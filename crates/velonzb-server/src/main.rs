mod api;
mod auth_util;
mod fleet;
mod metrics;
mod sab_api;
mod static_ui;
mod ws;

use axum::extract::DefaultBodyLimit;
use axum::routing::get;
use axum::Router;
use clap::Parser;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tower_http::compression::CompressionLayer;
use tower_http::cors::{Any, CorsLayer};
use tower_http::trace::TraceLayer;
use tracing_subscriber::{fmt, EnvFilter};
use velonzb_core::config::AppConfig;
use velonzb_core::yenc;
use velonzb_engine::DownloadManager;

#[derive(Debug, Parser)]
#[command(
    name = "velonzb",
    version,
    about = "VeloNZB — High-performance SIMD Usenet NZB downloader with drop-in SABnzbd API"
)]
struct Cli {
    /// Path to TOML configuration file
    #[arg(short, long, env = "VELONZB_CONFIG", default_value = "data/config.toml")]
    config: PathBuf,

    /// Override HTTP bind host
    #[arg(long, env = "VELONZB_HOST")]
    host: Option<String>,

    /// Override HTTP bind port
    #[arg(short, long, env = "VELONZB_PORT")]
    port: Option<u16>,

    /// Override data directory (stores SQLite DB & backups)
    #[arg(long, env = "VELONZB_DATA_DIR")]
    data_dir: Option<PathBuf>,

    /// Override browser tab title for this running instance (e.g. "VeloNZB 4K")
    #[arg(long, env = "VELONZB_TAB_TITLE")]
    tab_title: Option<String>,

    /// Override log level filter (e.g. info, debug, velonzb=debug)
    #[arg(long, env = "VELONZB_LOG", default_value = "info")]
    log_level: String,

    /// Emit JSON-formatted structured logs (great for Docker/Loki)
    #[arg(long, env = "VELONZB_LOG_JSON")]
    log_json: bool,

    /// Generate a fresh config file at --config and exit
    #[arg(long)]
    generate_config: bool,

    /// Run built-in SIMD vs scalar yEnc decoding benchmark (size in MiB) and exit
    #[arg(long, value_name = "MB")]
    benchmark_yenc: Option<usize>,

    /// Migrate servers, categories, and tuning from an existing sabnzbd.ini into --config and exit
    #[arg(long, value_name = "PATH")]
    import_sabnzbd_ini: Option<PathBuf>,

    /// When used with --import-sabnzbd-ini, also import SABnzbd api_key & nzb_key (zero *arr reconfiguration)
    #[arg(long)]
    import_api_keys: bool,

    /// When used with --import-sabnzbd-ini, also import directory paths
    #[arg(long)]
    import_paths: bool,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let cli = Cli::parse();

    if let Some(mb) = cli.benchmark_yenc {
        let simd = yenc::run_benchmark(mb, true);
        let scalar = yenc::run_benchmark(mb, false);
        let ratio = if scalar.throughput_mb_s > 0.0 {
            simd.throughput_mb_s / scalar.throughput_mb_s
        } else {
            1.0
        };
        println!("VeloNZB yEnc Decode + Hardware CRC32 Benchmark ({mb} MiB payload)");
        println!(
            "  SIMD   [{}]: {:8.1} MB/s ({:.2} ms, crc_ok={})",
            simd.backend, simd.throughput_mb_s, simd.duration_ms, simd.crc_verified
        );
        println!(
            "  Scalar [{}]: {:8.1} MB/s ({:.2} ms, crc_ok={})",
            scalar.backend, scalar.throughput_mb_s, scalar.duration_ms, scalar.crc_verified
        );
        println!("  Speedup: {:.2}x", ratio);
        return Ok(());
    }

    let filter = EnvFilter::try_new(&cli.log_level).unwrap_or_else(|_| EnvFilter::new("info"));
    if cli.log_json {
        fmt().with_env_filter(filter).json().init();
    } else {
        fmt().with_env_filter(filter).with_target(false).init();
    }

