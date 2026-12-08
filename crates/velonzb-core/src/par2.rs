use crate::error::{Result, VeloError};
use crc32fast::Hasher as Crc32Hasher;
use md5::{Digest, Md5};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

const PAR2_MAGIC: &[u8; 8] = b"PAR2\0PKT";
const TYPE_MAIN: &[u8; 16] = b"PAR 2.0\0Main\0\0\0\0";
const TYPE_FILE_DESC: &[u8; 16] = b"PAR 2.0\0FileDesc";
const TYPE_IFSC: &[u8; 16] = b"PAR 2.0\0IFSC\0\0\0\0";
const TYPE_RECV_SLIC: &[u8; 16] = b"PAR 2.0\0RecvSlic";
const TYPE_CREATOR: &[u8; 16] = b"PAR 2.0\0Creator\0";

#[derive(Debug, Clone)]
pub struct Par2FileDesc {
    pub file_id: [u8; 16],
    pub hash_full: [u8; 16],
    pub hash_16k: [u8; 16],
    pub file_length: u64,
    pub file_name: String,
}

#[derive(Debug, Clone, Copy)]
pub struct SliceChecksum {
    pub md5: [u8; 16],
    pub crc32: u32,
}

#[derive(Debug, Clone)]
pub struct Par2Set {
    pub recovery_set_id: [u8; 16],
    pub slice_size: u64,
    pub recovery_file_ids: Vec<[u8; 16]>,
    pub files: HashMap<[u8; 16], Par2FileDesc>,
    pub slice_checksums: HashMap<[u8; 16], Vec<SliceChecksum>>,
    pub recovery_slices_found: u32,
    pub creator: Option<String>,
    pub par2_files: Vec<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Par2FileVerifyStatus {
    pub expected_name: String,
    pub matched_name: Option<String>,
    pub intact: bool,
    pub missing: bool,
    pub renamed_from_obfuscated: bool,
    pub total_slices: u32,
    pub valid_slices: u32,
    pub damaged_slices: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Par2VerifyReport {
    pub slice_size: u64,
    pub total_files: usize,
    pub intact_files: usize,
    pub damaged_files: usize,
    pub missing_files: usize,
    pub total_slices: u32,
    pub valid_slices: u32,
    pub needed_blocks: u32,
    pub available_recovery_blocks: u32,
    pub repair_needed: bool,
    pub repairable: bool,
    pub renames_applied: Vec<(String, String)>,
    pub files: Vec<Par2FileVerifyStatus>,
    pub index_file: Option<PathBuf>,
}

/// Returns `true` if `path` starts with the PAR2 2.0 packet magic (`PAR2\0PKT`).
/// If the initial header bytes are all zeroes (e.g. a missing first segment on a recovery volume),
/// scans up to the first 64 KiB for a valid packet magic marker.
pub fn file_has_par2_magic(path: &Path) -> bool {
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    let mut head = [0u8; 8];
    if f.read_exact(&mut head).is_err() {
        return false;
    }
    if &head == PAR2_MAGIC {
        return true;
    }
    if head.iter().all(|&b| b == 0) {
        let mut buf = vec![0u8; 65536];
        if let Ok(n) = f.read(&mut buf) {
            return n >= 8 && buf[..n].windows(8).any(|w| w == PAR2_MAGIC);
        }
    }
    false
}

/// Scans `dir` for obfuscated/extensionless files (e.g. `14`, `1_14`, `file_0013.bin`) whose binary
/// contents are valid PAR2 2.0 packets (`PAR2\0PKT`) and appends `.par2` so both `par2cmdline-turbo`
/// repair and post-processing `.par2` cleanup work cleanly.
pub fn reveal_obfuscated_par2_files(dir: &Path) -> Vec<(String, String)> {
    let mut renamed = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return renamed;
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    paths.sort();

    for path in paths {
        let has_par2_ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("par2"))
            .unwrap_or(false);
        if has_par2_ext || !file_has_par2_magic(&path) {
            continue;
        }
        let Some(old_name) = path.file_name().and_then(|n| n.to_str()).map(|s| s.to_string()) else {
            continue;
        };
        let mut candidate_name = format!("{old_name}.par2");
        let mut candidate_path = dir.join(&candidate_name);
        let mut idx = 1u32;
        while candidate_path.exists() {
            candidate_name = format!("{old_name}_{idx}.par2");
            candidate_path = dir.join(&candidate_name);
            idx += 1;
        }
        if std::fs::rename(&path, &candidate_path).is_ok() {
            renamed.push((old_name, candidate_name));
        }
    }
    renamed
}

/// Scans a directory for PAR2 files (matching `.par2` extension OR `PAR2\0PKT` magic bytes),
/// parses valid PAR2 2.0 packets, and merges them by recovery set ID.
pub fn load_par2_sets(dir: &Path) -> Result<Vec<Par2Set>> {
    let mut par2_paths = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_file() {
            let is_ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("par2"))
                .unwrap_or(false);
            if is_ext || file_has_par2_magic(&path) {
                par2_paths.push(path);
            }
        }
    }
    par2_paths.sort();

    let mut sets: HashMap<[u8; 16], Par2Set> = HashMap::new();
    let mut seen_exponents: HashMap<[u8; 16], std::collections::HashSet<u32>> = HashMap::new();

    for path in par2_paths {
        let mut f = match File::open(&path) {
            Ok(f) => f,
            Err(_) => continue,
        };
        let meta_len = f.metadata().map(|m| m.len()).unwrap_or(0);
        if meta_len < 64 {
            continue;
        }
        // Stream header + metadata packets without loading giant recovery slice bodies into RAM!
        let mut offset = 0u64;
        let mut header = [0u8; 64];
        use std::io::{Seek, SeekFrom};

        while offset + 64 <= meta_len {
            if f.seek(SeekFrom::Start(offset)).is_err() || f.read_exact(&mut header).is_err() {
                break;
            }
            if &header[0..8] != PAR2_MAGIC {
                // Scan forward 4 KiB window for next magic
                offset += 1;
                let scan_len = (meta_len - offset).min(65536) as usize;
                if scan_len < 8 {
                    break;
                }
                let mut buf = vec![0u8; scan_len];
                if f.seek(SeekFrom::Start(offset)).is_err() || f.read_exact(&mut buf).is_err() {
                    break;
                }
                if let Some(rel) = buf.windows(8).position(|w| w == PAR2_MAGIC) {
                    offset += rel as u64;
                    continue;
                } else {
                    offset += scan_len.saturating_sub(7) as u64;
                    continue;
                }
            }

            let pkt_len = u64::from_le_bytes(header[8..16].try_into().unwrap());
            if pkt_len < 64 || pkt_len % 4 != 0 || offset + pkt_len > meta_len {
                offset += 8;
                continue;
            }

            let expected_hash: [u8; 16] = header[16..32].try_into().unwrap();
            let set_id: [u8; 16] = header[32..48].try_into().unwrap();
            let pkt_type: [u8; 16] = header[48..64].try_into().unwrap();
            let body_len = (pkt_len - 64) as usize;

            if &pkt_type == TYPE_RECV_SLIC {
                if body_len >= 4 {
                    let mut exp_bytes = [0u8; 4];
                    if f.read_exact(&mut exp_bytes).is_ok() {
                        let exponent = u32::from_le_bytes(exp_bytes);
                        // Verify packet MD5 streaming in chunks so large recovery slices stay tiny in RAM
                        let mut hasher = Md5::new();
                        hasher.update(&header[32..64]);
                        hasher.update(exp_bytes);
                        let mut rem = body_len - 4;
                        let mut chunk = [0u8; 65536];
                        let mut ok = true;
                        while rem > 0 {
                            let take = rem.min(chunk.len());
                            if f.read_exact(&mut chunk[..take]).is_err() {
                                ok = false;
                                break;
                            }
                            hasher.update(&chunk[..take]);
                            rem -= take;
                        }
                        if ok && hasher.finalize().as_slice() == expected_hash {
                            let set = sets.entry(set_id).or_insert_with(|| Par2Set::empty(set_id));
                            if !set.par2_files.contains(&path) {
                                set.par2_files.push(path.clone());
                            }
                            if seen_exponents.entry(set_id).or_default().insert(exponent) {
                                set.recovery_slices_found += 1;
                            }
                        }
                    }
                }
                offset += pkt_len;
                continue;
            }

            // Cap non-recovery metadata packets at 64 MiB for safety
            if body_len > 64 * 1024 * 1024 {
                offset += pkt_len;
                continue;
            }
            let mut body = vec![0u8; body_len];
            if f.read_exact(&mut body).is_err() {
                break;
            }
            let mut hasher = Md5::new();
            hasher.update(&header[32..64]);
            hasher.update(&body);
            if hasher.finalize().as_slice() != expected_hash {
                offset += 8;
                continue;
            }

            let set = sets.entry(set_id).or_insert_with(|| Par2Set::empty(set_id));
            if !set.par2_files.contains(&path) {
                set.par2_files.push(path.clone());
            }

            match &pkt_type {
                t if t == TYPE_MAIN => {
                    if body.len() >= 12 {
                        set.slice_size = u64::from_le_bytes(body[0..8].try_into().unwrap());
                        let count = u32::from_le_bytes(body[8..12].try_into().unwrap()) as usize;
                        let mut ids = Vec::with_capacity(count.min((body.len() - 12) / 16));
                        for i in 0..count {
                            let pos = 12 + i * 16;
                            if pos + 16 <= body.len() {
                                ids.push(body[pos..pos + 16].try_into().unwrap());
                            }
                        }
                        set.recovery_file_ids = ids;
                    }
                }
                t if t == TYPE_FILE_DESC => {
                    if body.len() >= 56 {
                        let file_id: [u8; 16] = body[0..16].try_into().unwrap();
                        let hash_full: [u8; 16] = body[16..32].try_into().unwrap();
                        let hash_16k: [u8; 16] = body[32..48].try_into().unwrap();
                        let file_length = u64::from_le_bytes(body[48..56].try_into().unwrap());
                        let raw_name = &body[56..];
                        let trimmed = raw_name
                            .split(|&b| b == 0)
                            .next()
                            .unwrap_or(raw_name);
                        let file_name = String::from_utf8_lossy(trimmed).into_owned();
                        set.files.insert(
                            file_id,
                            Par2FileDesc {
                                file_id,
                                hash_full,
                                hash_16k,
                                file_length,
                                file_name,
                            },
                        );
                    }
                }
                t if t == TYPE_IFSC => {
                    if body.len() >= 16 {
                        let file_id: [u8; 16] = body[0..16].try_into().unwrap();
                        let mut slices = Vec::with_capacity((body.len() - 16) / 20);
                        let mut pos = 16;
                        while pos + 20 <= body.len() {
                            let md5: [u8; 16] = body[pos..pos + 16].try_into().unwrap();
                            let crc32 = u32::from_le_bytes(body[pos + 16..pos + 20].try_into().unwrap());
                            slices.push(SliceChecksum { md5, crc32 });
                            pos += 20;
                        }
                        set.slice_checksums.insert(file_id, slices);
                    }
                }
                t if t == TYPE_CREATOR => {
                    let trimmed = body.split(|&b| b == 0).next().unwrap_or(&body);
                    set.creator = Some(String::from_utf8_lossy(trimmed).into_owned());
                }
                _ => {}
            }

            offset += pkt_len;
        }
    }

    Ok(sets
        .into_values()
        .filter(|s| s.slice_size > 0 && !s.files.is_empty())
        .collect())
}

