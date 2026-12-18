use regex::Regex;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use velonzb_core::config::{EngineConfig, ToolsConfig};
use velonzb_core::error::{Result, VeloError};
use velonzb_core::models::{ExternalToolStatus, JobRecord};

#[derive(Debug, Clone)]
pub struct ResolvedTools {
    pub par2: Option<String>,
    pub unrar: Option<String>,
    pub sevenzip: Option<String>,
}

pub fn resolve_tools(cfg: &ToolsConfig) -> ResolvedTools {
    ResolvedTools {
        par2: find_binary(cfg.par2_path.as_deref(), &["par2", "par2cmdline", "par2j64"]),
        unrar: find_binary(cfg.unrar_path.as_deref(), &["unrar", "unrar-nonfree"]),
        sevenzip: find_binary(cfg.sevenzip_path.as_deref(), &["7zz", "7z", "7za"]),
    }
}

pub async fn probe_external_tools(cfg: &ToolsConfig) -> Vec<ExternalToolStatus> {
    let resolved = resolve_tools(cfg);
    vec![
        probe_one("par2", resolved.par2, &["-V"]).await,
        probe_one("unrar", resolved.unrar, &["-?"]).await,
        probe_one("7z", resolved.sevenzip, &["i"]).await,
    ]
}

async fn probe_one(name: &str, path: Option<String>, args: &[&str]) -> ExternalToolStatus {
    let Some(bin) = path else {
        return ExternalToolStatus {
            name: name.to_string(),
            available: false,
            path: None,
            version: None,
        };
    };
    let version = Command::new(&bin)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await
        .ok()
        .and_then(|out| {
            let combined = format!(
                "{}\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            combined
                .lines()
                .map(|l| l.trim())
                .find(|l| !l.is_empty())
                .map(|l| l.chars().take(80).collect())
        });

    ExternalToolStatus {
        name: name.to_string(),
        available: true,
        path: Some(bin),
        version,
    }
}

fn find_binary(explicit: Option<&str>, candidates: &[&str]) -> Option<String> {
    if let Some(p) = explicit {
        let trimmed = p.trim();
        if !trimmed.is_empty() && Path::new(trimmed).exists() {
            return Some(trimmed.to_string());
        }
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        for cand in candidates {
            let p = dir.join(cand);
            if p.is_file() {
                return Some(p.to_string_lossy().into_owned());
            }
            #[cfg(windows)]
            {
                let p_exe = dir.join(format!("{cand}.exe"));
                if p_exe.is_file() {
                    return Some(p_exe.to_string_lossy().into_owned());
                }
            }
        }
    }
    None
}

/// Runs external `par2 repair` with live stdout percentage callbacks.
pub async fn run_par2_repair<F>(
    tools: &ToolsConfig,
    par2_index: &Path,
    work_dir: &Path,
    mut on_progress: F,
) -> Result<String>
where
    F: FnMut(f32, String) + Send,
{
    let resolved = resolve_tools(tools);
    let bin = resolved.par2.ok_or_else(|| VeloError::ExternalTool {
        tool: "par2".into(),
        message: "par2 binary not found in PATH or config".into(),
    })?;

    let mut cmd = Command::new(&bin);
    cmd.arg("r").arg("-q");
    if tools.par2_memory_limit_mb > 0 {
        cmd.arg(format!("-m{}", tools.par2_memory_limit_mb));
    }
    if tools.par2_threads > 0 {
        cmd.arg(format!("-t{}", tools.par2_threads));
    }
    for extra in &tools.par2_extra_args {
        if !extra.trim().is_empty() {
            cmd.arg(extra);
        }
    }
    cmd.arg(par2_index);
    // Pass sibling non-index files in work_dir so par2cmdline-turbo can match & recover
    // damaged obfuscated/extensionless files whose 16 KiB MD5 changed.
    if let Ok(entries) = std::fs::read_dir(work_dir) {
        let mut extras: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && p != par2_index)
            .collect();
        extras.sort();
        for p in extras {
            if let Some(name) = p.file_name() {
                cmd.arg(name);
            }
        }
    }
    cmd.current_dir(work_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    run_command_with_progress("par2", cmd, &mut on_progress).await
}

/// Collects candidate passwords (job-specific first, then global config, then optional passwords file).
pub fn collect_passwords(job_password: Option<&str>, engine: &EngineConfig) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |s: String| {
        if seen.insert(s.clone()) {
            out.push(s);
        }
    };
    if let Some(p) = job_password {
        if !p.is_empty() {
            push(p.to_string());
        }
    }
    for p in &engine.global_passwords {
        if !p.is_empty() {
            push(p.clone());
        }
    }
    if let Some(ref pf) = engine.passwords_file {
        if let Ok(raw) = std::fs::read_to_string(pf) {
            for line in raw.lines() {
                let t = line.trim();
                if !t.is_empty() && !t.starts_with('#') {
                    push(t.to_string());
                }
            }
        }
    }
    out
}

/// Detects primary entry-point archive files inside `dir` (recursively when requested).
pub fn find_archive_entrypoints(dir: &Path) -> Vec<PathBuf> {
    find_archive_entrypoints_recursive(dir, false)
}

pub fn find_archive_entrypoints_recursive(dir: &Path, recursive: bool) -> Vec<PathBuf> {
    static PART_RAR: OnceLock<Regex> = OnceLock::new();
    static OLD_RAR: OnceLock<Regex> = OnceLock::new();
    static SPLIT_7Z: OnceLock<Regex> = OnceLock::new();

    let part_rar = PART_RAR.get_or_init(|| Regex::new(r"(?i)\.part0*(\d+)\.rar$").unwrap());
    let old_rar = OLD_RAR.get_or_init(|| Regex::new(r"(?i)\.r\d{2,3}$").unwrap());
    let split_7z = SPLIT_7Z.get_or_init(|| Regex::new(r"(?i)\.(7z|zip)\.(\d{3})$").unwrap());

    let mut files = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return files;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() && recursive {
            let dname = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !dname.starts_with('_') {
                files.extend(find_archive_entrypoints_recursive(&path, true));
            }
            continue;
        }
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = name.to_lowercase();
        if let Some(caps) = part_rar.captures(&lower) {
            if caps[1].parse::<u32>().unwrap_or(0) == 1 {
                files.push(path);
            }
        } else if old_rar.is_match(&lower) {
            continue;
        } else if let Some(caps) = split_7z.captures(&lower) {
            if caps[2].parse::<u32>().unwrap_or(0) == 1 {
                files.push(path);
            }
        } else if lower.ends_with(".rar") || lower.ends_with(".zip") || lower.ends_with(".7z") {
            files.push(path);
        }
    }
    files.sort();
    files
}

