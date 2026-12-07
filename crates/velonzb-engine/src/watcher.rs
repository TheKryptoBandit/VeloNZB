use std::path::{Path, PathBuf};
use velonzb_core::config::WatchedFolderConfig;

#[derive(Debug, Clone)]
pub struct DiscoveredNzb {
    pub path: PathBuf,
    pub filename: String,
    pub category: String,
    pub delete_after_import: bool,
}

/// Scans a watched folder (and optionally immediate category subfolders) for `.nzb` and `.nzb.gz` files.
pub fn scan_watched_folder(cfg: &WatchedFolderConfig) -> Vec<DiscoveredNzb> {
    if !cfg.enabled || !cfg.path.exists() {
        return Vec::new();
    }
    let mut found = Vec::new();
    scan_dir(
        &cfg.path,
        &cfg.category,
        cfg.subfolder_as_category,
        cfg.delete_after_import,
        0,
        &mut found,
    );
    found
}

fn scan_dir(
    dir: &Path,
    category: &str,
    subfolder_as_cat: bool,
    delete_after: bool,
    depth: usize,
    out: &mut Vec<DiscoveredNzb>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() && subfolder_as_cat && depth == 0 {
            if let Some(sub) = path.file_name().and_then(|n| n.to_str()) {
                if !sub.starts_with('.') {
                    scan_dir(&path, sub, false, delete_after, depth + 1, out);
                }
            }
        } else if path.is_file() {
            let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let lower = fname.to_lowercase();
            if lower.ends_with(".nzb") || lower.ends_with(".nzb.gz") {
                out.push(DiscoveredNzb {
                    path: path.clone(),
                    filename: fname.to_string(),
                    category: category.to_string(),
                    delete_after_import: delete_after,
                });
            }
        }
    }
}
