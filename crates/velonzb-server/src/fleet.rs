use axum::body::Body;
use axum::extract::Request;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Json, Response};
use chrono::Utc;
use futures_util::future::join_all;
use reqwest::Client;
use serde_json::{json, Value};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use velonzb_core::config::SiblingInstanceConfig;
use velonzb_core::models::{
    FleetHistoryItem, FleetInstanceSummary, FleetJobItem, FleetOverview, HistoryRecord,
    InstanceActionResult, InstanceLiveStatus, JobStatus, JobView,
};
use velonzb_engine::DownloadManager;

const PROXY_HOP_HEADER: &str = "x-velonzb-proxy-hop";
const MAX_PROXY_BODY_BYTES: usize = 50 * 1024 * 1024;

fn fleet_http_client() -> &'static Client {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        Client::builder()
            .timeout(Duration::from_secs(5))
            .connect_timeout(Duration::from_secs(3))
            .pool_idle_timeout(Duration::from_secs(60))
            .user_agent(format!("VeloNZB-Fleet/{}", env!("CARGO_PKG_VERSION")))
            .build()
            .unwrap_or_else(|_| Client::new())
    })
}

fn fleet_action_client() -> &'static Client {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        Client::builder()
            .timeout(Duration::from_secs(20))
            .connect_timeout(Duration::from_secs(4))
            .pool_idle_timeout(Duration::from_secs(60))
            .user_agent(format!("VeloNZB-Fleet/{}", env!("CARGO_PKG_VERSION")))
            .build()
            .unwrap_or_else(|_| Client::new())
    })
}

fn fleet_proxy_client() -> &'static Client {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        Client::builder()
            .timeout(Duration::from_secs(60))
            .connect_timeout(Duration::from_secs(4))
            .pool_idle_timeout(Duration::from_secs(60))
            .user_agent(format!("VeloNZB-FleetProxy/{}", env!("CARGO_PKG_VERSION")))
            .build()
            .unwrap_or_else(|_| Client::new())
    })
}

fn normalize_base_url(raw: &str) -> String {
    raw.trim().trim_end_matches('/').to_string()
}

fn effective_web_url(inst: &SiblingInstanceConfig) -> String {
    let w = inst.web_url.trim().trim_end_matches('/');
    if !w.is_empty() {
        w.to_string()
    } else {
        normalize_base_url(&inst.url)
    }
}

fn with_optional_key(
    req: reqwest::RequestBuilder,
    api_key: &str,
) -> reqwest::RequestBuilder {
    let k = api_key.trim();
    if k.is_empty() {
        req
    } else {
        req.header("X-Api-Key", k)
    }
}

/// Probes a single sibling VeloNZB instance for live version, speed, queue count, and update state.
pub async fn probe_instance(inst: &SiblingInstanceConfig) -> InstanceLiveStatus {
    probe_instance_with_client(fleet_http_client(), inst).await
}

