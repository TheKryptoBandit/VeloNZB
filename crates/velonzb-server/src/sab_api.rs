use axum::body::Body;
use axum::extract::{FromRequest, Multipart, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Json, Response};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use subtle::ConstantTimeEq;
use velonzb_core::config::CategoryConfig;
use velonzb_core::models::{AddNzbOptions, JobStatus};
use velonzb_engine::DownloadManager;

/// Drop-in SABnzbd API handler for GET `/api` and `/sabnzbd/api`.
/// Compatible with Sonarr, Radarr, Lidarr, Readarr, Prowlarr, Whisparr, NZB360, LunaSea, Homepage, SABconnect++.
pub async fn sab_get(
    State(mgr): State<Arc<DownloadManager>>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let cb = params.get("callback").cloned();
    let (status, val) = dispatch_sab(mgr, headers, params, None).await;
    format_sab_response(status, val, cb.as_deref())
}

/// Drop-in SABnzbd API handler for POST `/api` and `/sabnzbd/api`.
/// Accepts BOTH `multipart/form-data` (standard `addfile`) and `application/x-www-form-urlencoded` (used by *arr/extensions).
pub async fn sab_post(
    State(mgr): State<Arc<DownloadManager>>,
    Query(mut params): Query<HashMap<String, String>>,
    req: Request,
) -> Response {
    let headers = req.headers().clone();
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();

    let mut uploaded: Option<(String, Vec<u8>)> = None;

    if content_type.starts_with("multipart/form-data") {
        if let Ok(mut multipart) = Multipart::from_request(req, &()).await {
            while let Ok(Some(field)) = multipart.next_field().await {
                let field_name = field.name().unwrap_or_default().to_string();
                let file_name = field.file_name().map(|s| s.to_string());
                let is_addfile = params
                    .get("mode")
                    .map(|m| m.eq_ignore_ascii_case("addfile"))
                    .unwrap_or(false);
                if file_name.is_some()
                    || field_name == "nzbfile"
                    || (field_name == "name" && is_addfile)
                {
                    if let Ok(bytes) = field.bytes().await {
                        if !bytes.is_empty() {
                            let fname = file_name.unwrap_or_else(|| "upload.nzb".to_string());
                            uploaded = Some((fname, bytes.to_vec()));
                        }
                    }
                } else if let Ok(text) = field.text().await {
                    if !field_name.is_empty() {
                        params.insert(field_name, text);
                    }
                }
            }
        }
    } else if content_type.starts_with("application/x-www-form-urlencoded") {
        if let Ok(body_bytes) = axum::body::to_bytes(req.into_body(), 100 * 1024 * 1024).await {
            if let Ok(form_pairs) =
                serde_json::from_slice::<HashMap<String, String>>(&body_bytes)
            {
                params.extend(form_pairs);
            } else {
                for (k, v) in parse_form_urlencoded(&body_bytes) {
                    params.insert(k, v);
                }
            }
            if params
                .get("mode")
                .map(|m| m.eq_ignore_ascii_case("addfile"))
                .unwrap_or(false)
            {
                if let Some(raw_nzb) = params.get("nzbfile").or_else(|| params.get("name")) {
                    if raw_nzb.contains("<nzb") {
                        let fname = params
                            .get("nzbname")
                            .cloned()
                            .unwrap_or_else(|| "upload.nzb".into());
                        uploaded = Some((fname, raw_nzb.as_bytes().to_vec()));
                    }
                }
            }
        }
    } else if content_type.contains("xml") || content_type.contains("nzb") {
        if let Ok(body_bytes) = axum::body::to_bytes(req.into_body(), 100 * 1024 * 1024).await {
            if !body_bytes.is_empty() {
                let fname = params
                    .get("nzbname")
                    .cloned()
                    .unwrap_or_else(|| "upload.nzb".into());
                uploaded = Some((fname, body_bytes.to_vec()));
            }
        }
    }

    let cb = params.get("callback").cloned();
    let (status, val) = dispatch_sab(mgr, headers, params, uploaded).await;
    format_sab_response(status, val, cb.as_deref())
}

fn format_sab_response(status: StatusCode, val: Value, callback: Option<&str>) -> Response {
    if let Some(cb) = callback {
        let safe = !cb.is_empty()
            && cb.len() <= 64
            && cb
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$' | b'.'));
        if safe {
            let body = format!("{cb}({});", serde_json::to_string(&val).unwrap_or_else(|_| "{}".into()));
            let mut resp = Response::new(Body::from(body));
            *resp.status_mut() = status;
            resp.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/javascript; charset=utf-8"),
            );
            return resp;
        }
    }
    (status, Json(val)).into_response()
}

fn parse_form_urlencoded(bytes: &[u8]) -> Vec<(String, String)> {
    let s = String::from_utf8_lossy(bytes);
    let mut out = Vec::new();
    for pair in s.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        out.push((percent_decode_plus(k), percent_decode_plus(v)));
    }
    out
}

