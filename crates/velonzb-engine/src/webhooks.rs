use chrono::Utc;
use hmac::{Hmac, Mac};
use reqwest::Client;
use serde_json::{json, Value};
use sha2::Sha256;
use std::time::Duration;
use velonzb_core::config::WebhookConfig;
use velonzb_core::models::{WebhookEvent, WebhookProvider};

type HmacSha256 = Hmac<Sha256>;

#[derive(Clone)]
pub struct WebhookDispatcher {
    client: Client,
}

impl Default for WebhookDispatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl WebhookDispatcher {
    pub fn new() -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent("VeloNZB/0.1")
            .build()
            .unwrap_or_else(|_| Client::new());
        Self { client }
    }

    pub fn dispatch_many(
        &self,
        hooks: Vec<WebhookConfig>,
        event: WebhookEvent,
        title: String,
        message: String,
        details: Value,
    ) {
        for hook in hooks {
            if !hook.enabled || hook.url.trim().is_empty() {
                continue;
            }
            if event != WebhookEvent::Test && !hook.events.contains(&event) {
                continue;
            }
            let dispatcher = self.clone();
            let t = title.clone();
            let m = message.clone();
            let d = details.clone();
            tokio::spawn(async move {
                let mut delay = Duration::from_secs(1);
                for attempt in 1..=3 {
                    match dispatcher.send_one(&hook, event, &t, &m, &d).await {
                        Ok(()) => return,
                        Err(err) => {
                            tracing::warn!(
                                webhook = %hook.name,
                                attempt,
                                error = %err,
                                "webhook delivery failed"
                            );
                            if attempt < 3 {
                                tokio::time::sleep(delay).await;
                                delay *= 3;
                            }
                        }
                    }
                }
            });
        }
    }

    pub async fn send_one(
        &self,
        hook: &WebhookConfig,
        event: WebhookEvent,
        title: &str,
        message: &str,
        details: &Value,
    ) -> Result<(), String> {
        let event_name = serde_json::to_value(event)
            .ok()
            .and_then(|v| v.as_str().map(|s| s.to_string()))
            .unwrap_or_else(|| "event".to_string());

        let color = match event {
            WebhookEvent::JobCompleted | WebhookEvent::DirectUnpackDone => 0x10B981u32,
            WebhookEvent::JobFailed | WebhookEvent::DiskLow | WebhookEvent::ServerDown => {
                0xEF4444u32
            }
            WebhookEvent::RepairStarted | WebhookEvent::JobRejected => 0xF59E0Bu32,
            _ => 0x22D3EEu32,
        };

        let payload = match hook.provider {
            WebhookProvider::Discord => json!({
                "username": "VeloNZB",
                "embeds": [{
                    "title": title,
                    "description": message,
                    "color": color,
                    "timestamp": Utc::now().to_rfc3339(),
                    "footer": { "text": format!("VeloNZB • {event_name}") }
                }]
            }),
            WebhookProvider::Slack => json!({
                "text": format!("*{title}*\n{message}"),
                "blocks": [
                    {
                        "type": "section",
                        "text": { "type": "mrkdwn", "text": format!("*{title}*\n{message}") }
                    },
                    {
                        "type": "context",
                        "elements": [{ "type": "mrkdwn", "text": format!("VeloNZB • `{event_name}`") }]
                    }
                ]
            }),
            WebhookProvider::Gotify => json!({
                "title": title,
                "message": message,
                "priority": match event {
                    WebhookEvent::JobFailed | WebhookEvent::DiskLow | WebhookEvent::ServerDown => 8,
                    _ => 5
                }
            }),
            WebhookProvider::Pushover => json!({
                "token": hook.gotify_token.clone().unwrap_or_default(),
                "user": hook.pushover_user.clone().unwrap_or_default(),
                "title": title,
                "message": message,
            }),
            WebhookProvider::Generic => json!({
                "source": "velonzb",
                "event": event_name,
                "title": title,
                "message": message,
                "timestamp": Utc::now().to_rfc3339(),
                "details": details,
            }),
        };

        let body_bytes =
            serde_json::to_vec(&payload).map_err(|e| format!("serialize payload: {e}"))?;

        let mut req = self
            .client
            .post(hook.url.trim())
            .header("Content-Type", "application/json")
            .header("X-VeloNZB-Event", &event_name);

        if hook.provider == WebhookProvider::Gotify {
            if let Some(ref tok) = hook.gotify_token {
                if !tok.is_empty() {
                    req = req.header("X-Gotify-Key", tok);
                }
            }
        }

        if let Some(ref secret) = hook.secret {
            if !secret.is_empty() {
                if let Ok(mut mac) = HmacSha256::new_from_slice(secret.as_bytes()) {
                    mac.update(&body_bytes);
                    let sig = hex::encode(mac.finalize().into_bytes());
                    req = req.header("X-VeloNZB-Signature-256", format!("sha256={sig}"));
                }
            }
        }

        for (k, v) in &hook.headers {
            if !k.trim().is_empty() {
                req = req.header(k.trim(), v.as_str());
            }
        }

        let resp = req
            .body(body_bytes)
            .send()
            .await
            .map_err(|e| format!("HTTP send failed: {e}"))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(format!("HTTP {status}: {}", text.chars().take(200).collect::<String>()));
        }
        Ok(())
    }
}
