use chrono::{DateTime, Utc};
use quick_xml::events::Event;
use quick_xml::Reader;
use regex::Regex;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use velonzb_core::config::RssFeedConfig;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RssItem {
    pub guid: String,
    pub title: String,
    pub link: String,
    pub size_bytes: Option<u64>,
    pub published_at: Option<DateTime<Utc>>,
    pub category: Option<String>,
    pub matched: bool,
    pub match_reason: String,
    pub already_seen: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RssFeedStatus {
    pub feed_id: String,
    pub last_checked: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub items_found: usize,
    pub items_matched_session: u64,
}

pub async fn fetch_and_parse_feed(
    client: &Client,
    feed: &RssFeedConfig,
) -> Result<Vec<RssItem>, String> {
    if feed.url.trim().is_empty() {
        return Err("RSS URL is empty".into());
    }
    let resp = client
        .get(feed.url.trim())
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| format!("RSS fetch failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("RSS HTTP {}", resp.status()));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("RSS body read failed: {e}"))?;
    parse_rss_xml(&bytes, feed)
}

pub fn parse_rss_xml(xml: &[u8], feed: &RssFeedConfig) -> Result<Vec<RssItem>, String> {
    let include_res: Vec<Regex> = feed
        .include_regex
        .iter()
        .filter(|s| !s.trim().is_empty())
        .map(|s| Regex::new(s).map_err(|e| format!("invalid include regex '{s}': {e}")))
        .collect::<Result<_, _>>()?;

    let exclude_res: Vec<Regex> = feed
        .exclude_regex
        .iter()
        .filter(|s| !s.trim().is_empty())
        .map(|s| Regex::new(s).map_err(|e| format!("invalid exclude regex '{s}': {e}")))
        .collect::<Result<_, _>>()?;

    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(true);
    reader.config_mut().expand_empty_elements = true;

    let mut buf = Vec::with_capacity(4096);
    let mut items = Vec::new();
    let mut in_item = false;
    let mut active_tag = String::new();
    let mut text = String::new();

    let mut title = String::new();
    let mut guid = String::new();
    let mut link = String::new();
    let mut enclosure_url = String::new();
    let mut size_bytes: Option<u64> = None;
    let mut pub_date: Option<DateTime<Utc>> = None;
    let mut category: Option<String> = None;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let tag = String::from_utf8_lossy(e.local_name().as_ref()).to_lowercase();
                if tag == "item" || tag == "entry" {
                    in_item = true;
                    title.clear();
                    guid.clear();
                    link.clear();
                    enclosure_url.clear();
                    size_bytes = None;
                    pub_date = None;
                    category = None;
                } else if in_item {
                    match tag.as_str() {
                        "enclosure" => {
                            for attr in e.attributes().flatten() {
                                match attr.key.as_ref() {
                                    b"url" => {
                                        enclosure_url = attr
                                            .unescape_value()
                                            .map(|s| s.into_owned())
                                            .unwrap_or_default();
                                    }
                                    b"length" => {
                                        if let Ok(v) = attr.unescape_value() {
                                            if let Ok(n) = v.parse::<u64>() {
                                                size_bytes = Some(n);
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        "attr" => {
                            // Newznab <newznab:attr name="size" value="..."/>
                            let mut aname = String::new();
                            let mut aval = String::new();
                            for attr in e.attributes().flatten() {
                                match attr.key.as_ref() {
                                    b"name" => {
                                        aname = attr
                                            .unescape_value()
                                            .map(|s| s.to_lowercase())
                                            .unwrap_or_default();
                                    }
                                    b"value" => {
                                        aval = attr
                                            .unescape_value()
                                            .map(|s| s.into_owned())
                                            .unwrap_or_default();
                                    }
                                    _ => {}
                                }
                            }
                            if aname == "size" {
                                if let Ok(n) = aval.parse::<u64>() {
                                    size_bytes = Some(n);
                                }
                            }
                        }
                        "link" => {
                            for attr in e.attributes().flatten() {
                                if attr.key.as_ref() == b"href" {
                                    if let Ok(v) = attr.unescape_value() {
                                        link = v.into_owned();
                                    }
                                }
                            }
                            active_tag = tag;
                            text.clear();
                        }
                        _ => {
                            active_tag = tag;
                            text.clear();
                        }
                    }
                }
            }
            Ok(Event::Text(e)) if in_item => {
                if let Ok(t) = e.unescape() {
                    text.push_str(&t);
                }
            }
            Ok(Event::CData(e)) if in_item => {
                text.push_str(&String::from_utf8_lossy(e.as_ref()));
            }
            Ok(Event::End(ref e)) => {
                let tag = String::from_utf8_lossy(e.local_name().as_ref()).to_lowercase();
                if tag == "item" || tag == "entry" {
                    let final_link = if !enclosure_url.is_empty() {
                        enclosure_url.clone()
                    } else {
                        link.clone()
                    };
                    let final_guid = if !guid.is_empty() {
                        guid.clone()
                    } else if !final_link.is_empty() {
                        final_link.clone()
                    } else {
                        title.clone()
                    };
                    if !title.is_empty() && !final_link.is_empty() {
                        let (matched, reason) = evaluate_rss_filters(
                            &title,
                            size_bytes,
                            pub_date,
                            feed,
                            &include_res,
                            &exclude_res,
                        );
                        items.push(RssItem {
                            guid: final_guid,
                            title: title.clone(),
                            link: final_link,
                            size_bytes,
                            published_at: pub_date,
                            category: category.clone(),
                            matched,
                            match_reason: reason,
                            already_seen: false,
                        });
                    }
                    in_item = false;
                } else if in_item && tag == active_tag {
                    let val = text.trim().to_string();
                    match tag.as_str() {
                        "title" => title = val,
                        "guid" | "id" => guid = val,
                        "link" if !val.is_empty() => link = val,
                        "pubdate" | "published" | "updated" => {
                            pub_date = DateTime::parse_from_rfc2822(&val)
                                .or_else(|_| DateTime::parse_from_rfc3339(&val))
                                .ok()
                                .map(|d| d.with_timezone(&Utc));
                        }
                        "category" if category.is_none() => category = Some(val),
                        "size" if size_bytes.is_none() => size_bytes = val.parse().ok(),
                        _ => {}
                    }
                    active_tag.clear();
                    text.clear();
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("RSS XML parse error: {e}")),
            _ => {}
        }
        buf.clear();
    }

    Ok(items)
}

fn evaluate_rss_filters(
    title: &str,
    size_bytes: Option<u64>,
    pub_date: Option<DateTime<Utc>>,
    feed: &RssFeedConfig,
    includes: &[Regex],
    excludes: &[Regex],
) -> (bool, String) {
    if !includes.is_empty() && !includes.iter().any(|r| r.is_match(title)) {
        return (false, "did not match include regex".into());
    }
    for ex in excludes {
        if ex.is_match(title) {
            return (false, format!("excluded by /{}/", ex.as_str()));
        }
    }
    if let Some(bytes) = size_bytes {
        let mb = bytes / (1024 * 1024);
        if let Some(min_mb) = feed.min_size_mb {
            if mb < min_mb {
                return (false, format!("size {mb} MiB < min {min_mb} MiB"));
            }
        }
        if let Some(max_mb) = feed.max_size_mb {
            if max_mb > 0 && mb > max_mb {
                return (false, format!("size {mb} MiB > max {max_mb} MiB"));
            }
        }
    }
    if let (Some(dt), Some(max_days)) = (pub_date, feed.max_age_days) {
        let age = (Utc::now() - dt).num_days();
        if max_days > 0 && age > max_days as i64 {
            return (false, format!("age {age}d > max {max_days}d"));
        }
    }
    (true, "matched".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_newznab_rss_and_filters() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <rss version="2.0" xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/">
          <channel>
            <item>
              <title>Debian.13.amd64.ISO</title>
              <guid>id-1</guid>
              <enclosure url="https://idx.example/getnzb/1" length="734003200" type="application/x-nzb"/>
            </item>
            <item>
              <title>Debian.13.CAM.FAKE</title>
              <guid>id-2</guid>
              <link>https://idx.example/getnzb/2</link>
              <newznab:attr name="size" value="52428800"/>
            </item>
          </channel>
        </rss>"#;

        let feed = RssFeedConfig {
            include_regex: vec!["(?i)debian".into()],
            exclude_regex: vec!["(?i)fake|cam".into()],
            min_size_mb: Some(100),
            ..Default::default()
        };

        let items = parse_rss_xml(xml.as_bytes(), &feed).unwrap();
        assert_eq!(items.len(), 2);
        assert!(items[0].matched);
        assert!(!items[1].matched);
    }
}
