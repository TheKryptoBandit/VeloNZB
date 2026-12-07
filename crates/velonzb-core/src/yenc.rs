use crate::error::{Result, VeloError};
use crate::models::YencBenchmarkResult;
use crc32fast::Hasher as Crc32Hasher;
use std::time::Instant;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YencHeader {
    pub line: usize,
    pub size: u64,
    pub name: String,
    pub part: Option<u32>,
    pub total: Option<u32>,
    pub part_begin: Option<u64>,
    pub part_end: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YencTrailer {
    pub size: u64,
    pub part: Option<u32>,
    pub pcrc32: Option<u32>,
    pub crc32: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct DecodedYenc {
    pub header: YencHeader,
    pub trailer: YencTrailer,
    pub data: Vec<u8>,
    pub offset: u64,
    pub computed_crc32: u32,
    pub crc_valid: bool,
}

/// Returns the active yEnc SIMD backend label for the current CPU and setting.
pub fn active_backend_name(simd_enabled: bool) -> &'static str {
    if !simd_enabled {
        return "scalar";
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            return "x86_64 AVX2 + HW CRC32";
        }
        #[cfg(target_arch = "x86_64")]
        {
            return "x86_64 SSE2 + HW CRC32";
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        return "aarch64 NEON + HW CRC32";
    }
    #[allow(unreachable_code)]
    "scalar"
}

/// Decodes a complete NNTP dot-unstuffed yEnc article payload into decoded bytes + metadata.
pub fn decode_article(raw: &[u8], simd_enabled: bool, verify_crc: bool) -> Result<DecodedYenc> {
    let mut header_end = None;
    let mut header_line: Option<&[u8]> = None;
    let mut part_line: Option<&[u8]> = None;
    let mut trailer_start = None;
    let mut trailer_line: Option<&[u8]> = None;

    let mut pos = 0usize;
    while pos < raw.len() {
        let line_start = pos;
        let line_end = find_byte(raw, pos, b'\n').unwrap_or(raw.len());
        let next_pos = if line_end < raw.len() {
            line_end + 1
        } else {
            raw.len()
        };
        let line = trim_cr(&raw[line_start..line_end]);

        if header_line.is_none() {
            if line.starts_with(b"=ybegin ") {
                header_line = Some(line);
                header_end = Some(next_pos);
            }
        } else if part_line.is_none() && line.starts_with(b"=ypart ") {
            part_line = Some(line);
            header_end = Some(next_pos);
        } else if line.starts_with(b"=yend ") {
            trailer_start = Some(line_start);
            trailer_line = Some(line);
            break;
        }
        pos = next_pos;
    }

    let h_line = header_line.ok_or_else(|| VeloError::YencDecode("missing =ybegin header".into()))?;
    let body_start = header_end.unwrap_or(0);
    let body_end = trailer_start.unwrap_or(raw.len());
    let mut header = parse_ybegin(h_line)?;
    if let Some(p_line) = part_line {
        let (begin, end) = parse_ypart(p_line)?;
        header.part_begin = Some(begin);
        header.part_end = Some(end);
    }

    let body = &raw[body_start..body_end];
    let mut data = Vec::with_capacity(body.len());
    decode_body_into(body, &mut data, simd_enabled);

    let trailer = match trailer_line {
        Some(t) => parse_yend(t)?,
        None => YencTrailer {
            size: data.len() as u64,
            part: header.part,
            pcrc32: None,
            crc32: None,
        },
    };

    let mut hasher = Crc32Hasher::new();
    hasher.update(&data);
    let computed_crc32 = hasher.finalize();

    let expected_crc = if header.part.is_some() {
        trailer.pcrc32.or(trailer.crc32)
    } else {
        trailer.crc32.or(trailer.pcrc32)
    };

    let crc_valid = match expected_crc {
        Some(exp) => exp == computed_crc32,
        None => true,
    };

    if verify_crc && !crc_valid {
        return Err(VeloError::YencCrcMismatch {
            expected: expected_crc.unwrap_or(0),
            actual: computed_crc32,
        });
    }

    let offset = header.part_begin.map(|b| b.saturating_sub(1)).unwrap_or(0);

    Ok(DecodedYenc {
        header,
        trailer,
        data,
        offset,
        computed_crc32,
        crc_valid,
    })
}

/// Decodes raw yEnc body bytes (without =ybegin/=yend lines) appending to `out`.
pub fn decode_body_into(input: &[u8], out: &mut Vec<u8>, simd_enabled: bool) {
    if input.is_empty() {
        return;
    }
    if simd_enabled {
        #[cfg(target_arch = "x86_64")]
        {
            if std::arch::is_x86_feature_detected!("avx2") {
                // SAFETY: AVX2 availability verified at runtime via is_x86_feature_detected.
                unsafe { decode_body_avx2(input, out) };
                return;
            }
            // SAFETY: SSE2 is guaranteed on all x86_64 targets.
            unsafe { decode_body_sse2(input, out) };
            return;
        }
        #[cfg(target_arch = "aarch64")]
        {
            // SAFETY: NEON is standard on aarch64 targets.
            unsafe { decode_body_neon(input, out) };
            return;
        }
    }
    decode_body_scalar(input, out);
}

pub fn decode_body_scalar(input: &[u8], out: &mut Vec<u8>) {
    out.reserve(input.len());
    let mut escaped = false;
    for &b in input {
        if b == b'\r' || b == b'\n' {
            continue;
        }
        if escaped {
            out.push(b.wrapping_sub(106));
            escaped = false;
        } else if b == b'=' {
            escaped = true;
        } else {
            out.push(b.wrapping_sub(42));
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn decode_body_avx2(input: &[u8], out: &mut Vec<u8>) {
    use std::arch::x86_64::*;

    let len = input.len();
    let base_len = out.len();
    out.reserve(len);

    let src = input.as_ptr();
    let dst = out.as_mut_ptr().add(base_len);

    let v_eq = _mm256_set1_epi8(b'=' as i8);
    let v_cr = _mm256_set1_epi8(b'\r' as i8);
    let v_lf = _mm256_set1_epi8(b'\n' as i8);
    let v_42 = _mm256_set1_epi8(42);

    let mut i = 0usize;
    let mut w = 0usize;
    let mut escaped = false;

    while i + 32 <= len {
        if escaped {
            let b = *src.add(i);
            i += 1;
            if b == b'\r' || b == b'\n' {
                continue;
            }
            *dst.add(w) = b.wrapping_sub(106);
            w += 1;
            escaped = false;
            continue;
        }

        let chunk = _mm256_loadu_si256(src.add(i) as *const __m256i);
        let m_eq = _mm256_cmpeq_epi8(chunk, v_eq);
        let m_cr = _mm256_cmpeq_epi8(chunk, v_cr);
        let m_lf = _mm256_cmpeq_epi8(chunk, v_lf);
        let mask = _mm256_movemask_epi8(_mm256_or_si256(m_eq, _mm256_or_si256(m_cr, m_lf))) as u32;
        let decoded = _mm256_sub_epi8(chunk, v_42);

        // Invariant: w <= i, so w + 32 <= i + 32 <= len (always within reserved spare capacity).
        _mm256_storeu_si256(dst.add(w) as *mut __m256i, decoded);

        if mask == 0 {
            i += 32;
            w += 32;
        } else {
            let clean = mask.trailing_zeros() as usize;
            i += clean;
            w += clean;
            let special = *src.add(i);
            i += 1;
            if special == b'=' {
                escaped = true;
            }
            // If special is '\r' or '\n', simply skip it.
        }
    }

    while i < len {
        let b = *src.add(i);
        i += 1;
        if b == b'\r' || b == b'\n' {
            continue;
        }
        if escaped {
            *dst.add(w) = b.wrapping_sub(106);
            w += 1;
            escaped = false;
        } else if b == b'=' {
            escaped = true;
        } else {
            *dst.add(w) = b.wrapping_sub(42);
            w += 1;
        }
    }

    out.set_len(base_len + w);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse2")]
unsafe fn decode_body_sse2(input: &[u8], out: &mut Vec<u8>) {
    use std::arch::x86_64::*;

    let len = input.len();
    let base_len = out.len();
    out.reserve(len);

    let src = input.as_ptr();
    let dst = out.as_mut_ptr().add(base_len);

    let v_eq = _mm_set1_epi8(b'=' as i8);
    let v_cr = _mm_set1_epi8(b'\r' as i8);
    let v_lf = _mm_set1_epi8(b'\n' as i8);
    let v_42 = _mm_set1_epi8(42);

    let mut i = 0usize;
    let mut w = 0usize;
    let mut escaped = false;

    while i + 16 <= len {
        if escaped {
            let b = *src.add(i);
            i += 1;
            if b == b'\r' || b == b'\n' {
                continue;
            }
            *dst.add(w) = b.wrapping_sub(106);
            w += 1;
            escaped = false;
            continue;
        }

        let chunk = _mm_loadu_si128(src.add(i) as *const __m128i);
        let m_eq = _mm_cmpeq_epi8(chunk, v_eq);
        let m_cr = _mm_cmpeq_epi8(chunk, v_cr);
        let m_lf = _mm_cmpeq_epi8(chunk, v_lf);
        let mask = _mm_movemask_epi8(_mm_or_si128(m_eq, _mm_or_si128(m_cr, m_lf))) as u32;
        let decoded = _mm_sub_epi8(chunk, v_42);

        _mm_storeu_si128(dst.add(w) as *mut __m128i, decoded);

        if mask == 0 {
            i += 16;
            w += 16;
        } else {
            let clean = mask.trailing_zeros() as usize;
            i += clean;
            w += clean;
            let special = *src.add(i);
            i += 1;
            if special == b'=' {
                escaped = true;
            }
        }
    }

    while i < len {
        let b = *src.add(i);
        i += 1;
        if b == b'\r' || b == b'\n' {
            continue;
        }
        if escaped {
            *dst.add(w) = b.wrapping_sub(106);
            w += 1;
            escaped = false;
        } else if b == b'=' {
            escaped = true;
        } else {
            *dst.add(w) = b.wrapping_sub(42);
            w += 1;
        }
    }

    out.set_len(base_len + w);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn decode_body_neon(input: &[u8], out: &mut Vec<u8>) {
    use std::arch::aarch64::*;

    let len = input.len();
    let base_len = out.len();
    out.reserve(len);

    let src = input.as_ptr();
    let dst = out.as_mut_ptr().add(base_len);

    let v_eq = vdupq_n_u8(b'=');
    let v_cr = vdupq_n_u8(b'\r');
    let v_lf = vdupq_n_u8(b'\n');
    let v_42 = vdupq_n_u8(42);

    let mut i = 0usize;
    let mut w = 0usize;
    let mut escaped = false;

    while i + 16 <= len {
        if escaped {
            let b = *src.add(i);
            i += 1;
            if b == b'\r' || b == b'\n' {
                continue;
            }
            *dst.add(w) = b.wrapping_sub(106);
            w += 1;
            escaped = false;
            continue;
        }

        let chunk = vld1q_u8(src.add(i));
        let special = vorrq_u8(
            vceqq_u8(chunk, v_eq),
            vorrq_u8(vceqq_u8(chunk, v_cr), vceqq_u8(chunk, v_lf)),
        );
        if vmaxvq_u8(special) == 0 {
            vst1q_u8(dst.add(w), vsubq_u8(chunk, v_42));
            i += 16;
            w += 16;
        } else {
            let end = i + 16;
            while i < end {
                let b = *src.add(i);
                i += 1;
                if b == b'\r' || b == b'\n' {
                    continue;
                }
                if escaped {
                    *dst.add(w) = b.wrapping_sub(106);
                    w += 1;
                    escaped = false;
                } else if b == b'=' {
                    escaped = true;
                } else {
                    *dst.add(w) = b.wrapping_sub(42);
                    w += 1;
                }
            }
        }
    }

    while i < len {
        let b = *src.add(i);
        i += 1;
        if b == b'\r' || b == b'\n' {
            continue;
        }
        if escaped {
            *dst.add(w) = b.wrapping_sub(106);
            w += 1;
            escaped = false;
        } else if b == b'=' {
            escaped = true;
        } else {
            *dst.add(w) = b.wrapping_sub(42);
            w += 1;
        }
    }

    out.set_len(base_len + w);
}

/// Encodes binary data into a valid single-part or multi-part yEnc article (used by benchmarks & tests).
pub fn encode_article(
    data: &[u8],
    name: &str,
    line_len: usize,
    part: Option<(u32, u32, u64, u64)>,
) -> Vec<u8> {
    let line_len = line_len.max(64);
    let mut out = Vec::with_capacity(data.len() + data.len() / 20 + 256);

    let total_size = part.map(|(_, _, _, full)| full).unwrap_or(data.len() as u64);
    if let Some((p, total, begin, _)) = part {
        let end = begin + data.len() as u64 - 1;
        out.extend_from_slice(
            format!("=ybegin part={p} total={total} line={line_len} size={total_size} name={name}\r\n")
                .as_bytes(),
        );
        out.extend_from_slice(format!("=ypart begin={begin} end={end}\r\n").as_bytes());
    } else {
        out.extend_from_slice(
            format!("=ybegin line={line_len} size={total_size} name={name}\r\n").as_bytes(),
        );
    }

    let mut col = 0usize;
    for &b in data {
        let enc = b.wrapping_add(42);
        let needs_escape = matches!(enc, 0x00 | 0x0A | 0x0D | 0x3D)
            || (col == 0 && (enc == b'.' || enc == b' ' || enc == b'\t'));
        if needs_escape {
            out.push(b'=');
            out.push(enc.wrapping_add(64));
            col += 2;
        } else {
            out.push(enc);
            col += 1;
        }
        if col >= line_len {
            out.extend_from_slice(b"\r\n");
            col = 0;
        }
    }
    if col > 0 {
        out.extend_from_slice(b"\r\n");
    }

    let mut hasher = Crc32Hasher::new();
    hasher.update(data);
    let crc = hasher.finalize();

    if let Some((p, _, _, _)) = part {
        out.extend_from_slice(
            format!("=yend size={} part={p} pcrc32={crc:08x}\r\n", data.len()).as_bytes(),
        );
    } else {
        out.extend_from_slice(
            format!("=yend size={} crc32={crc:08x}\r\n", data.len()).as_bytes(),
        );
    }

    out
}

/// Runs an in-process throughput benchmark comparing decoded MB/s with CRC32 verification.
pub fn run_benchmark(size_mb: usize, simd_enabled: bool) -> YencBenchmarkResult {
    let size_mb = size_mb.clamp(1, 256);
    let payload_len = size_mb * 1024 * 1024;
    let mut payload = vec![0u8; payload_len];
    // Deterministic pseudo-random pattern exercising all 256 byte values including escapes
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    for chunk in payload.chunks_mut(8) {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let bytes = state.to_le_bytes();
        chunk.copy_from_slice(&bytes[..chunk.len()]);
    }

    let encoded = encode_article(&payload, "benchmark.bin", 128, None);
    let start = Instant::now();
    let decoded = decode_article(&encoded, simd_enabled, true).expect("valid yEnc payload");
    let elapsed = start.elapsed();

    let secs = elapsed.as_secs_f64().max(1e-9);
    let payload_mb = payload_len as f64 / (1024.0 * 1024.0);
    let encoded_mb = encoded.len() as f64 / (1024.0 * 1024.0);
    YencBenchmarkResult {
        backend: active_backend_name(simd_enabled).to_string(),
        payload_mb,
        encoded_mb,
        duration_ms: secs * 1000.0,
        throughput_mb_s: payload_mb / secs,
        crc_verified: decoded.crc_valid && decoded.data.len() == payload_len,
    }
}

fn parse_ybegin(line: &[u8]) -> Result<YencHeader> {
    let s = String::from_utf8_lossy(line);
    let rest = s
        .strip_prefix("=ybegin ")
        .ok_or_else(|| VeloError::YencDecode("malformed =ybegin".into()))?;

    let (fields_part, name) = if let Some(idx) = rest.find("name=") {
        (&rest[..idx], rest[idx + 5..].trim().to_string())
    } else {
        (rest, "unnamed.bin".to_string())
    };

    let mut line_len = 128usize;
    let mut size = 0u64;
    let mut part = None;
    let mut total = None;

    for token in fields_part.split_whitespace() {
        if let Some((k, v)) = token.split_once('=') {
            match k {
                "line" => line_len = v.parse().unwrap_or(128),
                "size" => size = v.parse().unwrap_or(0),
                "part" => part = v.parse().ok(),
                "total" => total = v.parse().ok(),
                _ => {}
            }
        }
    }

    Ok(YencHeader {
        line: line_len,
        size,
        name,
        part,
        total,
        part_begin: None,
        part_end: None,
    })
}

fn parse_ypart(line: &[u8]) -> Result<(u64, u64)> {
    let s = String::from_utf8_lossy(line);
    let rest = s
        .strip_prefix("=ypart ")
        .ok_or_else(|| VeloError::YencDecode("malformed =ypart".into()))?;
    let mut begin = None;
    let mut end = None;
    for token in rest.split_whitespace() {
        if let Some((k, v)) = token.split_once('=') {
            match k {
                "begin" => begin = v.parse().ok(),
                "end" => end = v.parse().ok(),
                _ => {}
            }
        }
    }
    match (begin, end) {
        (Some(b), Some(e)) if b >= 1 && e >= b => Ok((b, e)),
        _ => Err(VeloError::YencDecode(format!("invalid =ypart line: {s}"))),
    }
}

fn parse_yend(line: &[u8]) -> Result<YencTrailer> {
    let s = String::from_utf8_lossy(line);
    let rest = s
        .strip_prefix("=yend ")
        .ok_or_else(|| VeloError::YencDecode("malformed =yend".into()))?;
    let mut size = 0u64;
    let mut part = None;
    let mut pcrc32 = None;
    let mut crc32 = None;

    for token in rest.split_whitespace() {
        if let Some((k, v)) = token.split_once('=') {
            match k {
                "size" => size = v.parse().unwrap_or(0),
                "part" => part = v.parse().ok(),
                "pcrc32" => pcrc32 = u32::from_str_radix(v.trim_start_matches("0x"), 16).ok(),
                "crc32" => crc32 = u32::from_str_radix(v.trim_start_matches("0x"), 16).ok(),
                _ => {}
            }
        }
    }

    Ok(YencTrailer {
        size,
        part,
        pcrc32,
        crc32,
    })
}

#[inline]
fn find_byte(slice: &[u8], start: usize, needle: u8) -> Option<usize> {
    slice[start..]
        .iter()
        .position(|&b| b == needle)
        .map(|p| start + p)
}

#[inline]
fn trim_cr(line: &[u8]) -> &[u8] {
    if line.last() == Some(&b'\r') {
        &line[..line.len() - 1]
    } else {
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_all_bytes_and_boundary_lengths() {
        let mut full = Vec::new();
        for _ in 0..8 {
            for b in 0u8..=255 {
                full.push(b);
            }
        }
        for len in [0usize, 1, 15, 16, 17, 31, 32, 33, 63, 64, 127, 128, 129, 513, full.len()] {
            let slice = &full[..len];
            let encoded = encode_article(slice, "test file with spaces.mkv", 128, None);
            let simd = decode_article(&encoded, true, true).expect("simd decode");
            let scalar = decode_article(&encoded, false, true).expect("scalar decode");
            assert_eq!(simd.data, slice, "simd mismatch at len={len}");
            assert_eq!(scalar.data, slice, "scalar mismatch at len={len}");
            assert_eq!(simd.header.name, "test file with spaces.mkv");
            assert!(simd.crc_valid);
        }
    }

    #[test]
    fn multipart_offset_and_pcrc_verified() {
        let part_data: Vec<u8> = (0..4096).map(|i| (i * 37 % 251) as u8).collect();
        let encoded = encode_article(&part_data, "archive.part01.rar", 128, Some((2, 10, 4097, 40960)));
        let decoded = decode_article(&encoded, true, true).unwrap();
        assert_eq!(decoded.offset, 4096);
        assert_eq!(decoded.header.part, Some(2));
        assert_eq!(decoded.header.total, Some(10));
        assert_eq!(decoded.data, part_data);
    }

    #[test]
    fn detects_crc_corruption() {
        let data = b"Hello high-speed SIMD Usenet world! 0123456789abcdef".repeat(20);
        let mut encoded = encode_article(&data, "corrupt.bin", 128, None);
        // Flip a byte in the middle of the yEnc body
        let mid = encoded.len() / 2;
        if encoded[mid] != b'=' && encoded[mid] != b'\r' && encoded[mid] != b'\n' {
            encoded[mid] = encoded[mid].wrapping_add(1);
        } else {
            encoded[mid + 2] = encoded[mid + 2].wrapping_add(1);
        }
        let err = decode_article(&encoded, true, true).unwrap_err();
        assert!(matches!(err, VeloError::YencCrcMismatch { .. }));
    }

    #[test]
    fn escape_across_32_byte_boundary() {
        // Place byte 214 (214+42=0 -> NUL, must escape) right at every offset 0..40
        for pos in 0..40 {
            let mut raw = vec![b'A'; 80];
            raw[pos] = 214; // encodes as =@
            let encoded = encode_article(&raw, "edge.bin", 128, None);
            let simd = decode_article(&encoded, true, true).unwrap();
            let scalar = decode_article(&encoded, false, true).unwrap();
            assert_eq!(simd.data, raw, "failed at pos={pos}");
            assert_eq!(scalar.data, raw);
        }
    }
}
