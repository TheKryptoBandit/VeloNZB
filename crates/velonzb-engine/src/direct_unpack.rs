use crate::postproc;
use dashmap::DashMap;
use parking_lot::Mutex;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::{watch, Semaphore};
use velonzb_core::config::ToolsConfig;
use velonzb_core::models::JobFileRecord;
use velonzb_core::nzb;

#[derive(Debug, Clone)]
pub struct ArchiveSet {
    pub key: String,
    pub is_rar: bool,
    pub entrypoint_filename: Option<String>,
    pub expected_files: HashSet<String>,
    /// Naturally sorted expected volumes (e.g. part01.rar, part02.rar, ..., or .rar, .r00, .r01)
    pub ordered_volumes: Vec<String>,
    pub completed_files: HashSet<String>,
    pub damaged: bool,
    pub started: bool,
    pub streaming: bool,
    pub finished: bool,
    pub finished_ok: bool,
}

#[derive(Debug, Clone, Default)]
struct VolumeSignal {
    completed_lower: HashSet<String>,
    aborted: bool,
    all_job_files_done: bool,
}

pub struct JobDirectUnpackState {
    pub sets: HashMap<String, ArchiveSet>,
    pub unpacked_dir: PathBuf,
    pub aborted: bool,
    pub completed_sets: usize,
    pub total_sets: usize,
    pub extracted_entrypoints: HashSet<String>,
    pub status_text: String,
    signal_tx: watch::Sender<VolumeSignal>,
}

/// Coordinates pipelined Direct-Unpack:
/// - For multi-volume RAR sets (when `streaming_enabled` and `unrar` is present), launches `unrar -vp`
///   immediately once **volume 1** finishes cleanly, pausing at each volume boundary until that exact
///   volume finishes downloading, flushing, and passing CRC verification!
/// - For single-volume archives (`.zip`, `.7z`, `.rar`) or when streaming is off, extracts the set
///   in the background as soon as all its volumes finish while other files/PAR2s keep downloading.
pub struct DirectUnpackCoordinator {
    jobs: DashMap<String, Arc<Mutex<JobDirectUnpackState>>>,
    semaphore: Arc<Semaphore>,
    active_count: Arc<AtomicUsize>,
}

