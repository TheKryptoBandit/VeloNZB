use std::fs::File;
use std::io::Read;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    Rar5,
    Rar4,
    Zip,
    SevenZip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveProbe {
    pub format: ArchiveFormat,
    pub headers_encrypted: bool,
    pub data_encrypted: bool,
}

impl ArchiveProbe {
    pub fn is_encrypted(&self) -> bool {
        self.headers_encrypted || self.data_encrypted
    }
}

/// Inspects the first up to 64 KiB of an archive volume to detect password protection early
/// (RAR4, RAR5, ZIP, 7z) before downloading remaining gigabytes.
pub fn probe_archive_file(path: &Path) -> Option<ArchiveProbe> {
    let mut f = File::open(path).ok()?;
    let mut buf = vec![0u8; 65536];
    let n = f.read(&mut buf).ok()?;
    buf.truncate(n);
    probe_archive_bytes(&buf)
}

pub fn probe_archive_bytes(buf: &[u8]) -> Option<ArchiveProbe> {
    if buf.starts_with(b"Rar!\x1A\x07\x01\x00") {
        return Some(probe_rar5(&buf[8..]));
    }
    if buf.starts_with(b"Rar!\x1A\x07\x00") {
        return Some(probe_rar4(&buf[7..]));
    }
    if buf.len() >= 30 && buf.starts_with(b"PK\x03\x04") {
        let flags = u16::from_le_bytes([buf[6], buf[7]]);
        let encrypted = (flags & 0x0001) != 0;
        return Some(ArchiveProbe {
            format: ArchiveFormat::Zip,
            headers_encrypted: false,
            data_encrypted: encrypted,
        });
    }
    if buf.len() >= 32 && buf.starts_with(b"7z\xBC\xAF\x27\x1C") {
        // 7zAES codec ID: 06 F1 07 01 (appears inside header when encrypted)
        let aes = buf.windows(4).any(|w| w == [0x06, 0xF1, 0x07, 0x01]);
        return Some(ArchiveProbe {
            format: ArchiveFormat::SevenZip,
            headers_encrypted: aes,
            data_encrypted: aes,
        });
    }
    None
}

fn probe_rar4(data: &[u8]) -> ArchiveProbe {
    let mut pos = 0usize;
    let mut headers_encrypted = false;
    let mut data_encrypted = false;

    for _ in 0..16 {
        if pos + 7 > data.len() {
            break;
        }
        let head_type = data[pos + 2];
        let head_flags = u16::from_le_bytes([data[pos + 3], data[pos + 4]]);
        let head_size = u16::from_le_bytes([data[pos + 5], data[pos + 6]]) as usize;
        if head_size < 7 {
            break;
        }

        match head_type {
            // MAIN_HEAD (0x73): bit 0x0080 = MHD_PASSWORD (encrypted archive headers)
            0x73 => {
                if (head_flags & 0x0080) != 0 {
                    headers_encrypted = true;
                    break;
                }
            }
            // FILE_HEAD (0x74): bit 0x0004 = LHD_PASSWORD (encrypted file data)
            0x74 => {
                if (head_flags & 0x0004) != 0 {
                    data_encrypted = true;
                    break;
                }
            }
            _ => {}
        }

        let mut advance = head_size;
        // If LONG_BLOCK flag (0x8000) or FILE_HEAD, add 4-byte packed data size
        if (head_flags & 0x8000) != 0 || head_type == 0x74 {
            if pos + 11 > data.len() {
                break;
            }
            let add_size =
                u32::from_le_bytes([data[pos + 7], data[pos + 8], data[pos + 9], data[pos + 10]])
                    as usize;
            advance = advance.saturating_add(add_size);
        }
        pos = pos.saturating_add(advance);
    }

    ArchiveProbe {
        format: ArchiveFormat::Rar4,
        headers_encrypted,
        data_encrypted,
    }
}

