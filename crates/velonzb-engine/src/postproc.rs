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
    cmd.arg(par2_index)
        .current_dir(work_dir)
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
            if base_l.ends_with(".7z") || base_l.ends_with(".zip") || base_l.ends_with(".rar") {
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
    // Generic numeric or fallback filenames like `file_0001` or `1234567890`
    if s.len() >= 6 && s.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    s.starts_with("file_") && s[5..].chars().all(|c| c.is_ascii_digit())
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

/// Moves a directory atomically when on the same mount, falling back to recursive copy+remove across mounts/volumes.
pub fn move_directory_contents(src: &Path, dst: &Path) -> Result<()> {
    if src == dst {
        return Ok(());
    }
    if !dst.exists() {
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if std::fs::rename(src, dst).is_ok() {
            return Ok(());
        }
    }
    std::fs::create_dir_all(dst)?;
    copy_dir_recursive(src, dst)?;
    let _ = std::fs::remove_dir_all(src);
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let sp = entry.path();
        let dp = dst.join(entry.file_name());
        if sp.is_dir() {
            copy_dir_recursive(&sp, &dp)?;
        } else {
            if std::fs::rename(&sp, &dp).is_err() {
                std::fs::copy(&sp, &dp)?;
                let _ = std::fs::remove_file(&sp);
            }
        }
    }
    Ok(())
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
}