impl Par2Set {
    fn empty(recovery_set_id: [u8; 16]) -> Self {
        Self {
            recovery_set_id,
            slice_size: 0,
            recovery_file_ids: Vec::new(),
            files: HashMap::new(),
            slice_checksums: HashMap::new(),
            recovery_slices_found: 0,
            creator: None,
            par2_files: Vec::new(),
        }
    }

    /// Returns the smallest `.par2` file (typically the index file) for passing to external `par2 repair`.
    pub fn primary_index_file(&self) -> Option<PathBuf> {
        self.par2_files
            .iter()
            .min_by_key(|p| {
                let is_vol = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|s| s.to_lowercase().contains(".vol"))
                    .unwrap_or(false);
                let size = p.metadata().map(|m| m.len()).unwrap_or(u64::MAX);
                (is_vol, size)
            })
            .cloned()
    }

    /// Verifies all files in the recovery set in parallel via `rayon`.
    /// If `auto_rename_obfuscated` is true, files matching `(file_length, hash_16k)` are renamed to their real PAR2 names!
    pub fn verify_directory(
        &self,
        dir: &Path,
        auto_rename_obfuscated: bool,
    ) -> Result<Par2VerifyReport> {
        if self.slice_size == 0 {
            return Err(VeloError::Par2("PAR2 set has zero slice_size".into()));
        }

        let target_ids: Vec<[u8; 16]> = if self.recovery_file_ids.is_empty() {
            self.files.keys().copied().collect()
        } else {
            self.recovery_file_ids.clone()
        };

        // Include non-recovery files from FileDesc (e.g. .nfo/.sfv) when renaming obfuscated releases
        let all_known_ids: Vec<[u8; 16]> = self.files.keys().copied().collect();

        // Build lookup index of non-par2 files by (size, hash_16k) only if any expected filename is missing
        let mut any_missing_by_name = false;
        for id in &all_known_ids {
            if let Some(desc) = self.files.get(id) {
                let candidate = safe_join(dir, &desc.file_name);
                if !candidate.exists() {
                    any_missing_by_name = true;
                    break;
                }
            }
        }

        let mut renames_applied = Vec::new();
        let mut obfuscated_matches: HashMap<[u8; 16], PathBuf> = HashMap::new();

        if any_missing_by_name {
            let mut by_sig: HashMap<(u64, [u8; 16]), PathBuf> = HashMap::new();
            let mut unmatched_by_len: HashMap<u64, Vec<PathBuf>> = HashMap::new();
            let expected_names: std::collections::HashSet<String> = self
                .files
                .values()
                .map(|d| d.file_name.to_lowercase())
                .collect();
            let par2_set: std::collections::HashSet<&PathBuf> = self.par2_files.iter().collect();

            if let Ok(entries) = std::fs::read_dir(dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if !path.is_file() || par2_set.contains(&path) {
                        continue;
                    }
                    let fname = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or_default()
                        .to_lowercase();
                    if fname.ends_with(".par2") || expected_names.contains(&fname) {
                        continue;
                    }
                    if let Ok(sig) = compute_file_16k_sig(&path) {
                        unmatched_by_len.entry(sig.0).or_default().push(path.clone());
                        by_sig.insert(sig, path);
                    }
                }
            }

            let mut claimed: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();

            // Pass 1: exact (file_length, 16 KiB MD5) match
            for id in &all_known_ids {
                if let Some(desc) = self.files.get(id) {
                    let expected_path = safe_join(dir, &desc.file_name);
                    if !expected_path.exists() {
                        if let Some(found_path) = by_sig.remove(&(desc.file_length, desc.hash_16k)) {
                            claimed.insert(found_path.clone());
                            if auto_rename_obfuscated {
                                if let Some(parent) = expected_path.parent() {
                                    let _ = std::fs::create_dir_all(parent);
                                }
                                if std::fs::rename(&found_path, &expected_path).is_ok() {
                                    let old_name = found_path
                                        .file_name()
                                        .and_then(|n| n.to_str())
                                        .unwrap_or_default()
                                        .to_string();
                                    renames_applied.push((old_name, desc.file_name.clone()));
                                    obfuscated_matches.insert(*id, expected_path);
                                    continue;
                                }
                            }
                            obfuscated_matches.insert(*id, found_path);
                        }
                    }
                }
            }

            // Pass 2: if a damaged obfuscated file had a corrupted byte inside its first 16 KiB,
            // match it against IFSC slice checksums so it can still be renamed & repaired cleanly.
            for id in &target_ids {
                if obfuscated_matches.contains_key(id) {
                    continue;
                }
                let Some(desc) = self.files.get(id) else {
                    continue;
                };
                let expected_path = safe_join(dir, &desc.file_name);
                if expected_path.exists() {
                    continue;
                }
                let Some(checksums) = self.slice_checksums.get(id) else {
                    continue;
                };
                if checksums.is_empty() {
                    continue;
                }
                let mut best: Option<(u32, PathBuf)> = None;
                if let Some(cands) = unmatched_by_len.get(&desc.file_length) {
                    for cand in cands {
                        if claimed.contains(cand) {
                            continue;
                        }
                        let valid = count_valid_slices(cand, self.slice_size, checksums).unwrap_or(0);
                        if valid > 0 && best.as_ref().map(|(b, _)| valid > *b).unwrap_or(true) {
                            best = Some((valid, cand.clone()));
                        }
                    }
                }
                if let Some((_, found_path)) = best {
                    claimed.insert(found_path.clone());
                    if auto_rename_obfuscated {
                        if let Some(parent) = expected_path.parent() {
                            let _ = std::fs::create_dir_all(parent);
                        }
                        if std::fs::rename(&found_path, &expected_path).is_ok() {
                            let old_name = found_path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or_default()
                                .to_string();
                            renames_applied.push((old_name, desc.file_name.clone()));
                            obfuscated_matches.insert(*id, expected_path);
                            continue;
                        }
                    }
                    obfuscated_matches.insert(*id, found_path);
                }
            }
        }

        let results: Vec<Par2FileVerifyStatus> = target_ids
            .par_iter()
            .filter_map(|id| self.files.get(id).map(|desc| (id, desc)))
            .map(|(id, desc)| {
                let total_slices = if desc.file_length == 0 {
                    0
                } else {
                    desc.file_length.div_ceil(self.slice_size) as u32
                };
                let renamed = obfuscated_matches.contains_key(id);
                let path = obfuscated_matches
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| safe_join(dir, &desc.file_name));

                if !path.exists() {
                    return Par2FileVerifyStatus {
                        expected_name: desc.file_name.clone(),
                        matched_name: None,
                        intact: false,
                        missing: true,
                        renamed_from_obfuscated: false,
                        total_slices,
                        valid_slices: 0,
                        damaged_slices: total_slices,
                    };
                }

                let matched_name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|s| s.to_string());

                // Fast path: check length + 16k hash + full MD5
                if verify_full_md5(&path, desc).unwrap_or(false) {
                    return Par2FileVerifyStatus {
                        expected_name: desc.file_name.clone(),
                        matched_name,
                        intact: true,
                        missing: false,
                        renamed_from_obfuscated: renamed,
                        total_slices,
                        valid_slices: total_slices,
                        damaged_slices: 0,
                    };
                }

                // Detailed path: per-slice verification using IFSC (CRC32 + MD5)
                let valid = if let Some(checksums) = self.slice_checksums.get(id) {
                    count_valid_slices(&path, self.slice_size, checksums).unwrap_or(0)
                } else {
                    0
                };
                let damaged = total_slices.saturating_sub(valid);

                Par2FileVerifyStatus {
                    expected_name: desc.file_name.clone(),
                    matched_name,
                    intact: false,
                    missing: false,
                    renamed_from_obfuscated: renamed,
                    total_slices,
                    valid_slices: valid,
                    damaged_slices: damaged,
                }
            })
            .collect();

        let total_files = results.len();
        let intact_files = results.iter().filter(|r| r.intact).count();
        let missing_files = results.iter().filter(|r| r.missing).count();
        let damaged_files = total_files - intact_files - missing_files;
        let total_slices: u32 = results.iter().map(|r| r.total_slices).sum();
        let valid_slices: u32 = results.iter().map(|r| r.valid_slices).sum();
        let needed_blocks = total_slices.saturating_sub(valid_slices);
        let repair_needed = needed_blocks > 0 || damaged_files > 0 || missing_files > 0;
        let repairable = needed_blocks <= self.recovery_slices_found;

        Ok(Par2VerifyReport {
            slice_size: self.slice_size,
            total_files,
            intact_files,
            damaged_files,
            missing_files,
            total_slices,
            valid_slices,
            needed_blocks,
            available_recovery_blocks: self.recovery_slices_found,
            repair_needed,
            repairable,
            renames_applied,
            files: results,
            index_file: self.primary_index_file(),
        })
    }
}