fn probe_rar5(data: &[u8]) -> ArchiveProbe {
    let mut pos = 0usize;
    let mut headers_encrypted = false;
    let mut data_encrypted = false;

    for _ in 0..16 {
        // Each RAR5 block starts with 4-byte CRC32 + vint header_size
        if pos + 5 > data.len() {
            break;
        }
        pos += 4;
        let Some((hdr_size, s_len)) = read_vint(&data[pos..]) else {
            break;
        };
        pos += s_len;
        let hdr_start = pos;
        let hdr_end = hdr_start.saturating_add(hdr_size as usize);
        if hdr_size == 0 || hdr_end > data.len() {
            // Even if block extends past our 64KiB buffer, check header type first
            if let Some((htype, _)) = read_vint(&data[hdr_start..]) {
                if htype == 4 {
                    headers_encrypted = true;
                }
            }
            break;
        }

        let mut cur = hdr_start;
        let Some((hdr_type, l1)) = read_vint(&data[cur..hdr_end]) else {
            break;
        };
        cur += l1;
        let Some((hdr_flags, l2)) = read_vint(&data[cur..hdr_end]) else {
            break;
        };
        cur += l2;

        // Type 4 = HEAD_CRYPT (archive encryption header — header names encrypted)
        if hdr_type == 4 {
            headers_encrypted = true;
            break;
        }

        let extra_size = if (hdr_flags & 0x0001) != 0 {
            let Some((es, le)) = read_vint(&data[cur..hdr_end]) else {
                break;
            };
            cur += le;
            es as usize
        } else {
            0
        };
        let data_size = if (hdr_flags & 0x0002) != 0 {
            let Some((ds, ld)) = read_vint(&data[cur..hdr_end]) else {
                break;
            };
            cur += ld;
            ds as usize
        } else {
            0
        };

        // Type 2 = HEAD_FILE: scan extra records at [hdr_end - extra_size .. hdr_end] for FHEXTRA_CRYPT (0x01)
        if hdr_type == 2 && extra_size > 0 && extra_size <= hdr_end.saturating_sub(cur) {
            let mut ex = hdr_end - extra_size;
            while ex < hdr_end {
                let Some((rec_size, lr)) = read_vint(&data[ex..hdr_end]) else {
                    break;
                };
                ex += lr;
                let rec_end = ex.saturating_add(rec_size as usize);
                if rec_size == 0 || rec_end > hdr_end {
                    break;
                }
                if let Some((rec_type, _)) = read_vint(&data[ex..rec_end]) {
                    if rec_type == 0x01 {
                        data_encrypted = true;
                        break;
                    }
                }
                ex = rec_end;
            }
            if data_encrypted {
                break;
            }
        }

        pos = hdr_end.saturating_add(data_size);
    }

    ArchiveProbe {
        format: ArchiveFormat::Rar5,
        headers_encrypted,
        data_encrypted,
    }
}

fn read_vint(slice: &[u8]) -> Option<(u64, usize)> {
    let mut val = 0u64;
    for (i, &b) in slice.iter().take(10).enumerate() {
        val |= ((b & 0x7F) as u64) << (i * 7);
        if (b & 0x80) == 0 {
            return Some((val, i + 1));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_encrypted_zip_rar4_and_rar5() {
        // Encrypted ZIP local file header
        let mut zip = vec![0u8; 32];
        zip[0..4].copy_from_slice(b"PK\x03\x04");
        zip[6..8].copy_from_slice(&0x0001u16.to_le_bytes());
        let p = probe_archive_bytes(&zip).unwrap();
        assert_eq!(p.format, ArchiveFormat::Zip);
        assert!(p.is_encrypted());

        // Plain ZIP
        zip[6..8].copy_from_slice(&0u16.to_le_bytes());
        assert!(!probe_archive_bytes(&zip).unwrap().is_encrypted());

        // RAR4 with MHD_PASSWORD (0x0080)
        let mut rar4 = b"Rar!\x1A\x07\x00".to_vec();
        rar4.extend_from_slice(&[0x00, 0x00, 0x73, 0x80, 0x00, 0x0D, 0x00, 0, 0, 0, 0, 0, 0]);
        let p4 = probe_archive_bytes(&rar4).unwrap();
        assert_eq!(p4.format, ArchiveFormat::Rar4);
        assert!(p4.headers_encrypted);

        // RAR5 with HEAD_CRYPT (type 4)
        let mut rar5 = b"Rar!\x1A\x07\x01\x00".to_vec();
        rar5.extend_from_slice(&[0, 0, 0, 0, 3, 4, 0, 0]);
        let p5 = probe_archive_bytes(&rar5).unwrap();
        assert_eq!(p5.format, ArchiveFormat::Rar5);
        assert!(p5.headers_encrypted);
    }
}
