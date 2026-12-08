use crc32fast::Hasher as Crc32Hasher;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SfvEntryResult {
    pub filename: String,
    pub expected_crc: u32,
    pub actual_crc: Option<u32>,
    pub intact: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SfvVerifyReport {
    pub sfv_file: String,
    pub total: usize,
    pub intact: usize,
    pub failed: usize,
    pub missing: usize,
    pub entries: Vec<SfvEntryResult>,
}

/// Detects obfuscated/extensionless `.sfv` files (e.g. `11_14` in `-xpost` releases) and uses
/// parallel hardware CRC32 (`crc32fast` + `rayon`) to rename obfuscated sibling files back to
/// their exact original names (`.rar`, `.r00`, `.r01`, etc.).
pub fn deobfuscate_from_sfv(dir: &Path) -> Vec<(String, String)> {
    let mut renames = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return renames;
    };
    let mut all_paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    all_paths.sort();

    // Step 1: discover explicit `.sfv` files AND extensionless/generic small text files matching strict SFV syntax
    let mut sfv_sets: Vec<(PathBuf, Vec<(String, u32)>)> = Vec::new();
    for path in &all_paths {
        let len = path.metadata().map(|m| m.len()).unwrap_or(0);
        if len == 0 || len > 512 * 1024 {
            continue;
        }
        let is_sfv_ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("sfv"))
            .unwrap_or(false);
        let is_known_other = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| {
                let l = e.to_ascii_lowercase();
                !l.is_empty() && l != "bin" && l != "txt" && !l.chars().all(|c| c.is_ascii_digit())
            })
            .unwrap_or(false);
        if !is_sfv_ext && is_known_other {
            continue;
        }
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        let end = bytes.iter().rposition(|&b| b != 0).map(|i| i + 1).unwrap_or(0);
        let trimmed = &bytes[..end];
        if trimmed.is_empty() || trimmed.contains(&0) {
            continue;
        }
        let Ok(text) = std::str::from_utf8(trimmed) else {
            continue;
        };
        let (parsed, total_data_lines) = parse_sfv_strict(text);
        let looks_like_sfv = if is_sfv_ext {
            !parsed.is_empty()
        } else {
            total_data_lines > 0
                && parsed.len() == total_data_lines
                && parsed.iter().all(|(name, _)| name.contains('.'))
        };
        if !looks_like_sfv {
            continue;
        }
        let mut active_path = path.clone();
        if !is_sfv_ext {
            if let Some(old_name) = path.file_name().and_then(|n| n.to_str()) {
                let mut cand_name = format!("{old_name}.sfv");
                let mut cand_path = dir.join(&cand_name);
                let mut n = 1u32;
                while cand_path.exists() {
                    cand_name = format!("{old_name}_{n}.sfv");
                    cand_path = dir.join(&cand_name);
                    n += 1;
                }
                if std::fs::rename(path, &cand_path).is_ok() {
                    renames.push((old_name.to_string(), cand_name));
                    active_path = cand_path;
                }
            }
        }
        sfv_sets.push((active_path, parsed));
    }

    if sfv_sets.is_empty() {
        return renames;
    }

    // Step 2: check if any referenced SFV filename is missing on disk before hashing
    let sfv_paths: HashSet<PathBuf> = sfv_sets.iter().map(|(p, _)| p.clone()).collect();
    let mut expected_lower: HashSet<String> = HashSet::new();
    let mut missing_entries: Vec<(String, u32)> = Vec::new();
    for (_, list) in &sfv_sets {
        for (fname, crc) in list {
            expected_lower.insert(fname.to_ascii_lowercase());
            if !safe_child(dir, fname).exists() {
                missing_entries.push((fname.clone(), *crc));
            }
        }
    }
    if missing_entries.is_empty() {
        return renames;
    }

    // Step 3: compute hardware CRC32 in parallel across unmatched files in `dir`
    let candidates: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            if !p.is_file() || sfv_paths.contains(p) {
                return false;
            }
            let lower = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            !lower.ends_with(".sfv")
                && !lower.ends_with(".par2")
                && !expected_lower.contains(&lower)
        })
        .collect();

    let hashed: Vec<(u32, PathBuf)> = candidates
        .par_iter()
        .filter_map(|p| file_crc32(p).ok().map(|c| (c, p.clone())))
        .collect();

    let mut by_crc: HashMap<u32, Vec<PathBuf>> = HashMap::new();
    for (crc, p) in hashed {
        by_crc.entry(crc).or_default().push(p);
    }
    for v in by_crc.values_mut() {
        v.sort();
    }

    for (fname, expected_crc) in missing_entries {
        let target = safe_child(dir, &fname);
        if target.exists() {
            continue;
        }
        let Some(list) = by_crc.get_mut(&expected_crc) else {
            continue;
        };
        if list.is_empty() {
            continue;
        }
        let src = list.remove(0);
        if let Some(parent) = target.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if std::fs::rename(&src, &target).is_ok() {
            let old = src
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_string();
            renames.push((old, fname));
        }
    }

    renames
}