fn safe_join(base: &Path, rel: &str) -> PathBuf {
    let mut out = base.to_path_buf();
    for comp in Path::new(rel).components() {
        if let std::path::Component::Normal(s) = comp {
            out.push(s);
        }
    }
    out
}

fn compute_file_16k_sig(path: &Path) -> std::io::Result<(u64, [u8; 16])> {
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    let take = (len as usize).min(16384);
    let mut buf = vec![0u8; take];
    f.read_exact(&mut buf)?;
    let digest: [u8; 16] = Md5::digest(&buf).into();
    Ok((len, digest))
}

fn verify_full_md5(path: &Path, desc: &Par2FileDesc) -> std::io::Result<bool> {
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    if len != desc.file_length {
        return Ok(false);
    }
    let mut hasher_full = Md5::new();
    let mut hasher_16k = Md5::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut read_total = 0usize;
    let mut checked_16k = false;

    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if !checked_16k {
            let need = 16384usize.saturating_sub(read_total);
            let take = n.min(need);
            hasher_16k.update(&buf[..take]);
            read_total += take;
            if read_total >= 16384 || (read_total as u64) == len {
                checked_16k = true;
                if hasher_16k.clone().finalize().as_slice() != desc.hash_16k {
                    return Ok(false);
                }
            }
        }
        hasher_full.update(&buf[..n]);
    }

    if !checked_16k && hasher_16k.finalize().as_slice() != desc.hash_16k {
        return Ok(false);
    }
    Ok(hasher_full.finalize().as_slice() == desc.hash_full)
}

