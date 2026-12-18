use futures_util::future::join_all;
use reqwest::Client;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use velonzb_core::config::SiblingInstanceConfig;
use velonzb_core::models::{InstanceActionResult, InstanceLiveStatus};
use velonzb_engine::DownloadManager;

fn fleet_http_client() -> Client {
    Client::builder()
        .timeout(Duration::from_secs(5))
        .connect_timeout(Duration::from_secs(3))
        .user_agent(format!("VeloNZB-Fleet/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .unwrap_or_else(|_| Client::new())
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
    let client = fleet_http_client();
    probe_instance_with_client(&client, inst).await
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
        .map(|inst| probe_instance_with_client(&client, inst));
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
    let client = Client::builder()
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(4))
        .user_agent(format!("VeloNZB-Fleet/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .unwrap_or_else(|_| Client::new());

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
    let client = Client::builder()
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(4))
        .user_agent(format!("VeloNZB-Fleet/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .unwrap_or_else(|_| Client::new());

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