/// Joins HJSplit/binary concatenated files (`foo.mkv.001`, `foo.mkv.002`, ...), ignoring `.7z.001` / `.zip.001`.
/// Returns a list of joined target filenames.
pub fn join_split_files(dir: &Path, delete_parts: bool) -> Result<Vec<String>> {
    static SPLIT_RE: OnceLock<Regex> = OnceLock::new();
    let re = SPLIT_RE.get_or_init(|| Regex::new(r"^(?i)(.+)\.(\d{3})$").unwrap());

    let mut groups: std::collections::HashMap<String, Vec<(u32, PathBuf)>> =
        std::collections::HashMap::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(Vec::new());
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if let Some(caps) = re.captures(name) {
            let base = caps[1].to_string();
            let base_l = base.to_lowercase();
            // `.7z.001` and `.zip.001` are extracted natively as split volumes by 7z;
            // `.rar.001` splits (HJSplit-cut RARs) DO need joining so `unrar` can read them.
            if base_l.ends_with(".7z") || base_l.ends_with(".zip") {
                continue;
            }
            if let Ok(num) = caps[2].parse::<u32>() {
                groups.entry(base).or_default().push((num, path));
            }
        }
    }

    let mut joined = Vec::new();
    let mut copy_buf = vec![0u8; 1024 * 1024];
    for (base, mut parts) in groups {
        parts.sort_by_key(|(n, _)| *n);
        if parts.len() < 2 || parts[0].0 != 1 {
            continue;
        }
        // Ensure parts are strictly contiguous (001, 002, ..., N)
        let contiguous = parts
            .iter()
            .enumerate()
            .all(|(i, (n, _))| *n == (i as u32) + 1);
        if !contiguous {
            continue;
        }

        let target = dir.join(&base);
        if target.exists() {
            continue;
        }
        use std::io::{Read, Write};
        let mut out = std::fs::File::create(&target)?;
        for (_, part_path) in &parts {
            let mut inp = std::fs::File::open(part_path)?;
            loop {
                let n = inp.read(&mut copy_buf)?;
                if n == 0 {
                    break;
                }
                out.write_all(&copy_buf[..n])?;
            }
        }
        out.flush()?;
        drop(out);
        if delete_parts {
            for (_, part_path) in &parts {
                let _ = std::fs::remove_file(part_path);
            }
        }
        joined.push(base);
    }
    Ok(joined)
}

/// Removes archive source volumes recursively when `recursive` is true.
pub fn cleanup_archive_volumes_recursive(dir: &Path, recursive: bool) {
    static VOL_RE: OnceLock<Regex> = OnceLock::new();
    let re = VOL_RE.get_or_init(|| {
        Regex::new(r"(?i)\.(rar|r\d{2,3}|s\d{2}|zip|z\d{2}|7z|7z\.\d{3}|zip\.\d{3})$").unwrap()
    });
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() && recursive {
                cleanup_archive_volumes_recursive(&p, true);
            } else if p.is_file() {
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    if re.is_match(name) {
                        let _ = std::fs::remove_file(&p);
                    }
                }
            }
        }
    }
}

/// Heuristic SABnzbd-style deobfuscation of extracted primary media files (e.g. `9f3a8b21c4d0e7f61234.mkv` -> `<job_name>.mkv`).
pub fn deobfuscate_final_media_files(dir: &Path, job_name: &str) -> Vec<(String, String)> {
    const MEDIA_EXTS: &[&str] = &[
        "mkv", "mp4", "avi", "m4v", "ts", "m2ts", "mov", "wmv", "webm", "iso", "img",
    ];
    let clean_job = velonzb_core::nzb::sanitize_filename(job_name);
    if clean_job.len() < 4 || is_obfuscated_stem(&clean_job) {
        return Vec::new();
    }

    let mut media_files: Vec<(u64, PathBuf)> = Vec::new();
    collect_files_by_ext(dir, MEDIA_EXTS, &mut media_files);
    if media_files.is_empty() {
        return Vec::new();
    }
    media_files.sort_by(|a, b| b.0.cmp(&a.0));

    let mut renames = Vec::new();
    let (_, largest) = &media_files[0];
    let Some(stem) = largest.file_stem().and_then(|s| s.to_str()) else {
        return renames;
    };
    let Some(ext) = largest.extension().and_then(|s| s.to_str()) else {
        return renames;
    };
    if is_obfuscated_stem(stem) {
        let new_name = format!("{clean_job}.{ext}");
        let new_path = largest.with_file_name(&new_name);
        if !new_path.exists() && std::fs::rename(largest, &new_path).is_ok() {
            let old_name = largest
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            renames.push((old_name, new_name));
            // Also rename matching sidecar subtitle files sharing the exact obfuscated stem
            for side_ext in ["srt", "sub", "idx", "ass", "vtt", "nfo"] {
                let side_old = largest.with_extension(side_ext);
                let side_new = largest.with_file_name(format!("{clean_job}.{side_ext}"));
                if side_old.is_file() && !side_new.exists() {
                    let _ = std::fs::rename(&side_old, &side_new);
                }
            }
        }
    }
    renames
}

pub fn is_obfuscated_stem(stem: &str) -> bool {
    let s = stem.trim();
    if s.is_empty() {
        return false;
    }
    // Pure hex string of length >= 12 (classic MD5/UUID/random obfuscation)
    let no_dash: String = s.chars().filter(|&c| c != '-' && c != '_').collect();
    if no_dash.len() >= 12 && no_dash.chars().all(|c| c.is_ascii_hexdigit()) {
        return true;
    }
    // Long mixed alphanumeric gibberish with no spaces/dots and high digit/case transitions
    if s.len() >= 16 && !s.contains(' ') && !s.contains('.') && s.chars().all(|c| c.is_ascii_alphanumeric()) {
        let digits = s.chars().filter(|c| c.is_ascii_digit()).count();
        let uppers = s.chars().filter(|c| c.is_ascii_uppercase()).count();
        let lowers = s.chars().filter(|c| c.is_ascii_lowercase()).count();
        if digits >= 4 && uppers >= 2 && lowers >= 2 {
            return true;
        }
    }
    // Generic numeric, counter (`1_14`), or fallback filenames like `file_0001` or `1234567890`
    if s.len() >= 6 && s.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    if velonzb_core::nzb::is_generic_or_counter_filename(s) {
        return true;
    }
    s.starts_with("file_") && s[5..].chars().all(|c| c.is_ascii_digit())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SniffedFormat {
    Rar4,
    Rar5 { volume_part: Option<u64> },
    SevenZip,
    Zip,
    Mkv,
    Mp4,
    Avi,
    Flac,
    Ogg,
    MpegTs,
}

fn read_rar5_vint(buf: &[u8], pos: &mut usize) -> Option<u64> {
    let mut val = 0u64;
    let mut shift = 0u32;
    for _ in 0..10 {
        let b = *buf.get(*pos)?;
        *pos += 1;
        val |= ((b & 0x7F) as u64) << shift;
        if (b & 0x80) == 0 {
            return Some(val);
        }
        shift += 7;
        if shift >= 64 {
            return None;
        }
    }
    None
}

/// Reads the 1-based volume part number from a RAR 5.0 unencrypted main archive header.
/// Returns `Some(1)` for the first volume, `Some(2)` for the second, etc., or `None` if single-volume/encrypted.
fn parse_rar5_volume_part(buf: &[u8]) -> Option<u64> {
    // 8-byte signature + 4-byte CRC32
    if buf.len() < 16 || &buf[..8] != b"Rar!\x1a\x07\x01\x00" {
        return None;
    }
    let mut pos = 12usize;
    let _hdr_size = read_rar5_vint(buf, &mut pos)?;
    let hdr_type = read_rar5_vint(buf, &mut pos)?;
    if hdr_type != 1 {
        return None;
    }
    let hdr_flags = read_rar5_vint(buf, &mut pos)?;
    if (hdr_flags & 0x0001) != 0 {
        let _extra_size = read_rar5_vint(buf, &mut pos)?;
    }
    if (hdr_flags & 0x0002) != 0 {
        let _data_size = read_rar5_vint(buf, &mut pos)?;
    }
    let archive_flags = read_rar5_vint(buf, &mut pos)?;
    if (archive_flags & 0x0001) == 0 {
        return None;
    }
    if (archive_flags & 0x0002) != 0 {
        let vol_num = read_rar5_vint(buf, &mut pos)?;
        Some(vol_num.saturating_add(1))
    } else {
        Some(1)
    }
}

fn has_unrecognized_or_missing_ext(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return true;
    };
    let l = ext.to_ascii_lowercase();
    if l.is_empty() || l == "bin" || l == "dat" || l == "tmp" || l == "part" {
        return true;
    }
    // Pure numeric extensions like `.1`, `.2`, `.001` (after split join skipped non-contiguous sets)
    l.chars().all(|c| c.is_ascii_digit())
}