fn count_valid_slices(
    path: &Path,
    slice_size: u64,
    expected: &[SliceChecksum],
) -> std::io::Result<u32> {
    if expected.is_empty() || slice_size == 0 {
        return Ok(0);
    }
    let mut f = File::open(path)?;
    let s_size = slice_size as usize;
    let file_len = f.metadata()?.len();

    // Pass 1: Fast aligned-offset check
    let mut matched = vec![false; expected.len()];
    let mut buf = vec![0u8; s_size];
    let mut valid = 0u32;

    for (idx, exp) in expected.iter().enumerate() {
        let mut filled = 0usize;
        while filled < s_size {
            let n = f.read(&mut buf[filled..])?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        if filled == 0 {
            break;
        }
        if filled < s_size {
            buf[filled..].fill(0);
        }
        let mut crc = Crc32Hasher::new();
        crc.update(&buf);
        if crc.finalize() == exp.crc32 && Md5::digest(&buf).as_slice() == exp.md5 {
            matched[idx] = true;
            valid += 1;
        }
    }

    // Pass 2: If there are unmatched slices and file is at least 1 full slice (cap window at 32 MiB),
    // run O(1)-per-byte Galois-field rolling IEEE CRC32 scan to detect shifted/misaligned intact blocks!
    if (valid as usize) < expected.len() && file_len >= slice_size && s_size <= 32 * 1024 * 1024 {
        let mut lookup: HashMap<u32, Vec<usize>> = HashMap::new();
        for (idx, exp) in expected.iter().enumerate() {
            if !matched[idx] {
                lookup.entry(exp.crc32).or_default().push(idx);
            }
        }
        if !lookup.is_empty() {
            use std::io::{Seek, SeekFrom};
            f.seek(SeekFrom::Start(0))?;
            let roller = RollingCrc32::new(slice_size);
            let mut ring = vec![0u8; s_size];
            if f.read_exact(&mut ring).is_ok() {
                let mut acc = roller.init_linear(&ring);
                let mut head = 0usize; // oldest byte index in circular buffer `ring`
                let mut skip_until: u64 = 0;
                let mut pos: u64 = 0; // start offset of current window in file

                let check_hit = |crc_val: u32,
                                     ring: &[u8],
                                     head: usize,
                                     matched: &mut [bool],
                                     valid: &mut u32|
                 -> bool {
                    if let Some(cands) = lookup.get(&crc_val) {
                        for &idx in cands {
                            if matched[idx] {
                                continue;
                            }
                            let mut md5 = Md5::new();
                            md5.update(&ring[head..]);
                            md5.update(&ring[..head]);
                            if md5.finalize().as_slice() == expected[idx].md5 {
                                matched[idx] = true;
                                *valid += 1;
                                return true;
                            }
                        }
                    }
                    false
                };

                if check_hit(roller.finalize(acc), &ring, head, &mut matched, &mut valid) {
                    skip_until = slice_size;
                }

                let mut io_buf = vec![0u8; 256 * 1024];
                while (valid as usize) < expected.len() {
                    let n = f.read(&mut io_buf)?;
                    if n == 0 {
                        break;
                    }
                    for &b_in in &io_buf[..n] {
                        let b_out = ring[head];
                        ring[head] = b_in;
                        head += 1;
                        if head == s_size {
                            head = 0;
                        }
                        acc = roller.roll(acc, b_out, b_in);
                        pos += 1;
                        if pos >= skip_until
                            && check_hit(roller.finalize(acc), &ring, head, &mut matched, &mut valid)
                        {
                            skip_until = pos + slice_size;
                            if (valid as usize) == expected.len() {
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    Ok(valid)
}

/// O(1)-per-byte sliding-window IEEE CRC32 using GF(2) matrix exponentiation (`M^window_len`).
pub struct RollingCrc32 {
    crc_table: [u32; 256],
    remove_table: [u32; 256],
    final_xor: u32,
}

impl RollingCrc32 {
    pub fn new(window_len: u64) -> Self {
        let mut crc_table = [0u32; 256];
        for i in 0..256u32 {
            let mut c = i;
            for _ in 0..8 {
                c = if (c & 1) != 0 {
                    (c >> 1) ^ 0xEDB8_8320
                } else {
                    c >> 1
                };
            }
            crc_table[i as usize] = c;
        }

        // Single zero-byte shift operator in GF(2): col[k] = step(1 << k, 0)
        let mut byte_mat = [0u32; 32];
        for (k, slot) in byte_mat.iter_mut().enumerate() {
            let v = 1u32 << k;
            *slot = (v >> 8) ^ crc_table[(v & 0xFF) as usize];
        }

        // Compute M^window_len via binary exponentiation
        let mut pow_mat = [0u32; 32];
        for (k, slot) in pow_mat.iter_mut().enumerate() {
            *slot = 1u32 << k;
        }
        let mut base = byte_mat;
        let mut exp = window_len;
        while exp > 0 {
            if (exp & 1) != 0 {
                pow_mat = gf2_mat_mul(&base, &pow_mat);
            }
            base = gf2_mat_mul(&base, &base);
            exp >>= 1;
        }

        let mut remove_table = [0u32; 256];
        for (b, slot) in remove_table.iter_mut().enumerate() {
            let entered = crc_table[b]; // step(0, b)
            *slot = gf2_mat_vec(&pow_mat, entered);
        }

        let final_xor = gf2_mat_vec(&pow_mat, 0xFFFF_FFFF) ^ 0xFFFF_FFFF;
        Self {
            crc_table,
            remove_table,
            final_xor,
        }
    }

    #[inline]
    pub fn init_linear(&self, window: &[u8]) -> u32 {
        let mut acc = 0u32;
        for &b in window {
            acc = (acc >> 8) ^ self.crc_table[((acc as u8) ^ b) as usize];
        }
        acc
    }

    #[inline]
    pub fn roll(&self, acc: u32, b_out: u8, b_in: u8) -> u32 {
        let shifted = (acc >> 8) ^ self.crc_table[((acc as u8) ^ b_in) as usize];
        shifted ^ self.remove_table[b_out as usize]
    }

    #[inline]
    pub fn finalize(&self, acc: u32) -> u32 {
        acc ^ self.final_xor
    }
}

fn gf2_mat_vec(mat: &[u32; 32], mut vec: u32) -> u32 {
    let mut sum = 0u32;
    let mut idx = 0usize;
    while vec != 0 {
        if (vec & 1) != 0 {
            sum ^= mat[idx];
        }
        vec >>= 1;
        idx += 1;
    }
    sum
}

fn gf2_mat_mul(a: &[u32; 32], b: &[u32; 32]) -> [u32; 32] {
    let mut out = [0u32; 32];
    for (k, slot) in out.iter_mut().enumerate() {
        *slot = gf2_mat_vec(a, b[k]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_packet(set_id: [u8; 16], pkt_type: &[u8; 16], body: &[u8]) -> Vec<u8> {
        let pad = (4 - (body.len() % 4)) % 4;
        let pkt_len = (64 + body.len() + pad) as u64;
        let mut padded_body = body.to_vec();
        padded_body.resize(body.len() + pad, 0);

        let mut hasher = Md5::new();
        hasher.update(set_id);
        hasher.update(pkt_type);
        hasher.update(&padded_body);
        let hash: [u8; 16] = hasher.finalize().into();

        let mut out = Vec::with_capacity(pkt_len as usize);
        out.extend_from_slice(PAR2_MAGIC);
        out.extend_from_slice(&pkt_len.to_le_bytes());
        out.extend_from_slice(&hash);
        out.extend_from_slice(&set_id);
        out.extend_from_slice(pkt_type);
        out.extend_from_slice(&padded_body);
        out
    }

    fn make_synthetic_par2(file_name: &str, data: &[u8], slice_size: u64) -> Vec<u8> {
        let hash_full: [u8; 16] = Md5::digest(data).into();
        let hash_16k: [u8; 16] = Md5::digest(&data[..data.len().min(16384)]).into();
        let len_bytes = (data.len() as u64).to_le_bytes();

        let mut id_h = Md5::new();
        id_h.update(hash_16k);
        id_h.update(len_bytes);
        id_h.update(file_name.as_bytes());
        let file_id: [u8; 16] = id_h.finalize().into();

        let mut main_body = Vec::new();
        main_body.extend_from_slice(&slice_size.to_le_bytes());
        main_body.extend_from_slice(&1u32.to_le_bytes());
        main_body.extend_from_slice(&file_id);
        let set_id: [u8; 16] = Md5::digest(&main_body).into();

        let mut desc_body = Vec::new();
        desc_body.extend_from_slice(&file_id);
        desc_body.extend_from_slice(&hash_full);
        desc_body.extend_from_slice(&hash_16k);
        desc_body.extend_from_slice(&len_bytes);
        desc_body.extend_from_slice(file_name.as_bytes());

        let mut ifsc_body = Vec::new();
        ifsc_body.extend_from_slice(&file_id);
        for chunk in data.chunks(slice_size as usize) {
            let mut padded = vec![0u8; slice_size as usize];
            padded[..chunk.len()].copy_from_slice(chunk);
            let m: [u8; 16] = Md5::digest(&padded).into();
            let mut c = Crc32Hasher::new();
            c.update(&padded);
            ifsc_body.extend_from_slice(&m);
            ifsc_body.extend_from_slice(&c.finalize().to_le_bytes());
        }

        let mut recv_body = vec![0u8; 4 + slice_size as usize];
        recv_body[0..4].copy_from_slice(&0u32.to_le_bytes());

        let mut stream = Vec::new();
        stream.extend(build_packet(set_id, TYPE_MAIN, &main_body));
        stream.extend(build_packet(set_id, TYPE_FILE_DESC, &desc_body));
        stream.extend(build_packet(set_id, TYPE_IFSC, &ifsc_body));
        stream.extend(build_packet(set_id, TYPE_RECV_SLIC, &recv_body));
        stream
    }

    #[test]
    fn verifies_intact_damaged_and_obfuscated_files() {
        let dir = tempfile::tempdir().unwrap();
        // Use non-periodic pseudo-random bytes so slices are distinct under rolling CRC32 search
        let mut st: u64 = 0x1234_5678_9ABC_DEF0;
        let data: Vec<u8> = (0..10_000)
            .map(|_| {
                st = st.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (st >> 33) as u8
            })
            .collect();
        let par2 = make_synthetic_par2("movie.mkv", &data, 4096);
        std::fs::write(dir.path().join("movie.par2"), par2).unwrap();

        // Write with obfuscated filename first
        std::fs::write(dir.path().join("a9f8c7d6e5b4.bin"), &data).unwrap();
        let sets = load_par2_sets(dir.path()).unwrap();
        assert_eq!(sets.len(), 1);

        let report = sets[0].verify_directory(dir.path(), true).unwrap();
        assert!(!report.repair_needed);
        assert_eq!(report.intact_files, 1);
        assert_eq!(report.available_recovery_blocks, 1);
        assert_eq!(report.renames_applied.len(), 1);
        assert!(dir.path().join("movie.mkv").exists());

        // Corrupt 1 slice (slice #1 at byte 5000)
        let mut damaged = data.clone();
        damaged[5000] ^= 0xFF;
        std::fs::write(dir.path().join("movie.mkv"), &damaged).unwrap();
        let report2 = sets[0].verify_directory(dir.path(), false).unwrap();
        assert!(report2.repair_needed);
        assert_eq!(report2.needed_blocks, 1);
        assert_eq!(report2.valid_slices, 2);
        assert!(report2.repairable);

        // Shift entire file by prepending 137 junk bytes: rolling CRC32 must still find both full slices!
        let mut shifted = vec![0xAAu8; 137];
        shifted.extend_from_slice(&data);
        std::fs::write(dir.path().join("movie.mkv"), &shifted).unwrap();
        let report3 = sets[0].verify_directory(dir.path(), false).unwrap();
        assert!(report3.repair_needed);
        assert_eq!(report3.valid_slices, 2, "rolling CRC32 should recover both shifted full slices");

        // Extensionless obfuscated PAR2 index (`14`) + extensionless obfuscated data file (`2_14`):
        // mirrors real-world `-xpost` releases without `.par2` extension!
        let dir2 = tempfile::tempdir().unwrap();
        let par2_bytes = std::fs::read(dir.path().join("movie.par2")).unwrap();
        std::fs::write(dir2.path().join("14"), &par2_bytes).unwrap();
        std::fs::write(dir2.path().join("2_14"), &data).unwrap();
        let par2_renames = reveal_obfuscated_par2_files(dir2.path());
        assert_eq!(par2_renames, vec![("14".to_string(), "14.par2".to_string())]);
        let sets2 = load_par2_sets(dir2.path()).unwrap();
        assert_eq!(sets2.len(), 1);
        let rep_xpost = sets2[0].verify_directory(dir2.path(), true).unwrap();
        assert!(!rep_xpost.repair_needed);
        assert_eq!(rep_xpost.intact_files, 1);
        assert!(dir2.path().join("movie.mkv").exists());
    }

    #[test]
    fn rolling_crc32_matches_crc32fast_exact() {
        let data: Vec<u8> = (0..1024).map(|i| ((i * 73 + 19) % 256) as u8).collect();
        let win = 137usize;
        let roller = RollingCrc32::new(win as u64);
        let mut acc = roller.init_linear(&data[..win]);
        assert_eq!(roller.finalize(acc), crc32fast::hash(&data[..win]));
        for i in 1..=(data.len() - win) {
            acc = roller.roll(acc, data[i - 1], data[i + win - 1]);
            assert_eq!(
                roller.finalize(acc),
                crc32fast::hash(&data[i..i + win]),
                "mismatch at window offset {i}"
            );
        }
    }
}