    let mut cfg = AppConfig::load_or_create(&cli.config)?;
    if let Some(ref ini_path) = cli.import_sabnzbd_ini {
        let raw = std::fs::read_to_string(ini_path)?;
        let opts = velonzb_core::sab_import::SabImportOptions {
            import_api_keys: cli.import_api_keys,
            import_paths: cli.import_paths,
            ..Default::default()
        };
        let rep = velonzb_core::sab_import::import_sabnzbd_ini(&raw, &mut cfg, &opts);
        cfg.save(&cli.config)?;
        println!(
            "Imported {} into {}:",
            ini_path.display(),
            cli.config.display()
        );
        println!("  Servers imported:    {}", rep.servers_imported);
        println!("  Categories imported: {}", rep.categories_imported);
        println!("  API keys imported:   {}", rep.api_keys_imported);
        println!("  Paths imported:      {}", rep.paths_imported);
        for note in rep.notes {
            println!("  Note: {note}");
        }
        return Ok(());
    }
    if cli.generate_config {
        cfg.save(&cli.config)?;
        println!("Generated configuration at {}", cli.config.display());
        println!("  API key: {}", cfg.http.api_key);
        println!("  NZB key: {}", cfg.http.nzb_key);
        return Ok(());
    }

    if let Some(host) = cli.host {
        cfg.http.host = host;
    }
    if let Some(port) = cli.port {
        cfg.http.port = port;
    }
    if let Some(data_dir) = cli.data_dir {
        cfg.paths.data_dir = data_dir;
    }
    if let Some(tab_title) = cli.tab_title {
        let clean = velonzb_core::config::sanitize_tab_title(&tab_title);
        if !clean.is_empty() {
            cfg.set_tab_title(&clean);
        }
    }

    let bind_addr: SocketAddr = format!("{}:{}", cfg.http.host, cfg.http.port).parse()?;
    let api_key_preview = if cfg.http.api_key.is_ascii() && cfg.http.api_key.len() >= 12 {
        format!(
            "{}...{}",
            &cfg.http.api_key[..4],
            &cfg.http.api_key[cfg.http.api_key.len() - 4..]
        )
    } else {
        "****".to_string()
    };
    let base_path = cfg
        .http
        .base_path
        .trim_end_matches('/')
        .to_string();

    let data_dir = cfg.paths.data_dir.clone();
    let mgr = DownloadManager::new(cli.config.clone(), cfg)?;
    mgr.start();

    let app = build_app(Arc::clone(&mgr), &base_path);

    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        instance = %mgr.config_snapshot().effective_tab_title(),
        addr = %bind_addr,
        config = %cli.config.display(),
        sab_api = %format!("http://{bind_addr}{base_path}/api"),
        api_key = %api_key_preview,
        yenc_simd = %yenc::active_backend_name(mgr.config_snapshot().engine.simd_yenc),
        "VeloNZB server listening"
    );

    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    // Confirm clean startup to `docker-entrypoint.sh` (clears self-update crash-loop marker)
    velonzb_engine::mark_boot_verified(&data_dir);
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    mgr.shutdown().await;
    Ok(())
}