fn sniff_file_magic(path: &Path) -> Option<SniffedFormat> {
    use std::io::Read;
    let meta_len = path.metadata().ok()?.len();
    if meta_len < 12 {
        return None;
    }
    let mut f = std::fs::File::open(path).ok()?;
    let mut buf = [0u8; 64];
    let n = f.read(&mut buf).ok()?;
    let b = &buf[..n];

    if n >= 8 && &b[..8] == b"Rar!\x1a\x07\x01\x00" {
        return Some(SniffedFormat::Rar5 {
            volume_part: parse_rar5_volume_part(b),
        });
    }
    if n >= 7 && &b[..7] == b"Rar!\x1a\x07\x00" {
        return Some(SniffedFormat::Rar4);
    }
    if n >= 6 && &b[..6] == b"7z\xbc\xaf\x27\x1c" {
        return Some(SniffedFormat::SevenZip);
    }
    if n >= 4 && &b[..4] == b"PK\x03\x04" {
        return Some(SniffedFormat::Zip);
    }
    if n >= 4 && &b[..4] == b"\x1a\x45\xdf\xa3" {
        return Some(SniffedFormat::Mkv);
    }
    if n >= 12 && &b[4..8] == b"ftyp" {
        return Some(SniffedFormat::Mp4);
    }
    if n >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"AVI " {
        return Some(SniffedFormat::Avi);
    }
    if n >= 4 && &b[..4] == b"fLaC" {
        return Some(SniffedFormat::Flac);
    }
    if n >= 4 && &b[..4] == b"OggS" {
        return Some(SniffedFormat::Ogg);
    }
    // MPEG-TS sync byte `0x47` repeated every 188 bytes (require >= 10 MiB to avoid false positives)
    if meta_len >= 10 * 1024 * 1024 && b[0] == 0x47 {
        let mut ts = [0u8; 377];
        ts[..n].copy_from_slice(b);
        if f.read_exact(&mut ts[n..]).is_ok() && ts[188] == 0x47 && ts[376] == 0x47 {
            return Some(SniffedFormat::MpegTs);
        }
    }
    None
}

/// Magic-byte fallback for PAR2-less obfuscated/extensionless `-xpost` files (`1_14`, `file_0001.bin`, etc.).
/// Restores extensions for single RAR/7z/ZIP archives and orders multi-volume RAR5 sets using embedded
/// header volume numbers. When `rename_media` is `true`, adds extensions to standalone extensionless
/// media files ONLY if no unextracted archive files exist and no larger video already exists (so a
/// 40 MiB extensionless sample `.mkv` is never mistaken for the main episode!).
pub fn reveal_obfuscated_archives_and_media(
    dir: &Path,
    job_name: &str,
    rename_media: bool,
) -> Vec<(String, String)> {
    let mut renames = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return renames;
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && has_unrecognized_or_missing_ext(p))
        .collect();
    paths.sort();

    let clean_job = velonzb_core::nzb::sanitize_filename(job_name);
    let safe_base = if clean_job.len() >= 4 && !is_obfuscated_stem(&clean_job) {
        clean_job
    } else {
        "release".to_string()
    };

    let mut rar_files: Vec<(PathBuf, SniffedFormat)> = Vec::new();
    let mut sz_files: Vec<PathBuf> = Vec::new();
    let mut zip_files: Vec<PathBuf> = Vec::new();
    let mut media_files: Vec<(u64, PathBuf, &'static str)> = Vec::new();

    for p in paths {
        let Some(fmt) = sniff_file_magic(&p) else {
            continue;
        };
        match fmt {
            SniffedFormat::Rar4 | SniffedFormat::Rar5 { .. } => rar_files.push((p, fmt)),
            SniffedFormat::SevenZip => sz_files.push(p),
            SniffedFormat::Zip => zip_files.push(p),
            SniffedFormat::Mkv => {
                media_files.push((p.metadata().map(|m| m.len()).unwrap_or(0), p, "mkv"))
            }
            SniffedFormat::Mp4 => {
                media_files.push((p.metadata().map(|m| m.len()).unwrap_or(0), p, "mp4"))
            }
            SniffedFormat::Avi => {
                media_files.push((p.metadata().map(|m| m.len()).unwrap_or(0), p, "avi"))
            }
            SniffedFormat::Flac => {
                media_files.push((p.metadata().map(|m| m.len()).unwrap_or(0), p, "flac"))
            }
            SniffedFormat::Ogg => {
                media_files.push((p.metadata().map(|m| m.len()).unwrap_or(0), p, "ogg"))
            }
            SniffedFormat::MpegTs => {
                media_files.push((p.metadata().map(|m| m.len()).unwrap_or(0), p, "ts"))
            }
        }
    }

    if rar_files.len() == 1 {
        let (p, _) = &rar_files[0];
        if let Some(pair) = rename_with_unique_ext(dir, p, "rar") {
            renames.push(pair);
        }
    } else if rar_files.len() > 1 {
        // Multi-volume RAR5 sets carry explicit 1-based volume indices in their main archive header
        let mut rar5_parts: Vec<(u64, PathBuf)> = Vec::new();
        let mut seen_parts = HashSet::new();
        let mut all_rar5_numbered = true;
        for (p, fmt) in &rar_files {
            if let SniffedFormat::Rar5 {
                volume_part: Some(part),
            } = fmt
            {
                if seen_parts.insert(*part) {
                    rar5_parts.push((*part, p.clone()));
                    continue;
                }
            }
            all_rar5_numbered = false;
            break;
        }
        if all_rar5_numbered && seen_parts.contains(&1) {
            rar5_parts.sort_by_key(|(part, _)| *part);
            for (part, p) in rar5_parts {
                let target_name = format!("{safe_base}.part{part:03}.rar");
                let target = dir.join(&target_name);
                if !target.exists() {
                    let old = p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or_default()
                        .to_string();
                    if std::fs::rename(&p, &target).is_ok() {
                        renames.push((old, target_name));
                    }
                }
            }
        }
    }

    if sz_files.len() == 1 {
        if let Some(pair) = rename_with_unique_ext(dir, &sz_files[0], "7z") {
            renames.push(pair);
        }
    }
    if zip_files.len() == 1 {
        if let Some(pair) = rename_with_unique_ext(dir, &zip_files[0], "zip") {
            renames.push(pair);
        }
    }

    // Only rename standalone extensionless media files when explicitly requested (post-extraction)
    // AND when no larger unextracted archive volumes or existing video files are present.
    if rename_media && !media_files.is_empty() {
        let has_remaining_archives = !rar_files.is_empty()
            || !sz_files.is_empty()
            || !zip_files.is_empty()
            || !find_archive_entrypoints_recursive(dir, false).is_empty();
        let mut existing_media: Vec<(u64, PathBuf)> = Vec::new();
        collect_files_by_ext(
            dir,
            &["mkv", "mp4", "avi", "m4v", "ts", "m2ts", "mov", "wmv", "webm"],
            &mut existing_media,
        );
        let max_existing_media = existing_media.iter().map(|(sz, _)| *sz).max().unwrap_or(0);

        if !has_remaining_archives {
            media_files.sort_by(|a, b| b.0.cmp(&a.0));
            for (idx, (sz, p, ext)) in media_files.into_iter().enumerate() {
                // Skip tiny extensionless sample `.mkv` when a much larger main video already extracted
                if max_existing_media > 0 && sz.saturating_mul(4) < max_existing_media {
                    continue;
                }
                let old = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default()
                    .to_string();
                if idx == 0 && max_existing_media == 0 && safe_base != "release" {
                    let target_name = format!("{safe_base}.{ext}");
                    let target = dir.join(&target_name);
                    if !target.exists() && std::fs::rename(&p, &target).is_ok() {
                        renames.push((old, target_name));
                        continue;
                    }
                }
                if let Some(pair) = rename_with_unique_ext(dir, &p, ext) {
                    renames.push(pair);
                }
            }
        }
    }

    renames
}

