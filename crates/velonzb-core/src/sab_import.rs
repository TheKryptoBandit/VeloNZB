use crate::config::{AppConfig, CategoryConfig, ServerConfig};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SabImportOptions {
    #[serde(default = "default_true")]
    pub import_servers: bool,
    #[serde(default = "default_true")]
    pub import_categories: bool,
    #[serde(default)]
    pub import_api_keys: bool,
    #[serde(default)]
    pub import_paths: bool,
    #[serde(default = "default_true")]
    pub import_misc_tuning: bool,
    #[serde(default)]
    pub replace_existing: bool,
}

fn default_true() -> bool {
    true
}

impl Default for SabImportOptions {
    fn default() -> Self {
        Self {
            import_servers: true,
            import_categories: true,
            import_api_keys: false,
            import_paths: false,
            import_misc_tuning: true,
            replace_existing: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SabImportReport {
    pub servers_imported: usize,
    pub categories_imported: usize,
    pub api_keys_imported: bool,
    pub paths_imported: bool,
    pub notes: Vec<String>,
}

/// Parses SABnzbd's ConfigObj-style `sabnzbd.ini` (`[section]` and `[[subsection]]`)
/// and merges servers, categories, tuning, optional API keys, and paths into `target`.
pub fn import_sabnzbd_ini(
    ini: &str,
    target: &mut AppConfig,
    opts: &SabImportOptions,
) -> SabImportReport {
    let mut section = String::new();
    let mut subsection = String::new();

    let mut misc: HashMap<String, String> = HashMap::new();
    let mut servers_map: Vec<(String, HashMap<String, String>)> = Vec::new();
    let mut cats_map: Vec<(String, HashMap<String, String>)> = Vec::new();

    for raw_line in ini.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with("[[[") && line.ends_with("]]]") {
            continue;
        }
        if line.starts_with("[[") && line.ends_with("]]") {
            subsection = line[2..line.len() - 2].trim().trim_matches('"').to_string();
            match section.as_str() {
                "servers" => servers_map.push((subsection.clone(), HashMap::new())),
                "categories" => cats_map.push((subsection.clone(), HashMap::new())),
                _ => {}
            }
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_lowercase();
            subsection.clear();
            continue;
        }

        let Some((k_raw, v_raw)) = line.split_once('=') else {
            continue;
        };
        let key = k_raw.trim().to_lowercase();
        let val = unquote_ini(v_raw.trim());

        match section.as_str() {
            "misc" => {
                misc.insert(key, val);
            }
            "servers" if !subsection.is_empty() => {
                if let Some((_, map)) = servers_map.last_mut() {
                    map.insert(key, val);
                }
            }
            "categories" if !subsection.is_empty() => {
                if let Some((_, map)) = cats_map.last_mut() {
                    map.insert(key, val);
                }
            }
            _ => {}
        }
    }

    let mut report = SabImportReport {
        servers_imported: 0,
        categories_imported: 0,
        api_keys_imported: false,
        paths_imported: false,
        notes: Vec::new(),
    };

    if opts.import_servers && !servers_map.is_empty() {
        if opts.replace_existing {
            target.servers.clear();
        }
        for (sub_name, m) in servers_map {
            let host = m.get("host").cloned().unwrap_or_default();
            if host.trim().is_empty() {
                continue;
            }
            let display = m
                .get("displayname")
                .or_else(|| m.get("name"))
                .filter(|s| !s.is_empty())
                .cloned()
                .unwrap_or(sub_name);
            let port = m
                .get("port")
                .and_then(|s| s.parse::<u16>().ok())
                .unwrap_or(563);
            let tls = parse_ini_bool(m.get("ssl"), port == 563 || port == 443);
            let verify_tls = m
                .get("ssl_verify")
                .and_then(|s| s.parse::<i32>().ok())
                .map(|v| v > 0)
                .unwrap_or(true);
            let connections = m
                .get("connections")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(10)
                .clamp(1, 200);
            let priority = m
                .get("priority")
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(0);
            let optional = parse_ini_bool(m.get("optional"), false);
            let backup = parse_ini_bool(m.get("required"), false) == false
                && (optional || priority >= 50 || parse_ini_bool(m.get("fillserver"), false));
            let retention_days = m
                .get("retention")
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(0);
            let timeout_secs = m
                .get("timeout")
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(30)
                .clamp(5, 300);
            let enabled = parse_ini_bool(m.get("enable"), true);
            let username = m.get("username").cloned().unwrap_or_default();
            let password = m.get("password").cloned().unwrap_or_default();
            let notes = m.get("notes").cloned().unwrap_or_default();

            let cfg = ServerConfig {
                id: uuid::Uuid::new_v4().to_string(),
                name: display.clone(),
                host: host.clone(),
                port,
                username: username.clone(),
                password,
                tls,
                verify_tls,
                connections,
                priority,
                backup,
                optional,
                retention_days,
                pipeline_depth: target.engine.default_pipeline_depth.clamp(1, 16),
                timeout_secs,
                enabled,
                quota_gb_monthly: 0,
                notes,
            };

            if let Some(existing) = target
                .servers
                .iter_mut()
                .find(|s| s.host.eq_ignore_ascii_case(&host) && s.username == username && s.port == port)
            {
                let keep_id = existing.id.clone();
                *existing = cfg;
                existing.id = keep_id;
                report.notes.push(format!("Updated existing server '{display}'"));
            } else {
                target.servers.push(cfg);
            }
            report.servers_imported += 1;
        }
    }

    if opts.import_categories && !cats_map.is_empty() {
        if opts.replace_existing {
            target.categories.retain(|c| c.name == "default");
        }
        for (sub_name, m) in cats_map {
            let raw_name = m
                .get("name")
                .filter(|s| !s.is_empty())
                .cloned()
                .unwrap_or(sub_name);
            let name = if raw_name == "*" {
                "default".to_string()
            } else {
                raw_name
            };
            let dir = m.get("dir").cloned().unwrap_or_default();
            let priority = m
                .get("priority")
                .and_then(|s| s.parse::<i32>().ok())
                .map(|p| if p == -100 { 0 } else { p })
                .unwrap_or(0);
            let pp_option = m
                .get("pp")
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(3)
                .clamp(0, 3);
            let script = m
                .get("script")
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("Default") && !s.eq_ignore_ascii_case("None"))
                .cloned();
            let order = m
                .get("order")
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(target.categories.len() as i32);

            let cat = CategoryConfig {
                name: name.clone(),
                dir,
                priority,
                pp_option,
                script,
                tags: Vec::new(),
                direct_unpack: None,
                bandwidth_limit_kbps: None,
                order,
            };
            if let Some(existing) = target
                .categories
                .iter_mut()
                .find(|c| c.name.eq_ignore_ascii_case(&name))
            {
                *existing = cat;
            } else {
                target.categories.push(cat);
            }
            report.categories_imported += 1;
        }
        target.categories.sort_by_key(|c| c.order);
    }

    if opts.import_api_keys {
        if let Some(ak) = misc.get("api_key").filter(|s| s.len() >= 8) {
            target.http.api_key = ak.clone();
            report.api_keys_imported = true;
        }
        if let Some(nk) = misc.get("nzb_key").filter(|s| s.len() >= 8) {
            target.http.nzb_key = nk.clone();
            report.api_keys_imported = true;
        }
        if report.api_keys_imported {
            report
                .notes
                .push("Imported SABnzbd API keys — existing *arr apps will connect with zero key changes".into());
        }
    }

    if opts.import_paths {
        let mut any = false;
        if let Some(v) = misc.get("complete_dir").filter(|s| !s.is_empty()) {
            target.paths.complete_dir = PathBuf::from(v);
            any = true;
        }
        if let Some(v) = misc.get("download_dir").filter(|s| !s.is_empty()) {
            target.paths.incomplete_dir = PathBuf::from(v);
            any = true;
        }
        if let Some(v) = misc.get("script_dir").filter(|s| !s.is_empty()) {
            target.paths.scripts_dir = PathBuf::from(v);
            any = true;
        }
        if let Some(v) = misc.get("dirscan_dir").filter(|s| !s.is_empty()) {
            target.paths.watched_dir = PathBuf::from(v);
            any = true;
        }
        if let Some(v) = misc.get("nzb_backup_dir").filter(|s| !s.is_empty()) {
            target.paths.nzb_backup_dir = PathBuf::from(v);
            any = true;
        }
        report.paths_imported = any;
    }

    if opts.import_misc_tuning {
        if let Some(bw) = misc.get("bandwidth_max").filter(|s| !s.is_empty()) {
            if let Some(kbps) = parse_sab_size_kb(bw) {
                target.engine.max_speed_kbps = kbps;
                report.notes.push(format!("Imported bandwidth_max: {kbps} KB/s"));
            }
        }
        if let Some(perc) = misc.get("bandwidth_perc").and_then(|s| s.parse::<u8>().ok()) {
            if perc > 0 {
                target.engine.speed_limit_percent = perc.clamp(1, 100);
            }
        }
        if let Some(cache) = misc.get("cache_limit").filter(|s| !s.is_empty()) {
            if let Some(kbps) = parse_sab_size_kb(cache) {
                let mb = (kbps / 1024).clamp(0, 4096) as usize;
                target.engine.article_cache_mb = mb;
                report.notes.push(format!("Imported article_cache_mb: {mb} MiB"));
            }
        }
        if misc.contains_key("direct_unpack") {
            target.engine.direct_unpack = parse_ini_bool(misc.get("direct_unpack"), true);
        }
        if misc.contains_key("pre_check") {
            target.engine.check_before_download = parse_ini_bool(misc.get("pre_check"), false);
        }
        if misc.contains_key("deobfuscate_final_filenames") {
            target.engine.deobfuscate_filenames =
                parse_ini_bool(misc.get("deobfuscate_final_filenames"), true);
        }
        if let Some(pf) = misc.get("password_file").filter(|s| !s.is_empty()) {
            target.engine.passwords_file = Some(PathBuf::from(pf));
        }
        if let Some(exts) = misc.get("unwanted_extensions").filter(|s| !s.is_empty()) {
            let list: Vec<String> = exts
                .split(',')
                .map(|s| s.trim().trim_matches('"').to_lowercase())
                .filter(|s| !s.is_empty())
                .collect();
            if !list.is_empty() {
                target.engine.unwanted_extensions = list;
            }
        }
    }

    report
}

fn unquote_ini(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        trimmed[1..trimmed.len() - 1].to_string()
    } else {
        trimmed.to_string()
    }
}