fn percent_decode_plus(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < b.len() => {
                if let (Some(hi), Some(lo)) = (hex_nibble(b[i + 1]), hex_nibble(b[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

async fn dispatch_sab(
    mgr: Arc<DownloadManager>,
    headers: HeaderMap,
    params: HashMap<String, String>,
    uploaded: Option<(String, Vec<u8>)>,
) -> (StatusCode, Value) {
    let cfg = mgr.config_snapshot();
    let mode = params
        .get("mode")
        .map(|s| s.to_lowercase())
        .unwrap_or_default();

    // Unauthenticated discovery modes per SABnzbd spec
    if mode == "version" {
        return ok(json!({ "version": cfg.http.sab_compat_version }));
    }
    if mode == "auth" {
        return ok(json!({ "auth": "apikey" }));
    }
    if mode == "translate" {
        return ok(json!({ "value": params.get("value").cloned().unwrap_or_default() }));
    }

    // Validate API key (accept full api_key, or nzb_key for add* endpoints)
    let provided_key = params
        .get("apikey")
        .map(|s| s.as_str())
        .or_else(|| headers.get("x-api-key").and_then(|v| v.to_str().ok()))
        .unwrap_or("");

    let is_add_mode = matches!(mode.as_str(), "addfile" | "addurl" | "addlocalfile");
    let valid_full = ct_eq(provided_key, &cfg.http.api_key);
    let valid_nzb = is_add_mode && ct_eq(provided_key, &cfg.http.nzb_key);

    if !valid_full && !valid_nzb {
        return ok(json!({ "status": false, "error": "API Key Incorrect" }));
    }

    match mode.as_str() {
        "get_cats" => {
            let mut cats = vec!["*".to_string()];
            for c in &cfg.categories {
                if !cats.iter().any(|x| x.eq_ignore_ascii_case(&c.name)) {
                    cats.push(c.name.clone());
                }
            }
            ok(json!({ "categories": cats }))
        }
        "get_scripts" => {
            let mut scripts = vec!["Default".to_string(), "None".to_string()];
            scripts.extend(mgr.list_scripts());
            ok(json!({ "scripts": scripts }))
        }
        "get_config" => {
            let mut cats = vec![json!({
                "name": "*",
                "order": 0,
                "pp": "3",
                "script": "Default",
                "dir": "",
                "newzbin": "",
                "priority": 0
            })];
            for (i, c) in cfg.categories.iter().enumerate() {
                cats.push(json!({
                    "name": c.name,
                    "order": i + 1,
                    "pp": c.pp_option.to_string(),
                    "script": c.script.clone().unwrap_or_else(|| "Default".into()),
                    "dir": c.dir,
                    "newzbin": "",
                    "priority": c.priority
                }));
            }
            let servers: Vec<Value> = cfg
                .servers
                .iter()
                .map(|s| {
                    json!({
                        "name": s.name,
                        "displayname": s.name,
                        "host": s.host,
                        "port": s.port,
                        "timeout": s.timeout_secs,
                        "username": s.username,
                        "connections": s.connections,
                        "ssl": if s.tls { 1 } else { 0 },
                        "ssl_verify": if s.verify_tls { 2 } else { 0 },
                        "enable": if s.enabled { 1 } else { 0 },
                        "required": 0,
                        "optional": if s.optional || s.backup { 1 } else { 0 },
                        "retention": s.retention_days,
                        "priority": s.priority,
                        "notes": s.notes
                    })
                })
                .collect();

            let action_code = match cfg.engine.unwanted_extension_action {
                velonzb_core::config::UnwantedExtensionAction::Ignore => 0,
                velonzb_core::config::UnwantedExtensionAction::Pause => 1,
                velonzb_core::config::UnwantedExtensionAction::Fail => 2,
                velonzb_core::config::UnwantedExtensionAction::DeleteFiles => 3,
            };

            let misc = json!({
                "complete_dir": cfg.paths.complete_dir.to_string_lossy(),
                "download_dir": cfg.paths.incomplete_dir.to_string_lossy(),
                "script_dir": cfg.paths.scripts_dir.to_string_lossy(),
                "nzb_backup_dir": cfg.paths.nzb_backup_dir.to_string_lossy(),
                "dirscan_dir": cfg.paths.watched_dir.to_string_lossy(),
                "bandwidth_max": if cfg.engine.max_speed_kbps == 0 {
                    "".to_string()
                } else {
                    format!("{}K", cfg.engine.max_speed_kbps)
                },
                "bandwidth_perc": cfg.engine.speed_limit_percent,
                "cache_limit": format!("{}M", cfg.engine.article_cache_mb),
                "direct_unpack": cfg.engine.direct_unpack,
                "pre_check": cfg.engine.check_before_download,
                "history_retention": format!("{}d", cfg.engine.history_retention_days),
                "enable_tv_sorting": cfg.sorters.iter().any(|s| s.enabled && s.kind == velonzb_core::sorter::SorterKind::Tv),
                "enable_movie_sorting": cfg.sorters.iter().any(|s| s.enabled && s.kind == velonzb_core::sorter::SorterKind::Movie),
                "enable_date_sorting": cfg.sorters.iter().any(|s| s.enabled && s.kind == velonzb_core::sorter::SorterKind::Date),
                "enable_meta": true,
                "safe_postproc": true,
                "pause_on_post_processing": false,
                "deobfuscate_final_filenames": cfg.engine.deobfuscate_filenames,
                "unwanted_extensions": cfg.engine.unwanted_extensions,
                "action_on_unwanted_extensions": action_code,
                "port": cfg.http.port.to_string(),
                "host": cfg.http.host,
                "api_key": cfg.http.api_key,
                "nzb_key": cfg.http.nzb_key,
                "url_base": cfg.http.base_path,
            });

            let full = match params.get("section").map(|s| s.to_lowercase()).as_deref() {
                Some("misc") => json!({ "misc": misc }),
                Some("categories") => json!({ "categories": cats }),
                Some("servers") => json!({ "servers": servers }),
                _ => json!({
                    "misc": misc,
                    "categories": cats,
                    "servers": servers,
                    "sorters": cfg.sorters.iter().map(|s| json!({
                        "name": s.name,
                        "order": s.order,
                        "sort_string": s.template,
                        "sort_cats": s.categories,
                        "is_active": s.enabled,
                        "min_size": s.min_size_mb
                    })).collect::<Vec<_>>(),
                }),
            };
            ok(json!({ "config": full }))
        }
        "set_config" => handle_set_config(&mgr, &params),
        "del_config" => {
            let section = params
                .get("section")
                .map(|s| s.to_lowercase())
                .unwrap_or_default();
            let kw = params.get("keyword").map(|s| s.as_str()).unwrap_or("");
            if section == "categories" && !kw.is_empty() && !kw.eq_ignore_ascii_case("default") {
                let _ = mgr.update_config(|c| {
                    c.categories.retain(|cat| !cat.name.eq_ignore_ascii_case(kw));
                    Ok(())
                });
            }
            ok(json!({ "status": true }))
        }
        "queue" => handle_queue_mode(&mgr, &cfg.http.sab_compat_version, &params),
        "qstatus" => handle_qstatus_mode(&mgr),
        "history" => handle_history_mode(&mgr, &cfg.http.sab_compat_version, &params),
        "addfile" => {
            let Some((fname, bytes)) = uploaded else {
                return ok(json!({ "status": false, "error": "Missing NZB file upload" }));
            };
            let opts = add_opts_from_params(&params);
            match mgr.add_nzb_bytes(&bytes, &fname, opts).await {
                Ok(job) => ok(json!({ "status": true, "nzo_ids": [job.nzo_id] })),
                Err(e) => ok(json!({ "status": false, "error": e.to_string() })),
            }
        }
        "addurl" => {
            let Some(url) = params.get("name").cloned().filter(|s| !s.is_empty()) else {
                return ok(json!({ "status": false, "error": "Missing 'name' URL parameter" }));
            };
            let opts = add_opts_from_params(&params);
            match mgr.add_nzb_url(&url, opts).await {
                Ok(job) => ok(json!({ "status": true, "nzo_ids": [job.nzo_id] })),
                Err(e) => ok(json!({ "status": false, "error": e.to_string() })),
            }
        }
        "addlocalfile" => {
            let Some(path_s) = params.get("name").cloned().filter(|s| !s.is_empty()) else {
                return ok(json!({ "status": false, "error": "Missing 'name' file path" }));
            };
            let path = std::path::PathBuf::from(&path_s);
            let fname = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("local.nzb")
                .to_string();
            match std::fs::read(&path) {
                Ok(bytes) => {
                    let opts = add_opts_from_params(&params);
                    match mgr.add_nzb_bytes(&bytes, &fname, opts).await {
                        Ok(job) => ok(json!({ "status": true, "nzo_ids": [job.nzo_id] })),
                        Err(e) => ok(json!({ "status": false, "error": e.to_string() })),
                    }
                }
                Err(e) => ok(json!({ "status": false, "error": format!("Cannot read file: {e}") })),
            }
        }
        "pause" => {
            mgr.set_paused(true);
            ok(json!({ "status": true }))
        }
        "resume" => {
            mgr.set_paused(false);
            ok(json!({ "status": true }))
        }
        "pause_pp" => {
            mgr.set_postproc_paused(true);
            ok(json!({ "status": true }))
        }
        "resume_pp" => {
            mgr.set_postproc_paused(false);
            ok(json!({ "status": true }))
        }
        "switch" => {
            let id = params.get("value").map(|s| s.as_str()).unwrap_or("");
            let pos = params
                .get("value2")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            let _ = mgr.move_job_to_index(id, pos);
            ok(json!({ "result": { "position": pos, "priority": 0 } }))
        }
        "config" => {
            let name = params
                .get("name")
                .map(|s| s.to_lowercase())
                .unwrap_or_default();
            match name.as_str() {
                "speedlimit" => {
                    let raw = params.get("value").map(|s| s.trim()).unwrap_or("100");
                    if let Err(e) = apply_sab_speedlimit(&mgr, raw) {
                        return ok(json!({ "status": false, "error": e }));
                    }
                }
                "set_pause" => {
                    let mins = params
                        .get("value")
                        .and_then(|s| s.trim().parse::<u64>().ok())
                        .unwrap_or(0);
                    mgr.pause_for_minutes(mins);
                }
                _ => {}
            }
            ok(json!({ "status": true }))
        }
        "retry" => {
            let id = params.get("value").map(|s| s.as_str()).unwrap_or("");
            let pw = params.get("password").cloned().filter(|s| !s.is_empty());
            match mgr.retry_history(id, pw).await {
                Ok(job) => ok(json!({ "status": true, "nzo_ids": [job.nzo_id] })),
                Err(e) => ok(json!({ "status": false, "error": e.to_string() })),
            }
        }
        "retry_all" => {
            let count = mgr.retry_all_failed().await;
            ok(json!({ "status": true, "retried": count }))
        }
        "get_files" => {
            let id = params.get("value").map(|s| s.as_str()).unwrap_or("");
            match mgr.list_job_files(id) {
                Ok(files) => {
                    let out: Vec<Value> = files
                        .into_iter()
                        .map(|f| {
                            let mb = f.total_bytes as f64 / (1024.0 * 1024.0);
                            let left = f.total_bytes.saturating_sub(f.downloaded_bytes) as f64
                                / (1024.0 * 1024.0);
                            json!({
                                "id": f.id.to_string(),
                                "nzf_id": format!("SABnzbd_nzf_{}", f.id),
                                "status": if f.completed { "finished" } else if f.paused { "paused" } else if f.held { "queued" } else { "active" },
                                "filename": f.filename,
                                "age": "0d",
                                "bytes": f.total_bytes.to_string(),
                                "mb": format!("{mb:.2}"),
                                "mbleft": format!("{left:.2}"),
                                "set": f.kind.as_str()
                            })
                        })
                        .collect();
                    ok(json!({ "files": out }))
                }
                Err(e) => ok(json!({ "status": false, "error": e.to_string() })),
            }
        }
        "warnings" => {
            if params
                .get("name")
                .map(|s| s.eq_ignore_ascii_case("clear"))
                .unwrap_or(false)
            {
                mgr.telemetry().clear_warnings();
                return ok(json!({ "status": true }));
            }
            let warns: Vec<Value> = mgr
                .telemetry()
                .recent_warnings()
                .into_iter()
                .map(|(ts, text)| {
                    json!({
                        "time": ts.timestamp(),
                        "type": "WARNING",
                        "text": text,
                        "origin": "VeloNZB"
                    })
                })
                .collect();
            ok(json!({ "warnings": warns }))
        }
        "server_stats" => {
            let (day, week, month, total) = mgr.history_totals();
            let ext = mgr.server_usage_extended();
            let mut servers_map = serde_json::Map::new();
            for s in mgr.server_stats() {
                let (sd, sw, sm, st) = ext
                    .get(&s.id)
                    .copied()
                    .unwrap_or((s.bytes_today, s.bytes_today, s.bytes_month, s.bytes_month));
                servers_map.insert(
                    s.name.clone(),
                    json!({
                        "total": st.max(s.bytes_month),
                        "month": sm.max(s.bytes_month),
                        "week": sw.max(s.bytes_today),
                        "day": sd.max(s.bytes_today),
                        "articles_tried": s.articles_ok + s.articles_missing + s.articles_failed,
                        "articles_success": s.articles_ok
                    }),
                );
            }
            ok(json!({
                "total": total,
                "month": month,
                "week": week,
                "day": day,
                "servers": servers_map
            }))
        }
        "fullstatus" | "status" => {
            let snap = mgr.telemetry().latest();
            let (day, week, month, total) = mgr.history_totals();
            let (inc_free, inc_tot, cmp_free, cmp_tot, load_cpu, mem_rss, speed_bps, cache_used) =
                snap.as_ref()
                    .map(|s| {
                        (
                            s.incomplete_free_bytes,
                            s.incomplete_total_bytes,
                            s.complete_free_bytes,
                            s.complete_total_bytes,
                            s.cpu_percent,
                            s.memory_rss_bytes,
                            s.speed_bps,
                            s.cache_used_bytes,
                        )
                    })
                    .unwrap_or((0, 0, 0, 0, 0.0, 0, 0, 0));

            let servers: Vec<Value> = mgr
                .server_stats()
                .into_iter()
                .map(|s| {
                    json!({
                        "servername": s.name,
                        "serveractive": s.enabled && !s.circuit_open,
                        "servertotalconn": s.max_connections,
                        "serveractiveconn": s.active_connections,
                        "serveroptional": s.backup,
                        "serverpriority": s.priority,
                        "serverbps": s.current_bps,
                        "serverlatency_ms": s.ewma_latency_ms,
                        "serverssl": s.tls,
                        "servererror": s.last_error.unwrap_or_default()
                    })
                })
                .collect();

            ok(json!({
                "status": {
                    "version": cfg.http.sab_compat_version,
                    "velonzb_version": env!("CARGO_PKG_VERSION"),
                    "uptime": format!("{}s", mgr.uptime_secs()),
                    "paused": mgr.is_paused(),
                    "paused_all": mgr.is_paused(),
                    "pause_int": format_pause_int(mgr.pause_remaining_secs()),
                    "speed": format_sab_speed(speed_bps),
                    "kbpersec": format!("{:.2}", speed_bps as f64 / 1024.0),
                    "diskspace1": format!("{:.2}", inc_free as f64 / GB),
                    "diskspace2": format!("{:.2}", cmp_free as f64 / GB),
                    "diskspacetotal1": format!("{:.2}", inc_tot as f64 / GB),
                    "diskspacetotal2": format!("{:.2}", cmp_tot as f64 / GB),
                    "loadavg": format!("{load_cpu:.1}%"),
                    "mem": format_human_bytes(mem_rss),
                    "cache_size": format_human_bytes(cache_used),
                    "have_warnings": mgr.telemetry().recent_warnings().len().to_string(),
                    "complete_dir": cfg.paths.complete_dir.to_string_lossy(),
                    "download_dir": cfg.paths.incomplete_dir.to_string_lossy(),
                    "day_size": format_human_bytes(day),
                    "week_size": format_human_bytes(week),
                    "month_size": format_human_bytes(month),
                    "total_size": format_human_bytes(total),
                    "servers": servers,
                    "warnings": []
                }
            }))
        }
        "restart" => {
            mgr.reload_runtime();
            ok(json!({ "status": true }))
        }
        "shutdown" => {
            let m = Arc::clone(&mgr);
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                m.shutdown().await;
                std::process::exit(0);
            });
            ok(json!({ "status": true }))
        }
        _ => ok(json!({ "status": false, "error": format!("Unsupported mode '{mode}'") })),
    }
}

fn handle_set_config(
    mgr: &DownloadManager,
    params: &HashMap<String, String>,
) -> (StatusCode, Value) {
    let section = params
        .get("section")
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    let keyword = params.get("keyword").map(|s| s.as_str()).unwrap_or("");
    let value = params.get("value").map(|s| s.as_str()).unwrap_or("");

    match section.as_str() {
        "misc" => {
            let kw = keyword.to_lowercase();
            let res = mgr.update_config(|c| {
                match kw.as_str() {
                    "bandwidth_max" => {
                        let _ = parse_speed_to_kbps(value).map(|k| c.engine.max_speed_kbps = k);
                    }
                    "bandwidth_perc" => {
                        if let Ok(p) = value.parse::<u8>() {
                            c.engine.speed_limit_percent = p.clamp(1, 100);
                        }
                    }
                    "direct_unpack" => {
                        c.engine.direct_unpack = matches!(value, "1" | "true" | "True");
                    }
                    "pre_check" => {
                        c.engine.check_before_download = matches!(value, "1" | "true" | "True");
                    }
                    "complete_dir" if !value.trim().is_empty() => {
                        c.paths.complete_dir = std::path::PathBuf::from(value.trim());
                    }
                    "download_dir" if !value.trim().is_empty() => {
                        c.paths.incomplete_dir = std::path::PathBuf::from(value.trim());
                    }
                    "deobfuscate_final_filenames" => {
                        c.engine.deobfuscate_filenames = matches!(value, "1" | "true" | "True");
                    }
                    _ => {}
                }
                Ok(())
            });
            match res {
                Ok(_) => ok(json!({ "status": true, "config": { "misc": { keyword: value } } })),
                Err(e) => ok(json!({ "status": false, "error": e.to_string() })),
            }
        }
        "categories" if !keyword.trim().is_empty() => {
            let name = if keyword == "*" {
                "default".to_string()
            } else {
                keyword.trim().to_string()
            };
            let _ = mgr.update_config(|c| {
                let entry = if let Some(ex) = c
                    .categories
                    .iter_mut()
                    .find(|x| x.name.eq_ignore_ascii_case(&name))
                {
                    ex
                } else {
                    c.categories.push(CategoryConfig {
                        name: name.clone(),
                        dir: name.clone(),
                        order: c.categories.len() as i32,
                        ..Default::default()
                    });
                    c.categories.last_mut().unwrap()
                };
                if let Some(d) = params.get("dir") {
                    entry.dir = d.clone();
                }
                if let Some(p) = params.get("priority").and_then(|s| s.parse::<i32>().ok()) {
                    entry.priority = p;
                }
                if let Some(pp) = params.get("pp").and_then(|s| s.parse::<i32>().ok()) {
                    entry.pp_option = pp.clamp(0, 3);
                }
                if let Some(sc) = params.get("script") {
                    entry.script = if sc.is_empty() || sc == "None" || sc == "Default" {
                        None
                    } else {
                        Some(sc.clone())
                    };
                }
                Ok(())
            });
            ok(json!({ "status": true }))
        }
        _ => ok(json!({ "status": true })),
    }
}

fn handle_qstatus_mode(mgr: &DownloadManager) -> (StatusCode, Value) {
    let views = mgr.list_queue_views().unwrap_or_default();
    let snap = mgr.telemetry().latest();
    let speed_bps = snap.as_ref().map(|s| s.speed_bps).unwrap_or(0);
    let total_bytes: u64 = views.iter().map(|v| v.job.total_bytes).sum();
    let left_bytes: u64 = views
        .iter()
        .map(|v| {
            v.job
                .total_bytes
                .saturating_sub(v.job.par2_held_bytes)
                .saturating_sub(v.job.downloaded_bytes)
        })
        .sum();
    let jobs: Vec<Value> = views
        .iter()
        .map(|v| {
            let left = v
                .job
                .total_bytes
                .saturating_sub(v.job.par2_held_bytes)
                .saturating_sub(v.job.downloaded_bytes);
            json!({
                "id": v.job.nzo_id,
                "filename": v.job.name,
                "mb": (v.job.total_bytes as f64 / MB * 100.0).round() / 100.0,
                "mbleft": (left as f64 / MB * 100.0).round() / 100.0,
                "msgid": ""
            })
        })
        .collect();
    let eta = if speed_bps > 0 && left_bytes > 0 {
        left_bytes / speed_bps
    } else {
        0
    };
    ok(json!({
        "state": if mgr.is_paused() { "Paused" } else if views.iter().any(|v| v.job.status == JobStatus::Downloading) { "Downloading" } else { "IDLE" },
        "paused": mgr.is_paused(),
        "pause_int": format_pause_int(mgr.pause_remaining_secs()),
        "kbpersec": (speed_bps as f64 / 1024.0 * 100.0).round() / 100.0,
        "mb": (total_bytes as f64 / MB * 100.0).round() / 100.0,
        "mbleft": (left_bytes as f64 / MB * 100.0).round() / 100.0,
        "noofslots": views.len(),
        "timeleft": format_hms(eta),
        "diskspace1": ((snap.as_ref().map(|s| s.incomplete_free_bytes).unwrap_or(0) as f64 / GB) * 100.0).round() / 100.0,
        "diskspace2": ((snap.as_ref().map(|s| s.complete_free_bytes).unwrap_or(0) as f64 / GB) * 100.0).round() / 100.0,
        "have_warnings": mgr.telemetry().recent_warnings().len().to_string(),
        "jobs": jobs
    }))
}

fn handle_queue_mode(
    mgr: &DownloadManager,
    sab_version: &str,
    params: &HashMap<String, String>,
) -> (StatusCode, Value) {
    if let Some(sub) = params.get("name").map(|s| s.to_lowercase()) {
        let val = params.get("value").map(|s| s.as_str()).unwrap_or("");
        let val2 = params.get("value2").map(|s| s.as_str()).unwrap_or("");
        let del_files = params
            .get("del_files")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);

        match sub.as_str() {
            "pause" => {
                let ids: Vec<&str> = val.split(',').filter(|s| !s.is_empty()).collect();
                for id in &ids {
                    let _ = mgr.pause_job(id);
                }
                return ok(json!({ "status": true, "nzo_ids": ids }));
            }
            "resume" => {
                let ids: Vec<&str> = val.split(',').filter(|s| !s.is_empty()).collect();
                for id in &ids {
                    let _ = mgr.resume_job(id);
                }
                return ok(json!({ "status": true, "nzo_ids": ids }));
            }
            "delete" => {
                if val.eq_ignore_ascii_case("all") {
                    if let Ok(jobs) = mgr.list_queue_views() {
                        for j in jobs {
                            let _ = mgr.delete_job(&j.job.id, del_files);
                        }
                    }
                    return ok(json!({ "status": true, "nzo_ids": [] }));
                }
                let ids: Vec<&str> = val.split(',').filter(|s| !s.is_empty()).collect();
                for id in &ids {
                    let _ = mgr.delete_job(id, del_files);
                }
                return ok(json!({ "status": true, "nzo_ids": ids }));
            }
            "delete_nzf" => {
                for raw_fid in val2.split(',').filter(|s| !s.is_empty()) {
                    let numeric = raw_fid.trim_start_matches("SABnzbd_nzf_");
                    if let Ok(fid) = numeric.parse::<i64>() {
                        let _ = mgr.delete_job_file(val, fid);
                    }
                }
                return ok(json!({ "status": true }));
            }
            "sort" => {
                let field = params.get("sort").map(|s| s.as_str()).unwrap_or("name");
                let desc = params
                    .get("dir")
                    .map(|d| d.eq_ignore_ascii_case("desc"))
                    .unwrap_or(false);
                let _ = mgr.sort_queue(field, desc);
                return ok(json!({ "status": true }));
            }
            "purge" => {
                if let Ok(jobs) = mgr.list_queue_views() {
                    for j in jobs {
                        let _ = mgr.delete_job(&j.job.id, del_files);
                    }
                }
                return ok(json!({ "status": true }));
            }
            "priority" => {
                let p = val2.parse::<i32>().unwrap_or(0);
                let _ = mgr.mutate_job(val, |j| j.priority = p);
                return ok(json!({ "status": true, "priority": p, "position": 0 }));
            }
            "change_cat" => {
                let cat = val2.to_string();
                let _ = mgr.mutate_job(val, |j| j.category = cat.clone());
                return ok(json!({ "status": true }));
            }
            "change_script" => {
                let sc = if val2.is_empty() || val2 == "None" {
                    None
                } else {
                    Some(val2.to_string())
                };
                let _ = mgr.mutate_job(val, |j| j.script = sc.clone());
                return ok(json!({ "status": true }));
            }
            "change_opts" => {
                let pp = val2.parse::<i32>().unwrap_or(3);
                let _ = mgr.mutate_job(val, |j| j.pp_option = pp);
                return ok(json!({ "status": true }));
            }
            "rename" => {
                let name = val2.to_string();
                let pw = params.get("value3").cloned().filter(|s| !s.is_empty());
                let _ = mgr.mutate_job(val, |j| {
                    if !name.trim().is_empty() {
                        j.name = name.clone();
                    }
                    if let Some(ref p) = pw {
                        j.password = Some(p.clone());
                    }
                });
                return ok(json!({ "status": true }));
            }
            "change_complete_action" => {
                return ok(json!({ "status": true }));
            }
            _ => {}
        }
    }

    let start = params
        .get("start")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    let limit = params
        .get("limit")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    let cat_filter = params
        .get("cat")
        .or_else(|| params.get("category"))
        .map(|s| s.as_str());
    let search = params.get("search").map(|s| s.to_lowercase());
    let nzo_filter: Option<Vec<&str>> = params
        .get("nzo_ids")
        .filter(|s| !s.is_empty())
        .map(|s| s.split(',').collect());

    let mut views = mgr.list_queue_views().unwrap_or_default();
    if let Some(ref ids) = nzo_filter {
        views.retain(|v| ids.contains(&v.job.nzo_id.as_str()) || ids.contains(&v.job.id.as_str()));
    }
    if let Some(cat) = cat_filter {
        if !cat.is_empty() && cat != "*" {
            views.retain(|v| v.job.category.eq_ignore_ascii_case(cat));
        }
    }
    if let Some(ref q) = search {
        if !q.is_empty() {
            views.retain(|v| v.job.name.to_lowercase().contains(q));
        }
    }

    let total_slots = views.len();
    let total_bytes: u64 = views.iter().map(|v| v.job.total_bytes).sum();
    let left_bytes: u64 = views
        .iter()
        .map(|v| {
            v.job
                .total_bytes
                .saturating_sub(v.job.par2_held_bytes)
                .saturating_sub(v.job.downloaded_bytes)
        })
        .sum();

    let sliced: Vec<_> = if limit > 0 {
        views.into_iter().skip(start).take(limit).collect()
    } else {
        views.into_iter().skip(start).collect()
    };

    let snap = mgr.telemetry().latest();
    let speed_bps = snap.as_ref().map(|s| s.speed_bps).unwrap_or(0);
    let inc_free = snap.as_ref().map(|s| s.incomplete_free_bytes).unwrap_or(0);
    let inc_tot = snap.as_ref().map(|s| s.incomplete_total_bytes).unwrap_or(0);
    let cmp_free = snap.as_ref().map(|s| s.complete_free_bytes).unwrap_or(0);
    let cmp_tot = snap.as_ref().map(|s| s.complete_total_bytes).unwrap_or(0);
    let cache_used = snap.as_ref().map(|s| s.cache_used_bytes).unwrap_or(0);
    let cfg = mgr.config_snapshot();

    let slots: Vec<Value> = sliced
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let j = &v.job;
            let active_total = j.total_bytes.saturating_sub(j.par2_held_bytes);
            let left = active_total.saturating_sub(j.downloaded_bytes);
            json!({
                "status": j.status.as_sab_status(),
                "index": start + i,
                "password": j.password.clone().unwrap_or_default(),
                "avg_age": format!("{:.0}d", j.avg_age_days),
                "script": j.script.clone().unwrap_or_else(|| "None".into()),
                "direct_unpack": j.direct_unpack_status.clone().unwrap_or_default(),
                "mb": format!("{:.2}", j.total_bytes as f64 / MB),
                "mbleft": format!("{:.2}", left as f64 / MB),
                "mbmissing": format!("{:.2}", j.missing_bytes as f64 / MB),
                "size": format_human_bytes(j.total_bytes),
                "sizeleft": format_human_bytes(left),
                "filename": j.name,
                "labels": j.tags,
                "priority": sab_priority_label(j.priority),
                "cat": j.category,
                "timeleft": format_hms(v.eta_secs.unwrap_or(0)),
                "percentage": format!("{:.0}", v.progress_percent),
                "nzo_id": j.nzo_id,
                "unpackopts": j.pp_option.to_string(),
                "eta": v.eta_secs.map(format_hms).unwrap_or_else(|| "unknown".into())
            })
        })
        .collect();

    let status_label = if mgr.is_paused() {
        "Paused"
    } else if sliced.iter().any(|v| v.job.status == JobStatus::Downloading) {
        "Downloading"
    } else {
        "Idle"
    };

    let overall_eta = if speed_bps > 0 && left_bytes > 0 {
        left_bytes / speed_bps
    } else {
        0
    };

    ok(json!({
        "queue": {
            "status": status_label,
            "version": sab_version,
            "paused": mgr.is_paused(),
            "pause_int": format_pause_int(mgr.pause_remaining_secs()),
            "paused_all": mgr.is_paused(),
            "speedlimit": cfg.engine.speed_limit_percent.to_string(),
            "speedlimit_abs": if cfg.engine.max_speed_kbps == 0 {
                "".to_string()
            } else {
                (cfg.engine.max_speed_kbps * 1024).to_string()
            },
            "speed": format_sab_speed(speed_bps),
            "kbpersec": format!("{:.2}", speed_bps as f64 / 1024.0),
            "diskspace1": format!("{:.2}", inc_free as f64 / GB),
            "diskspace2": format!("{:.2}", cmp_free as f64 / GB),
            "diskspacetotal1": format!("{:.2}", inc_tot as f64 / GB),
            "diskspacetotal2": format!("{:.2}", cmp_tot as f64 / GB),
            "diskspace1_norm": format_human_bytes(inc_free),
            "diskspace2_norm": format_human_bytes(cmp_free),
            "have_quota": false,
            "quota": "0 ",
            "left_quota": "0 ",
            "mb": format!("{:.2}", total_bytes as f64 / MB),
            "mbleft": format!("{:.2}", left_bytes as f64 / MB),
            "size": format_human_bytes(total_bytes),
            "sizeleft": format_human_bytes(left_bytes),
            "noofslots": slots.len(),
            "noofslots_total": total_slots,
            "start": start,
            "limit": limit,
            "finish": 0,
            "finishaction": Value::Null,
            "timeleft": format_hms(overall_eta),
            "eta": if overall_eta > 0 { format_hms(overall_eta) } else { "unknown".into() },
            "have_warnings": mgr.telemetry().recent_warnings().len().to_string(),
            "cache_art": "0",
            "cache_size": format_human_bytes(cache_used),
            "categories": cfg.categories.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            "scripts": mgr.list_scripts(),
            "slots": slots
        }
    }))
}

