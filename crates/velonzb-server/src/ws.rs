use crate::auth_util;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use std::sync::Arc;
use tokio::sync::broadcast::error::RecvError;
use velonzb_core::models::WsEvent;
use velonzb_engine::DownloadManager;

#[derive(Deserialize)]
pub struct WsQuery {
    pub apikey: Option<String>,
}

pub async fn ws_handler(
    State(mgr): State<Arc<DownloadManager>>,
    headers: HeaderMap,
    Query(q): Query<WsQuery>,
    ws: WebSocketUpgrade,
) -> impl IntoResponse {
    let cfg = mgr.config_snapshot();
    if cfg.http.require_auth_for_ui
        && auth_util::resolve_identity(&headers, q.apikey.as_deref(), &cfg.http).is_none()
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    ws.on_upgrade(move |socket| handle_socket(socket, mgr))
        .into_response()
}

async fn handle_socket(socket: WebSocket, mgr: Arc<DownloadManager>) {
    let (mut sender, mut receiver) = socket.split();

    // Send immediate initial hydration payload so UI renders with zero blank delay
    let init_events: Vec<WsEvent> = {
        let mut list = Vec::new();
        if let Some(latest) = mgr.telemetry().latest() {
            list.push(WsEvent::Telemetry(latest));
        }
        if let Ok(q) = mgr.list_queue_views() {
            list.push(WsEvent::QueueSnapshot(q));
        }
        list.push(WsEvent::ServersUpdated(mgr.server_stats()));
        list
    };

    for ev in init_events {
        if let Ok(txt) = serde_json::to_string(&ev) {
            if sender.send(Message::Text(txt.into())).await.is_err() {
                return;
            }
        }
    }

    let mut rx = mgr.telemetry().subscribe();

    let send_task = tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    if let Ok(txt) = serde_json::to_string(&ev) {
                        if sender.send(Message::Text(txt.into())).await.is_err() {
                            break;
                        }
                    }
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            }
        }
    });

    // Drain client messages (pings / close)
    while let Some(msg) = receiver.next().await {
        match msg {
            Ok(Message::Close(_)) | Err(_) => break,
            _ => {}
        }
    }
    send_task.abort();
}
