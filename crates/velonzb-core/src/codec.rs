use crate::error::{Result, VeloError};
use crate::yenc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArticleCodec {
    Yenc,
    Uuencode,
    Base64,
}

#[derive(Debug, Clone)]
pub struct DecodedArticle {
    pub codec: ArticleCodec,
    pub filename: Option<String>,
    pub file_size: Option<u64>,
    pub offset: u64,
    pub data: Vec<u8>,
    pub crc_valid: bool,
}

/// Decodes a dot-unstuffed NNTP article body using the fast SIMD yEnc path first,
/// falling back cleanly to UUencode (`begin <mode> <name>`) and MIME Base64 for legacy posts.
pub fn decode_any_article(
    raw: &[u8],
    simd_enabled: bool,
    verify_crc: bool,
    fallback_offset: u64,
) -> Result<DecodedArticle> {
    // Fast path: check for `=ybegin ` near the start (handles optional leading blank/header lines)
    if contains_line_prefix(raw, b"=ybegin ", 64) {
        let dec = yenc::decode_article(raw, simd_enabled, verify_crc)?;
        let fname = if !dec.header.name.is_empty() && dec.header.name != "unnamed.bin" {
            Some(dec.header.name)
        } else {
            None
        };
        return Ok(DecodedArticle {
            codec: ArticleCodec::Yenc,
            filename: fname,
            file_size: (dec.header.size > 0).then_some(dec.header.size),
            offset: dec.offset,
            data: dec.data,
            crc_valid: dec.crc_valid,
        });
    }

    // Legacy fallback 1: UUencode (`begin 644 filename.ext` or continuation lines `M...`)
    if let Some((fname, bytes)) = try_decode_uuencode(raw) {
        return Ok(DecodedArticle {
            codec: ArticleCodec::Uuencode,
            filename: fname,
            file_size: None,
            offset: fallback_offset,
            data: bytes,
            crc_valid: true,
        });
    }

    // Legacy fallback 2: MIME Base64
    if let Some((fname, bytes)) = try_decode_base64(raw) {
        return Ok(DecodedArticle {
            codec: ArticleCodec::Base64,
            filename: fname,
            file_size: None,
            offset: fallback_offset,
            data: bytes,
            crc_valid: true,
        });
    }

    Err(VeloError::YencDecode(
        "unrecognized article encoding (not yEnc, UUencode, or Base64)".into(),
    ))
}

fn contains_line_prefix(raw: &[u8], prefix: &[u8], max_lines: usize) -> bool {
    let mut pos = 0usize;
    for _ in 0..max_lines {
        if pos >= raw.len() {
            break;
        }
        let end = raw[pos..]
            .iter()
            .position(|&b| b == b'\n')
            .map(|p| pos + p)
            .unwrap_or(raw.len());
        if raw[pos..end].starts_with(prefix) {
            return true;
        }
        pos = (end + 1).min(raw.len());
    }
    false
}

/// Decodes single-part or multi-part UUencoded articles.
pub fn try_decode_uuencode(raw: &[u8]) -> Option<(Option<String>, Vec<u8>)> {
    let text = std::str::from_utf8(raw).ok()?;
    let mut filename: Option<String> = None;
    let mut started = false;
    let mut out = Vec::with_capacity(raw.len() * 3 / 4);
    let mut data_lines = 0usize;

    for raw_line in text.lines() {
        let line = raw_line.trim_end_matches('\r');
        if !started {
            if let Some(rest) = line.strip_prefix("begin ") {
                let mut parts = rest.splitn(2, ' ');
                let mode = parts.next().unwrap_or("");
                let name = parts.next().unwrap_or("").trim();
                if mode.len() >= 3 && mode.bytes().all(|b| (b'0'..=b'7').contains(&b)) {
                    started = true;
                    if !name.is_empty() {
                        filename = Some(name.to_string());
                    }
                    continue;
                }
            } else if line.len() == 61 && line.starts_with('M') {
                // Multi-part UUencode continuation article (45 bytes per 'M' line -> 1 + 60 chars)
                started = true;
            } else {
                continue;
            }
        }

        if line == "end" || line == "`" || line == " " || line.is_empty() {
            if data_lines > 0 && (line == "end" || line == "`") {
                break;
            }
            continue;
        }

        let bytes = line.as_bytes();
        let len_byte = uu_val(bytes[0])?;
        if len_byte == 0 {
            break;
        }
        let expected_len = len_byte as usize;
        if expected_len > 63 {
            return None;
        }
        let encoded = &bytes[1..];
        let mut produced = 0usize;
        let mut i = 0usize;
        while produced < expected_len {
            let c0 = uu_val(*encoded.get(i).unwrap_or(&b'`'))?;
            let c1 = uu_val(*encoded.get(i + 1).unwrap_or(&b'`'))?;
            let c2 = uu_val(*encoded.get(i + 2).unwrap_or(&b'`'))?;
            let c3 = uu_val(*encoded.get(i + 3).unwrap_or(&b'`'))?;
            i += 4;

            let b0 = (c0 << 2) | (c1 >> 4);
            let b1 = (c1 << 4) | (c2 >> 2);
            let b2 = (c2 << 6) | c3;
            out.push(b0);
            produced += 1;
            if produced < expected_len {
                out.push(b1);
                produced += 1;
            }
            if produced < expected_len {
                out.push(b2);
                produced += 1;
            }
        }
        data_lines += 1;
    }

    if data_lines > 0 && !out.is_empty() {
        Some((filename, out))
    } else {
        None
    }
}