fn rename_with_unique_ext(dir: &Path, path: &Path, ext: &str) -> Option<(String, String)> {
    let old = path.file_name()?.to_str()?.to_string();
    let base = old
        .strip_suffix(".bin")
        .or_else(|| old.strip_suffix(".BIN"))
        .unwrap_or(&old);
    let mut name = format!("{base}.{ext}");
    let mut dst = dir.join(&name);
    let mut n = 1u32;
    while dst.exists() {
        name = format!("{base}_{n}.{ext}");
        dst = dir.join(&name);
        n += 1;
    }
    std::fs::rename(path, &dst).ok()?;
    Some((old, name))
}

fn is_media_category(category: &str) -> bool {
    let c = category.trim().to_ascii_lowercase();
    matches!(
        c.as_str(),
        "tv" | "movies"
            | "movie"
            | "anime"
            | "sonarr"
            | "radarr"
            | "whisparr"
            | "series"
            | "shows"
            | "hd"
            | "uhd"
            | "4k"
            | "music"
            | "audio"
            | "lidarr"
            | "books"
            | "ebooks"
            | "readarr"
            | "audiobooks"
            | "comics"
            | "xxx"
    )
}

/// Validates that post-processing produced importable files when unpack (`pp_option >= 2`) was requested.
/// Failing here instead of reporting `Completed` allows Sonarr/Radarr to immediately blocklist and grab
/// the next candidate rather than leaving stuck yellow "No files found are eligible for import" items.
pub fn validate_postproc_output(
    dir: &Path,
    category: &str,
    pp_option: i32,
) -> std::result::Result<(), String> {
    if pp_option < 2 {
        return Ok(());
    }

    const CONTENT_EXTS: &[&str] = &[
        "mkv", "mp4", "avi", "m4v", "ts", "m2ts", "mov", "wmv", "webm", "mpg", "mpeg", "vob",
        "flv", "ogv", "iso", "img", "flac", "mp3", "m4a", "aac", "ogg", "opus", "wav", "alac",
        "wma", "epub", "mobi", "azw3", "pdf", "cbz", "cbr", "djvu", "m4b",
    ];
    const ALWAYS_METADATA_EXTS: &[&str] = &[
        "nfo", "sfv", "md5", "sha1", "sha256", "srr", "srs", "nzb", "par2", "rev", "diz", "url",
        "lnk",
    ];
    const NON_MEDIA_EXTS: &[&str] = &[
        "txt", "jpg", "jpeg", "png", "gif", "bmp", "webp", "html", "htm", "xml", "srt", "sub",
        "idx", "ass", "vtt", "sup", "exe", "bat", "cmd", "scr", "vbs", "com", "pif", "msi",
    ];
    static ARCHIVE_RE: OnceLock<Regex> = OnceLock::new();
    let archive_re = ARCHIVE_RE.get_or_init(|| {
        Regex::new(r"(?i)\.(rar|r\d{2,3}|s\d{2}|zip|z\d{2}|7z|7z\.\d{3}|zip\.\d{3}|rar\.\d{3})$")
            .unwrap()
    });

    let mut has_disc_dir = false;
    let mut all_files: Vec<PathBuf> = Vec::new();
    collect_non_empty_files(dir, &mut all_files, &mut has_disc_dir);

    if has_disc_dir {
        return Ok(());
    }
    if all_files.is_empty() {
        return Err("No eligible files found after post-processing (empty output folder)".into());
    }

    let mut has_content = false;
    let mut content_bytes = 0u64;
    let mut archive_bytes = 0u64;
    let mut unextracted_archives: Vec<String> = Vec::new();
    let mut obfuscated_unknown: Vec<String> = Vec::new();
    let mut other_real_files = 0usize;
    let media_cat = is_media_category(category);

    for p in &all_files {
        let fsize = p.metadata().map(|m| m.len()).unwrap_or(0);
        let name = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();

        if CONTENT_EXTS.contains(&ext.as_str()) {
            has_content = true;
            content_bytes = content_bytes.saturating_add(fsize);
            continue;
        }
        if archive_re.is_match(&name) {
            archive_bytes = archive_bytes.saturating_add(fsize);
            if unextracted_archives.len() < 4 {
                unextracted_archives.push(name);
            }
            continue;
        }
        if has_unrecognized_or_missing_ext(p) {
            if matches!(
                sniff_file_magic(p),
                Some(
                    SniffedFormat::Rar4
                        | SniffedFormat::Rar5 { .. }
                        | SniffedFormat::SevenZip
                        | SniffedFormat::Zip
                )
            ) {
                archive_bytes = archive_bytes.saturating_add(fsize);
                if unextracted_archives.len() < 4 {
                    unextracted_archives.push(name);
                }
            } else if obfuscated_unknown.len() < 4 {
                obfuscated_unknown.push(name);
            }
            continue;
        }
        if ALWAYS_METADATA_EXTS.contains(&ext.as_str()) {
            continue;
        }
        if media_cat && NON_MEDIA_EXTS.contains(&ext.as_str()) {
            continue;
        }
        other_real_files += 1;
    }

    // Never treat a small sample video as a successful unpack if larger unextracted archives remain!
    if !unextracted_archives.is_empty() && (!has_content || archive_bytes > content_bytes) {
        return Err(format!(
            "Unextracted archive(s) remained after post-processing (missing PAR2/SFV rename info or password): {}",
            unextracted_archives.join(", ")
        ));
    }
    if has_content {
        return Ok(());
    }
    if other_real_files == 0 && !obfuscated_unknown.is_empty() {
        return Err(format!(
            "No eligible files found after post-processing (only unrecognized/obfuscated files remained: {})",
            obfuscated_unknown.join(", ")
        ));
    }
    if other_real_files == 0 {
        return Err(if media_cat {
            format!(
                "No eligible media files found in category '{category}' after post-processing"
            )
        } else {
            "No eligible files found after post-processing (only metadata/junk files remained)"
                .into()
        });
    }
    Ok(())
}