/// Scans `dir` for `.sfv` files and verifies referenced files in parallel using hardware CRC32.
pub fn verify_sfv_in_directory(dir: &Path) -> Vec<SfvVerifyReport> {
    let mut reports = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return reports;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let is_sfv = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("sfv"))
            .unwrap_or(false);
        if !is_sfv {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let parsed = parse_sfv(&raw);
        if parsed.is_empty() {
            continue;
        }

        let results: Vec<SfvEntryResult> = parsed
            .par_iter()
            .map(|(fname, expected)| {
                let target = safe_child(dir, fname);
                match file_crc32(&target) {
                    Ok(actual) => SfvEntryResult {
                        filename: fname.clone(),
                        expected_crc: *expected,
                        actual_crc: Some(actual),
                        intact: actual == *expected,
                    },
                    Err(_) => SfvEntryResult {
                        filename: fname.clone(),
                        expected_crc: *expected,
                        actual_crc: None,
                        intact: false,
                    },
                }
            })
            .collect();

        let total = results.len();
        let intact = results.iter().filter(|r| r.intact).count();
        let missing = results.iter().filter(|r| r.actual_crc.is_none()).count();
        let failed = total - intact - missing;
        let sfv_file = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("check.sfv")
            .to_string();

        reports.push(SfvVerifyReport {
            sfv_file,
            total,
            intact,
            failed,
            missing,
            entries: results,
        });
    }
    reports
}

pub fn parse_sfv(content: &str) -> Vec<(String, u32)> {
    parse_sfv_strict(content).0
}

fn parse_sfv_strict(content: &str) -> (Vec<(String, u32)>, usize) {
    let mut out = Vec::new();
    let mut data_lines = 0usize;
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        data_lines += 1;
        if let Some((name, hex_crc)) = line.rsplit_once(char::is_whitespace) {
            let clean_hex = hex_crc.trim();
            if clean_hex.len() == 8 {
                if let Ok(crc) = u32::from_str_radix(clean_hex, 16) {
                    let clean_name = name.trim().trim_matches('"');
                    if !clean_name.is_empty() {
                        out.push((clean_name.to_string(), crc));
                    }
                }
            }
        }
    }
    (out, data_lines)
}

fn safe_child(dir: &Path, rel: &str) -> std::path::PathBuf {
    let mut p = dir.to_path_buf();
    for c in Path::new(rel).components() {
        if let std::path::Component::Normal(s) = c {
            p.push(s);
        }
    }
    p
}

fn file_crc32(path: &Path) -> std::io::Result<u32> {
    let mut f = File::open(path)?;
    let mut hasher = Crc32Hasher::new();
    let mut buf = [0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_sfv_intact_and_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let data = b"VeloNZB hardware CRC32 test payload";
        let crc = crc32fast::hash(data);
        std::fs::write(dir.path().join("my file.rar"), data).unwrap();
        std::fs::write(dir.path().join("bad.rar"), b"tampered").unwrap();
        std::fs::write(
            dir.path().join("release.sfv"),
            format!("; generated comment\nmy file.rar {crc:08X}\nbad.rar {crc:08X}\nmissing.rar 00000000\n"),
        )
        .unwrap();

        let reps = verify_sfv_in_directory(dir.path());
        assert_eq!(reps.len(), 1);
        assert_eq!(reps[0].total, 3);
        assert_eq!(reps[0].intact, 1);
        assert_eq!(reps[0].failed, 1);
        assert_eq!(reps[0].missing, 1);
    }

    #[test]
    fn deobfuscates_extensionless_xpost_rar4_volumes_via_sfv_crc32() {
        let dir = tempfile::tempdir().unwrap();
        let vol_first = b"Rar!\x1a\x07\x00first-volume-payload";
        let vol_r00 = b"Rar!\x1a\x07\x00second-volume-payload";
        let crc1 = crc32fast::hash(vol_first);
        let crc2 = crc32fast::hash(vol_r00);

        std::fs::write(dir.path().join("13_14"), vol_first).unwrap();
        std::fs::write(dir.path().join("2_14"), vol_r00).unwrap();
        std::fs::write(dir.path().join("14"), "   Release NFO text line\n   Not an SFV\n").unwrap();
        std::fs::write(
            dir.path().join("11_14"),
            format!("charmed.s05e03.rar {crc1:08x}\ncharmed.s05e03.r00 {crc2:08x}\n"),
        )
        .unwrap();

        let renames = deobfuscate_from_sfv(dir.path());
        assert_eq!(renames.len(), 3);
        assert!(dir.path().join("11_14.sfv").exists());
        assert!(dir.path().join("charmed.s05e03.rar").exists());
        assert!(dir.path().join("charmed.s05e03.r00").exists());
        // NFO must remain untouched
        assert!(dir.path().join("14").exists());
    }
}