fn handle_history_mode(
    mgr: &DownloadManager,
    sab_version: &str,
    params: &HashMap<String, String>,
) -> (StatusCode, Value) {
    if let Some(sub) = params.get("name").map(|s| s.to_lowercase()) {
        let val = params.get("value").map(|s| s.as_str()).unwrap_or("");
        let del_files = params
            .get("del_files")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        match sub.as_str() {
            "delete" => {
                if val.eq_ignore_ascii_case("all") {
                    let _ = mgr.purge_history_from_sab(false);
                } else if val.eq_ignore_ascii_case("failed") {
                    let _ = mgr.purge_history_from_sab(true);
                } else {
                    for id in val.split(',').filter(|s| !s.is_empty()) {
                        let _ = mgr.delete_history_from_sab(id, del_files);
                    }
                }
                return ok(json!({ "status": true }));
            }
            "mark_as_completed" => {
                for id in val.split(',').filter(|s| !s.is_empty()) {
                    let _ = mgr.mark_history_completed(id);
                }
                return ok(json!({ "status": true }));
            }
            _ => {}
        }
    }

    let start = params
        .get("start")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    let limit = params
        .get("limit")
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&l| l > 0)
        .unwrap_or(50);
    let cat = params
        .get("category")
        .or_else(|| params.get("cat"))
        .map(|s| s.as_str());
    let search = params.get("search").map(|s| s.as_str());
    let failed_only = params
        .get("failed_only")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let nzo_filter: Option<Vec<&str>> = params
        .get("nzo_ids")
        .filter(|s| !s.is_empty())
        .map(|s| s.split(',').collect());

    let (mut items, mut total_count) = mgr
        .list_history(start, limit, cat, search, failed_only, false)
        .unwrap_or_default();
    if let Some(ref ids) = nzo_filter {
        items.retain(|h| ids.contains(&h.nzo_id.as_str()) || ids.contains(&h.id.as_str()));
        total_count = items.len();
    }
    let (day, week, month, total_bytes) = mgr.history_totals();

    let slots: Vec<Value> = items
        .into_iter()
        .enumerate()
        .map(|(i, h)| {
            let pp_time = (h.verify_secs + h.repair_secs + h.unpack_secs + h.script_secs) as u64;
            let stage_log: Vec<Value> = h
                .stage_log
                .iter()
                .map(|s| json!({ "name": s.stage, "actions": [s.message] }))
                .collect();
            json!({
                "id": start + i,
                "nzo_id": h.nzo_id,
                "name": h.name,
                "nzb_name": h.nzb_filename,
                "category": h.category,
                "pp": "D",
                "script": h.script.unwrap_or_else(|| "None".into()),
                "script_line": h.script_exit_code.map(|c| format!("Exit code {c}")).unwrap_or_default(),
                "script_log": h.script_log.unwrap_or_default(),
                "status": h.status.as_sab_status(),
                "fail_message": h.error_message.unwrap_or_default(),
                "bytes": h.total_bytes,
                "size": format_human_bytes(h.total_bytes),
                "downloaded": h.downloaded_bytes,
                "storage": h.final_path.unwrap_or_default(),
                "path": "",
                "download_time": h.download_secs as u64,
                "postproc_time": pp_time,
                "completed": h.completed_at.timestamp(),
                "stage_log": stage_log,
                "action_line": "",
                "retry": h.status == JobStatus::Failed && h.nzb_backup_path.is_some(),
                "direct_unpacked": h.direct_unpacked,
            })
        })
        .collect();

    ok(json!({
        "history": {
            "noofslots": total_count,
            "ppslots": 0,
            "day_size": format_human_bytes(day),
            "week_size": format_human_bytes(week),
            "month_size": format_human_bytes(month),
            "total_size": format_human_bytes(total_bytes),
            "last_history_update": chrono::Utc::now().timestamp(),
            "version": sab_version,
            "slots": slots
        }
    }))
}