fn collect_non_empty_files(dir: &Path, out: &mut Vec<PathBuf>, has_disc_dir: &mut bool) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            let dname = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if dname.starts_with('_') {
                continue;
            }
            if dname == "bdmv" || dname == "video_ts" || dname == "audio_ts" {
                *has_disc_dir = true;
            }
            collect_non_empty_files(&p, out, has_disc_dir);
        } else if p.is_file() && p.metadata().map(|m| m.len() > 0).unwrap_or(false) {
            out.push(p);
        }
    }
}

fn collect_files_by_ext(dir: &Path, exts: &[&str], out: &mut Vec<(u64, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_files_by_ext(&p, exts, out);
        } else if p.is_file() {
            if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
                if exts.iter().any(|x| ext.eq_ignore_ascii_case(x)) {
                    let len = p.metadata().map(|m| m.len()).unwrap_or(0);
                    out.push((len, p));
                }
            }
        }
    }
}

/// Flattens a redundant single nested directory (`Release/Release/movie.mkv` -> `Release/movie.mkv`),
/// while preserving standard optical disc structures (`BDMV`, `VIDEO_TS`, `AUDIO_TS`, `CERTIFICATE`).
pub fn flatten_single_subdir(dir: &Path) {
    const KEEP_DIRS: &[&str] = &[
        "bdmv",
        "certificate",
        "video_ts",
        "audio_ts",
        "subs",
        "subtitles",
        "extras",
        "featurettes",
    ];
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let items: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    if items.len() == 1 && items[0].is_dir() {
        let sub = &items[0];
        let name_l = sub
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_lowercase();
        if KEEP_DIRS.contains(&name_l.as_str()) {
            return;
        }
        let tmp = dir.join(format!("_flatten_{}", uuid::Uuid::new_v4().simple()));
        if std::fs::rename(sub, &tmp).is_ok() {
            if let Ok(sub_entries) = std::fs::read_dir(&tmp) {
                for se in sub_entries.flatten() {
                    let dst = dir.join(se.file_name());
                    let _ = std::fs::rename(se.path(), dst);
                }
            }
            let _ = std::fs::remove_dir_all(&tmp);
        }
    }
}

/// Scans `dir` recursively for files matching `unwanted_extensions` (e.g. `exe`, `bat`, `scr`).
pub fn find_unwanted_files(dir: &Path, unwanted_exts: &[String]) -> Vec<PathBuf> {
    if unwanted_exts.is_empty() {
        return Vec::new();
    }
    let normalized: Vec<String> = unwanted_exts
        .iter()
        .map(|e| e.trim().trim_start_matches('.').to_lowercase())
        .filter(|e| !e.is_empty())
        .collect();
    let mut hits = Vec::new();
    collect_unwanted(dir, &normalized, &mut hits);
    hits
}

fn collect_unwanted(dir: &Path, exts: &[String], out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_unwanted(&p, exts, out);
        } else if p.is_file() {
            if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
                if exts.iter().any(|x| ext.eq_ignore_ascii_case(x)) {
                    out.push(p);
                }
            }
        }
    }
}

/// Applies optional octal POSIX permissions (e.g. `"0664"` / `"0775"`) on Unix hosts/Docker.
#[cfg(unix)]
pub fn apply_posix_permissions(dir: &Path, file_mode: Option<&str>, dir_mode: Option<&str>) {
    use std::os::unix::fs::PermissionsExt;
    let fmode = file_mode.and_then(parse_octal);
    let dmode = dir_mode.and_then(parse_octal);
    if fmode.is_none() && dmode.is_none() {
        return;
    }
    if let Some(dm) = dmode {
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(dm));
    }
    apply_chmod_rec(dir, fmode, dmode);
}

#[cfg(unix)]
fn apply_chmod_rec(dir: &Path, fmode: Option<u32>, dmode: Option<u32>) {
    use std::os::unix::fs::PermissionsExt;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if let Some(dm) = dmode {
                let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(dm));
            }
            apply_chmod_rec(&p, fmode, dmode);
        } else if p.is_file() {
            if let Some(fm) = fmode {
                let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(fm));
            }
        }
    }
}

#[cfg(unix)]
fn parse_octal(s: &str) -> Option<u32> {
    let clean = s.trim().trim_start_matches("0o").trim_start_matches("0O");
    u32::from_str_radix(clean, 8).ok()
}

#[cfg(not(unix))]
pub fn apply_posix_permissions(_dir: &Path, _file_mode: Option<&str>, _dir_mode: Option<&str>) {}

/// Extracts a single archive entrypoint (native Rust `zip` first for `.zip`, `unrar` for `.rar`, `7z` fallback).
pub async fn extract_archive<F>(
    tools: &ToolsConfig,
    archive_path: &Path,
    dest_dir: &Path,
    passwords: &[String],
    mut on_progress: F,
) -> Result<()>
where
    F: FnMut(f32, String) + Send,
{
    std::fs::create_dir_all(dest_dir)?;
    let lower = archive_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_lowercase();

    // Fast native Rust ZIP extractor when unencrypted single-file .zip
    if lower.ends_with(".zip") && passwords.is_empty() {
        let src = archive_path.to_path_buf();
        let dst = dest_dir.to_path_buf();
        let native_res = tokio::task::spawn_blocking(move || extract_zip_native(&src, &dst))
            .await
            .map_err(|e| VeloError::ExternalTool {
                tool: "zip".into(),
                message: e.to_string(),
            })?;
        if native_res.is_ok() {
            on_progress(100.0, format!("Extracted {} (native ZIP)", lower));
            return Ok(());
        }
        // Fall through to 7z for encrypted/unsupported ZIP compression methods
    }

    let resolved = resolve_tools(tools);
    let mut pw_attempts: Vec<Option<&str>> = vec![None];
    for p in passwords {
        pw_attempts.push(Some(p.as_str()));
    }

    let is_rar = lower.ends_with(".rar");
    if is_rar {
        if let Some(ref unrar_bin) = resolved.unrar {
            let mut last_err = String::new();
            for pw in &pw_attempts {
                let mut cmd = Command::new(unrar_bin);
                cmd.arg("x").arg("-o+").arg("-y").arg("-idcdp");
                match pw {
                    Some(p) => {
                        cmd.arg(format!("-p{p}"));
                    }
                    None => {
                        cmd.arg("-p-");
                    }
                }
                cmd.arg(archive_path)
                    .arg(format!("{}{}", dest_dir.display(), std::path::MAIN_SEPARATOR))
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                match run_command_with_progress("unrar", cmd, &mut on_progress).await {
                    Ok(_) => return Ok(()),
                    Err(e) => last_err = e.to_string(),
                }
            }
            return Err(VeloError::ExternalTool {
                tool: "unrar".into(),
                message: last_err,
            });
        }
    }

    if let Some(ref sz_bin) = resolved.sevenzip {
        let mut last_err = String::new();
        for pw in &pw_attempts {
            let mut cmd = Command::new(sz_bin);
            cmd.arg("x").arg("-y").arg("-aoa").arg("-bsp1");
            match pw {
                Some(p) => {
                    cmd.arg(format!("-p{p}"));
                }
                None => {
                    cmd.arg("-p");
                }
            }
            cmd.arg(format!("-o{}", dest_dir.display()))
                .arg(archive_path)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            match run_command_with_progress("7z", cmd, &mut on_progress).await {
                Ok(_) => return Ok(()),
                Err(e) => last_err = e.to_string(),
            }
        }
        return Err(VeloError::ExternalTool {
            tool: "7z".into(),
            message: last_err,
        });
    }

    Err(VeloError::ExternalTool {
        tool: if is_rar { "unrar" } else { "7z" }.into(),
        message: format!(
            "No extraction binary available for {} (configure unrar/7z in Settings -> Tools)",
            archive_path.display()
        ),
    })
}

