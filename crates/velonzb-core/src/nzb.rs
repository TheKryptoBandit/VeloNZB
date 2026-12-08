use crate::error::{Result, VeloError};
use crate::models::FileKind;
use chrono::Utc;
use flate2::read::GzDecoder;
use quick_xml::events::Event;
use quick_xml::Reader;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::OnceLock;

#[derive(Debug, Clone)]
pub struct ParsedNzb {
    pub title: Option<String>,
    pub password: Option<String>,
    pub category_hint: Option<String>,
    pub meta: HashMap<String, String>,
    pub files: Vec<ParsedNzbFile>,
    pub groups: Vec<String>,
    pub total_bytes: u64,
    pub par2_recovery_bytes: u64,
    pub total_segments: u32,
    pub avg_age_days: f32,
    pub primary_poster: String,
    pub has_par2: bool,
    pub extensions: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ParsedNzbFile {
    pub filename: String,
    pub subject: String,
    pub poster: String,
    pub posted_at: i64,
    pub groups: Vec<String>,
    pub segments: Vec<ParsedSegment>,
    pub total_bytes: u64,
    pub kind: FileKind,
    pub par2_blocks: u32,
}

#[derive(Debug, Clone)]
pub struct ParsedSegment {
    pub number: u32,
    pub bytes: u64,
    pub message_id: String,
}

/// Parses an NZB file (automatically decompressing gzip-encoded `.nzb.gz` payloads).
pub fn parse_nzb_bytes(raw: &[u8], fallback_filename: &str) -> Result<ParsedNzb> {
    let owned;
    let xml_bytes: &[u8] = if raw.len() >= 2 && raw[0] == 0x1F && raw[1] == 0x8B {
        let mut decoder = GzDecoder::new(raw);
        let mut buf = Vec::new();
        decoder
            .read_to_end(&mut buf)
            .map_err(|e| VeloError::NzbParse(format!("invalid gzipped NZB: {e}")))?;
        owned = buf;
        &owned
    } else {
        raw
    };

    let mut reader = Reader::from_reader(xml_bytes);
    reader.config_mut().trim_text(true);
    reader.config_mut().expand_empty_elements = true;

    let mut meta: HashMap<String, String> = HashMap::new();
    let mut files: Vec<ParsedNzbFile> = Vec::new();
    let mut all_groups: HashSet<String> = HashSet::new();

    let mut current_meta_type: Option<String> = None;
    let mut current_file: Option<ParsedNzbFile> = None;
    let mut in_group = false;
    let mut current_segment: Option<(u32, u64)> = None;
    let mut text_buf = String::new();
    let mut xml_buf = Vec::with_capacity(4096);
    let mut seen_names: HashMap<String, u32> = HashMap::new();

    loop {
        match reader.read_event_into(&mut xml_buf) {
            Ok(Event::Start(ref e)) => {
                let name = e.name();
                match name.as_ref() {
                    b"meta" => {
                        current_meta_type = None;
                        text_buf.clear();
                        for attr in e.attributes().flatten() {
                            if attr.key.as_ref() == b"type" {
                                current_meta_type =
                                    attr.unescape_value().ok().map(|s| s.to_lowercase());
                            }
                        }
                    }
                    b"file" => {
                        let mut poster = String::new();
                        let mut subject = String::new();
                        let mut posted_at = Utc::now().timestamp();
                        for attr in e.attributes().flatten() {
                            match attr.key.as_ref() {
                                b"poster" => {
                                    poster = attr
                                        .unescape_value()
                                        .map(|s| s.into_owned())
                                        .unwrap_or_default();
                                }
                                b"subject" => {
                                    subject = attr
                                        .unescape_value()
                                        .map(|s| s.into_owned())
                                        .unwrap_or_default();
                                }
                                b"date" => {
                                    if let Ok(v) = attr.unescape_value() {
                                        posted_at = v.parse().unwrap_or(posted_at);
                                    }
                                }
                                _ => {}
                            }
                        }
                        let mut filename = extract_filename_from_subject(&subject, files.len());
                        let lower = filename.to_lowercase();
                        let count = seen_names.entry(lower).or_insert(0);
                        if *count > 0 {
                            filename = format!("{}_{}", count, filename);
                        }
                        *count += 1;

                        let (kind, par2_blocks) = classify_filename(&filename);
                        current_file = Some(ParsedNzbFile {
                            filename,
                            subject,
                            poster,
                            posted_at,
                            groups: Vec::new(),
                            segments: Vec::new(),
                            total_bytes: 0,
                            kind,
                            par2_blocks,
                        });
                    }
                    b"group" => {
                        in_group = true;
                        text_buf.clear();
                    }
                    b"segment" => {
                        let mut number = 1u32;
                        let mut bytes = 0u64;
                        for attr in e.attributes().flatten() {
                            match attr.key.as_ref() {
                                b"number" => {
                                    if let Ok(v) = attr.unescape_value() {
                                        number = v.parse().unwrap_or(1);
                                    }
                                }
                                b"bytes" => {
                                    if let Ok(v) = attr.unescape_value() {
                                        bytes = v.parse().unwrap_or(0);
                                    }
                                }
                                _ => {}
                            }
                        }
                        current_segment = Some((number, bytes));
                        text_buf.clear();
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(e)) => {
                if current_meta_type.is_some() || in_group || current_segment.is_some() {
                    if let Ok(t) = e.unescape() {
                        text_buf.push_str(&t);
                    }
                }
            }
            Ok(Event::CData(e)) => {
                if current_meta_type.is_some() || in_group || current_segment.is_some() {
                    text_buf.push_str(&String::from_utf8_lossy(e.as_ref()));
                }
            }
            Ok(Event::End(ref e)) => match e.name().as_ref() {
                b"meta" => {
                    if let Some(key) = current_meta_type.take() {
                        let val = text_buf.trim().to_string();
                        if !val.is_empty() {
                            meta.insert(key, val);
                        }
                    }
                    text_buf.clear();
                }
                b"group" => {
                    if in_group {
                        let grp = text_buf.trim().to_string();
                        if !grp.is_empty() {
                            all_groups.insert(grp.clone());
                            if let Some(f) = current_file.as_mut() {
                                f.groups.push(grp);
                            }
                        }
                        in_group = false;
                        text_buf.clear();
                    }
                }
                b"segment" => {
                    if let Some((number, bytes)) = current_segment.take() {
                        let msg_id = text_buf
                            .trim()
                            .trim_start_matches('<')
                            .trim_end_matches('>')
                            .to_string();
                        if !msg_id.is_empty() {
                            if let Some(f) = current_file.as_mut() {
                                f.total_bytes = f.total_bytes.saturating_add(bytes);
                                f.segments.push(ParsedSegment {
                                    number,
                                    bytes,
                                    message_id: msg_id,
                                });
                            }
                        }
                        text_buf.clear();
                    }
                }
                b"file" => {
                    if let Some(mut f) = current_file.take() {
                        if !f.segments.is_empty() {
                            f.segments.sort_by_key(|s| s.number);
                            files.push(f);
                        }
                    }
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(VeloError::NzbParse(format!(
                    "XML error at byte {}: {e}",
                    reader.error_position()
                )));
            }
            _ => {}
        }
        xml_buf.clear();
    }

    if files.is_empty() {
        return Err(VeloError::NzbParse("NZB contains no downloadable files".into()));
    }

    // Optimal download order for Direct-Unpack & Smart PAR2 Hold:
    // 1. Par2Index (tiny, gives exact hashes & deobfuscated filenames immediately!)
    // 2. NFO
    // 3. Archives sorted naturally (part01, part02, ..., .rar, .r00, .r01)
    // 4. Data files sorted naturally
    // 5. Other / Sample
    // 6. Par2Volume sorted ascending by block count (smallest recovery files first if needed)
    files.sort_by(|a, b| {
        let rank = |k: FileKind| match k {
            FileKind::Par2Index => 0u8,
            FileKind::Nfo => 1,
            FileKind::Archive => 2,
            FileKind::Data => 3,
            FileKind::Other => 4,
            FileKind::Sample => 5,
            FileKind::Par2Volume => 6,
        };
        rank(a.kind)
            .cmp(&rank(b.kind))
            .then_with(|| {
                if a.kind == FileKind::Par2Volume {
                    a.par2_blocks.cmp(&b.par2_blocks)
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .then_with(|| natural_cmp(&a.filename, &b.filename))
    });

    let now = Utc::now().timestamp();
    let mut total_bytes = 0u64;
    let mut par2_recovery_bytes = 0u64;
    let mut total_segments = 0u32;
    let mut age_sum_days = 0.0f64;
    let mut has_par2 = false;
    let mut ext_set: HashSet<String> = HashSet::new();

    for f in &files {
        total_bytes = total_bytes.saturating_add(f.total_bytes);
        if f.kind == FileKind::Par2Volume {
            par2_recovery_bytes = par2_recovery_bytes.saturating_add(f.total_bytes);
            has_par2 = true;
        } else if f.kind == FileKind::Par2Index {
            has_par2 = true;
        }
        total_segments = total_segments.saturating_add(f.segments.len() as u32);
        let age = ((now - f.posted_at).max(0) as f64) / 86400.0;
        age_sum_days += age;
        if let Some((_, ext)) = f.filename.rsplit_once('.') {
            if !ext.is_empty() && ext.len() <= 10 {
                ext_set.insert(ext.to_lowercase());
            }
        }
    }

    let avg_age_days = (age_sum_days / files.len() as f64) as f32;
    let primary_poster = files
        .first()
        .map(|f| f.poster.clone())
        .unwrap_or_default();

    let (clean_from_file, password_from_file) = extract_password_from_name(fallback_filename);
    let password = meta
        .get("password")
        .cloned()
        .or(password_from_file)
        .filter(|p| !p.is_empty());
    let title = meta
        .get("title")
        .cloned()
        .filter(|t| !t.is_empty())
        .or_else(|| {
            let trimmed = strip_nzb_extension(&clean_from_file);
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        });
    let category_hint = meta.get("category").cloned();

    let mut groups: Vec<String> = all_groups.into_iter().collect();
    groups.sort();
    let mut extensions: Vec<String> = ext_set.into_iter().collect();
    extensions.sort();

    Ok(ParsedNzb {
        title,
        password,
        category_hint,
        meta,
        files,
        groups,
        total_bytes,
        par2_recovery_bytes,
        total_segments,
        avg_age_days,
        primary_poster,
        has_par2,
        extensions,
    })
}

/// Extracts SABnzbd-style inline `{{password}}` from an NZB filename or job title.
pub fn extract_password_from_name(name: &str) -> (String, Option<String>) {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"\{\{([^}]+)\}\}").unwrap());
    if let Some(caps) = re.captures(name) {
        let pw = caps.get(1).map(|m| m.as_str().to_string());
        let cleaned = re.replace(name, "").trim().to_string();
        (cleaned, pw)
    } else {
        (name.to_string(), None)
    }
}

pub fn strip_nzb_extension(name: &str) -> &str {
    let lower = name.to_lowercase();
    if lower.ends_with(".nzb.gz") {
        &name[..name.len() - 7]
    } else if lower.ends_with(".nzb") {
        &name[..name.len() - 4]
    } else {
        name
    }
}

/// Returns `true` for generic placeholder names (`file_0001.bin`) or extensionless
/// numeric/counter names (`14`, `1_14`, `1/14`) commonly emitted by obfuscated `-xpost` subjects.
pub fn is_generic_or_counter_filename(name: &str) -> bool {
    let t = name.trim();
    if t.is_empty() {
        return true;
    }
    if t.starts_with("file_") && t.ends_with(".bin") {
        return true;
    }
    if t.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    if let Some((a, b)) = t.split_once('/').or_else(|| t.split_once('_')) {
        return !a.is_empty()
            && !b.is_empty()
            && a.chars().all(|c| c.is_ascii_digit())
            && b.chars().all(|c| c.is_ascii_digit());
    }
    false
}

pub fn extract_filename_from_subject(subject: &str, index: usize) -> String {
    static QUOTED: OnceLock<Regex> = OnceLock::new();
    static YENC: OnceLock<Regex> = OnceLock::new();

    let quoted = QUOTED.get_or_init(|| Regex::new(r#""([^"]+)""#).unwrap());
    let quoted_vals: Vec<&str> = quoted
        .captures_iter(subject)
        .filter_map(|c| c.get(1).map(|m| m.as_str().trim()))
        .filter(|s| !s.is_empty())
        .collect();

    // Prefer the last quoted token containing a real extension (avoids grabbing `"1/14"` or `"14"` counters)
    for raw in quoted_vals.iter().rev() {
        let candidate = sanitize_filename(raw);
        if candidate.contains('.')
            && !candidate.starts_with('.')
            && !candidate.ends_with('.')
            && !is_generic_or_counter_filename(raw)
        {
            return candidate;
        }
    }
    // Secondary quoted match: extensionless string as long as it isn't a pure `N/M` or numeric counter
    for raw in quoted_vals.iter().rev() {
        if !is_generic_or_counter_filename(raw) {
            let candidate = sanitize_filename(raw);
            if !candidate.is_empty() {
                return candidate;
            }
        }
    }

    let yenc = YENC.get_or_init(|| Regex::new(r"(?i)([^\s/\\]+\.[a-z0-9]{1,8})\s+yEnc\b").unwrap());
    if let Some(caps) = yenc.captures(subject) {
        let candidate = sanitize_filename(caps[1].trim());
        if !candidate.is_empty() {
            return candidate;
        }
    }

    // Fallback: last token containing a dot
    for tok in subject.split_whitespace().rev() {
        let cleaned = tok.trim_matches(|c: char| matches!(c, '[' | ']' | '(' | ')' | '"' | '\''));
        if cleaned.contains('.') && !cleaned.starts_with('.') && !cleaned.ends_with('.') && cleaned.len() >= 3 {
            let s = sanitize_filename(cleaned);
            if !s.is_empty() {
                return s;
            }
        }
    }

    format!("file_{index:04}.bin")
}

pub fn classify_filename(filename: &str) -> (FileKind, u32) {
    static PAR2_VOL: OnceLock<Regex> = OnceLock::new();
    static RAR_SPLIT: OnceLock<Regex> = OnceLock::new();

    let lower = filename.to_lowercase();

    let par2_vol = PAR2_VOL
        .get_or_init(|| Regex::new(r"(?i)\.vol\d+[\+\-](\d+)\.par2$").unwrap());
    if let Some(caps) = par2_vol.captures(&lower) {
        let blocks = caps[1].parse::<u32>().unwrap_or(1);
        return (FileKind::Par2Volume, blocks);
    }
    if lower.ends_with(".par2") {
        return (FileKind::Par2Index, 0);
    }
    if lower.ends_with(".nfo") {
        return (FileKind::Nfo, 0);
    }
    if lower.contains("sample")
        && (lower.ends_with(".mkv")
            || lower.ends_with(".mp4")
            || lower.ends_with(".avi")
            || lower.ends_with(".ts"))
    {
        return (FileKind::Sample, 0);
    }

    let rar_split = RAR_SPLIT
        .get_or_init(|| Regex::new(r"(?i)\.(rar|r\d{2,3}|s\d{2}|zip|z\d{2}|7z|7z\.\d{3}|\d{3})$").unwrap());
    if rar_split.is_match(&lower) {
        return (FileKind::Archive, 0);
    }

    if lower.ends_with(".sfv")
        || lower.ends_with(".srr")
        || lower.ends_with(".srs")
        || lower.ends_with(".nzb")
        || lower.ends_with(".txt")
        || lower.ends_with(".jpg")
        || lower.ends_with(".png")
    {
        return (FileKind::Other, 0);
    }

    (FileKind::Data, 0)
}

pub fn sanitize_filename(name: &str) -> String {
    let base = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(name)
        .trim();
    let cleaned: String = base
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim_matches(|c| c == '.' || c == ' ');
    if trimmed.is_empty() {
        String::new()
    } else {
        trimmed.chars().take(240).collect()
    }
}

/// Natural ASCII comparison so `part2.rar` sorts before `part10.rar`.
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let (mut i, mut j) = (0usize, 0usize);
    while i < ab.len() && j < bb.len() {
        if ab[i].is_ascii_digit() && bb[j].is_ascii_digit() {
            let i0 = i;
            let j0 = j;
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let na = &a[i0..i].trim_start_matches('0');
            let nb = &b[j0..j].trim_start_matches('0');
            let ord = na.len().cmp(&nb.len()).then_with(|| na.cmp(nb));
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
        } else {
            let ca = ab[i].to_ascii_lowercase();
            let cb = bb[j].to_ascii_lowercase();
            if ca != cb {
                return ca.cmp(&cb);
            }
            i += 1;
            j += 1;
        }
    }
    ab.len().cmp(&bb.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    const SAMPLE_NZB: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">
  <head>
    <meta type="title">Ubuntu 24.04 LTS</meta>
    <meta type="category">software</meta>
  </head>
  <file poster="bot@example.com" date="1735689600" subject='[1/4] - "ubuntu.vol00+08.par2" yEnc (1/1)'>
    <groups><group>alt.binaries.linux</group></groups>
    <segments><segment bytes="50000" number="1">par2vol@example.com</segment></segments>
  </file>
  <file poster="bot@example.com" date="1735689600" subject='[2/4] - "ubuntu.part10.rar" yEnc (1/2)'>
    <groups><group>alt.binaries.linux</group></groups>
    <segments>
      <segment bytes="1000" number="2">p10s2@example.com</segment>
      <segment bytes="1000" number="1">p10s1@example.com</segment>
    </segments>
  </file>
  <file poster="bot@example.com" date="1735689600" subject='[3/4] - "ubuntu.part2.rar" yEnc (1/1)'>
    <groups><group>alt.binaries.linux</group></groups>
    <segments><segment bytes="2000" number="1">p2s1@example.com</segment></segments>
  </file>
  <file poster="bot@example.com" date="1735689600" subject='[4/4] - "ubuntu.par2" yEnc (1/1)'>
    <groups><group>alt.binaries.linux</group></groups>
    <segments><segment bytes="4000" number="1">par2idx@example.com</segment></segments>
  </file>
</nzb>"#;

    #[test]
    fn parses_sorts_and_extracts_par2_metadata() {
        let parsed = parse_nzb_bytes(SAMPLE_NZB.as_bytes(), "ubuntu{{mysecret}}.nzb").unwrap();
        assert_eq!(parsed.title.as_deref(), Some("Ubuntu 24.04 LTS"));
        assert_eq!(parsed.password.as_deref(), Some("mysecret"));
        assert_eq!(parsed.category_hint.as_deref(), Some("software"));
        assert!(parsed.has_par2);
        assert_eq!(parsed.par2_recovery_bytes, 50_000);
        assert_eq!(parsed.total_bytes, 58_000);
        assert_eq!(parsed.total_segments, 5);

        let order: Vec<&str> = parsed.files.iter().map(|f| f.filename.as_str()).collect();
        assert_eq!(
            order,
            vec![
                "ubuntu.par2",
                "ubuntu.part2.rar",
                "ubuntu.part10.rar",
                "ubuntu.vol00+08.par2"
            ]
        );
        assert_eq!(parsed.files[2].segments[0].number, 1);
        assert_eq!(parsed.files[3].par2_blocks, 8);
    }

    #[test]
    fn parses_gzipped_nzb() {
        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(SAMPLE_NZB.as_bytes()).unwrap();
        let gz = enc.finish().unwrap();
        let parsed = parse_nzb_bytes(&gz, "ubuntu.nzb.gz").unwrap();
        assert_eq!(parsed.files.len(), 4);
    }

    #[test]
    fn skips_quoted_xpost_counter_tokens() {
        assert_eq!(
            extract_filename_from_subject(r#"ab12cd "1/14" yEnc (1/50)"#, 0),
            "file_0000.bin"
        );
        assert_eq!(
            extract_filename_from_subject(r#"ab12cd "14" yEnc (1/1)"#, 13),
            "file_0013.bin"
        );
        assert_eq!(
            extract_filename_from_subject(r#""show.part01.rar" "2/14" yEnc (1/50)"#, 1),
            "show.part01.rar"
        );
        assert!(is_generic_or_counter_filename("1_14"));
        assert!(is_generic_or_counter_filename("14"));
        assert!(is_generic_or_counter_filename("file_0003.bin"));
        assert!(!is_generic_or_counter_filename("movie.mkv"));
    }
}
