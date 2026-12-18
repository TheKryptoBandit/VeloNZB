use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use reqwest::Client;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use velonzb_core::config::UpdateConfig;
use velonzb_core::error::{Result, VeloError};
use velonzb_core::updater::{
    expected_asset_name, is_newer_version, managed_binary_path, parse_sha256sums,
    sanitize_github_repo, verify_sha256, ReleaseInfo, SemVer, UpdatePhase, UpdateStatus,
    DEFAULT_GITHUB_REPO,
};

const MIN_BINARY_BYTES: u64 = 1024 * 1024; // 1 MiB sanity floor
const MAX_BINARY_BYTES: u64 = 256 * 1024 * 1024; // 256 MiB sanity cap

#[derive(Default)]
struct UpdateState {
    latest: Option<ReleaseInfo>,
    checked_at: Option<DateTime<Utc>>,
    phase: UpdatePhase,
    progress_percent: f32,
    message: Option<String>,
    last_error: Option<String>,
    pending_version: Option<String>,
    last_failed_auto_version: Option<String>,
}

pub struct UpdateManager {
    state: Mutex<UpdateState>,
    in_progress: AtomicBool,
    cancel_requested: AtomicBool,
    http: Client,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    html_url: String,
    #[serde(default)]
    published_at: Option<DateTime<Utc>>,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

impl UpdateManager {
    pub fn new() -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(300))
            .connect_timeout(Duration::from_secs(15))
            .user_agent(format!("VeloNZB/{}", env!("CARGO_PKG_VERSION")))
            .build()
            .unwrap_or_else(|_| Client::new());
        Self {
            state: Mutex::new(UpdateState::default()),
            in_progress: AtomicBool::new(false),
            cancel_requested: AtomicBool::new(false),
            http,
        }
    }

    pub fn is_in_progress(&self) -> bool {
        self.in_progress.load(Ordering::Relaxed)
    }

    pub fn request_cancel(&self) {
        self.cancel_requested.store(true, Ordering::SeqCst);
    }

    pub fn clear_cancel(&self) {
        self.cancel_requested.store(false, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel_requested.load(Ordering::SeqCst)
    }

    pub fn try_begin_operation(&self) -> bool {
        self.in_progress
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    pub fn end_operation(&self) {
        self.in_progress.store(false, Ordering::SeqCst);
        self.cancel_requested.store(false, Ordering::SeqCst);
    }

    pub fn set_phase(
        &self,
        phase: UpdatePhase,
        progress_percent: f32,
        message: Option<String>,
        pending_version: Option<String>,
    ) {
        let mut g = self.state.lock();
        g.phase = phase;
        g.progress_percent = progress_percent.clamp(0.0, 100.0);
        g.message = message;
        if pending_version.is_some() || phase == UpdatePhase::Idle || phase == UpdatePhase::Error {
            g.pending_version = pending_version;
        }
        if phase != UpdatePhase::Error {
            g.last_error = None;
        }
    }

    pub fn set_error(&self, err: String, failed_auto_version: Option<String>) {
        let mut g = self.state.lock();
        g.phase = UpdatePhase::Error;
        g.progress_percent = 0.0;
        g.message = Some(err.clone());
        g.last_error = Some(err);
        g.pending_version = None;
        if let Some(v) = failed_auto_version {
            g.last_failed_auto_version = Some(v);
        }
    }

    pub fn should_skip_auto_version(&self, version: &str) -> bool {
        self.state
            .lock()
            .last_failed_auto_version
            .as_deref()
            == Some(version)
    }

    pub fn latest_release(&self) -> Option<ReleaseInfo> {
        self.state.lock().latest.clone()
    }

    pub fn last_checked_at(&self) -> Option<DateTime<Utc>> {
        self.state.lock().checked_at
    }

    pub fn update_available_version(&self) -> Option<String> {
        let current = env!("CARGO_PKG_VERSION");
        let g = self.state.lock();
        let latest = g.latest.as_ref()?;
        if is_newer_version(&latest.version, current) {
            Some(latest.version.clone())
        } else {
            None
        }
    }

    pub fn snapshot(&self, data_dir: &Path) -> UpdateStatus {
        let current = env!("CARGO_PKG_VERSION").to_string();
        let os = std::env::consts::OS;
        let arch = std::env::consts::ARCH;
        let platform = format!("{os}/{arch}");
        let expected_asset = expected_asset_name(os, arch).map(|s| s.to_string());
        let image_version = std::env::var("VELONZB_IMAGE_VERSION")
            .ok()
            .map(|s| s.trim().trim_start_matches("velonzb ").trim_start_matches('v').to_string())
            .filter(|s| !s.is_empty());
        let managed_bin = managed_binary_path(data_dir);
        let running_override = managed_bin
            .as_ref()
            .and_then(|mb| std::env::current_exe().ok().map(|cur| cur == *mb))
            .unwrap_or(false);

        let (self_update_supported, self_update_reason) = match (&expected_asset, &managed_bin) {
            (None, _) => (
                false,
                Some(format!(
                    "In-app binary self-update supports Linux amd64/arm64 containers (current platform: {platform})."
                )),
            ),
            (Some(_), None) => (
                false,
                Some(
                    "In-app self-update requires the VeloNZB Docker container (v0.3.0+ entrypoint with VELONZB_MANAGED_BIN)."
                        .to_string(),
                ),
            ),
            (Some(_), Some(_)) => (true, None),
        };

        let (can_rollback, rollback_version) = match &managed_bin {
            Some(mb) => {
                let prev = prev_binary_path(mb);
                if prev.is_file() {
                    (true, probe_binary_version_sync(&prev).or_else(|| Some("previous".into())))
                } else if mb.is_file() && image_version.is_some() {
                    (true, image_version.clone())
                } else {
                    (false, None)
                }
            }
            None => (false, None),
        };

        let g = self.state.lock();
        let update_available = g
            .latest
            .as_ref()
            .map(|r| is_newer_version(&r.version, &current))
            .unwrap_or(false);

        UpdateStatus {
            current_version: current,
            image_version,
            running_override,
            platform,
            expected_asset,
            self_update_supported,
            self_update_reason,
            can_rollback,
            rollback_version,
            update_available,
            latest: g.latest.clone(),
            checked_at: g.checked_at,
            phase: g.phase,
            progress_percent: g.progress_percent,
            message: g.message.clone(),
            last_error: g.last_error.clone(),
            pending_version: g.pending_version.clone(),
        }
    }

    pub async fn check(&self, cfg: &UpdateConfig, data_dir: &Path) -> Result<UpdateStatus> {
        let repo = sanitize_github_repo(&cfg.github_repo)
            .unwrap_or_else(|| DEFAULT_GITHUB_REPO.to_string());

        let busy = self.is_in_progress();
        if !busy {
            let mut g = self.state.lock();
            g.phase = UpdatePhase::Checking;
            g.message = Some(format!("Checking GitHub Releases ({repo})..."));
            g.last_error = None;
        }

        let res = fetch_latest_release(&self.http, &repo, cfg.include_prereleases).await;
        match res {
            Ok(info) => {
                let mut g = self.state.lock();
                g.latest = Some(info);
                g.checked_at = Some(Utc::now());
                if !busy {
                    g.phase = UpdatePhase::Idle;
                    g.progress_percent = 0.0;
                    g.message = None;
                    g.last_error = None;
                }
                drop(g);
                Ok(self.snapshot(data_dir))
            }
            Err(e) => {
                let msg = e.to_string();
                let mut g = self.state.lock();
                g.checked_at = Some(Utc::now());
                if !busy {
                    g.phase = UpdatePhase::Error;
                    g.message = Some(msg.clone());
                    g.last_error = Some(msg);
                }
                drop(g);
                Err(e)
            }
        }
    }

    /// Streams the release binary to `<managed_bin>.new`, verifies its SHA-256 against `SHA256SUMS.txt`,
    /// sets executable permissions, and smoke-tests `--version` before returning the staged path.
    pub async fn download_and_verify(
        &self,
        release: &ReleaseInfo,
        managed_bin: &Path,
    ) -> Result<PathBuf> {
        let asset_name = release.asset_name.as_deref().ok_or_else(|| {
            VeloError::Config(format!(
                "Release {} does not include a binary asset for this platform ({}/{})",
                release.tag,
                std::env::consts::OS,
                std::env::consts::ARCH
            ))
        })?;
        let asset_url = release.asset_url.as_deref().ok_or_else(|| {
            VeloError::Config(format!(
                "Release {} is missing download URL for {asset_name}",
                release.tag
            ))
        })?;
        let checksums_url = release.checksums_url.as_deref().ok_or_else(|| {
            VeloError::Config(format!(
                "Release {} is missing SHA256SUMS.txt; refusing unverified binary install",
                release.tag
            ))
        })?;

        let bin_dir = managed_bin
            .parent()
            .ok_or_else(|| VeloError::Config("invalid managed binary directory".into()))?;
        std::fs::create_dir_all(bin_dir)?;

        let staged_path = staged_binary_path(managed_bin);
        let _ = std::fs::remove_file(&staged_path);

        self.set_phase(
            UpdatePhase::Downloading,
            0.0,
            Some(format!("Downloading {asset_name} ({})...", release.tag)),
            Some(release.version.clone()),
        );

        let mut resp = self
            .http
            .get(asset_url)
            .header("Accept", "application/octet-stream")
            .send()
            .await
            .map_err(|e| VeloError::Config(format!("failed downloading update binary: {e}")))?;
        if !resp.status().is_success() {
            return Err(VeloError::Config(format!(
                "binary download returned HTTP {}",
                resp.status()
            )));
        }

        let expected_len = resp.content_length().or(release.asset_size);
        let mut payload = Vec::with_capacity(
            expected_len
                .unwrap_or(16 * 1024 * 1024)
                .min(MAX_BINARY_BYTES) as usize,
        );

        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| VeloError::Config(format!("error reading update stream: {e}")))?
        {
            if self.is_cancelled() {
                return Err(VeloError::Config("Update cancelled".into()));
            }
            payload.extend_from_slice(&chunk);
            if payload.len() as u64 > MAX_BINARY_BYTES {
                return Err(VeloError::Config(
                    "Downloaded update exceeds maximum allowed binary size".into(),
                ));
            }
            if let Some(tot) = expected_len.filter(|&n| n > 0) {
                let pct = ((payload.len() as f64 / tot as f64) * 100.0).clamp(0.0, 100.0) as f32;
                let mut g = self.state.lock();
                g.progress_percent = pct;
            }
        }

        if (payload.len() as u64) < MIN_BINARY_BYTES {
            return Err(VeloError::Config(format!(
                "Downloaded update is unexpectedly small ({} bytes); aborting",
                payload.len()
            )));
        }

        self.set_phase(
            UpdatePhase::Verifying,
            100.0,
            Some(format!("Verifying SHA-256 checksum for {asset_name}...")),
            Some(release.version.clone()),
        );

        let sums_resp = self
            .http
            .get(checksums_url)
            .timeout(Duration::from_secs(30))
            .send()
            .await
            .map_err(|e| VeloError::Config(format!("failed fetching SHA256SUMS.txt: {e}")))?;
        if !sums_resp.status().is_success() {
            return Err(VeloError::Config(format!(
                "SHA256SUMS.txt fetch returned HTTP {}",
                sums_resp.status()
            )));
        }
        let sums_text = sums_resp
            .text()
            .await
            .map_err(|e| VeloError::Config(format!("failed reading SHA256SUMS.txt: {e}")))?;
        let expected_sha = parse_sha256sums(&sums_text, asset_name).ok_or_else(|| {
            VeloError::Config(format!("SHA256SUMS.txt did not contain an entry for {asset_name}"))
        })?;
        if !verify_sha256(&payload, &expected_sha) {
            return Err(VeloError::Config(format!(
                "SHA-256 verification failed for {asset_name} (file may be corrupted)"
            )));
        }

        std::fs::write(&staged_path, &payload)?;
        set_executable(&staged_path)?;

        // Smoke-test the staged binary by running `--version` before swapping the live executable!
        self.set_phase(
            UpdatePhase::Verifying,
            100.0,
            Some(format!("Smoke-testing staged {} binary...", release.tag)),
            Some(release.version.clone()),
        );
        let ver_out = tokio::time::timeout(
            Duration::from_secs(10),
            tokio::process::Command::new(&staged_path)
                .arg("--version")
                .output(),
        )
        .await
        .map_err(|_| {
            let _ = std::fs::remove_file(&staged_path);
            VeloError::Config("Staged binary timed out during --version smoke test".into())
        })?
        .map_err(|e| {
            let _ = std::fs::remove_file(&staged_path);
            VeloError::Config(format!("Staged binary failed to execute (--version): {e}"))
        })?;

        if !ver_out.status.success() {
            let _ = std::fs::remove_file(&staged_path);
            return Err(VeloError::Config(format!(
                "Staged binary exited with {} during --version check",
                ver_out.status
            )));
        }
        let stdout = String::from_utf8_lossy(&ver_out.stdout);
        let probed = SemVer::parse(&stdout);
        let expected_sv = SemVer::parse(&release.version);
        if probed.is_none() || (expected_sv.is_some() && probed != expected_sv) {
            let _ = std::fs::remove_file(&staged_path);
            return Err(VeloError::Config(format!(
                "Staged binary version mismatch (got '{}', expected '{}')",
                stdout.trim(),
                release.version
            )));
        }

        Ok(staged_path)
    }
}