pub fn extract_zip_native(archive_path: &Path, dest_dir: &Path) -> Result<()> {
    let file = std::fs::File::open(archive_path)?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| VeloError::ExternalTool {
        tool: "zip".into(),
        message: e.to_string(),
    })?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| VeloError::ExternalTool {
            tool: "zip".into(),
            message: e.to_string(),
        })?;
        let Some(rel) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        let out_path = dest_dir.join(rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut out_file = std::fs::File::create(&out_path)?;
            std::io::copy(&mut entry, &mut out_file)?;
        }
    }
    Ok(())
}

/// Removes archive source volumes after successful extraction.
pub fn cleanup_archive_volumes(dir: &Path) {
    static VOL_RE: OnceLock<Regex> = OnceLock::new();
    let re = VOL_RE.get_or_init(|| {
        Regex::new(r"(?i)\.(rar|r\d{2,3}|s\d{2}|zip|z\d{2}|7z|7z\.\d{3}|zip\.\d{3})$").unwrap()
    });
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    if re.is_match(name) {
                        let _ = std::fs::remove_file(&p);
                    }
                }
            }
        }
    }
}

/// Removes unwanted cleanup extensions and optional small sample media files.
pub fn cleanup_artifacts(dir: &Path, engine: &EngineConfig) {
    let exts: Vec<String> = engine
        .cleanup_extensions
        .iter()
        .map(|e| {
            let l = e.trim().to_lowercase();
            if l.starts_with('.') {
                l
            } else {
                format!(".{l}")
            }
        })
        .collect();

    let max_sample_bytes = engine.sample_max_mb.saturating_mul(1024 * 1024);
    cleanup_recursive(dir, &exts, engine.remove_sample_files, max_sample_bytes);
}

fn cleanup_recursive(dir: &Path, exts: &[String], rm_samples: bool, max_sample_bytes: u64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_lowercase();
            if rm_samples && name == "sample" {
                let _ = std::fs::remove_dir_all(&p);
                continue;
            }
            cleanup_recursive(&p, exts, rm_samples, max_sample_bytes);
            // Remove empty dir
            let _ = std::fs::remove_dir(&p);
        } else if p.is_file() {
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_lowercase();
            if exts.iter().any(|e| name.ends_with(e)) {
                let _ = std::fs::remove_file(&p);
                continue;
            }
            if rm_samples
                && name.contains("sample")
                && (name.ends_with(".mkv")
                    || name.ends_with(".mp4")
                    || name.ends_with(".avi")
                    || name.ends_with(".ts"))
            {
                if let Ok(meta) = p.metadata() {
                    if meta.len() <= max_sample_bytes {
                        let _ = std::fs::remove_file(&p);
                    }
                }
            }
        }
    }
}

/// Summary returned by [`move_directory_contents_with_progress`].
#[derive(Debug, Clone, Copy, Default)]
pub struct MoveStats {
    pub copied_bytes: u64,
    pub cross_device: bool,
    pub elapsed_secs: f64,
}

/// Moves a directory atomically when on the same mount, falling back to a 4 MiB buffered
/// atomic `.velotmp` streaming copy+rename across mounts/volumes with live progress callbacks.
pub fn move_directory_contents(src: &Path, dst: &Path) -> Result<()> {
    move_directory_contents_with_progress(src, dst, |_, _, _| {})?;
    Ok(())
}

/// Same as [`move_directory_contents`] while streaming `(copied_bytes, total_bytes, bps)`
/// progress updates during cross-device copies.
pub fn move_directory_contents_with_progress<F>(
    src: &Path,
    dst: &Path,
    mut on_progress: F,
) -> Result<MoveStats>
where
    F: FnMut(u64, u64, u64),
{
    let started = std::time::Instant::now();
    if src == dst {
        return Ok(MoveStats::default());
    }
    if !dst.exists() {
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if std::fs::rename(src, dst).is_ok() {
            return Ok(MoveStats {
                copied_bytes: 0,
                cross_device: false,
                elapsed_secs: started.elapsed().as_secs_f64(),
            });
        }
    }

    std::fs::create_dir_all(dst)?;
    let mut entries: Vec<(PathBuf, PathBuf, bool, u64)> = Vec::new();
    let mut total_bytes = 0u64;
    collect_move_entries(src, dst, &mut entries, &mut total_bytes)?;

    let mut buf = vec![0u8; 4 * 1024 * 1024];
    let mut copied_so_far = 0u64;
    let mut cross_device = false;
    let mut last_emit = std::time::Instant::now();

    for (sp, dp, is_dir, fsize) in entries {
        if is_dir {
            std::fs::create_dir_all(&dp)?;
            continue;
        }
        if let Some(parent) = dp.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if std::fs::rename(&sp, &dp).is_ok() {
            copied_so_far = copied_so_far.saturating_add(fsize);
            continue;
        }

        cross_device = true;
        stream_copy_file_atomic(
            &sp,
            &dp,
            &mut buf,
            &mut copied_so_far,
            total_bytes,
            started,
            &mut last_emit,
            &mut on_progress,
        )?;
        let _ = std::fs::remove_file(&sp);
    }

    let elapsed = started.elapsed().as_secs_f64();
    if cross_device && total_bytes > 0 {
        let bps = if elapsed > 0.001 {
            (copied_so_far as f64 / elapsed) as u64
        } else {
            copied_so_far
        };
        on_progress(copied_so_far, total_bytes, bps);
    }
    let _ = std::fs::remove_dir_all(src);
    Ok(MoveStats {
        copied_bytes: if cross_device { copied_so_far } else { 0 },
        cross_device,
        elapsed_secs: elapsed,
    })
}

