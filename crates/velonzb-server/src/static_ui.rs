use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use rust_embed::Embed;
use std::sync::Arc;
use velonzb_engine::DownloadManager;

#[derive(Embed)]
#[folder = "../../web/dist"]
struct UiAssets;

pub async fn serve_static_ui(
    State(mgr): State<Arc<DownloadManager>>,
    uri: Uri,
) -> Response {
    let raw_path = uri.path().trim_start_matches('/');
    let path = if raw_path.is_empty() {
        "index.html"
    } else {
        raw_path
    };

    if path == "index.html" {
        if let Some(index) = UiAssets::get("index.html") {
            return index_html_response(&mgr, index.data.as_ref());
        }
    }

    if path == "manifest.webmanifest" {
        if let Some(manifest) = UiAssets::get("manifest.webmanifest") {
            return manifest_response(&mgr, manifest.data.as_ref());
        }
    }

    if let Some(file) = UiAssets::get(path) {
        return asset_response(path, file.data.into_owned());
    }

    // SPA client-side route fallback (do not intercept missing API/asset paths)
    if !path.starts_with("api/") && !path.starts_with("assets/") {
        if let Some(index) = UiAssets::get("index.html") {
            return index_html_response(&mgr, index.data.as_ref());
        }
    }

    (StatusCode::NOT_FOUND, "Not Found").into_response()
}

fn index_html_response(mgr: &DownloadManager, raw: &[u8]) -> Response {
    let custom_title = mgr.config_snapshot().custom_tab_title();
    let bytes = match std::str::from_utf8(raw) {
        Ok(html) => render_index_html(html, custom_title.as_deref()).into_bytes(),
        Err(_) => raw.to_vec(),
    };
    asset_response("index.html", bytes)
}

fn manifest_response(mgr: &DownloadManager, raw: &[u8]) -> Response {
    let custom_title = mgr.config_snapshot().custom_tab_title();
    let bytes = render_manifest(raw, custom_title.as_deref());
    asset_response("manifest.webmanifest", bytes)
}

fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

fn replace_tag_by_prefix(html: &str, prefix: &str, replacement: &str) -> Option<String> {
    let start = html.find(prefix)?;
    let end_rel = html[start..].find('>')?;
    let end = start + end_rel + 1;
    Some(format!("{}{}{}", &html[..start], replacement, &html[end..]))
}

pub(crate) fn render_index_html(template: &str, custom_title: Option<&str>) -> String {
    let escaped_custom = custom_title.map(escape_html).unwrap_or_default();
    let meta_tag = format!(
        r#"<meta name="velonzb-tab-title" content="{escaped_custom}" data-injected="1" />"#
    );

    let mut html = replace_tag_by_prefix(template, r#"<meta name="velonzb-tab-title""#, &meta_tag)
        .unwrap_or_else(|| {
            if let Some(head_end) = template.find("</head>") {
                format!(
                    "{}    {}\n  {}",
                    &template[..head_end],
                    meta_tag,
                    &template[head_end..]
                )
            } else {
                template.to_string()
            }
        });

    if !escaped_custom.is_empty() {
        if let (Some(t_start), Some(t_end)) = (html.find("<title>"), html.find("</title>")) {
            if t_start < t_end {
                html = format!(
                    "{}<title>{}</title>{}",
                    &html[..t_start],
                    escaped_custom,
                    &html[t_end + "</title>".len()..]
                );
            }
        }
        let apple_tag = format!(
            r#"<meta name="apple-mobile-web-app-title" content="{escaped_custom}" />"#
        );
        if let Some(updated) =
            replace_tag_by_prefix(&html, r#"<meta name="apple-mobile-web-app-title""#, &apple_tag)
        {
            html = updated;
        }
    }

    html
}

pub(crate) fn render_manifest(raw: &[u8], custom_title: Option<&str>) -> Vec<u8> {
    let Some(title) = custom_title else {
        return raw.to_vec();
    };
    match serde_json::from_slice::<serde_json::Value>(raw) {
        Ok(mut val) => {
            if let Some(obj) = val.as_object_mut() {
                obj.insert(
                    "name".to_string(),
                    serde_json::Value::String(title.to_string()),
                );
                obj.insert(
                    "short_name".to_string(),
                    serde_json::Value::String(title.to_string()),
                );
            }
            serde_json::to_vec_pretty(&val).unwrap_or_else(|_| raw.to_vec())
        }
        Err(_) => raw.to_vec(),
    }
}

fn asset_response(path: &str, bytes: Vec<u8>) -> Response {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let cache = if path.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-store, no-cache, must-revalidate"
    };

    let mut resp = Response::new(Body::from(bytes));
    *resp.status_mut() = StatusCode::OK;
    if let Ok(ct) = HeaderValue::from_str(mime.as_ref()) {
        resp.headers_mut().insert(header::CONTENT_TYPE, ct);
    }
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_HTML: &str = r#"<!doctype html>
<html>
  <head>
    <meta name="apple-mobile-web-app-title" content="VeloNZB" />
    <meta name="velonzb-tab-title" content="" />
    <title>VeloNZB — SIMD Usenet Engine</title>
  </head>
</html>"#;

    #[test]
    fn renders_default_html_with_injected_empty_meta() {
        let out = render_index_html(SAMPLE_HTML, None);
        assert!(out.contains(r#"<meta name="velonzb-tab-title" content="" data-injected="1" />"#));
        assert!(out.contains("<title>VeloNZB — SIMD Usenet Engine</title>"));
        assert!(out.contains(r#"<meta name="apple-mobile-web-app-title" content="VeloNZB" />"#));
    }

    #[test]
    fn renders_custom_tab_title_and_escapes_html() {
        let out = render_index_html(SAMPLE_HTML, Some(r#"VeloNZB <4K> & "TV""#));
        assert!(out.contains("<title>VeloNZB &lt;4K&gt; &amp; &quot;TV&quot;</title>"));
        assert!(out.contains(
            r#"<meta name="apple-mobile-web-app-title" content="VeloNZB &lt;4K&gt; &amp; &quot;TV&quot;" />"#
        ));
        assert!(out.contains(
            r#"<meta name="velonzb-tab-title" content="VeloNZB &lt;4K&gt; &amp; &quot;TV&quot;" data-injected="1" />"#
        ));
    }

    #[test]
    fn renders_custom_manifest_names() {
        let raw = r#"{"name":"VeloNZB — SIMD Usenet Engine","short_name":"VeloNZB"}"#.as_bytes();
        let out = render_manifest(raw, Some("Seedbox NZB"));
        let parsed: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(parsed["name"], "Seedbox NZB");
        assert_eq!(parsed["short_name"], "Seedbox NZB");
    }
}