pub fn staged_binary_path(managed_bin: &Path) -> PathBuf {
    let mut os = managed_bin.as_os_str().to_os_string();
    os.push(".new");
    PathBuf::from(os)
}

pub fn prev_binary_path(managed_bin: &Path) -> PathBuf {
    let mut os = managed_bin.as_os_str().to_os_string();
    os.push(".prev");
    PathBuf::from(os)
}

/// Atomically installs `staged` onto `managed_bin`, saving any prior override as `.prev`
/// and writing the `.unverified` crash-loop rollback flag read by `docker-entrypoint.sh`.
pub fn install_staged_binary(managed_bin: &Path, staged: &Path) -> Result<()> {
    let bin_dir = managed_bin
        .parent()
        .ok_or_else(|| VeloError::Config("invalid managed binary path".into()))?;
    std::fs::create_dir_all(bin_dir)?;

    let prev = prev_binary_path(managed_bin);
    if managed_bin.exists() {
        let _ = std::fs::remove_file(&prev);
        // Copy+rename fallback or direct rename (POSIX allows renaming a running executable!)
        if std::fs::rename(managed_bin, &prev).is_err() {
            std::fs::copy(managed_bin, &prev)?;
            let _ = std::fs::remove_file(managed_bin);
        }
    }

    if let Err(e) = std::fs::rename(staged, managed_bin) {
        // Restore `.prev` if swap failed
        if prev.exists() && !managed_bin.exists() {
            let _ = std::fs::rename(&prev, managed_bin);
        }
        return Err(e.into());
    }
    set_executable(managed_bin)?;

    // Reset boot verification flags so entrypoint protects against startup crashes
    let _ = std::fs::remove_file(bin_dir.join(".boot_tried"));
    std::fs::write(bin_dir.join(".unverified"), b"1\n")?;
    Ok(())
}

