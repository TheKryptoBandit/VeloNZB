use crc32fast::Hasher as Crc32Hasher;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::Read;
use std::path::Path;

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
    let mut out = Vec::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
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
    out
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
}