#[inline]
fn uu_val(b: u8) -> Option<u8> {
    if b == b'`' {
        Some(0)
    } else if (32..=96).contains(&b) {
        Some((b - 32) & 0x3F)
    } else {
        None
    }
}

/// Decodes MIME Base64 article payloads.
pub fn try_decode_base64(raw: &[u8]) -> Option<(Option<String>, Vec<u8>)> {
    let text = std::str::from_utf8(raw).ok()?;
    let mut has_mime_hint = false;
    let mut filename: Option<String> = None;
    let mut in_body = false;
    let mut b64_chars: Vec<u8> = Vec::with_capacity(raw.len());

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if !in_body {
            let lower = line.to_lowercase();
            if lower.contains("content-transfer-encoding:") && lower.contains("base64") {
                has_mime_hint = true;
            }
            if let Some(idx) = lower.find("filename=") {
                let val = line[idx + 9..]
                    .split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .trim_matches('"');
                if !val.is_empty() {
                    filename = Some(val.to_string());
                }
            }
            if line.is_empty() && has_mime_hint {
                in_body = true;
                continue;
            }
            if !has_mime_hint && line.len() >= 16 && line.len() % 4 == 0 && is_b64_line(line) {
                in_body = true;
            } else {
                continue;
            }
        }

        if line.is_empty() || line.starts_with("--") {
            if !b64_chars.is_empty() && line.starts_with("--") {
                break;
            }
            continue;
        }
        if !is_b64_line(line) {
            if has_mime_hint && !b64_chars.is_empty() {
                break;
            }
            return None;
        }
        b64_chars.extend_from_slice(line.as_bytes());
    }

    if b64_chars.len() < 4 || b64_chars.len() % 4 != 0 {
        return None;
    }
    // Require either an explicit MIME header or substantial clean base64 payload
    if !has_mime_hint && b64_chars.len() < 48 {
        return None;
    }

    let mut out = Vec::with_capacity((b64_chars.len() / 4) * 3);
    for quad in b64_chars.chunks_exact(4) {
        let v0 = b64_val(quad[0])?;
        let v1 = b64_val(quad[1])?;
        let pad2 = quad[2] == b'=';
        let pad3 = quad[3] == b'=';
        let v2 = if pad2 { 0 } else { b64_val(quad[2])? };
        let v3 = if pad3 { 0 } else { b64_val(quad[3])? };
        out.push((v0 << 2) | (v1 >> 4));
        if !pad2 {
            out.push((v1 << 4) | (v2 >> 2));
        }
        if !pad3 {
            out.push((v2 << 6) | v3);
        }
    }

    if out.is_empty() {
        None
    } else {
        Some((filename, out))
    }
}

fn is_b64_line(line: &str) -> bool {
    !line.is_empty()
        && line
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'=')
}

#[inline]
fn b64_val(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_uuencode_article() {
        // Standard UUencoding of "Cat" is: #0V%T
        let raw = b"begin 644 pet.txt\r\n#0V%T\r\n`\r\nend\r\n";
        let dec = decode_any_article(raw, true, true, 0).unwrap();
        assert_eq!(dec.codec, ArticleCodec::Uuencode);
        assert_eq!(dec.filename.as_deref(), Some("pet.txt"));
        assert_eq!(dec.data, b"Cat");
    }

    #[test]
    fn decodes_mime_base64_article() {
        let raw = concat!(
            "Content-Type: application/octet-stream; name=\"note.txt\"\r\n",
            "Content-Disposition: attachment; filename=\"note.txt\"\r\n",
            "Content-Transfer-Encoding: base64\r\n",
            "\r\n",
            "VmVsb05aQiByb2NrcyE=\r\n"
        );
        let dec = decode_any_article(raw.as_bytes(), true, true, 128).unwrap();
        assert_eq!(dec.codec, ArticleCodec::Base64);
        assert_eq!(dec.filename.as_deref(), Some("note.txt"));
        assert_eq!(dec.offset, 128);
        assert_eq!(dec.data, b"VeloNZB rocks!");
    }
}