pub fn build_app(mgr: Arc<DownloadManager>, base_path: &str) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    let inner = Router::new()
        .route("/health", get(api::health_check))
        // Prometheus metrics exposition
        .route("/metrics", get(metrics::prometheus_metrics))
        // Drop-in SABnzbd API endpoints (Sonarr, Radarr, Lidarr, Readarr, Prowlarr)
        .route("/api", get(sab_api::sab_get).post(sab_api::sab_post))
        .route(
            "/sabnzbd/api",
            get(sab_api::sab_get).post(sab_api::sab_post),
        )
        // WebSocket live telemetry & queue stream
        .route("/api/v1/ws", get(ws::ws_handler))
        // Modern VeloNZB REST API (public auth routes merged alongside guarded API routes)
        .nest(
            "/api/v1",
            api::build_public_auth_router().merge(api::build_api_router(Arc::clone(&mgr))),
        )
        // Embedded React SPA
        .fallback(static_ui::serve_static_ui)
        .layer(DefaultBodyLimit::max(100 * 1024 * 1024))
        .layer(CompressionLayer::new())
        .layer(TraceLayer::new_for_http())
        .layer(cors)
        .with_state(mgr);

    if !base_path.is_empty() && base_path.starts_with('/') {
        Router::new().nest(base_path, inner)
    } else {
        inner
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut sig) = signal(SignalKind::terminate()) {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("Shutdown signal received, flushing article cache and database...");
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use serde_json::Value;
    use tower::ServiceExt;

    async fn read_json(resp: axum::response::Response) -> Value {
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn sabnzbd_drop_in_and_rest_api_compat() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg_path = tmp.path().join("config.toml");
        let mut cfg = AppConfig::default();
        cfg.http.api_key = "secretapikey123".into();
        cfg.http.nzb_key = "nzbonlykey456".into();
        cfg.paths.data_dir = tmp.path().join("data");
        cfg.paths.incomplete_dir = tmp.path().join("inc");
        cfg.paths.complete_dir = tmp.path().join("cmp");
        cfg.paths.nzb_backup_dir = tmp.path().join("bak");
        cfg.paths.scripts_dir = tmp.path().join("scripts");
        cfg.paths.watched_dir = tmp.path().join("watch");
        cfg.save(&cfg_path).unwrap();

        let mgr = DownloadManager::new(cfg_path, cfg).unwrap();
        let app = build_app(Arc::clone(&mgr), "");

        // 1. Health check
        let r = app
            .clone()
            .oneshot(Request::builder().uri("/health").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(read_json(r).await["status"], "ok");

        // 2. SABnzbd version (unauthenticated)
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api?mode=version&output=json")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(read_json(r).await["version"], "4.4.1");

        // 3. SABnzbd rejects wrong API key
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api?mode=queue&apikey=wrong")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(read_json(r).await["status"], false);

        // 4. SABnzbd get_config shape (used by Sonarr / Radarr)
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/sabnzbd/api?mode=get_config&apikey=secretapikey123")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = read_json(r).await;
        assert!(body["config"]["misc"]["complete_dir"].is_string());
        assert!(body["config"]["categories"].as_array().unwrap().len() >= 2);

        // 5. SABnzbd addfile multipart using NZB-only key
        let boundary = "----veloboundary";
        let nzb = r#"<?xml version="1.0"?><nzb><file poster="p" date="1760000000" subject='"a.bin" yEnc (1/1)'><groups><group>alt.test</group></groups><segments><segment bytes="1024" number="1">x1@test</segment></segments></file></nzb>"#;
        let mp_body = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"nzbfile\"; filename=\"sample.nzb\"\r\nContent-Type: application/x-nzb\r\n\r\n{nzb}\r\n--{boundary}--\r\n"
        );
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api?mode=addfile&cat=tv&apikey=nzbonlykey456")
                    .header("content-type", format!("multipart/form-data; boundary={boundary}"))
                    .body(Body::from(mp_body))
                    .unwrap(),
            )
            .await
            .unwrap();
        let add_res = read_json(r).await;
        assert_eq!(add_res["status"], true);
        let nzo_id = add_res["nzo_ids"][0].as_str().unwrap().to_string();
        assert!(nzo_id.starts_with("SABnzbd_nzo_"));

        // 6. Verify item appears in queue, pause it, then delete it
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api?mode=queue&apikey=secretapikey123")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let q = read_json(r).await;
        assert_eq!(q["queue"]["noofslots_total"], 1);
        assert_eq!(q["queue"]["slots"][0]["cat"], "tv");

        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api?mode=queue&name=pause&value={nzo_id}&apikey=secretapikey123"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(read_json(r).await["status"], true);

        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api?mode=queue&name=delete&value={nzo_id}&del_files=1&apikey=secretapikey123"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(read_json(r).await["status"], true);

        // 7. POST application/x-www-form-urlencoded + timed pause + qstatus + JSONP + server_stats
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from(
                        "mode=config&name=set_pause&value=15&apikey=secretapikey123",
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(read_json(r).await["status"], true);

        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api?mode=qstatus&apikey=secretapikey123")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let qs = read_json(r).await;
        assert_eq!(qs["paused"], true);
        assert_ne!(qs["pause_int"], "0");

        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api?mode=set_config&section=categories&keyword=radarr&dir=movies/4k&apikey=secretapikey123")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(read_json(r).await["status"], true);
        assert!(mgr.config_snapshot().find_category("radarr").is_some());

        // 8. REST API sabnzbd.ini 1-click migration endpoint
        let ini_payload = serde_json::json!({
            "ini": "[servers]\n[[eu]]\nhost = news.eu.example\nport = 563\nconnections = 20\nssl = 1\n",
            "options": { "import_servers": true, "import_categories": false }
        });
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/config/import-sabnzbd")
                    .header("content-type", "application/json")
                    .body(Body::from(ini_payload.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let imp = read_json(r).await;
        assert_eq!(imp["report"]["servers_imported"], 1);

        // 9. Prometheus /metrics endpoint
        let r = app
            .clone()
            .oneshot(Request::builder().uri("/metrics").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let metrics_txt = String::from_utf8(
            r.into_body().collect().await.unwrap().to_bytes().to_vec(),
        )
        .unwrap();
        assert!(metrics_txt.contains("velonzb_speed_bytes_per_second"));
        assert!(metrics_txt.contains("velonzb_server_health_score"));

        // 10. Server analytics & Sorter preview & NZB Inspector
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/servers/analytics?days=7")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(read_json(r).await["dates"].as_array().unwrap().len(), 7);

        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/sorters/preview")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "release_name": "Arrival.2016.2160p.BluRay.HDR10",
                            "category": "movies",
                            "ext": "mkv",
                            "sorter": {
                                "name": "Movies",
                                "kind": "movie",
                                "enabled": true,
                                "template": "{title} ({year})/{title} ({year}) [{quality}].{ext}"
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            read_json(r).await["rendered_relative_path"],
            "Arrival (2016)/Arrival (2016) [2160p BluRay HDR10].mkv"
        );

        let mp_inspect = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"inspect.nzb\"\r\nContent-Type: application/x-nzb\r\n\r\n{nzb}\r\n--{boundary}--\r\n"
        );
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/queue/inspect")
                    .header("content-type", format!("multipart/form-data; boundary={boundary}"))
                    .body(Body::from(mp_inspect))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(read_json(r).await["items"][0]["total_segments"], 1);

        // 11. PBKDF2 password login cookie + reverse-proxy auth
        let _ = mgr.update_config(|c| {
            c.http.require_auth_for_ui = true;
            c.http.auth_username = "cam".into();
            c.http.auth_password_hash = velonzb_core::auth::hash_password("hunter2pass");
            c.http.session_secret = velonzb_core::auth::generate_session_secret();
            c.http.trusted_proxy_header = "Remote-User".into();
            c.http.trusted_proxy_users = vec!["proxyadmin".into()];
            Ok(())
        });

        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/system/info")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);

        // Login with username/password -> receive HttpOnly session cookie
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"username":"cam","password":"hunter2pass"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let set_cookie = r
            .headers()
            .get("set-cookie")
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();

        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/system/info")
                    .header("cookie", set_cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);

        // Trusted reverse-proxy header
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/system/info")
                    .header("Remote-User", "proxyadmin")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn custom_tab_title_persists_and_injects_html_and_manifest() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg_path = tmp.path().join("config.toml");
        let mut cfg = AppConfig::default();
        cfg.http.api_key = "tabtitletestkey".into();
        cfg.paths.data_dir = tmp.path().join("data");
        cfg.paths.incomplete_dir = tmp.path().join("inc");
        cfg.paths.complete_dir = tmp.path().join("cmp");
        cfg.paths.nzb_backup_dir = tmp.path().join("bak");
        cfg.paths.scripts_dir = tmp.path().join("scripts");
        cfg.paths.watched_dir = tmp.path().join("watch");
        cfg.save(&cfg_path).unwrap();

        let mgr = DownloadManager::new(cfg_path.clone(), cfg).unwrap();
        let app = build_app(Arc::clone(&mgr), "");

        // Rename instance tab via PUT /api/v1/ui
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/ui")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"tabTitle":"  VeloNZB 4K\n  ","showSpeedInTitle":true}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let ui_res = read_json(r).await;
        assert_eq!(ui_res["tabTitle"], "VeloNZB 4K");

        // Reload from disk to verify persistence
        let reloaded = AppConfig::load_or_create(&cfg_path).unwrap();
        assert_eq!(reloaded.custom_tab_title().as_deref(), Some("VeloNZB 4K"));

        // system/info & unauthenticated auth/status both return tab_title
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/system/info")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let info_res = read_json(r).await;
        assert_eq!(info_res["tab_title"], "VeloNZB 4K");
        assert_eq!(info_res["prioritize_episodes_by_season_order"], false);

        // Toggle episode season-order prioritization via REST API and verify persistence + sort endpoint
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/queue/season-order")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"enabled":true}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(read_json(r).await["enabled"], true);

        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/queue/sort")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"sort":"episode","desc":false}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(read_json(r).await["ok"], true);

        let reloaded = AppConfig::load_or_create(&cfg_path).unwrap();
        assert!(reloaded.engine.prioritize_episodes_by_season_order);

        // Update status endpoint & updates config persistence
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/system/updates")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let upd_st = read_json(r).await;
        assert_eq!(upd_st["current_version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(upd_st["phase"], "idle");

        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PATCH")
                    .uri("/api/v1/config")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"updates":{"check_enabled":true,"check_interval_hours":12,"include_prereleases":false,"auto_update_on_idle":true,"github_repo":"TheKryptoBandit/VeloNZB"}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let patched_cfg = read_json(r).await;
        assert_eq!(patched_cfg["updates"]["auto_update_on_idle"], true);
        assert_eq!(patched_cfg["updates"]["check_interval_hours"], 12);

        // Linked sibling instances CRUD + secret redaction + live status empty check
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/instances")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"[{"id":"sib-1","name":"Movies","url":"http://127.0.0.1:9","web_url":"http://localhost:8282","api_key":"topsecretkey","enabled":true}]"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let insts = read_json(r).await;
        assert_eq!(insts[0]["name"], "Movies");
        assert_eq!(insts[0]["api_key"], "••••••••");

        // Saving back redacted placeholder preserves the real API key on disk
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/instances")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"[{"id":"sib-1","name":"Movies 4K","url":"http://127.0.0.1:9","web_url":"http://localhost:8282","api_key":"••••••••","enabled":true}]"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let reloaded_inst = AppConfig::load_or_create(&cfg_path).unwrap();
        assert_eq!(reloaded_inst.instances[0].api_key, "topsecretkey");
        assert_eq!(reloaded_inst.instances[0].name, "Movies 4K");

        let _ = mgr.update_config(|c| {
            c.http.require_auth_for_ui = true;
            Ok(())
        });
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/auth/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let auth_res = read_json(r).await;
        assert_eq!(auth_res["require_auth"], true);
        assert_eq!(auth_res["authenticated"], false);
        assert_eq!(auth_res["tab_title"], "VeloNZB 4K");

        // Served index.html and manifest.webmanifest reflect the custom tab title
        let r = app
            .clone()
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let html = String::from_utf8(
            r.into_body().collect().await.unwrap().to_bytes().to_vec(),
        )
        .unwrap();
        assert!(html.contains("<title>VeloNZB 4K</title>"));
        assert!(html.contains(r#"<meta name="velonzb-tab-title" content="VeloNZB 4K" data-injected="1" />"#));

        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/manifest.webmanifest")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let manifest = read_json(r).await;
        assert_eq!(manifest["name"], "VeloNZB 4K");
        assert_eq!(manifest["short_name"], "VeloNZB 4K");
    }

    #[tokio::test]
    async fn shared_fleet_overview_and_sibling_proxy_end_to_end() {
        // Spin up sibling instance B with UI auth enabled so proxy must inject X-Api-Key
        let tmp_b = tempfile::tempdir().unwrap();
        let cfg_b_path = tmp_b.path().join("config.toml");
        let mut cfg_b = AppConfig::default();
        cfg_b.http.api_key = "moviessecretkey999".into();
        cfg_b.http.require_auth_for_ui = true;
        cfg_b.set_tab_title("VeloNZB Movies");
        cfg_b.paths.data_dir = tmp_b.path().join("data");
        cfg_b.paths.incomplete_dir = tmp_b.path().join("inc");
        cfg_b.paths.complete_dir = tmp_b.path().join("cmp");
        cfg_b.paths.nzb_backup_dir = tmp_b.path().join("bak");
        cfg_b.paths.scripts_dir = tmp_b.path().join("scripts");
        cfg_b.paths.watched_dir = tmp_b.path().join("watch");
        cfg_b.save(&cfg_b_path).unwrap();
        let mgr_b = DownloadManager::new(cfg_b_path, cfg_b).unwrap();

        let nzb_bytes = br#"<?xml version="1.0"?><nzb><file poster="p" date="1760000000" subject='"movie.mkv" yEnc (1/1)'><groups><group>alt.test</group></groups><segments><segment bytes="4096" number="1">m1@test</segment></segments></file></nzb>"#;
        let movie_job = mgr_b
            .add_nzb_bytes(
                nzb_bytes,
                "Dune.2021.2160p.nzb",
                velonzb_core::models::AddNzbOptions {
                    category: Some("movies".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();

        let listener_b = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_b = listener_b.local_addr().unwrap();
        let app_b = build_app(Arc::clone(&mgr_b), "");
        let srv_b = tokio::spawn(async move {
            let _ = axum::serve(listener_b, app_b).await;
        });

        // Create primary instance A pointing to sibling B
        let tmp_a = tempfile::tempdir().unwrap();
        let cfg_a_path = tmp_a.path().join("config.toml");
        let mut cfg_a = AppConfig::default();
        cfg_a.http.api_key = "tvsecretkey111".into();
        cfg_a.set_tab_title("VeloNZB TV");
        cfg_a.paths.data_dir = tmp_a.path().join("data");
        cfg_a.paths.incomplete_dir = tmp_a.path().join("inc");
        cfg_a.paths.complete_dir = tmp_a.path().join("cmp");
        cfg_a.paths.nzb_backup_dir = tmp_a.path().join("bak");
        cfg_a.paths.scripts_dir = tmp_a.path().join("scripts");
        cfg_a.paths.watched_dir = tmp_a.path().join("watch");
        cfg_a.instances.push(velonzb_core::config::SiblingInstanceConfig {
            id: "movies".into(),
            name: "Movies".into(),
            url: format!("http://{addr_b}"),
            web_url: format!("http://{addr_b}"),
            api_key: "moviessecretkey999".into(),
            enabled: true,
        });
        cfg_a.save(&cfg_a_path).unwrap();
        let mgr_a = DownloadManager::new(cfg_a_path, cfg_a).unwrap();
        let app_a = build_app(Arc::clone(&mgr_a), "");

        // 1. Aggregated fleet overview returns self + sibling + merged queue
        let r = app_a
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/instances/overview")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let ov = read_json(r).await;
        assert_eq!(ov["online_count"], 2);
        assert_eq!(ov["total_count"], 2);
        assert_eq!(ov["combined_queue_count"], 1);
        assert_eq!(ov["instances"][0]["name"], "VeloNZB TV");
        assert_eq!(ov["instances"][1]["name"], "VeloNZB Movies");
        assert_eq!(ov["jobs"].as_array().unwrap().len(), 1);
        assert_eq!(ov["jobs"][0]["instance_id"], "movies");
        assert_eq!(ov["jobs"][0]["job"]["id"], movie_job.id);

        // 2. Fleet-wide pause-all & resume-all control both A and B
        let r = app_a
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/instances/pause-all")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert!(mgr_a.is_paused());
        assert!(mgr_b.is_paused());

        let r = app_a
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/instances/resume-all")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert!(!mgr_a.is_paused());
        assert!(!mgr_b.is_paused());

        // 3. Server-side sibling proxy injects B's API key & forwards GET + POST mutations
        let r = app_a
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/instances/movies/proxy/system/info")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(read_json(r).await["tab_title"], "VeloNZB Movies");

        let r = app_a
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/instances/movies/proxy/queue/{}/pause", movie_job.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(read_json(r).await["status"], "paused");

        // 4. Security: proxy blocks traversal, auth routes, nested proxy chains, and hop loops
        for bad_uri in [
            "/api/v1/instances/movies/proxy/auth/login",
            "/api/v1/instances/movies/proxy/instances/other/proxy/system/info",
        ] {
            let r = app_a
                .clone()
                .oneshot(Request::builder().uri(bad_uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::BAD_REQUEST, "expected 400 for {bad_uri}");
        }
        assert!(fleet::sanitize_proxy_subpath("../secret").is_err());
        let r = app_a
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/instances/movies/proxy/system/info")
                    .header("x-velonzb-proxy-hop", "1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::BAD_REQUEST);

        srv_b.abort();
    }
}