/// Reverts `managed_bin` to `.prev`, or removes `managed_bin` to fall back to the Docker image binary.
pub fn perform_rollback(managed_bin: &Path) -> Result<String> {
    let bin_dir = managed_bin
        .parent()
        .ok_or_else(|| VeloError::Config("invalid managed binary path".into()))?;
    let prev = prev_binary_path(managed_bin);
    let _ = std::fs::remove_file(bin_dir.join(".unverified"));
    let _ = std::fs::remove_file(bin_dir.join(".boot_tried"));

    if prev.is_file() {
        let label = probe_binary_version_sync(&prev).unwrap_or_else(|| "previous version".into());
        let _ = std::fs::remove_file(managed_bin);
        std::fs::rename(&prev, managed_bin)?;
        set_executable(managed_bin)?;
        Ok(label)
    } else if managed_bin.is_file() {
        std::fs::remove_file(managed_bin)?;
        let img = std::env::var("VELONZB_IMAGE_VERSION")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Docker image version".into());
        Ok(img)
    } else {
        Err(VeloError::Config(
            "No previous override binary or rollback target is available".into(),
        ))
    }
}

fn set_executable(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(path)?.permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(path, perms)?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn probe_binary_version_sync(path: &Path) -> Option<String> {
    let out = std::process::Command::new(path)
        .arg("--version")
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout);
    let sv = SemVer::parse(&s)?;
    Some(match sv.prerelease {
        Some(pre) => format!("{}.{}.{}-{pre}", sv.major, sv.minor, sv.patch),
        None => format!("{}.{}.{}", sv.major, sv.minor, sv.patch),
    })
}