fn collect_move_entries(
    src: &Path,
    dst: &Path,
    out: &mut Vec<(PathBuf, PathBuf, bool, u64)>,
    total_bytes: &mut u64,
) -> std::io::Result<()> {
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let sp = entry.path();
        let dp = dst.join(entry.file_name());
        let meta = entry.metadata()?;
        if meta.is_dir() {
            out.push((sp.clone(), dp.clone(), true, 0));
            collect_move_entries(&sp, &dp, out, total_bytes)?;
        } else {
            let len = meta.len();
            *total_bytes = total_bytes.saturating_add(len);
            out.push((sp, dp, false, len));
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn stream_copy_file_atomic<F>(
    src: &Path,
    dst: &Path,
    buf: &mut [u8],
    copied_so_far: &mut u64,
    total_bytes: u64,
    started: std::time::Instant,
    last_emit: &mut std::time::Instant,
    on_progress: &mut F,
) -> std::io::Result<()>
where
    F: FnMut(u64, u64, u64),
{
    use std::io::{Read, Write};

    let fname = dst
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let tmp_dst = dst.with_file_name(format!(".{fname}.velotmp"));

    let res = (|| -> std::io::Result<()> {
        let mut reader = std::fs::File::open(src)?;
        let mut writer = std::fs::File::create(&tmp_dst)?;
        loop {
            let n = reader.read(buf)?;
            if n == 0 {
                break;
            }
            writer.write_all(&buf[..n])?;
            *copied_so_far = copied_so_far.saturating_add(n as u64);
            if last_emit.elapsed() >= std::time::Duration::from_millis(200) {
                let secs = started.elapsed().as_secs_f64().max(0.001);
                let bps = (*copied_so_far as f64 / secs) as u64;
                on_progress(*copied_so_far, total_bytes, bps);
                *last_emit = std::time::Instant::now();
            }
        }
        writer.flush()?;
        drop(writer);
        if dst.exists() {
            let _ = std::fs::remove_file(dst);
        }
        std::fs::rename(&tmp_dst, dst)?;
        Ok(())
    })();

    if res.is_err() {
        let _ = std::fs::remove_file(&tmp_dst);
    }
    res
}

/// Runs a custom user post-processing script with SABnzbd-compatible positional args and env vars.
pub async fn run_postproc_script(
    scripts_dir: &Path,
    script_name: &str,
    job: &JobRecord,
    final_dir: &Path,
    status_code: i32,
) -> Result<(i32, String)> {
    let clean_name = Path::new(script_name)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| VeloError::ExternalTool {
            tool: script_name.into(),
            message: "invalid script name".into(),
        })?;
    let script_path = scripts_dir.join(clean_name);
    if !script_path.is_file() {
        return Err(VeloError::ExternalTool {
            tool: clean_name.into(),
            message: format!("script not found: {}", script_path.display()),
        });
    }

    let primary_group = job.groups.first().cloned().unwrap_or_default();
    let ext = script_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_lowercase();

    let mut cmd = if ext == "py" {
        let mut c = Command::new("python3");
        c.arg(&script_path);
        c
    } else if ext == "sh" {
        let mut c = Command::new("sh");
        c.arg(&script_path);
        c
    } else if cfg!(windows) && ext == "ps1" {
        let mut c = Command::new("powershell");
        c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&script_path);
        c
    } else {
        Command::new(&script_path)
    };

    // Standard SABnzbd 7+ positional arguments
    cmd.arg(final_dir)
        .arg(&job.nzb_filename)
        .arg(&job.name)
        .arg("")
        .arg(&job.category)
        .arg(&primary_group)
        .arg(status_code.to_string())
        .arg("")
        // SABnzbd-compatible environment variables + VeloNZB extras
        .env("SAB_VERSION", "4.4.1")
        .env("VELONZB_VERSION", env!("CARGO_PKG_VERSION"))
        .env("SAB_NZO_ID", &job.nzo_id)
        .env("SAB_FINAL_NAME", &job.name)
        .env("SAB_ORIG_NZB_GZ", &job.nzb_filename)
        .env("SAB_COMPLETE_DIR", final_dir)
        .env("SAB_CAT", &job.category)
        .env("SAB_GROUP", &primary_group)
        .env("SAB_STATUS", status_code.to_string())
        .env("SAB_PP_STATUS", if status_code == 0 { "1" } else { "0" })
        .env("SAB_BYTES", job.total_bytes.to_string())
        .env("SAB_BYTES_DOWNLOADED", job.downloaded_bytes.to_string())
        .env("VELONZB_TAGS", job.tags.join(","))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let out = tokio::time::timeout(std::time::Duration::from_secs(600), cmd.output())
        .await
        .map_err(|_| VeloError::Timeout(format!("script '{clean_name}' exceeded 10m timeout")))?
        .map_err(|e| VeloError::ExternalTool {
            tool: clean_name.into(),
            message: format!("failed executing script: {e}"),
        })?;

    let code = out.status.code().unwrap_or(-1);
    let mut combined = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr);
    if !stderr.is_empty() {
        if !combined.is_empty() {
            combined.push('\n');
        }
        combined.push_str(&stderr);
    }
    // Truncate huge logs to 32 KiB
    if combined.len() > 32768 {
        combined.truncate(32768);
        combined.push_str("\n...[truncated]");
    }
    Ok((code, combined))
}

async fn run_command_with_progress<F>(
    tool: &str,
    mut cmd: Command,
    on_progress: &mut F,
) -> Result<String>
where
    F: FnMut(f32, String) + Send,
{
    static PCT_RE: OnceLock<Regex> = OnceLock::new();
    let pct_re = PCT_RE.get_or_init(|| Regex::new(r"(\d{1,3})(?:\.\d+)?%").unwrap());

    let mut child = cmd.spawn().map_err(|e| VeloError::ExternalTool {
        tool: tool.into(),
        message: format!("failed to spawn: {e}"),
    })?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let err_task = tokio::spawn(async move {
        let mut acc = String::new();
        if let Some(se) = stderr {
            let mut r = BufReader::new(se);
            let mut line = String::new();
            while let Ok(n) = r.read_line(&mut line).await {
                if n == 0 {
                    break;
                }
                if acc.len() < 8192 {
                    acc.push_str(&line);
                }
                line.clear();
            }
        }
        acc
    });

    let mut out_acc = String::new();
    if let Some(so) = stdout {
        let mut r = BufReader::new(so);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match r.read_until(b'\n', &mut buf).await {
                Ok(0) => break,
                Ok(_) => {
                    let s = String::from_utf8_lossy(&buf);
                    for seg in s.split('\r') {
                        let t = seg.trim();
                        if t.is_empty() {
                            continue;
                        }
                        if let Some(caps) = pct_re.captures(t) {
                            if let Ok(p) = caps[1].parse::<f32>() {
                                on_progress(p.clamp(0.0, 100.0), t.chars().take(120).collect());
                            }
                        }
                        if out_acc.len() < 8192 {
                            out_acc.push_str(t);
                            out_acc.push('\n');
                        }
                    }
                }
                Err(_) => break,
            }
        }
    }

    let status = child.wait().await.map_err(|e| VeloError::ExternalTool {
        tool: tool.into(),
        message: e.to_string(),
    })?;
    let err_text = err_task.await.unwrap_or_default();

    if !status.success() {
        return Err(VeloError::ExternalTool {
            tool: tool.into(),
            message: format!(
                "exit {}: {}",
                status.code().unwrap_or(-1),
                if !err_text.trim().is_empty() {
                    err_text.trim()
                } else {
                    out_acc.trim()
                }
            ),
        });
    }
    Ok(out_acc)
}

