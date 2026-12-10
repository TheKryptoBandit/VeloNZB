use crate::telemetry::TelemetryHub;
use dashmap::DashMap;
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use velonzb_core::error::Result;

struct FileBuffer {
    path: PathBuf,
    expected_size: u64,
    max_written_end: u64,
    preallocated: bool,
    bytes_buffered: usize,
    /// Ordered offset -> payload for automatic contiguous write coalescing
    chunks: BTreeMap<u64, Vec<u8>>,
}

/// Bounded in-memory article write-coalescing cache using positional file I/O (`pwrite` / `seek_write`).
/// Reduces HDD fragmentation and IOPS by sorting out-of-order NNTP segments and merging contiguous spans
/// before flushing to disk.
pub struct ArticleCacheWriter {
    buffers: DashMap<i64, Arc<Mutex<FileBuffer>>>,
    used_bytes: AtomicUsize,
    limit_bytes: AtomicUsize,
    flushes_total: AtomicU64,
    preallocate: std::sync::atomic::AtomicBool,
    telemetry: Arc<TelemetryHub>,
}

impl ArticleCacheWriter {
    pub fn new(limit_mb: usize, preallocate: bool, telemetry: Arc<TelemetryHub>) -> Self {
        Self {
            buffers: DashMap::new(),
            used_bytes: AtomicUsize::new(0),
            limit_bytes: AtomicUsize::new(limit_mb.saturating_mul(1024 * 1024)),
            flushes_total: AtomicU64::new(0),
            preallocate: std::sync::atomic::AtomicBool::new(preallocate),
            telemetry,
        }
    }

    pub fn update_config(&self, limit_mb: usize, preallocate: bool) {
        self.limit_bytes
            .store(limit_mb.saturating_mul(1024 * 1024), Ordering::Relaxed);
        self.preallocate.store(preallocate, Ordering::Relaxed);
    }

    pub fn used_bytes(&self) -> u64 {
        self.used_bytes.load(Ordering::Relaxed) as u64
    }

    pub fn limit_bytes(&self) -> u64 {
        self.limit_bytes.load(Ordering::Relaxed) as u64
    }

    pub fn flushes_total(&self) -> u64 {
        self.flushes_total.load(Ordering::Relaxed)
    }

    /// Buffers a decoded yEnc segment (or writes straight through when cache limit is 0).
    pub async fn write_segment(
        self: &Arc<Self>,
        file_id: i64,
        path: PathBuf,
        expected_size: u64,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<()> {
        let len = data.len();
        if len == 0 {
            return Ok(());
        }

        let limit = self.limit_bytes.load(Ordering::Relaxed);
        if limit == 0 {
            let prealloc = self.preallocate.load(Ordering::Relaxed);
            let telemetry = Arc::clone(&self.telemetry);
            tokio::task::spawn_blocking(move || -> Result<()> {
                let f = open_file(&path, expected_size, prealloc)?;
                write_all_at(&f, offset, &data)?;
                telemetry.add_disk_written_bytes(len as u64);
                Ok(())
            })
            .await
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))??;
            self.flushes_total.fetch_add(1, Ordering::Relaxed);
            return Ok(());
        }

        let entry = self
            .buffers
            .entry(file_id)
            .or_insert_with(|| {
                Arc::new(Mutex::new(FileBuffer {
                    path,
                    expected_size,
                    max_written_end: 0,
                    preallocated: false,
                    bytes_buffered: 0,
                    chunks: BTreeMap::new(),
                }))
            })
            .clone();

        {
            let mut guard = entry.lock();
            if expected_size > guard.expected_size {
                guard.expected_size = expected_size;
            }
            let end_off = offset.saturating_add(len as u64);
            if end_off > guard.max_written_end {
                guard.max_written_end = end_off;
            }
            if let Some(prev) = guard.chunks.insert(offset, data) {
                guard.bytes_buffered = guard.bytes_buffered.saturating_sub(prev.len());
                self.used_bytes.fetch_sub(prev.len(), Ordering::Relaxed);
            }
            guard.bytes_buffered += len;
        }
        let now_used = self.used_bytes.fetch_add(len, Ordering::Relaxed) + len;