async fn fetch_latest_release(
    http: &Client,
    repo: &str,
    include_prereleases: bool,
) -> Result<ReleaseInfo> {
    let url = if include_prereleases {
        format!("https://api.github.com/repos/{repo}/releases?per_page=10")
    } else {
        format!("https://api.github.com/repos/{repo}/releases/latest")
    };

    let resp = http
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| VeloError::Config(format!("GitHub update check failed: {e}")))?;

    if !resp.status().is_success() {
        return Err(VeloError::Config(format!(
            "GitHub Releases API returned HTTP {} for {repo}",
            resp.status()
        )));
    }

    let chosen: GhRelease = if include_prereleases {
        let list: Vec<GhRelease> = resp
            .json()
            .await
            .map_err(|e| VeloError::Config(format!("invalid GitHub releases JSON: {e}")))?;
        list.into_iter()
            .find(|r| !r.draft)
            .ok_or_else(|| VeloError::Config(format!("No published releases found for {repo}")))?
    } else {
        resp.json()
            .await
            .map_err(|e| VeloError::Config(format!("invalid GitHub release JSON: {e}")))?
    };

    let expected = expected_asset_name(std::env::consts::OS, std::env::consts::ARCH);
    let matched_asset = expected.and_then(|name| {
        chosen
            .assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(name))
    });
    let checksums_asset = chosen
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt"));

    let clean_version = chosen
        .tag_name
        .trim()
        .trim_start_matches('v')
        .trim_start_matches('V')
        .to_string();

    Ok(ReleaseInfo {
        tag: chosen.tag_name.clone(),
        version: clean_version,
        name: chosen
            .name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| chosen.tag_name.clone()),
        body: chosen.body.unwrap_or_default(),
        html_url: chosen.html_url,
        published_at: chosen.published_at,
        prerelease: chosen.prerelease,
        asset_name: matched_asset.map(|a| a.name.clone()),
        asset_url: matched_asset.map(|a| a.browser_download_url.clone()),
        asset_size: matched_asset.map(|a| a.size),
        checksums_url: checksums_asset.map(|a| a.browser_download_url.clone()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use velonzb_core::updater::mark_boot_verified;

    #[test]
    fn installs_staged_binary_sets_unverified_and_rolls_back_cleanly() {
        let tmp = tempfile::tempdir().unwrap();
        let bin_dir = tmp.path().join("bin");
        let managed = bin_dir.join("velonzb");
        let staged = staged_binary_path(&managed);
        std::fs::create_dir_all(&bin_dir).unwrap();

        // Install initial v1 binary
        std::fs::write(&staged, b"binary-v1").unwrap();
        install_staged_binary(&managed, &staged).unwrap();
        assert_eq!(std::fs::read(&managed).unwrap(), b"binary-v1");
        assert!(bin_dir.join(".unverified").exists());
        assert!(!prev_binary_path(&managed).exists());

        // Simulated clean boot clears verification markers
        mark_boot_verified(tmp.path());
        assert!(!bin_dir.join(".unverified").exists());

        // Upgrade to v2 -> v1 saved as .prev
        std::fs::write(&staged, b"binary-v2").unwrap();
        install_staged_binary(&managed, &staged).unwrap();
        assert_eq!(std::fs::read(&managed).unwrap(), b"binary-v2");
        assert_eq!(std::fs::read(prev_binary_path(&managed)).unwrap(), b"binary-v1");
        assert!(bin_dir.join(".unverified").exists());

        // Rollback restores v1 from .prev and clears verification flag
        perform_rollback(&managed).unwrap();
        assert_eq!(std::fs::read(&managed).unwrap(), b"binary-v1");
        assert!(!prev_binary_path(&managed).exists());
        assert!(!bin_dir.join(".unverified").exists());

        // Second rollback removes override binary so Docker entrypoint falls back to image binary
        perform_rollback(&managed).unwrap();
        assert!(!managed.exists());
    }
}
