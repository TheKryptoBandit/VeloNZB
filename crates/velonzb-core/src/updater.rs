use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::path::{Path, PathBuf};

/// Exit code used to signal `docker-entrypoint.sh` to re-exec the newly installed (or rolled-back) binary.
pub const UPDATE_RESTART_EXIT_CODE: i32 = 75;

pub const DEFAULT_GITHUB_REPO: &str = "TheKryptoBandit/VeloNZB";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub prerelease: Option<String>,
}

impl SemVer {
    /// Parses `v0.3.0`, `0.3.0`, `velonzb 0.3.0-rc.1`, or `0.3.0+build`.
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        // Find the first ASCII digit (handles prefixes like `v`, `velonzb `, etc.)
        let start = trimmed.find(|c: char| c.is_ascii_digit())?;
        let token = trimmed[start..]
            .split_whitespace()
            .next()
            .unwrap_or("")
            .split('+')
            .next()
            .unwrap_or("");
        let (core, pre) = match token.split_once('-') {
            Some((c, p)) => (c, Some(p.to_string()).filter(|s| !s.is_empty())),
            None => (token, None),
        };
        let mut parts = core.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let patch = parts.next().unwrap_or("0").parse().ok()?;
        Some(Self {
            major,
            minor,
            patch,
            prerelease: pre,
        })
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(|| match (&self.prerelease, &other.prerelease) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater, // stable > prerelease
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => compare_prerelease(a, b),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_prerelease(a: &str, b: &str) -> Ordering {
    let a_parts: Vec<&str> = a.split('.').collect();
    let b_parts: Vec<&str> = b.split('.').collect();
    for (pa, pb) in a_parts.iter().zip(b_parts.iter()) {
        let ord = match (pa.parse::<u64>(), pb.parse::<u64>()) {
            (Ok(na), Ok(nb)) => na.cmp(&nb),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => pa.cmp(pb),
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a_parts.len().cmp(&b_parts.len())
}

/// Returns `true` if `candidate` is strictly newer than `current` per SemVer.
pub fn is_newer_version(candidate: &str, current: &str) -> bool {
    match (SemVer::parse(candidate), SemVer::parse(current)) {
        (Some(cand), Some(curr)) => cand > curr,
        _ => false,
    }
}

/// Maps `(std::env::consts::OS, std::env::consts::ARCH)` to the GitHub Release asset name.
pub fn expected_asset_name(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("linux", "x86_64") => Some("velonzb-linux-amd64"),
        ("linux", "aarch64") => Some("velonzb-linux-arm64"),
        _ => None,
    }
}

/// Parses standard `sha256sum` output (`<64-hex>  <filename>` or `<64-hex> *<filename>`)
/// and returns the lowercase hex digest matching `asset_name`.
pub fn parse_sha256sums(contents: &str, asset_name: &str) -> Option<String> {
    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut iter = trimmed.splitn(2, char::is_whitespace);
        let hash = iter.next()?.trim();
        let raw_name = iter.next()?.trim().trim_start_matches('*');
        let base = raw_name.rsplit(['/', '\\']).next().unwrap_or(raw_name);
        if base == asset_name
            && hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Computes SHA-256 of `bytes` and compares (case-insensitively) against `expected_hex`.
pub fn verify_sha256(bytes: &[u8], expected_hex: &str) -> bool {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let actual = hex::encode(hasher.finalize());
    actual.eq_ignore_ascii_case(expected_hex.trim())
}

/// Sanitizes an `owner/repo` string for GitHub API calls.
pub fn sanitize_github_repo(raw: &str) -> Option<String> {
    let trimmed = raw
        .trim()
        .trim_start_matches("https://github.com/")
        .trim_start_matches("http://github.com/")
        .trim_end_matches('/')
        .trim_end_matches(".git");
    let (owner, repo) = trimmed.split_once('/')?;
    let valid_part = |s: &str, allow_dots: bool| {
        !s.is_empty()
            && s != "."
            && s != ".."
            && !s.contains("..")
            && !s.starts_with('.')
            && !s.ends_with('.')
            && s.chars().all(|c| {
                c.is_ascii_alphanumeric() || matches!(c, '-' | '_') || (allow_dots && c == '.')
            })
    };
    if !valid_part(owner, false) || !valid_part(repo, true) {
        return None;
    }
    Some(format!("{owner}/{repo}"))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReleaseInfo {
    pub tag: String,
    pub version: String,
    pub name: String,
    pub body: String,
    pub html_url: String,
    pub published_at: Option<DateTime<Utc>>,
    pub prerelease: bool,
    pub asset_name: Option<String>,
    pub asset_url: Option<String>,
    pub asset_size: Option<u64>,
    pub checksums_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdatePhase {
    Idle,
    Checking,
    Downloading,
    Verifying,
    WaitingForIdle,
    Installing,
    Restarting,
    Error,
}

impl Default for UpdatePhase {
    fn default() -> Self {
        Self::Idle
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateStatus {
    pub current_version: String,
    pub image_version: Option<String>,
    pub running_override: bool,
    pub platform: String,
    pub expected_asset: Option<String>,
    pub self_update_supported: bool,
    pub self_update_reason: Option<String>,
    pub can_rollback: bool,
    pub rollback_version: Option<String>,
    pub update_available: bool,
    pub latest: Option<ReleaseInfo>,
    pub checked_at: Option<DateTime<Utc>>,
    pub phase: UpdatePhase,
    pub progress_percent: f32,
    pub message: Option<String>,
    pub last_error: Option<String>,
    pub pending_version: Option<String>,
}

/// Resolves the managed self-update binary path (e.g. `/config/bin/velonzb` inside Docker).
pub fn managed_binary_path(data_dir: &Path) -> Option<PathBuf> {
    if let Ok(p) = std::env::var("VELONZB_MANAGED_BIN") {
        let trimmed = p.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    if cfg!(target_os = "linux") {
        // Only treat `<data_dir>/bin/velonzb` as managed if explicitly configured via env
        // or if the current binary is already running out of `<data_dir>/bin/`.
        let candidate = data_dir.join("bin").join("velonzb");
        if let Ok(cur) = std::env::current_exe() {
            if cur == candidate {
                return Some(candidate);
            }
        }
    }
    None
}

/// Clears `.unverified` and `.boot_tried` markers once the HTTP listener binds cleanly,
/// confirming to `docker-entrypoint.sh` that a self-updated binary booted without crashing.
pub fn mark_boot_verified(data_dir: &Path) {
    let bin_dir = managed_binary_path(data_dir)
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| data_dir.join("bin"));
    let _ = std::fs::remove_file(bin_dir.join(".unverified"));
    let _ = std::fs::remove_file(bin_dir.join(".boot_tried"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_including_prefixes_and_prereleases() {
        assert!(is_newer_version("v0.3.0", "0.2.0"));
        assert!(is_newer_version("0.3.1", "v0.3.0"));
        assert!(is_newer_version("1.0.0", "0.9.9"));
        assert!(is_newer_version("velonzb 0.3.0", "0.3.0-rc.1"));
        assert!(is_newer_version("0.3.0-rc.2", "0.3.0-rc.1"));
        assert!(is_newer_version("0.3.0-rc.10", "0.3.0-rc.2"));
        assert!(!is_newer_version("0.3.0", "0.3.0"));
        assert!(!is_newer_version("0.2.9", "0.3.0"));
        assert!(!is_newer_version("0.3.0-rc.1", "0.3.0"));
    }

    #[test]
    fn parses_sha256sums_and_verifies_payload() {
        let data = b"hello velonzb release binary";
        let mut h = Sha256::new();
        h.update(data);
        let digest = hex::encode(h.finalize());

        let sums = format!(
            "# checksums\n\
             0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  velonzb-linux-arm64\n\
             {digest} *dist/velonzb-linux-amd64\n"
        );
        let parsed = parse_sha256sums(&sums, "velonzb-linux-amd64").unwrap();
        assert_eq!(parsed, digest);
        assert!(verify_sha256(data, &parsed));
        assert!(!verify_sha256(b"tampered", &parsed));
        assert!(parse_sha256sums(&sums, "velonzb-windows-amd64.exe").is_none());
    }

    #[test]
    fn resolves_platform_assets_and_sanitizes_repo() {
        assert_eq!(expected_asset_name("linux", "x86_64"), Some("velonzb-linux-amd64"));
        assert_eq!(expected_asset_name("linux", "aarch64"), Some("velonzb-linux-arm64"));
        assert_eq!(expected_asset_name("windows", "x86_64"), None);

        assert_eq!(
            sanitize_github_repo("https://github.com/TheKryptoBandit/VeloNZB.git").as_deref(),
            Some("TheKryptoBandit/VeloNZB")
        );
        assert_eq!(
            sanitize_github_repo("TheKryptoBandit/VeloNZB").as_deref(),
            Some("TheKryptoBandit/VeloNZB")
        );
        assert!(sanitize_github_repo("bad/repo/extra").is_none());
        assert!(sanitize_github_repo("../evil").is_none());
    }
}