impl DirectUnpackCoordinator {
    pub fn new(max_concurrent: usize) -> Self {
        Self {
            jobs: DashMap::new(),
            semaphore: Arc::new(Semaphore::new(max_concurrent.max(1))),
            active_count: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub fn active_count(&self) -> usize {
        self.active_count.load(Ordering::Relaxed)
    }

    pub fn register_job(&self, job_id: &str, incomplete_dir: &Path, files: &[JobFileRecord]) {
        let mut sets: HashMap<String, ArchiveSet> = HashMap::new();
        let mut init_completed = HashSet::new();

        for f in files {
            if let Some((key, is_entry)) = classify_archive_volume(&f.filename) {
                let is_rar = key.starts_with("rar:");
                let entry = sets.entry(key.clone()).or_insert_with(|| ArchiveSet {
                    key,
                    is_rar,
                    entrypoint_filename: None,
                    expected_files: HashSet::new(),
                    ordered_volumes: Vec::new(),
                    completed_files: HashSet::new(),
                    damaged: false,
                    started: false,
                    streaming: false,
                    finished: false,
                    finished_ok: false,
                });
                entry.expected_files.insert(f.filename.clone());
                entry.ordered_volumes.push(f.filename.clone());
                if is_entry {
                    entry.entrypoint_filename = Some(f.filename.clone());
                }
                if f.completed && f.missing_segments == 0 && f.crc_valid != Some(false) {
                    entry.completed_files.insert(f.filename.clone());
                    init_completed.insert(f.filename.to_lowercase());
                }
            }
        }
        sets.retain(|_, s| s.entrypoint_filename.is_some());
        for s in sets.values_mut() {
            sort_rar_volumes(&mut s.ordered_volumes, s.entrypoint_filename.as_deref());
        }

        let total_sets = sets.len();
        let (signal_tx, _) = watch::channel(VolumeSignal {
            completed_lower: init_completed,
            aborted: false,
            all_job_files_done: false,
        });

        self.jobs.insert(
            job_id.to_string(),
            Arc::new(Mutex::new(JobDirectUnpackState {
                sets,
                unpacked_dir: incomplete_dir.join("_direct_unpack"),
                aborted: false,
                completed_sets: 0,
                total_sets,
                extracted_entrypoints: HashSet::new(),
                status_text: if total_sets > 0 {
                    format!("Watching {total_sets} archive set(s)")
                } else {
                    "No archives detected".into()
                },
                signal_tx,
            })),
        );
    }

    /// Aborts any active streaming/queued direct-unpack for `job_id` (e.g. if damage or missing password found).
    pub fn abort_job(&self, job_id: &str, reason: &str) {
        if let Some(st_arc) = self.jobs.get(job_id).map(|e| Arc::clone(e.value())) {
            let mut st = st_arc.lock();
            if !st.aborted {
                st.aborted = true;
                st.status_text = reason.to_string();
                let mut sig = st.signal_tx.borrow().clone();
                sig.aborted = true;
                let _ = st.signal_tx.send(sig);
                let _ = std::fs::remove_dir_all(&st.unpacked_dir);
            }
        }
    }

    /// Records completion of one flushed file.
    /// - If multi-volume RAR with `streaming_enabled` and `unrar` available, starts streaming right when volume 1 lands!
    /// - Otherwise starts background extraction as soon as all volumes of the set are intact on disk.
    #[allow(clippy::too_many_arguments)]
    pub fn on_file_completed<F>(
        &self,
        job_id: &str,
        incomplete_dir: PathBuf,
        filename: &str,
        intact: bool,
        streaming_enabled: bool,
        tools: ToolsConfig,
        passwords: Vec<String>,
        on_status: F,
    ) where
        F: Fn(String, f32) + Send + Sync + 'static,
    {
        let Some(state_arc) = self.jobs.get(job_id).map(|e| Arc::clone(e.value())) else {
            return;
        };

        let Some((key, _)) = classify_archive_volume(filename) else {
            return;
        };

        enum LaunchKind {
            FullSet {
                ep: String,
                archive_path: PathBuf,
                unpacked_dir: PathBuf,
            },
            StreamingRar {
                unrar_bin: String,
                ep: String,
                ordered_volumes: Vec<String>,
                archive_path: PathBuf,
                unpacked_dir: PathBuf,
                signal_rx: watch::Receiver<VolumeSignal>,
            },
        }

        let resolved_unrar = if streaming_enabled {
            postproc::resolve_tools(&tools).unrar
        } else {
            None
        };

        let launch: Option<LaunchKind> = {
            let mut st = state_arc.lock();
            if st.aborted {
                return;
            }
            if !intact {
                if let Some(set) = st.sets.get_mut(&key) {
                    set.damaged = true;
                }
                st.aborted = true;
                st.status_text = format!("Aborted ({filename} damaged; deferring to PAR2 repair)");
                let mut sig = st.signal_tx.borrow().clone();
                sig.aborted = true;
                let _ = st.signal_tx.send(sig);
                let _ = std::fs::remove_dir_all(&st.unpacked_dir);
                on_status(st.status_text.clone(), 0.0);
                return;
            }

            // Broadcast completed volume to any waiting streaming unrar task!
            {
                let mut sig = st.signal_tx.borrow().clone();
                sig.completed_lower.insert(filename.to_lowercase());
                let _ = st.signal_tx.send(sig);
            }

            let unpacked_dir = st.unpacked_dir.clone();
            let decision = {
                let set = match st.sets.get_mut(&key) {
                    Some(s) => s,
                    None => return,
                };
                set.completed_files.insert(filename.to_string());

                if set.started || set.damaged {
                    None
                } else if set.completed_files.len() >= set.expected_files.len() {
                    set.entrypoint_filename.clone().map(|ep| {
                        set.started = true;
                        (ep, false, set.ordered_volumes.clone())
                    })
                } else if set.is_rar && set.expected_files.len() > 1 && resolved_unrar.is_some() {
                    // Launch streaming mid-set Direct-Unpack right when volume 1 completes!
                    let ep_ready = set
                        .entrypoint_filename
                        .as_ref()
                        .map(|ep| set.completed_files.contains(ep))
                        .unwrap_or(false);
                    if ep_ready {
                        set.entrypoint_filename.clone().map(|ep| {
                            set.started = true;
                            set.streaming = true;
                            (ep, true, set.ordered_volumes.clone())
                        })
                    } else {
                        None
                    }
                } else {
                    None
                }
            };

            if let Some((ep, is_streaming, ordered_volumes)) = decision {
                let msg = if is_streaming {
                    format!("Streaming Direct-Unpack {ep} (1/{} vols)", ordered_volumes.len())
                } else {
                    format!("Direct-unpacking {ep}")
                };
                let pct = if st.total_sets > 0 {
                    (st.completed_sets as f32 / st.total_sets as f32) * 100.0
                } else {
                    0.0
                };
                st.status_text = msg.clone();
                on_status(msg, pct);
                let archive_path = incomplete_dir.join(&ep);
                if is_streaming {
                    Some(LaunchKind::StreamingRar {
                        unrar_bin: resolved_unrar.unwrap(),
                        ep,
                        ordered_volumes,
                        archive_path,
                        unpacked_dir,
                        signal_rx: st.signal_tx.subscribe(),
                    })
                } else {
                    Some(LaunchKind::FullSet {
                        ep,
                        archive_path,
                        unpacked_dir,
                    })
                }
            } else {
                None
            }
        };

        let Some(kind) = launch else {
            return;
        };

        let sem = Arc::clone(&self.semaphore);
        let active = Arc::clone(&self.active_count);
        let on_status = Arc::new(on_status);
        let key_clone = key.clone();

        tokio::spawn(async move {
            let Ok(_permit) = sem.acquire_owned().await else {
                return;
            };
            if state_arc.lock().aborted {
                return;
            }
            active.fetch_add(1, Ordering::Relaxed);
            let (ep_name, res) = match kind {
                LaunchKind::FullSet {
                    ep,
                    archive_path,
                    unpacked_dir,
                } => {
                    let cb = Arc::clone(&on_status);
                    let ep_lbl = ep.clone();
                    let r = postproc::extract_archive(
                        &tools,
                        &archive_path,
                        &unpacked_dir,
                        &passwords,
                        move |pct, _| {
                            cb(format!("Direct-unpacking {ep_lbl} ({pct:.0}%)"), pct);
                        },
                    )
                    .await
                    .map_err(|e| e.to_string());
                    (ep, r)
                }
                LaunchKind::StreamingRar {
                    unrar_bin,
                    ep,
                    ordered_volumes,
                    archive_path,
                    unpacked_dir,
                    signal_rx,
                } => {
                    let cb = Arc::clone(&on_status);
                    let pw = passwords.first().map(|s| s.as_str());
                    let r = run_streaming_unrar(
                        &unrar_bin,
                        &archive_path,
                        &unpacked_dir,
                        &ordered_volumes,
                        pw,
                        signal_rx,
                        move |msg, pct| cb(msg, pct),
                    )
                    .await;
                    (ep, r)
                }
            };
            active.fetch_sub(1, Ordering::Relaxed);

            let mut st = state_arc.lock();
            if let Some(set) = st.sets.get_mut(&key_clone) {
                set.finished = true;
            }
            if st.aborted {
                let _ = std::fs::remove_dir_all(&st.unpacked_dir);
                return;
            }
            match res {
                Ok(()) => {
                    if let Some(set) = st.sets.get_mut(&key_clone) {
                        set.finished_ok = true;
                    }
                    st.completed_sets += 1;
                    st.extracted_entrypoints.insert(ep_name);
                    let pct = if st.total_sets > 0 {
                        (st.completed_sets as f32 / st.total_sets as f32) * 100.0
                    } else {
                        100.0
                    };
                    st.status_text = format!(
                        "Direct-unpacked {}/{} set(s)",
                        st.completed_sets, st.total_sets
                    );
                    on_status(st.status_text.clone(), pct);
                }
                Err(e) => {
                    // Clean any partial streaming artifacts if no set completed yet; postproc handles cleanly
                    if st.completed_sets == 0 {
                        let _ = std::fs::remove_dir_all(&st.unpacked_dir);
                    }
                    st.status_text = format!("Deferred to post-proc ({e})");
                    on_status(st.status_text.clone(), 0.0);
                }
            }
        });
    }

    /// Signals that all downloads for `job_id` finished, waits for any in-flight direct-unpack tasks,
    /// and returns `(extracted_entrypoints, unpacked_dir, all_done)`.
    pub async fn finalize_job(&self, job_id: &str) -> (HashSet<String>, Option<PathBuf>, bool) {
        if let Some(st_arc) = self.jobs.get(job_id).map(|e| Arc::clone(e.value())) {
            let st = st_arc.lock();
            let mut sig = st.signal_tx.borrow().clone();
            sig.all_job_files_done = true;
            let _ = st.signal_tx.send(sig);
        }

        // Wait up to 5 minutes if a large streaming direct-unpack extraction is finishing up
        for _ in 0..1200 {
            let busy = self
                .jobs
                .get(job_id)
                .map(|s| {
                    let g = s.value().lock();
                    !g.aborted && g.sets.values().any(|v| v.started && !v.finished)
                })
                .unwrap_or(false);
            if !busy {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }

        let Some((_, state_arc)) = self.jobs.remove(job_id) else {
            return (HashSet::new(), None, false);
        };
        let st = state_arc.lock();
        if st.aborted || st.extracted_entrypoints.is_empty() {
            return (HashSet::new(), None, false);
        }
        let all_done = st.total_sets > 0 && st.completed_sets >= st.total_sets;
        (
            st.extracted_entrypoints.clone(),
            Some(st.unpacked_dir.clone()),
            all_done,
        )
    }

    pub fn remove_job(&self, job_id: &str) {
        if let Some((_, st)) = self.jobs.remove(job_id) {
            let mut g = st.lock();
            g.aborted = true;
            let mut sig = g.signal_tx.borrow().clone();
            sig.aborted = true;
            let _ = g.signal_tx.send(sig);
            let _ = std::fs::remove_dir_all(&g.unpacked_dir);
        }
    }
}

/// Runs `unrar x -o+ -vp -idcdp` on volume 1, intercepting volume-pause prompts and feeding `C\n`
/// ONLY after each requested volume is 100% downloaded, flushed, and CRC-verified.
async fn run_streaming_unrar<F>(
    unrar_bin: &str,
    first_volume: &Path,
    dest_dir: &Path,
    ordered_volumes: &[String],
    password: Option<&str>,
    mut signal_rx: watch::Receiver<VolumeSignal>,
    on_status: F,
) -> Result<(), String>
where
    F: Fn(String, f32) + Send + Sync + 'static,
{
    std::fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;

    let mut cmd = Command::new(unrar_bin);
    cmd.arg("x").arg("-o+").arg("-vp").arg("-idcdp");
    match password {
        Some(pw) if !pw.is_empty() => {
            cmd.arg(format!("-p{pw}"));
        }
        _ => {
            cmd.arg("-p-");
        }
    }
    cmd.arg(first_volume)
        .arg(format!("{}{}", dest_dir.display(), std::path::MAIN_SEPARATOR))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| format!("spawn unrar: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("no stdin pipe")?;
    let mut stdout = child.stdout.take().ok_or("no stdout pipe")?;
    let mut stderr = child.stderr.take().ok_or("no stderr pipe")?;

    // Merge stdout & stderr byte chunks into one channel since unrar prints prompts without trailing '\n'
    let (chunk_tx, mut chunk_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(64);
    let tx_out = chunk_tx.clone();
    tokio::spawn(async move {
        let mut buf = [0u8; 2048];
        while let Ok(n) = stdout.read(&mut buf).await {
            if n == 0 {
                break;
            }
            if tx_out.send(buf[..n].to_vec()).await.is_err() {
                break;
            }
        }
    });
    tokio::spawn(async move {
        let mut buf = [0u8; 2048];
        while let Ok(n) = stderr.read(&mut buf).await {
            if n == 0 {
                break;
            }
            if chunk_tx.send(buf[..n].to_vec()).await.is_err() {
                break;
            }
        }
    });

    let total_vols = ordered_volumes.len().max(1);
    let mut next_vol_idx = 0usize; // unrar -vp may pause even before volume 1 or before volume 2
    let mut tail = String::new();
    let mut last_err = String::new();

    loop {
        tokio::select! {
            changed = signal_rx.changed() => {
                if changed.is_ok() && signal_rx.borrow().aborted {
                    let _ = stdin.write_all(b"Q\n").await;
                    let _ = child.kill().await;
                    return Err("aborted".into());
                }
            }
            maybe_chunk = chunk_rx.recv() => {
                let Some(chunk) = maybe_chunk else {
                    break;
                };
                let s = String::from_utf8_lossy(&chunk);
                tail.push_str(&s);
                if tail.len() > 2048 {
                    let cut = tail.len() - 1024;
                    tail = tail[cut..].to_string();
                }

                let lower_tail = tail.to_lowercase();
                if lower_tail.contains("password is incorrect") || lower_tail.contains("wrong password") {
                    let _ = child.kill().await;
                    return Err("password required or incorrect".into());
                }

                // Detect interactive volume pause/continue prompts
                if lower_tail.contains("[c]ontinue") || lower_tail.contains("insert disk with") && lower_tail.contains("?") {
                    let requested = parse_unrar_volume_prompt(&tail)
                        .or_else(|| ordered_volumes.get(next_vol_idx).cloned())
                        .or_else(|| ordered_volumes.get(next_vol_idx.saturating_add(1)).cloned());

                    if let Some(vol_name) = requested {
                        let vol_lower = vol_name.to_lowercase();
                        if let Some(pos) = ordered_volumes.iter().position(|v| v.to_lowercase() == vol_lower) {
                            next_vol_idx = pos + 1;
                        } else {
                            next_vol_idx += 1;
                        }

                        // Wait until the requested volume is completely flushed & intact on disk
                        loop {
                            let (ready, aborted, job_done) = {
                                let sig = signal_rx.borrow();
                                (
                                    sig.completed_lower.contains(&vol_lower),
                                    sig.aborted,
                                    sig.all_job_files_done,
                                )
                            };
                            if aborted {
                                let _ = stdin.write_all(b"Q\n").await;
                                let _ = child.kill().await;
                                return Err("aborted due to damaged file".into());
                            }
                            if ready {
                                break;
                            }
                            if job_done {
                                let _ = stdin.write_all(b"Q\n").await;
                                let _ = child.kill().await;
                                return Err(format!("volume {vol_name} missing"));
                            }
                            let pct = ((next_vol_idx.saturating_sub(1) as f32) / (total_vols as f32)) * 100.0;
                            on_status(
                                format!("Streaming Direct-Unpack waiting for {vol_name} ({}/{total_vols})", next_vol_idx.min(total_vols)),
                                pct,
                            );
                            if signal_rx.changed().await.is_err() {
                                let _ = child.kill().await;
                                return Err("channel closed".into());
                            }
                        }

                        let pct = ((next_vol_idx as f32) / (total_vols as f32)) * 100.0;
                        on_status(
                            format!("Streaming Direct-Unpack vol {}/{total_vols}", next_vol_idx.min(total_vols)),
                            pct.min(99.0),
                        );
                    }

                    tail.clear();
                    if stdin.write_all(b"C\n").await.is_err() || stdin.flush().await.is_err() {
                        break;
                    }
                } else if lower_tail.contains("cannot find volume") || lower_tail.contains("checksum error") || lower_tail.contains("corrupt") {
                    last_err = s.trim().chars().take(120).collect();
                }
            }
        }
    }

    let status = child.wait().await.map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(if last_err.is_empty() {
            format!("unrar exit {}", status.code().unwrap_or(-1))
        } else {
            last_err
        })
    }
}

/// Extracts a volume basename from `unrar`'s `Insert disk with /path/to/foo.part02.rar` prompt.
pub fn parse_unrar_volume_prompt(text: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?i)(?:insert disk with|pause before|cannot find volume)\s+([^\r\n\[]+?\.(?:rar|r\d{2,3}))").unwrap()
    });
    re.captures_iter(text).last().and_then(|caps| {
        let raw = caps[1].trim().trim_matches('"');
        Path::new(raw)
            .file_name()
            .and_then(|n| n.to_str())
            .map(|s| s.to_string())
    })
}

fn sort_rar_volumes(vols: &mut [String], entrypoint: Option<&str>) {
    vols.sort_by(|a, b| {
        let a_ep = entrypoint.map(|e| e.eq_ignore_ascii_case(a)).unwrap_or(false);
        let b_ep = entrypoint.map(|e| e.eq_ignore_ascii_case(b)).unwrap_or(false);
        b_ep.cmp(&a_ep).then_with(|| nzb::natural_cmp(a, b))
    });
}

/// Returns `(set_key, is_entrypoint)` for supported archive volume naming conventions.
pub fn classify_archive_volume(filename: &str) -> Option<(String, bool)> {
    static PART_RAR: OnceLock<Regex> = OnceLock::new();
    static OLD_RAR: OnceLock<Regex> = OnceLock::new();
    static SPLIT_7Z: OnceLock<Regex> = OnceLock::new();

    let lower = filename.to_lowercase();

    let part_rar = PART_RAR.get_or_init(|| Regex::new(r"^(.+)\.part0*(\d+)\.rar$").unwrap());
    if let Some(caps) = part_rar.captures(&lower) {
        let num = caps[2].parse::<u32>().unwrap_or(0);
        return Some((format!("rar:{}", &caps[1]), num == 1));
    }

    if let Some(stem) = lower.strip_suffix(".rar") {
        return Some((format!("rar:{stem}"), true));
    }

    let old_rar = OLD_RAR.get_or_init(|| Regex::new(r"^(.+)\.r(\d{2,3})$").unwrap());
    if let Some(caps) = old_rar.captures(&lower) {
        return Some((format!("rar:{}", &caps[1]), false));
    }

    let split_7z = SPLIT_7Z.get_or_init(|| Regex::new(r"^(.+)\.(7z|zip)\.(\d{3})$").unwrap());
    if let Some(caps) = split_7z.captures(&lower) {
        let num = caps[3].parse::<u32>().unwrap_or(0);
        return Some((format!("{}:{}", &caps[2], &caps[1]), num == 1));
    }

    if let Some(stem) = lower.strip_suffix(".7z") {
        return Some((format!("7z:{stem}"), true));
    }
    if let Some(stem) = lower.strip_suffix(".zip") {
        return Some((format!("zip:{stem}"), true));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_multipart_rar_and_7z_volumes() {
        assert_eq!(
            classify_archive_volume("Show.S01E01.part01.rar"),
            Some(("rar:show.s01e01".into(), true))
        );
        assert_eq!(
            classify_archive_volume("Show.S01E01.part02.rar"),
            Some(("rar:show.s01e01".into(), false))
        );
        assert_eq!(
            classify_archive_volume("Release.rar"),
            Some(("rar:release".into(), true))
        );
        assert_eq!(
            classify_archive_volume("Release.r00"),
            Some(("rar:release".into(), false))
        );
        assert_eq!(
            classify_archive_volume("Bundle.7z.001"),
            Some(("7z:bundle".into(), true))
        );
        assert_eq!(classify_archive_volume("video.mkv"), None);
    }

    #[test]
    fn parses_unrar_interactive_volume_prompt() {
        let prompt = "Insert disk with /incomplete/job_1/Movie.2026.part02.rar\n[C]ontinue, [Q]uit ";
        assert_eq!(
            parse_unrar_volume_prompt(prompt).as_deref(),
            Some("Movie.2026.part02.rar")
        );
        let old = "Insert disk with release.r00 [C]ontinue";
        assert_eq!(parse_unrar_volume_prompt(old).as_deref(), Some("release.r00"));
    }

    #[test]
    fn sorts_old_style_rar_before_r00() {
        let mut v = vec!["foo.r01".into(), "foo.r00".into(), "foo.rar".into()];
        sort_rar_volumes(&mut v, Some("foo.rar"));
        assert_eq!(v, vec!["foo.rar", "foo.r00", "foo.r01"]);
    }
}