        // If cache is above watermark, flush the largest buffered file asynchronously
        if now_used >= limit {
            self.flush_largest().await?;
        }
        Ok(())
    }

    /// Flushes and removes the buffer for a completed file.
    pub async fn flush_file(&self, file_id: i64, remove_entry: bool) -> Result<()> {
        let entry = if remove_entry {
            self.buffers.remove(&file_id).map(|(_, v)| v)
        } else {
            self.buffers.get(&file_id).map(|v| v.clone())
        };
        let Some(buf_arc) = entry else {
            return Ok(());
        };
        self.drain_buffer(&buf_arc).await?;
        if remove_entry {
            let (path, target_len) = {
                let g = buf_arc.lock();
                let t = if g.expected_size > 0 {
                    g.expected_size.max(g.max_written_end)
                } else {
                    g.max_written_end
                };
                (g.path.clone(), t)
            };
            if target_len > 0 {
                let _ = tokio::task::spawn_blocking(move || {
                    if let Ok(meta) = std::fs::metadata(&path) {
                        if meta.len() > target_len {
                            if let Ok(f) = OpenOptions::new().write(true).open(&path) {
                                let _ = f.set_len(target_len);
                            }
                        }
                    }
                })
                .await;
            }
        }
        Ok(())
    }

    /// Drops buffered data for a deleted/cancelled file without touching disk.
    pub fn discard_file(&self, file_id: i64) {
        if let Some((_, buf_arc)) = self.buffers.remove(&file_id) {
            let mut guard = buf_arc.lock();
            let freed = guard.bytes_buffered;
            guard.bytes_buffered = 0;
            guard.chunks.clear();
            sub_saturating(&self.used_bytes, freed);
        }
    }

    pub async fn flush_all(&self) -> Result<()> {
        let ids: Vec<i64> = self.buffers.iter().map(|e| *e.key()).collect();
        for id in ids {
            self.flush_file(id, true).await?;
        }
        Ok(())
    }

    async fn flush_largest(&self) -> Result<()> {
        let mut largest: Option<(i64, usize)> = None;
        for entry in self.buffers.iter() {
            let sz = entry.value().lock().bytes_buffered;
            if sz > 0 && largest.map(|(_, best)| sz > best).unwrap_or(true) {
                largest = Some((*entry.key(), sz));
            }
        }
        if let Some((fid, _)) = largest {
            self.flush_file(fid, false).await?;
        }
        Ok(())
    }

    async fn drain_buffer(&self, buf_arc: &Arc<Mutex<FileBuffer>>) -> Result<()> {
        let (path, expected_size, need_prealloc, drained, byte_count) = {
            let mut guard = buf_arc.lock();
            if guard.chunks.is_empty() {
                return Ok(());
            }
            let drained = std::mem::take(&mut guard.chunks);
            let bc = guard.bytes_buffered;
            guard.bytes_buffered = 0;
            let pre = self.preallocate.load(Ordering::Relaxed) && !guard.preallocated;
            if pre {
                guard.preallocated = true;
            }
            (guard.path.clone(), guard.expected_size, pre, drained, bc)
        };

        sub_saturating(&self.used_bytes, byte_count);

        let telemetry = Arc::clone(&self.telemetry);
        tokio::task::spawn_blocking(move || -> Result<()> {
            let file = open_file(&path, expected_size, need_prealloc)?;
            // Coalesce contiguous runs up to 32 MiB per write syscall (reduces HDD/9p syscall overhead)
            const MAX_RUN: usize = 32 * 1024 * 1024;
            let mut run_start: Option<u64> = None;
            let mut run_buf: Vec<u8> = Vec::new();
            let mut written_total = 0u64;

            for (off, chunk) in drained {
                match run_start {
                    Some(start)
                        if start + (run_buf.len() as u64) == off
                            && run_buf.len() + chunk.len() <= MAX_RUN =>
                    {
                        run_buf.extend_from_slice(&chunk);
                    }
                    Some(start) => {
                        write_all_at(&file, start, &run_buf)?;
                        written_total += run_buf.len() as u64;
                        run_buf.clear();
                        run_start = Some(off);
                        run_buf.extend_from_slice(&chunk);
                    }
                    None => {
                        run_start = Some(off);
                        run_buf.extend_from_slice(&chunk);
                    }
                }
            }
            if let Some(start) = run_start {
                if !run_buf.is_empty() {
                    write_all_at(&file, start, &run_buf)?;
                    written_total += run_buf.len() as u64;
                }
            }
            telemetry.add_disk_written_bytes(written_total);
            Ok(())
        })
        .await
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))??;

        self.flushes_total.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

fn sub_saturating(atom: &AtomicUsize, amount: usize) {
    let mut cur = atom.load(Ordering::Relaxed);
    loop {
        let next = cur.saturating_sub(amount);
        match atom.compare_exchange_weak(cur, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => break,
            Err(actual) => cur = actual,
        }
    }
}

fn open_file(path: &Path, expected_size: u64, preallocate: bool) -> std::io::Result<File> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(path)?;

    if preallocate && expected_size > 0 {
        if let Ok(meta) = file.metadata() {
            if meta.len() < expected_size {
                let _ = file.set_len(expected_size);
            }
        }
    }
    Ok(file)
}

#[cfg(unix)]
fn write_all_at(file: &File, offset: u64, data: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::FileExt;
    file.write_all_at(data, offset)
}

#[cfg(windows)]
fn write_all_at(file: &File, mut offset: u64, mut data: &[u8]) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !data.is_empty() {
        let n = file.seek_write(data, offset)?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "failed to write whole segment buffer",
            ));
        }
        offset += n as u64;
        data = &data[n..];
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn coalesces_out_of_order_segments_correctly() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("reassembled.bin");
        let hub = Arc::new(TelemetryHub::new(64));
        let writer = Arc::new(ArticleCacheWriter::new(16, true, hub));

        writer
            .write_segment(1, target.clone(), 15, 10, b"WORLD".to_vec())
            .await
            .unwrap();
        writer
            .write_segment(1, target.clone(), 15, 0, b"HELLO".to_vec())
            .await
            .unwrap();
        writer
            .write_segment(1, target.clone(), 15, 5, b"_FAST".to_vec())
            .await
            .unwrap();

        assert_eq!(writer.used_bytes(), 15);
        writer.flush_file(1, true).await.unwrap();
        assert_eq!(writer.used_bytes(), 0);
        assert_eq!(std::fs::read(&target).unwrap(), b"HELLO_FASTWORLD");

        // Verify zero-expected-size (e.g. UUencode/Base64 without header size) adds no trailing padding,
        // and final flush truncates any stale pre-allocated oversized file back to exact decoded length.
        let oversized = dir.path().join("exact.bin");
        std::fs::write(&oversized, vec![0u8; 64]).unwrap();
        writer
            .write_segment(2, oversized.clone(), 0, 0, b"EXACT_DATA".to_vec())
            .await
            .unwrap();
        writer.flush_file(2, true).await.unwrap();
        assert_eq!(std::fs::read(&oversized).unwrap(), b"EXACT_DATA");
    }
}