fn add_opts_from_params(params: &HashMap<String, String>) -> AddNzbOptions {
    AddNzbOptions {
        name: params.get("nzbname").cloned().filter(|s| !s.is_empty()),
        category: params.get("cat").cloned().filter(|s| !s.is_empty()),
        priority: params.get("priority").and_then(|s| s.parse().ok()),
        pp_option: params.get("pp").and_then(|s| s.parse().ok()),
        script: params.get("script").cloned().filter(|s| !s.is_empty()),
        password: params.get("password").cloned().filter(|s| !s.is_empty()),
        source: Some("sab_api".into()),
        ..Default::default()
    }
}

fn parse_speed_to_kbps(raw: &str) -> Option<u64> {
    let up = raw.trim().to_uppercase();
    if up.is_empty() || up == "0" {
        return Some(0);
    }
    if let Some(num) = up.strip_suffix('G') {
        return num.trim().parse::<f64>().ok().map(|v| (v * 1024.0 * 1024.0) as u64);
    }
    if let Some(num) = up.strip_suffix('M') {
        return num.trim().parse::<f64>().ok().map(|v| (v * 1024.0) as u64);
    }
    if let Some(num) = up.strip_suffix('K') {
        return num.trim().parse::<f64>().ok().map(|v| v as u64);
    }
    up.parse::<u64>().ok()
}