pub fn list_available_scripts(scripts_dir: &Path) -> Vec<String> {
    let mut scripts = Vec::new();
    if let Ok(entries) = std::fs::read_dir(scripts_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    if !name.starts_with('.') {
                        scripts.push(name.to_string());
                    }
                }
            }
        }
    }
    scripts.sort();
    scripts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_split_001_files_and_ignores_7z() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("movie.mkv.001"), b"PART1_").unwrap();
        std::fs::write(dir.path().join("movie.mkv.002"), b"PART2_").unwrap();
        std::fs::write(dir.path().join("movie.mkv.003"), b"PART3").unwrap();
        std::fs::write(dir.path().join("bundle.7z.001"), b"7zA").unwrap();
        std::fs::write(dir.path().join("bundle.7z.002"), b"7zB").unwrap();

        let joined = join_split_files(dir.path(), true).unwrap();
        assert_eq!(joined, vec!["movie.mkv"]);
        assert_eq!(
            std::fs::read(dir.path().join("movie.mkv")).unwrap(),
            b"PART1_PART2_PART3"
        );
        assert!(!dir.path().join("movie.mkv.001").exists());
        assert!(dir.path().join("bundle.7z.001").exists());
    }

    #[test]
    fn deobfuscates_hex_media_and_sidecar_subtitles() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("9f3a8b21c4d0e7f61234.mkv"), b"video-data").unwrap();
        std::fs::write(dir.path().join("9f3a8b21c4d0e7f61234.srt"), b"subs").unwrap();

        let renames = deobfuscate_final_media_files(dir.path(), "Big.Buck.Bunny.2026.1080p");
        assert_eq!(renames.len(), 1);
        assert!(dir.path().join("Big.Buck.Bunny.2026.1080p.mkv").exists());
        assert!(dir.path().join("Big.Buck.Bunny.2026.1080p.srt").exists());
    }

    #[test]
    fn flattens_single_subdir_and_detects_unwanted() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("Release");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join("video.mkv"), b"ok").unwrap();
        std::fs::write(nested.join("bad.exe"), b"nope").unwrap();

        flatten_single_subdir(dir.path());
        assert!(dir.path().join("video.mkv").exists());
        assert!(!nested.exists());

        let hits = find_unwanted_files(dir.path(), &["exe".into(), ".bat".into()]);
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn reveals_extensionless_rar5_volumes_and_mkv() {
        // Multi-volume RAR5 (unencrypted main header type=1, archive_flags volume=0x01, vol_num=0x02)
        let dir = tempfile::tempdir().unwrap();
        let mut vol1 = Vec::from(*b"Rar!\x1a\x07\x01\x00");
        vol1.extend_from_slice(&[0u8; 4]); // crc
        vol1.extend_from_slice(&[3, 1, 0, 0x01]); // size=3, type=1, flags=0, archive_flags=volume
        let mut vol2 = Vec::from(*b"Rar!\x1a\x07\x01\x00");
        vol2.extend_from_slice(&[0u8; 4]);
        vol2.extend_from_slice(&[4, 1, 0, 0x03, 1]); // archive_flags=volume|vol_num, vol_num=1 -> part002
        std::fs::write(dir.path().join("9_14"), &vol2).unwrap();
        std::fs::write(dir.path().join("2_14"), &vol1).unwrap();

        let renames = reveal_obfuscated_archives_and_media(dir.path(), "Charmed.S05E03.1080p", false);
        assert_eq!(renames.len(), 2);
        assert!(dir.path().join("Charmed.S05E03.1080p.part001.rar").exists());
        assert!(dir.path().join("Charmed.S05E03.1080p.part002.rar").exists());

        // Standalone extensionless MKV (no archives present) gets named after the job
        let dir2 = tempfile::tempdir().unwrap();
        let mut mkv = vec![0x1a, 0x45, 0xdf, 0xa3];
        mkv.extend_from_slice(&[0u8; 32]);
        std::fs::write(dir2.path().join("file_0000.bin"), &mkv).unwrap();
        let r2 = reveal_obfuscated_archives_and_media(dir2.path(), "Charmed.S05E03.1080p", true);
        assert_eq!(r2.len(), 1);
        assert!(dir2.path().join("Charmed.S05E03.1080p.mkv").exists());

        // Extensionless sample MKV next to unextracted RAR4 blobs must NOT be promoted to episode name
        let dir3 = tempfile::tempdir().unwrap();
        let mut rar4 = Vec::from(*b"Rar!\x1a\x07\x00");
        rar4.extend_from_slice(&[0u8; 256]);
        std::fs::write(dir3.path().join("1_14"), &mkv).unwrap();
        std::fs::write(dir3.path().join("2_14"), &rar4).unwrap();
        std::fs::write(dir3.path().join("3_14"), &rar4).unwrap();
        let r3 = reveal_obfuscated_archives_and_media(dir3.path(), "Charmed.S05E03.1080p", true);
        assert!(r3.is_empty());
        assert!(dir3.path().join("1_14").exists());
    }

    #[test]
    fn validates_postproc_output_catches_stuck_xpost_and_allows_media() {
        let empty = tempfile::tempdir().unwrap();
        assert!(validate_postproc_output(empty.path(), "tv", 3).is_err());

        // Obfuscated unextracted RAR4 blobs (`2_14`, `3_14`) + tiny sample `.mkv` must STILL fail cleanly
        let obf = tempfile::tempdir().unwrap();
        let mut rar4 = Vec::from(*b"Rar!\x1a\x07\x00");
        rar4.extend_from_slice(&[0u8; 1024]);
        std::fs::write(obf.path().join("sample.mkv"), b"tiny-sample").unwrap();
        std::fs::write(obf.path().join("2_14"), &rar4).unwrap();
        std::fs::write(obf.path().join("11_14"), b"info").unwrap();
        let err = validate_postproc_output(obf.path(), "tv", 3).unwrap_err();
        assert!(err.contains("Unextracted archive"));

        // Metadata/exe-only in `tv` fails, while `.exe` in `software` is allowed
        let meta = tempfile::tempdir().unwrap();
        std::fs::write(meta.path().join("fake.exe"), b"MZ1234567890").unwrap();
        assert!(validate_postproc_output(meta.path(), "tv", 3).is_err());
        assert!(validate_postproc_output(meta.path(), "software", 3).is_ok());

        // Valid `.mkv` in `tv` succeeds
        let ok_dir = tempfile::tempdir().unwrap();
        std::fs::write(ok_dir.path().join("Charmed.S05E03.mkv"), b"video").unwrap();
        assert!(validate_postproc_output(ok_dir.path(), "tv", 3).is_ok());

        // Download-only (pp_option < 2) bypasses validation
        assert!(validate_postproc_output(obf.path(), "tv", 0).is_ok());
    }

    #[test]
    fn streams_atomic_copy_and_moves_nested_directories_cleanly() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        std::fs::create_dir_all(src.join("Subs")).unwrap();
        let payload = vec![0xABu8; 512 * 1024];
        std::fs::write(src.join("episode.mkv"), &payload).unwrap();
        std::fs::write(src.join("Subs").join("en.srt"), b"1\n00:00:01,000 --> 00:00:02,000\nHi\n")
            .unwrap();

        // Exercise stream_copy_file_atomic directly (simulating EXDEV cross-device fallback)
        let atomic_dst = tmp.path().join("copied.mkv");
        let mut buf = vec![0u8; 64 * 1024];
        let mut copied = 0u64;
        let started = std::time::Instant::now();
        let mut last_emit = started;
        stream_copy_file_atomic(
            &src.join("episode.mkv"),
            &atomic_dst,
            &mut buf,
            &mut copied,
            payload.len() as u64,
            started,
            &mut last_emit,
            &mut |_, _, _| {},
        )
        .unwrap();
        assert_eq!(copied, payload.len() as u64);
        assert_eq!(std::fs::read(&atomic_dst).unwrap(), payload);
        assert!(!tmp.path().join(".copied.mkv.velotmp").exists());

        // Exercise full directory move into pre-existing destination
        std::fs::create_dir_all(&dst).unwrap();
        move_directory_contents_with_progress(&src, &dst, |_, _, _| {}).unwrap();
        assert!(!src.exists());
        assert_eq!(std::fs::read(dst.join("episode.mkv")).unwrap(), payload);
        assert!(dst.join("Subs").join("en.srt").exists());
    }
}