async fn probe_instance_with_client(
    client: &Client,
    inst: &SiblingInstanceConfig,
) -> InstanceLiveStatus {
    let base = normalize_base_url(&inst.url);
    let web_url = effective_web_url(inst);
    if base.is_empty() || (!base.starts_with("http://") && !base.starts_with("https://")) {
        return InstanceLiveStatus {
            id: inst.id.clone(),
            name: inst.name.clone(),
            url: base,
            web_url,
            online: false,
            version: None,
            tab_title: None,
            speed_bps: 0,
            paused: false,
            queue_count: 0,
            active_connections: 0,
            total_connections: 0,
            update_available: None,
            error: Some("URL must start with http:// or https://".into()),
        };
    }

    let info_req = with_optional_key(client.get(format!("{base}/api/v1/system/info")), &inst.api_key);
    let tel_req = with_optional_key(
        client.get(format!("{base}/api/v1/system/telemetry?latest=true")),
        &inst.api_key,
    );

    let (info_res, tel_res) = tokio::join!(info_req.send(), tel_req.send());

    let info_json = match info_res {
        Ok(resp) if resp.status().is_success() => match resp.json::<Value>().await {
            Ok(v) => v,
            Err(e) => {
                return offline_status(inst, base, web_url, format!("Invalid JSON from /system/info: {e}"));
            }
        },
        Ok(resp) => {
            let code = resp.status();
            let hint = if code.as_u16() == 401 {
                "HTTP 401 Unauthorized (check sibling API key)".to_string()
            } else {
                format!("HTTP {code} from /api/v1/system/info")
            };
            return offline_status(inst, base, web_url, hint);
        }
        Err(e) => {
            return offline_status(inst, base, web_url, format!("Unreachable: {e}"));
        }
    };

    let latest_tel: Option<Value> = match tel_res {
        Ok(resp) if resp.status().is_success() => resp
            .json::<Vec<Value>>()
            .await
            .ok()
            .and_then(|mut arr| arr.pop()),
        _ => None,
    };

    let version = info_json
        .get("version")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let tab_title = info_json
        .get("tab_title")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let update_available = info_json
        .get("update_available")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty());
    let info_paused = info_json
        .get("paused")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let speed_bps = latest_tel
        .as_ref()
        .and_then(|t| t.get("speed_bps"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let paused = latest_tel
        .as_ref()
        .and_then(|t| t.get("paused"))
        .and_then(|v| v.as_bool())
        .unwrap_or(info_paused);
    let queue_count = latest_tel
        .as_ref()
        .and_then(|t| t.get("queue_count"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let active_connections = latest_tel
        .as_ref()
        .and_then(|t| t.get("active_connections"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let total_connections = latest_tel
        .as_ref()
        .and_then(|t| t.get("total_connections"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;

    InstanceLiveStatus {
        id: inst.id.clone(),
        name: inst.name.clone(),
        url: base,
        web_url,
        online: true,
        version,
        tab_title,
        speed_bps,
        paused,
        queue_count,
        active_connections,
        total_connections,
        update_available,
        error: None,
    }
}

fn offline_status(
    inst: &SiblingInstanceConfig,
    base: String,
    web_url: String,
    error: String,
) -> InstanceLiveStatus {
    InstanceLiveStatus {
        id: inst.id.clone(),
        name: inst.name.clone(),
        url: base,
        web_url,
        online: false,
        version: None,
        tab_title: None,
        speed_bps: 0,
        paused: false,
        queue_count: 0,
        active_connections: 0,
        total_connections: 0,
        update_available: None,
        error: Some(error),
    }
}

pub async fn fleet_status(mgr: &Arc<DownloadManager>) -> Vec<InstanceLiveStatus> {
    let instances: Vec<SiblingInstanceConfig> = mgr
        .config_snapshot()
        .instances
        .into_iter()
        .filter(|i| i.enabled && !i.url.trim().is_empty())
        .collect();
    if instances.is_empty() {
        return Vec::new();
    }
    let client = fleet_http_client();
    let futs = instances
        .iter()
        .map(|inst| probe_instance_with_client(client, inst));
    join_all(futs).await
}

pub async fn fleet_check_updates(mgr: &Arc<DownloadManager>) -> Vec<InstanceActionResult> {
    let self_name = mgr.config_snapshot().effective_tab_title();
    let siblings: Vec<SiblingInstanceConfig> = mgr
        .config_snapshot()
        .instances
        .into_iter()
        .filter(|i| i.enabled && !i.url.trim().is_empty())
        .collect();
    let client = fleet_action_client().clone();

    let self_fut = async {
        match mgr.check_for_updates().await {
            Ok(st) => InstanceActionResult {
                id: "self".into(),
                name: self_name.clone(),
                ok: true,
                message: if st.update_available {
                    format!(
                        "Update available: v{}",
                        st.latest.map(|l| l.version).unwrap_or_default()
                    )
                } else {
                    format!("Up to date (v{})", st.current_version)
                },
            },
            Err(e) => InstanceActionResult {
                id: "self".into(),
                name: self_name.clone(),
                ok: false,
                message: e.to_string(),
            },
        }
    };

    let sib_futs = siblings.into_iter().map(|inst| {
        let client = client.clone();
        async move {
            let base = normalize_base_url(&inst.url);
            let req = with_optional_key(
                client.post(format!("{base}/api/v1/system/updates/check")),
                &inst.api_key,
            );
            match req.send().await {
                Ok(resp) if resp.status().is_success() => match resp.json::<Value>().await {
                    Ok(v) => {
                        let avail = v.get("update_available").and_then(|x| x.as_bool()).unwrap_or(false);
                        let cur = v.get("current_version").and_then(|x| x.as_str()).unwrap_or("?");
                        let latest = v
                            .get("latest")
                            .and_then(|l| l.get("version"))
                            .and_then(|x| x.as_str())
                            .unwrap_or("?");
                        InstanceActionResult {
                            id: inst.id,
                            name: inst.name,
                            ok: true,
                            message: if avail {
                                format!("Update available: v{latest}")
                            } else {
                                format!("Up to date (v{cur})")
                            },
                        }
                    }
                    Err(e) => InstanceActionResult {
                        id: inst.id,
                        name: inst.name,
                        ok: false,
                        message: format!("Invalid response: {e}"),
                    },
                },
                Ok(resp) => InstanceActionResult {
                    id: inst.id,
                    name: inst.name,
                    ok: false,
                    message: format!("HTTP {} (requires sibling v0.3.0+)", resp.status()),
                },
                Err(e) => InstanceActionResult {
                    id: inst.id,
                    name: inst.name,
                    ok: false,
                    message: format!("Unreachable: {e}"),
                },
            }
        }
    });

    let (self_res, sib_res) = tokio::join!(self_fut, join_all(sib_futs));
    let mut out = Vec::with_capacity(1 + sib_res.len());
    out.push(self_res);
    out.extend(sib_res);
    out
}

pub async fn fleet_update_all(
    mgr: &Arc<DownloadManager>,
    wait_for_idle: bool,
) -> Vec<InstanceActionResult> {
    let self_name = mgr.config_snapshot().effective_tab_title();
    let siblings: Vec<SiblingInstanceConfig> = mgr
        .config_snapshot()
        .instances
        .into_iter()
        .filter(|i| i.enabled && !i.url.trim().is_empty())
        .collect();
    let client = fleet_action_client().clone();

    // Trigger updates on all eligible siblings FIRST so this instance can finish responding cleanly
    let sib_futs = siblings.into_iter().map(|inst| {
        let client = client.clone();
        async move {
            let base = normalize_base_url(&inst.url);
            // Check sibling update status first so we don't trigger unnecessary restarts
            let st_req = with_optional_key(
                client.get(format!("{base}/api/v1/system/updates")),
                &inst.api_key,
            );
            let st_json = match st_req.send().await {
                Ok(r) if r.status().is_success() => r.json::<Value>().await.ok(),
                Ok(r) => {
                    return InstanceActionResult {
                        id: inst.id,
                        name: inst.name,
                        ok: false,
                        message: format!("HTTP {} from /system/updates", r.status()),
                    };
                }
                Err(e) => {
                    return InstanceActionResult {
                        id: inst.id,
                        name: inst.name,
                        ok: false,
                        message: format!("Unreachable: {e}"),
                    };
                }
            };

            let Some(st) = st_json else {
                return InstanceActionResult {
                    id: inst.id,
                    name: inst.name,
                    ok: false,
                    message: "Invalid response from /system/updates".into(),
                };
            };
            let avail = st.get("update_available").and_then(|v| v.as_bool()).unwrap_or(false);
            if !avail {
                let cur = st.get("current_version").and_then(|v| v.as_str()).unwrap_or("?");
                return InstanceActionResult {
                    id: inst.id,
                    name: inst.name,
                    ok: true,
                    message: format!("Already up to date (v{cur})"),
                };
            }
            let supported = st
                .get("self_update_supported")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if !supported {
                return InstanceActionResult {
                    id: inst.id,
                    name: inst.name,
                    ok: false,
                    message: "Self-update not supported on this sibling".into(),
                };
            }

            let apply_req = with_optional_key(
                client
                    .post(format!("{base}/api/v1/system/updates/apply"))
                    .json(&json!({ "wait_for_idle": wait_for_idle })),
                &inst.api_key,
            );
            match apply_req.send().await {
                Ok(r) if r.status().is_success() => {
                    let target = st
                        .get("latest")
                        .and_then(|l| l.get("tag"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("latest");
                    InstanceActionResult {
                        id: inst.id,
                        name: inst.name,
                        ok: true,
                        message: format!("Started update to {target}"),
                    }
                }
                Ok(r) => {
                    let err_txt = r.text().await.unwrap_or_default();
                    InstanceActionResult {
                        id: inst.id,
                        name: inst.name,
                        ok: false,
                        message: format!("Failed starting update: {err_txt}"),
                    }
                }
                Err(e) => InstanceActionResult {
                    id: inst.id,
                    name: inst.name,
                    ok: false,
                    message: format!("Failed triggering update: {e}"),
                },
            }
        }
    });

    let sib_results = join_all(sib_futs).await;

    // Now trigger self update if available & supported
    let self_status = mgr.update_status();
    let self_result = if !self_status.update_available {
        InstanceActionResult {
            id: "self".into(),
            name: self_name,
            ok: true,
            message: format!("Already up to date (v{})", self_status.current_version),
        }
    } else if !self_status.self_update_supported {
        InstanceActionResult {
            id: "self".into(),
            name: self_name,
            ok: false,
            message: self_status
                .self_update_reason
                .unwrap_or_else(|| "Self-update not supported on this instance".into()),
        }
    } else {
        match mgr.apply_update(wait_for_idle).await {
            Ok(st) => InstanceActionResult {
                id: "self".into(),
                name: self_name,
                ok: true,
                message: format!(
                    "Started update to {}",
                    st.latest.map(|l| l.tag).unwrap_or_else(|| "latest".into())
                ),
            },
            Err(e) => InstanceActionResult {
                id: "self".into(),
                name: self_name,
                ok: false,
                message: e.to_string(),
            },
        }
    };

    let mut out = Vec::with_capacity(1 + sib_results.len());
    out.push(self_result);
    out.extend(sib_results);
    out
}

fn job_sort_rank(status: JobStatus) -> u8 {
    match status {
        JobStatus::Downloading
        | JobStatus::Verifying
        | JobStatus::Repairing
        | JobStatus::Extracting
        | JobStatus::Moving
        | JobStatus::RunningScript => 0,
        JobStatus::Queued => 1,
        JobStatus::Paused => 2,
        JobStatus::Completed | JobStatus::Failed | JobStatus::Deleted => 3,
    }
}

async fn fetch_sibling_overview_slice(
    client: &Client,
    inst: &SiblingInstanceConfig,
    per_inst_history: usize,
) -> (FleetInstanceSummary, Vec<FleetJobItem>, Vec<FleetHistoryItem>) {
    let base = normalize_base_url(&inst.url);
    let web_url = effective_web_url(inst);
    if base.is_empty() || (!base.starts_with("http://") && !base.starts_with("https://")) {
        return (
            offline_fleet_summary(
                inst,
                base,
                web_url,
                "URL must start with http:// or https://".into(),
            ),
            Vec::new(),
            Vec::new(),
        );
    }

    let info_req = with_optional_key(client.get(format!("{base}/api/v1/system/info")), &inst.api_key);
    let tel_req = with_optional_key(
        client.get(format!("{base}/api/v1/system/telemetry?latest=true")),
        &inst.api_key,
    );
    let queue_req = with_optional_key(client.get(format!("{base}/api/v1/queue")), &inst.api_key);
    let hist_req = with_optional_key(
        client.get(format!("{base}/api/v1/history?limit={per_inst_history}")),
        &inst.api_key,
    );

    let (info_res, tel_res, queue_res, hist_res) =
        tokio::join!(info_req.send(), tel_req.send(), queue_req.send(), hist_req.send());

    let info_json = match info_res {
        Ok(resp) if resp.status().is_success() => match resp.json::<Value>().await {
            Ok(v) => v,
            Err(e) => {
                return (
                    offline_fleet_summary(
                        inst,
                        base,
                        web_url,
                        format!("Invalid JSON from /system/info: {e}"),
                    ),
                    Vec::new(),
                    Vec::new(),
                );
            }
        },
        Ok(resp) => {
            let code = resp.status();
            let hint = if code.as_u16() == 401 {
                "HTTP 401 Unauthorized (check sibling API key)".to_string()
            } else {
                format!("HTTP {code} from /api/v1/system/info")
            };
            return (
                offline_fleet_summary(inst, base, web_url, hint),
                Vec::new(),
                Vec::new(),
            );
        }
        Err(e) => {
            return (
                offline_fleet_summary(inst, base, web_url, format!("Unreachable: {e}")),
                Vec::new(),
                Vec::new(),
            );
        }
    };

    let latest_tel: Option<Value> = match tel_res {
        Ok(resp) if resp.status().is_success() => resp
            .json::<Vec<Value>>()
            .await
            .ok()
            .and_then(|mut arr| arr.pop()),
        _ => None,
    };

    let queue_jobs: Vec<JobView> = match queue_res {
        Ok(resp) if resp.status().is_success() => resp
            .json::<Value>()
            .await
            .ok()
            .and_then(|v| v.get("jobs").cloned())
            .and_then(|j| serde_json::from_value::<Vec<JobView>>(j).ok())
            .unwrap_or_default(),
        _ => Vec::new(),
    };

    let hist_records: Vec<HistoryRecord> = match hist_res {
        Ok(resp) if resp.status().is_success() => resp
            .json::<Value>()
            .await
            .ok()
            .and_then(|v| v.get("items").cloned())
            .and_then(|items| serde_json::from_value::<Vec<HistoryRecord>>(items).ok())
            .unwrap_or_default(),
        _ => Vec::new(),
    };

    let version = info_json
        .get("version")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let tab_title = info_json
        .get("tab_title")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let display_name = tab_title.unwrap_or_else(|| {
        let trimmed = inst.name.trim();
        if trimmed.is_empty() {
            base.clone()
        } else {
            trimmed.to_string()
        }
    });
    let update_available = info_json
        .get("update_available")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty());
    let info_paused = info_json
        .get("paused")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let info_pp_paused = info_json
        .get("postproc_paused")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let info_speed_limit = info_json
        .get("speed_limit_kbps")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let day_bytes = info_json
        .get("totals")
        .and_then(|t| t.get("day_bytes"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    let speed_bps = latest_tel
        .as_ref()
        .and_then(|t| t.get("speed_bps"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let speed_limit_kbps = latest_tel
        .as_ref()
        .and_then(|t| t.get("speed_limit_kbps"))
        .and_then(|v| v.as_u64())
        .unwrap_or(info_speed_limit);
    let paused = latest_tel
        .as_ref()
        .and_then(|t| t.get("paused"))
        .and_then(|v| v.as_bool())
        .unwrap_or(info_paused);
    let postproc_paused = latest_tel
        .as_ref()
        .and_then(|t| t.get("postproc_paused"))
        .and_then(|v| v.as_bool())
        .unwrap_or(info_pp_paused);
    let queue_count = latest_tel
        .as_ref()
        .and_then(|t| t.get("queue_count"))
        .and_then(|v| v.as_u64())
        .map(|v| v as usize)
        .unwrap_or(queue_jobs.len())
        .max(queue_jobs.len());
    let computed_remaining: u64 = queue_jobs
        .iter()
        .map(|j| {
            j.job
                .total_bytes
                .saturating_sub(j.job.downloaded_bytes.saturating_add(j.job.par2_held_bytes))
        })
        .sum();
    let queue_remaining_bytes = latest_tel
        .as_ref()
        .and_then(|t| t.get("queue_remaining_bytes"))
        .and_then(|v| v.as_u64())
        .unwrap_or(computed_remaining);
    let active_connections = latest_tel
        .as_ref()
        .and_then(|t| t.get("active_connections"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let total_connections = latest_tel
        .as_ref()
        .and_then(|t| t.get("total_connections"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let disk_write_bps = latest_tel
        .as_ref()
        .and_then(|t| t.get("disk_write_bps"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let incomplete_free_bytes = latest_tel
        .as_ref()
        .and_then(|t| t.get("incomplete_free_bytes"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let incomplete_total_bytes = latest_tel
        .as_ref()
        .and_then(|t| t.get("incomplete_total_bytes"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let complete_free_bytes = latest_tel
        .as_ref()
        .and_then(|t| t.get("complete_free_bytes"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let complete_total_bytes = latest_tel
        .as_ref()
        .and_then(|t| t.get("complete_total_bytes"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    let summary = FleetInstanceSummary {
        id: inst.id.clone(),
        is_self: false,
        name: display_name.clone(),
        url: base,
        web_url,
        online: true,
        version,
        speed_bps,
        speed_limit_kbps,
        paused,
        postproc_paused,
        queue_count,
        queue_remaining_bytes,
        active_connections,
        total_connections,
        disk_write_bps,
        incomplete_free_bytes,
        incomplete_total_bytes,
        complete_free_bytes,
        complete_total_bytes,
        update_available,
        day_bytes,
        error: None,
    };

    let jobs = queue_jobs
        .into_iter()
        .map(|job| FleetJobItem {
            instance_id: inst.id.clone(),
            instance_name: display_name.clone(),
            is_self: false,
            job,
        })
        .collect();

    let history = hist_records
        .into_iter()
        .map(|record| FleetHistoryItem {
            instance_id: inst.id.clone(),
            instance_name: display_name.clone(),
            is_self: false,
            record,
        })
        .collect();

    (summary, jobs, history)
}

fn offline_fleet_summary(
    inst: &SiblingInstanceConfig,
    base: String,
    web_url: String,
    error: String,
) -> FleetInstanceSummary {
    FleetInstanceSummary {
        id: inst.id.clone(),
        is_self: false,
        name: inst.name.clone(),
        url: base,
        web_url,
        online: false,
        version: None,
        speed_bps: 0,
        speed_limit_kbps: 0,
        paused: false,
        postproc_paused: false,
        queue_count: 0,
        queue_remaining_bytes: 0,
        active_connections: 0,
        total_connections: 0,
        disk_write_bps: 0,
        incomplete_free_bytes: 0,
        incomplete_total_bytes: 0,
        complete_free_bytes: 0,
        complete_total_bytes: 0,
        update_available: None,
        day_bytes: 0,
        error: Some(error),
    }
}

/// Aggregates live telemetry, queues, and recent history across this instance and all enabled siblings.
pub async fn fleet_overview(mgr: &Arc<DownloadManager>, history_limit: usize) -> FleetOverview {
    let history_limit = history_limit.clamp(5, 100);
    let per_inst_history = history_limit.min(30);

    let cfg = mgr.config_snapshot();
    let self_name = cfg.effective_tab_title();
    let latest_tel = mgr.telemetry_history().pop();
    let local_jobs = mgr.list_queue_views().unwrap_or_default();
    let local_hist = mgr
        .list_history(0, per_inst_history, None, None, false, true)
        .map(|(items, _)| items)
        .unwrap_or_default();
    let (self_day_bytes, _, _, _) = mgr.history_totals();

    let local_remaining: u64 = local_jobs
        .iter()
        .map(|j| {
            j.job
                .total_bytes
                .saturating_sub(j.job.downloaded_bytes.saturating_add(j.job.par2_held_bytes))
        })
        .sum();

    let self_summary = FleetInstanceSummary {
        id: "self".into(),
        is_self: true,
        name: self_name.clone(),
        url: String::new(),
        web_url: String::new(),
        online: true,
        version: Some(env!("CARGO_PKG_VERSION").to_string()),
        speed_bps: latest_tel.as_ref().map(|t| t.speed_bps).unwrap_or(0),
        speed_limit_kbps: mgr.current_speed_limit_kbps(),
        paused: latest_tel
            .as_ref()
            .map(|t| t.paused)
            .unwrap_or_else(|| mgr.is_paused()),
        postproc_paused: latest_tel
            .as_ref()
            .map(|t| t.postproc_paused)
            .unwrap_or_else(|| mgr.is_postproc_paused()),
        queue_count: local_jobs.len(),
        queue_remaining_bytes: latest_tel
            .as_ref()
            .map(|t| t.queue_remaining_bytes)
            .unwrap_or(local_remaining),
        active_connections: latest_tel.as_ref().map(|t| t.active_connections).unwrap_or(0),
        total_connections: latest_tel.as_ref().map(|t| t.total_connections).unwrap_or(0),
        disk_write_bps: latest_tel.as_ref().map(|t| t.disk_write_bps).unwrap_or(0),
        incomplete_free_bytes: latest_tel
            .as_ref()
            .map(|t| t.incomplete_free_bytes)
            .unwrap_or(0),
        incomplete_total_bytes: latest_tel
            .as_ref()
            .map(|t| t.incomplete_total_bytes)
            .unwrap_or(0),
        complete_free_bytes: latest_tel
            .as_ref()
            .map(|t| t.complete_free_bytes)
            .unwrap_or(0),
        complete_total_bytes: latest_tel
            .as_ref()
            .map(|t| t.complete_total_bytes)
            .unwrap_or(0),
        update_available: mgr.update_available_version(),
        day_bytes: self_day_bytes,
        error: None,
    };

    let siblings: Vec<SiblingInstanceConfig> = cfg
        .instances
        .into_iter()
        .filter(|i| i.enabled && !i.url.trim().is_empty())
        .collect();

    let client = fleet_http_client();
    let sib_slices = join_all(
        siblings
            .iter()
            .map(|inst| fetch_sibling_overview_slice(client, inst, per_inst_history)),
    )
    .await;

    let mut instances = Vec::with_capacity(1 + sib_slices.len());
    let mut jobs: Vec<FleetJobItem> = local_jobs
        .into_iter()
        .map(|job| FleetJobItem {
            instance_id: "self".into(),
            instance_name: self_name.clone(),
            is_self: true,
            job,
        })
        .collect();
    let mut recent_history: Vec<FleetHistoryItem> = local_hist
        .into_iter()
        .map(|record| FleetHistoryItem {
            instance_id: "self".into(),
            instance_name: self_name.clone(),
            is_self: true,
            record,
        })
        .collect();

    instances.push(self_summary);
    for (summary, sib_jobs, sib_hist) in sib_slices {
        instances.push(summary);
        jobs.extend(sib_jobs);
        recent_history.extend(sib_hist);
    }

    // Active / post-processing jobs first, then queued, then paused, preserving queue order within each tier
    jobs.sort_by(|a, b| {
        job_sort_rank(a.job.job.status)
            .cmp(&job_sort_rank(b.job.job.status))
            .then_with(|| b.job.job.priority.cmp(&a.job.job.priority))
            .then_with(|| a.job.job.queue_order.cmp(&b.job.job.queue_order))
            .then_with(|| a.instance_name.cmp(&b.instance_name))
    });

    recent_history.sort_by(|a, b| b.record.completed_at.cmp(&a.record.completed_at));
    recent_history.truncate(history_limit);

    let online_count = instances.iter().filter(|i| i.online).count();
    let total_count = instances.len();
    let combined_speed_bps = instances
        .iter()
        .filter(|i| i.online)
        .map(|i| i.speed_bps)
        .sum();
    let combined_disk_write_bps = instances
        .iter()
        .filter(|i| i.online)
        .map(|i| i.disk_write_bps)
        .sum();
    let combined_queue_count = instances
        .iter()
        .filter(|i| i.online)
        .map(|i| i.queue_count)
        .sum();
    let combined_queue_remaining_bytes = instances
        .iter()
        .filter(|i| i.online)
        .map(|i| i.queue_remaining_bytes)
        .sum();
    let combined_active_connections = instances
        .iter()
        .filter(|i| i.online)
        .map(|i| i.active_connections)
        .sum();
    let combined_total_connections = instances
        .iter()
        .filter(|i| i.online)
        .map(|i| i.total_connections)
        .sum();
    let combined_day_bytes = instances
        .iter()
        .filter(|i| i.online)
        .map(|i| i.day_bytes)
        .sum();

    FleetOverview {
        timestamp: Utc::now().timestamp(),
        combined_speed_bps,
        combined_disk_write_bps,
        combined_queue_count,
        combined_queue_remaining_bytes,
        combined_active_connections,
        combined_total_connections,
        combined_day_bytes,
        online_count,
        total_count,
        instances,
        jobs,
        recent_history,
    }
}

/// Pauses or resumes this instance and all enabled siblings in parallel.
pub async fn fleet_set_paused_all(
    mgr: &Arc<DownloadManager>,
    pause: bool,
) -> Vec<InstanceActionResult> {
    let self_name = mgr.config_snapshot().effective_tab_title();
    let siblings: Vec<SiblingInstanceConfig> = mgr
        .config_snapshot()
        .instances
        .into_iter()
        .filter(|i| i.enabled && !i.url.trim().is_empty())
        .collect();

    mgr.set_paused(pause);

    let self_res = InstanceActionResult {
        id: "self".into(),
        name: self_name,
        ok: true,
        message: if pause { "Paused".into() } else { "Resumed".into() },
    };

    let endpoint = if pause { "pause" } else { "resume" };
    let client = fleet_action_client().clone();
    let sib_futs = siblings.into_iter().map(|inst| {
        let client = client.clone();
        async move {
            let base = normalize_base_url(&inst.url);
            let req = with_optional_key(
                client.post(format!("{base}/api/v1/queue/{endpoint}")),
                &inst.api_key,
            );
            match req.send().await {
                Ok(r) if r.status().is_success() => InstanceActionResult {
                    id: inst.id,
                    name: inst.name,
                    ok: true,
                    message: if pause { "Paused".into() } else { "Resumed".into() },
                },
                Ok(r) => InstanceActionResult {
                    id: inst.id,
                    name: inst.name,
                    ok: false,
                    message: format!("HTTP {}", r.status()),
                },
                Err(e) => InstanceActionResult {
                    id: inst.id,
                    name: inst.name,
                    ok: false,
                    message: format!("Unreachable: {e}"),
                },
            }
        }
    });

    let sib_results = join_all(sib_futs).await;
    let mut out = Vec::with_capacity(1 + sib_results.len());
    out.push(self_res);
    out.extend(sib_results);
    out
}

/// Validates a relative `/api/v1/{rest}` path for the sibling proxy.
pub fn sanitize_proxy_subpath(rest: &str) -> Result<String, &'static str> {
    let clean = rest.trim_start_matches('/');
    if clean.is_empty() {
        return Err("Empty proxy target path");
    }
    if clean.contains('\\')
        || clean.contains('@')
        || clean.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err("Invalid characters in proxy path");
    }
    let segments: Vec<&str> = clean.split('/').collect();
    for seg in &segments {
        if *seg == ".." || *seg == "." {
            return Err("Path traversal is not allowed");
        }
    }
    if segments.first().copied() == Some("auth") {
        return Err("Auth endpoints cannot be proxied across instances");
    }
    if segments.first().copied() == Some("instances") && segments.contains(&"proxy") {
        return Err("Nested fleet proxy chaining is not allowed");
    }
    Ok(clean.to_string())
}

/// Securely forwards an authenticated `/api/v1/instances/{id}/proxy/{*rest}` request
/// to the configured sibling instance, injecting its stored `X-Api-Key` server-side.
pub async fn proxy_to_sibling(
    mgr: &Arc<DownloadManager>,
    id: &str,
    rest: &str,
    req: Request,
) -> Response {
    if req.headers().contains_key(PROXY_HOP_HEADER) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Fleet proxy loop detected" })),
        )
            .into_response();
    }

    let subpath = match sanitize_proxy_subpath(rest) {
        Ok(p) => p,
        Err(msg) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response();
        }
    };

    let inst = match mgr
        .config_snapshot()
        .instances
        .into_iter()
        .find(|i| i.id == id && i.enabled)
    {
        Some(i) => i,
        None => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": format!("Linked instance '{id}' not found or disabled") })),
            )
                .into_response();
        }
    };

    let base = normalize_base_url(&inst.url);
    if !base.starts_with("http://") && !base.starts_with("https://") {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Sibling instance URL must start with http:// or https://" })),
        )
            .into_response();
    }

    let method = match reqwest::Method::from_bytes(req.method().as_str().as_bytes()) {
        Ok(m)
            if matches!(
                m,
                reqwest::Method::GET
                    | reqwest::Method::POST
                    | reqwest::Method::PUT
                    | reqwest::Method::PATCH
                    | reqwest::Method::DELETE
                    | reqwest::Method::HEAD
            ) =>
        {
            m
        }
        _ => {
            return (
                StatusCode::METHOD_NOT_ALLOWED,
                Json(json!({ "error": "Unsupported HTTP method for fleet proxy" })),
            )
                .into_response();
        }
    };

    let mut target_url = format!("{base}/api/v1/{subpath}");
    if let Some(q) = req.uri().query() {
        if !q.is_empty() {
            target_url.push('?');
            target_url.push_str(q);
        }
    }

    let content_type = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());

    let body_bytes = match axum::body::to_bytes(req.into_body(), MAX_PROXY_BODY_BYTES).await {
        Ok(b) => b,
        Err(e) => {
            return (
                StatusCode::PAYLOAD_TOO_LARGE,
                Json(json!({ "error": format!("Request body too large or unreadable: {e}") })),
            )
                .into_response();
        }
    };

    let mut builder = fleet_proxy_client()
        .request(method, &target_url)
        .header(PROXY_HOP_HEADER, "1");
    builder = with_optional_key(builder, &inst.api_key);
    if let Some(ct) = content_type {
        builder = builder.header("Content-Type", ct);
    }
    if !body_bytes.is_empty() {
        builder = builder.body(body_bytes);
    }

    let upstream = match builder.send().await {
        Ok(r) => r,
        Err(e) => {
            return (
                StatusCode::BAD_GATEWAY,
                Json(json!({
                    "error": format!("Sibling '{}' unreachable: {e}", inst.name)
                })),
            )
                .into_response();
        }
    };

    let status_u16 = upstream.status().as_u16();
    // Never forward upstream 401/403 directly as 401, which would log the user out of their local UI!
    if status_u16 == 401 || status_u16 == 403 {
        return (
            StatusCode::BAD_GATEWAY,
            Json(json!({
                "error": format!(
                    "Sibling '{}' rejected credentials (HTTP {status_u16}) — check its API key in Settings → Instances",
                    inst.name
                )
            })),
        )
            .into_response();
    }

    let resp_ct = upstream
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let resp_cd = upstream
        .headers()
        .get(reqwest::header::CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());

    let resp_bytes = match upstream.bytes().await {
        Ok(b) => b,
        Err(e) => {
            return (
                StatusCode::BAD_GATEWAY,
                Json(json!({
                    "error": format!("Failed reading response from sibling '{}': {e}", inst.name)
                })),
            )
                .into_response();
        }
    };

    let status = StatusCode::from_u16(status_u16).unwrap_or(StatusCode::BAD_GATEWAY);
    let mut response = Response::builder().status(status);
    if let Some(ct) = resp_ct {
        if let Ok(hv) = HeaderValue::from_str(&ct) {
            response = response.header(header::CONTENT_TYPE, hv);
        }
    }
    if let Some(cd) = resp_cd {
        if let Ok(hv) = HeaderValue::from_str(&cd) {
            response = response.header(header::CONTENT_DISPOSITION, hv);
        }
    }
    response
        .body(Body::from(resp_bytes))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}