fn apply_sab_speedlimit(mgr: &DownloadManager, raw: &str) -> Result<(), String> {
    let up = raw.trim().to_uppercase();
    if up.is_empty() || up == "0" {
        return mgr.set_speed_limit_kbps(0).map_err(|e| e.to_string());
    }
    if up.ends_with('M') || up.ends_with('K') || up.ends_with('G') {
        let kbps = parse_speed_to_kbps(&up).ok_or_else(|| "invalid speed".to_string())?;
        return mgr.set_speed_limit_kbps(kbps).map_err(|e| e.to_string());
    }
    let val: u64 = up.parse().map_err(|_| "invalid speedlimit".to_string())?;
    if val <= 100 {
        mgr.set_speed_limit_percent(val as u8)
            .map_err(|e| e.to_string())
    } else {
        mgr.set_speed_limit_kbps(val).map_err(|e| e.to_string())
    }
}

fn ct_eq(a: &str, b: &str) -> bool {
    !b.is_empty() && a.len() == b.len() && bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}

fn ok(v: Value) -> (StatusCode, Value) {
    (StatusCode::OK, v)
}

const MB: f64 = 1024.0 * 1024.0;
const GB: f64 = 1024.0 * 1024.0 * 1024.0;

fn sab_priority_label(p: i32) -> &'static str {
    match p {
        2.. => "Force",
        1 => "High",
        0 => "Normal",
        -1 => "Low",
        -2 => "Paused",
        _ => "Duplicate",
    }
}

fn format_sab_speed(bps: u64) -> String {
    if bps >= 1024 * 1024 {
        format!("{:.1} M", bps as f64 / MB)
    } else {
        format!("{:.1} K", bps as f64 / 1024.0)
    }
}

fn format_human_bytes(bytes: u64) -> String {
    const TB: f64 = GB * 1024.0;
    let b = bytes as f64;
    if b >= TB {
        format!("{:.2} TB", b / TB)
    } else if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= 1024.0 {
        format!("{:.1} KB", b / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn format_hms(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    format!("{h}:{m:02}:{s:02}")
}

fn format_pause_int(secs: u64) -> String {
    if secs == 0 {
        "0".to_string()
    } else {
        let m = secs / 60;
        let s = secs % 60;
        format!("{m}:{s:02}")
    }
}