fn parse_ini_bool(v: Option<&String>, default: bool) -> bool {
    match v.map(|s| s.trim().to_lowercase()).as_deref() {
        Some("1" | "true" | "yes" | "on") => true,
        Some("0" | "false" | "no" | "off") => false,
        _ => default,
    }
}

fn parse_sab_size_kb(raw: &str) -> Option<u64> {
    let up = raw.trim().to_uppercase();
    if let Some(n) = up.strip_suffix('G') {
        return n.trim().parse::<f64>().ok().map(|v| (v * 1024.0 * 1024.0) as u64);
    }
    if let Some(n) = up.strip_suffix('M') {
        return n.trim().parse::<f64>().ok().map(|v| (v * 1024.0) as u64);
    }
    if let Some(n) = up.strip_suffix('K') {
        return n.trim().parse::<f64>().ok().map(|v| v as u64);
    }
    up.parse::<u64>().ok().map(|b| if b > 1_000_000 { b / 1024 } else { b })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_sabnzbd_ini_servers_categories_and_keys() {
        let ini = r#"
[misc]
api_key = abcdef0123456789abcdef0123456789
nzb_key = 99998888777766665555444433332222
bandwidth_max = 80M
cache_limit = 512M
direct_unpack = 1
pre_check = 1
unwanted_extensions = exe, bat, scr

[servers]
[[news.eweka.nl]]
name = news.eweka.nl
displayname = Eweka Primary
host = news.eweka.nl
port = 563
username = alice
password = "s3cr3t=value"
connections = 50
ssl = 1
ssl_verify = 2
enable = 1
priority = 0
retention = 5500

[[block.farm]]
displayname = UsenetFarm Block
host = news.usenet.farm
port = 563
username = bob
password = pass
connections = 10
ssl = 1
optional = 1
priority = 80

[categories]
[[sonarr]]
name = sonarr
order = 1
pp = 3
script = Default
dir = tv/sonarr
priority = 1
"#;
        let mut cfg = AppConfig::default();
        let rep = import_sabnzbd_ini(
            ini,
            &mut cfg,
            &SabImportOptions {
                import_api_keys: true,
                ..Default::default()
            },
        );
        assert_eq!(rep.servers_imported, 2);
        assert_eq!(rep.categories_imported, 1);
        assert!(rep.api_keys_imported);
        assert_eq!(cfg.http.api_key, "abcdef0123456789abcdef0123456789");
        assert_eq!(cfg.engine.max_speed_kbps, 80 * 1024);
        assert_eq!(cfg.engine.article_cache_mb, 512);
        assert!(cfg.engine.check_before_download);
        assert_eq!(cfg.servers[0].password, "s3cr3t=value");
        assert!(!cfg.servers[0].backup);
        assert!(cfg.servers[1].backup);
        assert!(cfg.categories.iter().any(|c| c.name == "sonarr" && c.dir == "tv/sonarr"));
    }
}
