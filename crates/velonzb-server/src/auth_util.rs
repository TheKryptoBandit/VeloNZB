use axum::http::{header, HeaderMap};
use velonzb_core::auth;
use velonzb_core::config::HttpConfig;

pub const SESSION_COOKIE_NAME: &str = "velonzb_session";

#[derive(Debug, Clone)]
pub struct AuthIdentity {
    pub user: String,
    pub method: &'static str,
}

/// Evaluates credentials from API key header, Bearer token, query apikey, HMAC session cookie,
/// or configured trusted reverse-proxy header.
pub fn resolve_identity(
    headers: &HeaderMap,
    query_apikey: Option<&str>,
    cfg: &HttpConfig,
) -> Option<AuthIdentity> {
    // 1. X-Api-Key or Authorization: Bearer
    let header_key = headers
        .get("x-api-key")
        .and_then(|v| v.to_str().ok())
        .or_else(|| {
            headers
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.strip_prefix("Bearer "))
        })
        .or(query_apikey);

    if let Some(k) = header_key {
        if auth::constant_time_eq(k.trim(), &cfg.api_key) {
            return Some(AuthIdentity {
                user: "api-key".to_string(),
                method: "api_key",
            });
        }
    }

    // 2. Signed HttpOnly session cookie
    if let Some(cookie_val) = extract_cookie(headers, SESSION_COOKIE_NAME) {
        if let Some(user) = auth::verify_session_token(&cookie_val, &cfg.session_secret) {
            return Some(AuthIdentity {
                user,
                method: "session",
            });
        }
    }

    // 3. Trusted reverse-proxy auth header (e.g. Remote-User, X-Auth-Request-User)
    let proxy_hdr = cfg.trusted_proxy_header.trim();
    if !proxy_hdr.is_empty() {
        if let Some(raw_user) = headers
            .get(proxy_hdr)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            let allowed = cfg.trusted_proxy_users.is_empty()
                || cfg
                    .trusted_proxy_users
                    .iter()
                    .any(|u| u.eq_ignore_ascii_case(raw_user));
            if allowed {
                return Some(AuthIdentity {
                    user: raw_user.to_string(),
                    method: "proxy_header",
                });
            }
        }
    }

    None
}

pub fn extract_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    for val in headers.get_all(header::COOKIE) {
        let Ok(s) = val.to_str() else {
            continue;
        };
        for pair in s.split(';') {
            let trimmed = pair.trim();
            if let Some((k, v)) = trimmed.split_once('=') {
                if k.trim() == name {
                    let clean = v.trim();
                    if !clean.is_empty() {
                        return Some(clean.to_string());
                    }
                }
            }
        }
    }
    None
}

pub fn is_https_request(headers: &HeaderMap) -> bool {
    headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.eq_ignore_ascii_case("https"))
        .unwrap_or(false)
}
