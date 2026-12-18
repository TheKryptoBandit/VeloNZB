use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashMap;
use std::path::Path;
use velonzb_core::error::{Result, VeloError};
use velonzb_core::models::{
    FileKind, HistoryRecord, JobFileRecord, JobRecord, JobStatus, SegmentRecord, SegmentState,
    StageLogEntry,
};
use velonzb_core::nzb::ParsedNzbFile;

pub struct Database {
    conn: Mutex<Connection>,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(path).map_err(|e| VeloError::Database(e.to_string()))?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;
            PRAGMA temp_store = MEMORY;
            PRAGMA cache_size = -16000;
            PRAGMA busy_timeout = 5000;
            ",
        )
        .map_err(|e| VeloError::Database(e.to_string()))?;

        let db = Self {
            conn: Mutex::new(conn),
        };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&self) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS jobs (
                id TEXT PRIMARY KEY,
                nzo_id TEXT NOT NULL UNIQUE,
                name TEXT NOT NULL,
                original_name TEXT NOT NULL,
                nzb_filename TEXT NOT NULL,
                category TEXT NOT NULL,
                tags_json TEXT NOT NULL,
                priority INTEGER NOT NULL,
                pp_option INTEGER NOT NULL,
                script TEXT,
                password TEXT,
                status TEXT NOT NULL,
                queue_order INTEGER NOT NULL,
                total_bytes INTEGER NOT NULL,
                downloaded_bytes INTEGER NOT NULL,
                par2_held_bytes INTEGER NOT NULL,
                missing_bytes INTEGER NOT NULL,
                total_segments INTEGER NOT NULL,
                completed_segments INTEGER NOT NULL,
                missing_segments INTEGER NOT NULL,
                direct_unpack INTEGER NOT NULL,
                direct_unpack_status TEXT,
                direct_unpack_progress REAL NOT NULL DEFAULT 0,
                stage_message TEXT,
                stage_progress REAL NOT NULL DEFAULT 0,
                avg_age_days REAL NOT NULL DEFAULT 0,
                poster TEXT NOT NULL,
                groups_json TEXT NOT NULL,
                source TEXT NOT NULL,
                output_dir_override TEXT,
                incomplete_path TEXT NOT NULL,
                final_path TEXT,
                bandwidth_limit_kbps INTEGER,
                duplicate_key TEXT NOT NULL,
                error_message TEXT,
                server_bytes_json TEXT NOT NULL DEFAULT '{}',
                stage_timings_json TEXT NOT NULL DEFAULT '{}',
                created_at TEXT NOT NULL,
                started_at TEXT,
                completed_at TEXT
            );

            CREATE TABLE IF NOT EXISTS job_files (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                file_index INTEGER NOT NULL,
                filename TEXT NOT NULL,
                subject TEXT NOT NULL,
                poster TEXT NOT NULL,
                posted_at INTEGER NOT NULL,
                kind TEXT NOT NULL,
                par2_blocks INTEGER NOT NULL DEFAULT 0,
                held INTEGER NOT NULL DEFAULT 0,
                total_bytes INTEGER NOT NULL,
                downloaded_bytes INTEGER NOT NULL DEFAULT 0,
                total_segments INTEGER NOT NULL,
                completed_segments INTEGER NOT NULL DEFAULT 0,
                missing_segments INTEGER NOT NULL DEFAULT 0,
                crc_valid INTEGER,
                completed INTEGER NOT NULL DEFAULT 0,
                paused INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_job_files_job ON job_files(job_id, file_index);

            CREATE TABLE IF NOT EXISTS segments (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                file_id INTEGER NOT NULL REFERENCES job_files(id) ON DELETE CASCADE,
                number INTEGER NOT NULL,
                message_id TEXT NOT NULL,
                bytes INTEGER NOT NULL,
                state INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_segments_job_state ON segments(job_id, state, file_id, number);
            CREATE INDEX IF NOT EXISTS idx_segments_file ON segments(file_id, number);

            CREATE TABLE IF NOT EXISTS history (
                id TEXT PRIMARY KEY,
                nzo_id TEXT NOT NULL,
                name TEXT NOT NULL,
                nzb_filename TEXT NOT NULL,
                category TEXT NOT NULL,
                tags_json TEXT NOT NULL,
                status TEXT NOT NULL,
                total_bytes INTEGER NOT NULL,
                downloaded_bytes INTEGER NOT NULL,
                missing_bytes INTEGER NOT NULL,
                download_secs REAL NOT NULL,
                avg_speed_bps INTEGER NOT NULL,
                verify_secs REAL NOT NULL,
                repair_secs REAL NOT NULL,
                unpack_secs REAL NOT NULL,
                script_secs REAL NOT NULL,
                direct_unpacked INTEGER NOT NULL,
                par2_repaired INTEGER NOT NULL,
                par2_blocks_missing INTEGER NOT NULL,
                par2_blocks_repaired INTEGER NOT NULL,
                final_path TEXT,
                script TEXT,
                script_exit_code INTEGER,
                script_log TEXT,
                error_message TEXT,
                server_bytes_json TEXT NOT NULL,
                stage_log_json TEXT NOT NULL,
                duplicate_key TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL,
                completed_at TEXT NOT NULL,
                nzb_backup_path TEXT,
                archived INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_history_completed ON history(completed_at DESC);
            CREATE INDEX IF NOT EXISTS idx_history_dup ON history(duplicate_key);

            CREATE TABLE IF NOT EXISTS server_usage (
                server_id TEXT NOT NULL,
                day TEXT NOT NULL,
                bytes INTEGER NOT NULL DEFAULT 0,
                articles_ok INTEGER NOT NULL DEFAULT 0,
                articles_missing INTEGER NOT NULL DEFAULT 0,
                articles_failed INTEGER NOT NULL DEFAULT 0,
                latency_sum_ms REAL NOT NULL DEFAULT 0,
                latency_samples INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (server_id, day)
            );

            CREATE TABLE IF NOT EXISTS rss_seen (
                feed_id TEXT NOT NULL,
                guid TEXT NOT NULL,
                title TEXT NOT NULL,
                matched INTEGER NOT NULL DEFAULT 0,
                seen_at TEXT NOT NULL,
                PRIMARY KEY (feed_id, guid)
            );
            ",
        )
        .map_err(|e| VeloError::Database(e.to_string()))?;

        // Safe additive column migrations for existing databases
        for ddl in [
            "ALTER TABLE server_usage ADD COLUMN articles_failed INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE server_usage ADD COLUMN latency_sum_ms REAL NOT NULL DEFAULT 0",
            "ALTER TABLE server_usage ADD COLUMN latency_samples INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE history ADD COLUMN archived INTEGER NOT NULL DEFAULT 0",
        ] {
            let _ = conn.execute(ddl, []);
        }
        Ok(())
    }

    pub fn next_queue_order(&self) -> Result<i64> {
        let conn = self.conn.lock();
        let max_val: Option<i64> = conn
            .query_row("SELECT MAX(queue_order) FROM jobs", [], |r| r.get(0))
            .map_err(|e| VeloError::Database(e.to_string()))?;
        Ok(max_val.unwrap_or(0) + 1)
    }

    pub fn is_duplicate(&self, dup_key: &str) -> Result<bool> {
        let conn = self.conn.lock();
        let active: i64 = conn
            .query_row(
                "SELECT COUNT(1) FROM jobs WHERE duplicate_key = ?1",
                params![dup_key],
                |r| r.get(0),
            )
            .map_err(|e| VeloError::Database(e.to_string()))?;
        if active > 0 {
            return Ok(true);
        }
        let hist: i64 = conn
            .query_row(
                "SELECT COUNT(1) FROM history WHERE duplicate_key = ?1 AND status = 'completed' AND archived = 0",
                params![dup_key],
                |r| r.get(0),
            )
            .map_err(|e| VeloError::Database(e.to_string()))?;
        Ok(hist > 0)
    }

    pub fn insert_job_with_files(
        &self,
        job: &JobRecord,
        files: &[ParsedNzbFile],
        hold_par2_volumes: bool,
    ) -> Result<()> {
        let mut conn = self.conn.lock();
        let tx = conn
            .transaction()
            .map_err(|e| VeloError::Database(e.to_string()))?;

        tx.execute(
            "INSERT INTO jobs (
                id, nzo_id, name, original_name, nzb_filename, category, tags_json,
                priority, pp_option, script, password, status, queue_order,
                total_bytes, downloaded_bytes, par2_held_bytes, missing_bytes,
                total_segments, completed_segments, missing_segments,
                direct_unpack, direct_unpack_status, direct_unpack_progress,
                stage_message, stage_progress, avg_age_days, poster, groups_json,
                source, output_dir_override, incomplete_path, final_path,
                bandwidth_limit_kbps, duplicate_key, error_message,
                server_bytes_json, stage_timings_json, created_at, started_at, completed_at
            ) VALUES (
                ?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,
                ?21,?22,?23,?24,?25,?26,?27,?28,?29,?30,?31,?32,?33,?34,?35,?36,?37,?38,?39,?40
            )",
            params![
                job.id,
                job.nzo_id,
                job.name,
                job.original_name,
                job.nzb_filename,
                job.category,
                serde_json::to_string(&job.tags).unwrap_or_else(|_| "[]".into()),
                job.priority,
                job.pp_option,
                job.script,
                job.password,
                job.status.as_str(),
                job.queue_order,
                job.total_bytes as i64,
                job.downloaded_bytes as i64,
                job.par2_held_bytes as i64,
                job.missing_bytes as i64,
                job.total_segments as i64,
                job.completed_segments as i64,
                job.missing_segments as i64,
                job.direct_unpack as i32,
                job.direct_unpack_status,
                job.direct_unpack_progress,
                job.stage_message,
                job.stage_progress,
                job.avg_age_days,
                job.poster,
                serde_json::to_string(&job.groups).unwrap_or_else(|_| "[]".into()),
                job.source,
                job.output_dir_override,
                job.incomplete_path,
                job.final_path,
                job.bandwidth_limit_kbps.map(|v| v as i64),
                job.duplicate_key,
                job.error_message,
                serde_json::to_string(&job.server_bytes).unwrap_or_else(|_| "{}".into()),
                serde_json::to_string(&job.stage_timings_secs).unwrap_or_else(|_| "{}".into()),
                job.created_at.to_rfc3339(),
                job.started_at.map(|d| d.to_rfc3339()),
                job.completed_at.map(|d| d.to_rfc3339()),
            ],
        )
        .map_err(|e| VeloError::Database(e.to_string()))?;

        {
            let mut file_stmt = tx
                .prepare(
                    "INSERT INTO job_files (
                        job_id, file_index, filename, subject, poster, posted_at,
                        kind, par2_blocks, held, total_bytes, total_segments
                    ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
                )
                .map_err(|e| VeloError::Database(e.to_string()))?;

            let mut seg_stmt = tx
                .prepare(
                    "INSERT INTO segments (job_id, file_id, number, message_id, bytes, state)
                     VALUES (?1,?2,?3,?4,?5,?6)",
                )
                .map_err(|e| VeloError::Database(e.to_string()))?;

            for (idx, f) in files.iter().enumerate() {
                let held = hold_par2_volumes && f.kind == FileKind::Par2Volume;
                file_stmt
                    .execute(params![
                        job.id,
                        idx as i64,
                        f.filename,
                        f.subject,
                        f.poster,
                        f.posted_at,
                        f.kind.as_str(),
                        f.par2_blocks as i64,
                        held as i32,
                        f.total_bytes as i64,
                        f.segments.len() as i64,
                    ])
                    .map_err(|e| VeloError::Database(e.to_string()))?;
                let file_id = tx.last_insert_rowid();
                let seg_state = if held {
                    SegmentState::Held as i32
                } else {
                    SegmentState::Pending as i32
                };
                for seg in &f.segments {
                    seg_stmt
                        .execute(params![
                            job.id,
                            file_id,
                            seg.number as i64,
                            seg.message_id,
                            seg.bytes as i64,
                            seg_state,
                        ])
                        .map_err(|e| VeloError::Database(e.to_string()))?;
                }
            }
        }

        tx.commit()
            .map_err(|e| VeloError::Database(e.to_string()))?;
        Ok(())
    }

    pub fn reset_inflight_on_startup(&self) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE segments SET state = ?1 WHERE state = ?2",
            params![SegmentState::Pending as i32, SegmentState::InFlight as i32],
        )
        .map_err(|e| VeloError::Database(e.to_string()))?;
        conn.execute(
            "UPDATE jobs SET status = 'queued' WHERE status IN ('downloading','verifying','repairing','extracting','moving','running_script')",
            [],
        )
        .map_err(|e| VeloError::Database(e.to_string()))?;
        Ok(())
    }

    pub fn list_jobs(&self) -> Result<Vec<JobRecord>> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare(
                "SELECT id, nzo_id, name, original_name, nzb_filename, category, tags_json,
                        priority, pp_option, script, password, status, queue_order,
                        total_bytes, downloaded_bytes, par2_held_bytes, missing_bytes,
                        total_segments, completed_segments, missing_segments,
                        direct_unpack, direct_unpack_status, direct_unpack_progress,
                        stage_message, stage_progress, avg_age_days, poster, groups_json,
                        source, output_dir_override, incomplete_path, final_path,
                        bandwidth_limit_kbps, duplicate_key, error_message,
                        server_bytes_json, stage_timings_json, created_at, started_at, completed_at
                 FROM jobs
                 ORDER BY priority DESC, queue_order ASC",
            )
            .map_err(|e| VeloError::Database(e.to_string()))?;

        let rows = stmt
            .query_map([], map_job_row)
            .map_err(|e| VeloError::Database(e.to_string()))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| VeloError::Database(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn get_job(&self, id_or_nzo: &str) -> Result<Option<JobRecord>> {
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT id, nzo_id, name, original_name, nzb_filename, category, tags_json,
                    priority, pp_option, script, password, status, queue_order,
                    total_bytes, downloaded_bytes, par2_held_bytes, missing_bytes,
                    total_segments, completed_segments, missing_segments,
                    direct_unpack, direct_unpack_status, direct_unpack_progress,
                    stage_message, stage_progress, avg_age_days, poster, groups_json,
                    source, output_dir_override, incomplete_path, final_path,
                    bandwidth_limit_kbps, duplicate_key, error_message,
                    server_bytes_json, stage_timings_json, created_at, started_at, completed_at
             FROM jobs WHERE id = ?1 OR nzo_id = ?1",
            params![id_or_nzo],
            map_job_row,
        )
        .optional()
        .map_err(|e| VeloError::Database(e.to_string()))
    }

    pub fn update_job(&self, job: &JobRecord) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE jobs SET
                name=?2, category=?3, tags_json=?4, priority=?5, pp_option=?6, script=?7,
                password=?8, status=?9, queue_order=?10, downloaded_bytes=?11,
                par2_held_bytes=?12, missing_bytes=?13, completed_segments=?14,
                missing_segments=?15, direct_unpack=?16, direct_unpack_status=?17,
                direct_unpack_progress=?18, stage_message=?19, stage_progress=?20,
                output_dir_override=?21, final_path=?22, bandwidth_limit_kbps=?23,
                error_message=?24, server_bytes_json=?25, stage_timings_json=?26,
                started_at=?27, completed_at=?28
             WHERE id = ?1",
            params![
                job.id,
                job.name,
                job.category,
                serde_json::to_string(&job.tags).unwrap_or_else(|_| "[]".into()),
                job.priority,
                job.pp_option,
                job.script,
                job.password,
                job.status.as_str(),
                job.queue_order,
                job.downloaded_bytes as i64,
                job.par2_held_bytes as i64,
                job.missing_bytes as i64,
                job.completed_segments as i64,
                job.missing_segments as i64,
                job.direct_unpack as i32,
                job.direct_unpack_status,
                job.direct_unpack_progress,
                job.stage_message,
                job.stage_progress,
                job.output_dir_override,
                job.final_path,
                job.bandwidth_limit_kbps.map(|v| v as i64),
                job.error_message,
                serde_json::to_string(&job.server_bytes).unwrap_or_else(|_| "{}".into()),
                serde_json::to_string(&job.stage_timings_secs).unwrap_or_else(|_| "{}".into()),
                job.started_at.map(|d| d.to_rfc3339()),
                job.completed_at.map(|d| d.to_rfc3339()),
            ],
        )
        .map_err(|e| VeloError::Database(e.to_string()))?;
        Ok(())
    }

    pub fn reorder_jobs(&self, ordered_ids: &[String]) -> Result<()> {
        let mut conn = self.conn.lock();
        let tx = conn
            .transaction()
            .map_err(|e| VeloError::Database(e.to_string()))?;
        for (idx, id) in ordered_ids.iter().enumerate() {
            tx.execute(
                "UPDATE jobs SET queue_order = ?1 WHERE id = ?2 OR nzo_id = ?2",
                params![(idx as i64) + 1, id],
            )
            .map_err(|e| VeloError::Database(e.to_string()))?;
        }
        tx.commit()
            .map_err(|e| VeloError::Database(e.to_string()))?;
        Ok(())
    }

    pub fn delete_job(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM jobs WHERE id = ?1 OR nzo_id = ?1", params![id])
            .map_err(|e| VeloError::Database(e.to_string()))?;
        Ok(())
    }

    pub fn list_job_files(&self, job_id: &str) -> Result<Vec<JobFileRecord>> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare(
                "SELECT id, job_id, file_index, filename, subject, poster, posted_at,
                        kind, par2_blocks, held, total_bytes, downloaded_bytes,
                        total_segments, completed_segments, missing_segments,
                        crc_valid, completed, paused
                 FROM job_files WHERE job_id = ?1 ORDER BY file_index ASC",
            )
            .map_err(|e| VeloError::Database(e.to_string()))?;
        let rows = stmt
            .query_map(params![job_id], |r| {
                let kind_s: String = r.get(7)?;
                let crc_i: Option<i32> = r.get(15)?;
                Ok(JobFileRecord {
                    id: r.get(0)?,
                    job_id: r.get(1)?,
                    file_index: r.get::<_, i64>(2)? as u32,
                    filename: r.get(3)?,
                    subject: r.get(4)?,
                    poster: r.get(5)?,
                    posted_at: r.get(6)?,
                    kind: FileKind::from_str_lossy(&kind_s),
                    par2_blocks: r.get::<_, i64>(8)? as u32,
                    held: r.get::<_, i32>(9)? != 0,
                    total_bytes: r.get::<_, i64>(10)? as u64,
                    downloaded_bytes: r.get::<_, i64>(11)? as u64,
                    total_segments: r.get::<_, i64>(12)? as u32,
                    completed_segments: r.get::<_, i64>(13)? as u32,
                    missing_segments: r.get::<_, i64>(14)? as u32,
                    crc_valid: crc_i.map(|v| v != 0),
                    completed: r.get::<_, i32>(16)? != 0,
                    paused: r.get::<_, i32>(17)? != 0,
                })
            })
            .map_err(|e| VeloError::Database(e.to_string()))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| VeloError::Database(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn job_file_counts(&self, job_id: &str) -> Result<(usize, usize, u64)> {
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT COUNT(1),
                    COALESCE(SUM(CASE WHEN completed = 1 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN kind = 'par2_volume' OR (kind = 'par2_index' AND total_bytes >= 524288) THEN total_bytes ELSE 0 END), 0)
             FROM job_files WHERE job_id = ?1",
            params![job_id],
            |r| {
                Ok((
                    r.get::<_, i64>(0)? as usize,
                    r.get::<_, i64>(1)? as usize,
                    r.get::<_, i64>(2)? as u64,
                ))
            },
        )
        .map_err(|e| VeloError::Database(e.to_string()))
    }

    pub fn list_pending_segments(&self, job_id: &str) -> Result<Vec<SegmentRecord>> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare(
                "SELECT s.id, s.job_id, s.file_id, s.number, s.message_id, s.bytes, s.state
                 FROM segments s
                 JOIN job_files f ON f.id = s.file_id
                 WHERE s.job_id = ?1 AND s.state = 0 AND f.paused = 0 AND f.held = 0
                 ORDER BY f.file_index ASC, s.number ASC",
            )
            .map_err(|e| VeloError::Database(e.to_string()))?;
        let rows = stmt
            .query_map(params![job_id], |r| {
                Ok(SegmentRecord {
                    id: r.get(0)?,
                    job_id: r.get(1)?,
                    file_id: r.get(2)?,
                    number: r.get::<_, i64>(3)? as u32,
                    message_id: r.get(4)?,
                    bytes: r.get::<_, i64>(5)? as u64,
                    state: SegmentState::Pending,
                })
            })
            .map_err(|e| VeloError::Database(e.to_string()))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| VeloError::Database(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn mark_segments_batch(&self, updates: &[(i64, SegmentState)]) -> Result<()> {
        if updates.is_empty() {
            return Ok(());
        }
        let mut conn = self.conn.lock();
        let tx = conn
            .transaction()
            .map_err(|e| VeloError::Database(e.to_string()))?;
        {
            let mut stmt = tx
                .prepare("UPDATE segments SET state = ?1 WHERE id = ?2")
                .map_err(|e| VeloError::Database(e.to_string()))?;
            for &(id, state) in updates {
                stmt.execute(params![state as i32, id])
                    .map_err(|e| VeloError::Database(e.to_string()))?;
            }
        }
        tx.commit()
            .map_err(|e| VeloError::Database(e.to_string()))?;
        Ok(())
    }

    pub fn update_file_progress(
        &self,
        file_id: i64,
        downloaded_bytes: u64,
        completed_segments: u32,
        missing_segments: u32,
        crc_valid: Option<bool>,
        completed: bool,
    ) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE job_files
             SET downloaded_bytes=?2, completed_segments=?3, missing_segments=?4,
                 crc_valid=?5, completed=?6
             WHERE id = ?1",
            params![
                file_id,
                downloaded_bytes as i64,
                completed_segments as i64,
                missing_segments as i64,
                crc_valid.map(|b| b as i32),
                completed as i32,
            ],
        )
        .map_err(|e| VeloError::Database(e.to_string()))?;
        Ok(())
    }

    pub fn set_file_paused(&self, file_id: i64, paused: bool) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE job_files SET paused = ?2 WHERE id = ?1",
            params![file_id, paused as i32],
        )
        .map_err(|e| VeloError::Database(e.to_string()))?;
        Ok(())
    }

    pub fn update_file_filename(&self, file_id: i64, new_name: &str) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE job_files SET filename = ?2 WHERE id = ?1",
            params![file_id, new_name],
        )
        .map_err(|e| VeloError::Database(e.to_string()))?;
        Ok(())
    }

    pub fn delete_job_file(&self, job_id: &str, file_id: i64) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "DELETE FROM job_files WHERE id = ?1 AND job_id = ?2",
            params![file_id, job_id],
        )
        .map_err(|e| VeloError::Database(e.to_string()))?;
        Ok(())
    }

    pub fn mark_history_completed(&self, id_or_nzo: &str) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE history SET status = 'completed', error_message = NULL WHERE id = ?1 OR nzo_id = ?1",
            params![id_or_nzo],
        )
        .map_err(|e| VeloError::Database(e.to_string()))?;
        Ok(())
    }

    /// Unholds enough PAR2 recovery volume files to supply at least `needed_blocks` recovery slices.
    /// Returns the number of newly unheld files and their total released bytes.
    pub fn unhold_par2_files(&self, job_id: &str, needed_blocks: u32) -> Result<(usize, u64)> {
        let mut conn = self.conn.lock();
        let tx = conn
            .transaction()
            .map_err(|e| VeloError::Database(e.to_string()))?;

        let held_files: Vec<(i64, u32, u64)> = {
            let mut stmt = tx
                .prepare(
                    "SELECT id, par2_blocks, total_bytes FROM job_files
                     WHERE job_id = ?1 AND held = 1 AND kind = 'par2_volume'
                     ORDER BY par2_blocks ASC, file_index ASC",
                )
                .map_err(|e| VeloError::Database(e.to_string()))?;
            let rows = stmt
                .query_map(params![job_id], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)? as u32,
                        r.get::<_, i64>(2)? as u64,
                    ))
                })
                .map_err(|e| VeloError::Database(e.to_string()))?;
            rows.filter_map(|r| r.ok()).collect()
        };

        let mut acc_blocks = 0u32;
        let mut released_count = 0usize;
        let mut released_bytes = 0u64;

        for (fid, blocks, bytes) in held_files {
            if released_count > 0 && needed_blocks > 0 && acc_blocks >= needed_blocks {
                break;
            }
            tx.execute("UPDATE job_files SET held = 0 WHERE id = ?1", params![fid])
                .map_err(|e| VeloError::Database(e.to_string()))?;
            tx.execute(
                "UPDATE segments SET state = 0 WHERE file_id = ?1 AND state = 5",
                params![fid],
            )
            .map_err(|e| VeloError::Database(e.to_string()))?;
            acc_blocks = acc_blocks.saturating_add(blocks.max(1));
            released_count += 1;
            released_bytes = released_bytes.saturating_add(bytes);
        }

        if released_bytes > 0 {
            tx.execute(
                "UPDATE jobs SET par2_held_bytes = MAX(0, par2_held_bytes - ?2) WHERE id = ?1",
                params![job_id, released_bytes as i64],
            )
            .map_err(|e| VeloError::Database(e.to_string()))?;
        }

        tx.commit()
            .map_err(|e| VeloError::Database(e.to_string()))?;
        Ok((released_count, released_bytes))
    }

    pub fn insert_history(&self, rec: &HistoryRecord, duplicate_key: &str) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT OR REPLACE INTO history (
                id, nzo_id, name, nzb_filename, category, tags_json, status,
                total_bytes, downloaded_bytes, missing_bytes,
                download_secs, avg_speed_bps, verify_secs, repair_secs, unpack_secs, script_secs,
                direct_unpacked, par2_repaired, par2_blocks_missing, par2_blocks_repaired,
                final_path, script, script_exit_code, script_log, error_message,
                server_bytes_json, stage_log_json, duplicate_key, created_at, completed_at, nzb_backup_path, archived
            ) VALUES (
                ?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,
                ?21,?22,?23,?24,?25,?26,?27,?28,?29,?30,?31,?32
            )",
            params![
                rec.id,
                rec.nzo_id,
                rec.name,
                rec.nzb_filename,
                rec.category,
                serde_json::to_string(&rec.tags).unwrap_or_else(|_| "[]".into()),
                rec.status.as_str(),
                rec.total_bytes as i64,
                rec.downloaded_bytes as i64,
                rec.missing_bytes as i64,
                rec.download_secs,
                rec.avg_speed_bps as i64,
                rec.verify_secs,
                rec.repair_secs,
                rec.unpack_secs,
                rec.script_secs,
                rec.direct_unpacked as i32,
                rec.par2_repaired as i32,
                rec.par2_blocks_missing as i64,
                rec.par2_blocks_repaired as i64,
                rec.final_path,
                rec.script,
                rec.script_exit_code,
                rec.script_log,
                rec.error_message,
                serde_json::to_string(&rec.server_bytes).unwrap_or_else(|_| "{}".into()),
                serde_json::to_string(&rec.stage_log).unwrap_or_else(|_| "[]".into()),
                duplicate_key,
                rec.created_at.to_rfc3339(),
                rec.completed_at.to_rfc3339(),
                rec.nzb_backup_path,
                rec.archived as i32,
            ],
        )
        .map_err(|e| VeloError::Database(e.to_string()))?;
        Ok(())
    }

    pub fn list_history(
        &self,
        start: usize,
        limit: usize,
        category: Option<&str>,
        search: Option<&str>,
        failed_only: bool,
        include_archived: bool,
    ) -> Result<(Vec<HistoryRecord>, usize)> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare(
                "SELECT id, nzo_id, name, nzb_filename, category, tags_json, status,
                        total_bytes, downloaded_bytes, missing_bytes,
                        download_secs, avg_speed_bps, verify_secs, repair_secs, unpack_secs, script_secs,
                        direct_unpacked, par2_repaired, par2_blocks_missing, par2_blocks_repaired,
                        final_path, script, script_exit_code, script_log, error_message,
                        server_bytes_json, stage_log_json, created_at, completed_at, nzb_backup_path, archived
                 FROM history ORDER BY completed_at DESC",
            )
            .map_err(|e| VeloError::Database(e.to_string()))?;

        let rows = stmt
            .query_map([], map_history_row)
            .map_err(|e| VeloError::Database(e.to_string()))?;
        let mut filtered = Vec::new();
        let search_l = search.map(|s| s.to_lowercase());

        for r in rows {
            let item = r.map_err(|e| VeloError::Database(e.to_string()))?;
            if !include_archived && item.archived {
                continue;
            }
            if failed_only && item.status != JobStatus::Failed {
                continue;
            }
            if let Some(cat) = category {
                if !cat.is_empty() && cat != "*" && !item.category.eq_ignore_ascii_case(cat) {
                    continue;
                }
            }
            if let Some(ref q) = search_l {
                if !q.is_empty()
                    && !item.name.to_lowercase().contains(q)
                    && !item.category.to_lowercase().contains(q)
                {
                    continue;
                }
            }
            filtered.push(item);
        }

        let total = filtered.len();
        let page = filtered.into_iter().skip(start).take(limit.max(1)).collect();
        Ok((page, total))
    }

    pub fn get_history(&self, id_or_nzo: &str) -> Result<Option<HistoryRecord>> {
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT id, nzo_id, name, nzb_filename, category, tags_json, status,
                    total_bytes, downloaded_bytes, missing_bytes,
                    download_secs, avg_speed_bps, verify_secs, repair_secs, unpack_secs, script_secs,
                    direct_unpacked, par2_repaired, par2_blocks_missing, par2_blocks_repaired,
                    final_path, script, script_exit_code, script_log, error_message,
                    server_bytes_json, stage_log_json, created_at, completed_at, nzb_backup_path, archived
             FROM history WHERE id = ?1 OR nzo_id = ?1",
            params![id_or_nzo],
            map_history_row,
        )
        .optional()
        .map_err(|e| VeloError::Database(e.to_string()))
    }

    pub fn archive_history(&self, id_or_nzo: &str) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE history SET archived = 1 WHERE id = ?1 OR nzo_id = ?1",
            params![id_or_nzo],
        )
        .map_err(|e| VeloError::Database(e.to_string()))?;
        Ok(())
    }

    pub fn archive_all_history(&self, failed_only: bool) -> Result<usize> {
        let conn = self.conn.lock();
        let n = if failed_only {
            conn.execute(
                "UPDATE history SET archived = 1 WHERE status = 'failed' AND archived = 0",
                [],
            )
        } else {
            conn.execute("UPDATE history SET archived = 1 WHERE archived = 0", [])
        }
        .map_err(|e| VeloError::Database(e.to_string()))?;
        Ok(n)
    }

    pub fn delete_history(&self, id_or_nzo: &str) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "DELETE FROM history WHERE id = ?1 OR nzo_id = ?1",
            params![id_or_nzo],
        )
        .map_err(|e| VeloError::Database(e.to_string()))?;
        Ok(())
    }

    pub fn purge_history(&self, failed_only: bool) -> Result<usize> {
        let conn = self.conn.lock();
        let n = if failed_only {
            conn.execute("DELETE FROM history WHERE status = 'failed'", [])
        } else {
            conn.execute("DELETE FROM history", [])
        }
        .map_err(|e| VeloError::Database(e.to_string()))?;
        Ok(n)
    }

    pub fn prune_old_history(&self, retention_days: u32) -> Result<usize> {
        if retention_days == 0 {
            return Ok(0);
        }
        let cutoff = (Utc::now() - chrono::Duration::days(retention_days as i64)).to_rfc3339();
        let conn = self.conn.lock();
        let n = conn
            .execute("DELETE FROM history WHERE completed_at < ?1", params![cutoff])
            .map_err(|e| VeloError::Database(e.to_string()))?;
        Ok(n)
    }

    pub fn add_server_usage(
        &self,
        server_id: &str,
        bytes: u64,
        articles_ok: u64,
        articles_missing: u64,
        articles_failed: u64,
        latency_sum_ms: f64,
        latency_samples: u64,
    ) -> Result<()> {
        let day = Utc::now().format("%Y-%m-%d").to_string();
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO server_usage (
                server_id, day, bytes, articles_ok, articles_missing,
                articles_failed, latency_sum_ms, latency_samples
             )
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(server_id, day) DO UPDATE SET
               bytes = bytes + excluded.bytes,
               articles_ok = articles_ok + excluded.articles_ok,
               articles_missing = articles_missing + excluded.articles_missing,
               articles_failed = articles_failed + excluded.articles_failed,
               latency_sum_ms = latency_sum_ms + excluded.latency_sum_ms,
               latency_samples = latency_samples + excluded.latency_samples",
            params![
                server_id,
                day,
                bytes as i64,
                articles_ok as i64,
                articles_missing as i64,
                articles_failed as i64,
                latency_sum_ms,
                latency_samples as i64,
            ],
        )
        .map_err(|e| VeloError::Database(e.to_string()))?;
        Ok(())
    }

    /// Returns historical daily usage rows `(server_id, day, bytes, ok, missing, failed, lat_sum, lat_samples)`.
    pub fn query_server_daily_usage(
        &self,
        days: u32,
    ) -> Result<Vec<(String, String, u64, u64, u64, u64, f64, u64)>> {
        let cutoff = (Utc::now() - chrono::Duration::days(days.saturating_sub(1) as i64))
            .format("%Y-%m-%d")
            .to_string();
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare(
                "SELECT server_id, day, bytes, articles_ok, articles_missing,
                        articles_failed, latency_sum_ms, latency_samples
                 FROM server_usage
                 WHERE day >= ?1
                 ORDER BY day ASC",
            )
            .map_err(|e| VeloError::Database(e.to_string()))?;
        let rows = stmt
            .query_map(params![cutoff], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)? as u64,
                    r.get::<_, i64>(3)? as u64,
                    r.get::<_, i64>(4)? as u64,
                    r.get::<_, i64>(5)? as u64,
                    r.get::<_, f64>(6)?,
                    r.get::<_, i64>(7)? as u64,
                ))
            })
            .map_err(|e| VeloError::Database(e.to_string()))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| VeloError::Database(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn history_status_counts(&self) -> Result<(u64, u64)> {
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT
                COALESCE(SUM(CASE WHEN status = 'completed' THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN status = 'failed' THEN 1 ELSE 0 END), 0)
             FROM history",
            [],
            |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64)),
        )
        .map_err(|e| VeloError::Database(e.to_string()))
    }

    /// Returns `(server_id, bytes_today, bytes_this_month)` for all recorded servers.
    pub fn load_server_usage_summary(&self) -> Result<Vec<(String, u64, u64)>> {
        let today = Utc::now().format("%Y-%m-%d").to_string();
        let month_prefix = Utc::now().format("%Y-%m-").to_string() + "%";
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare(
                "SELECT server_id,
                        COALESCE(SUM(CASE WHEN day = ?1 THEN bytes ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN day LIKE ?2 THEN bytes ELSE 0 END), 0)
                 FROM server_usage GROUP BY server_id",
            )
            .map_err(|e| VeloError::Database(e.to_string()))?;
        let rows = stmt
            .query_map(params![today, month_prefix], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)? as u64,
                    r.get::<_, i64>(2)? as u64,
                ))
            })
            .map_err(|e| VeloError::Database(e.to_string()))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| VeloError::Database(e.to_string()))?);
        }
        Ok(out)
    }

    /// Returns `(server_id, bytes_day, bytes_week, bytes_month, bytes_total)` for SABnzbd `server_stats`.
    pub fn load_server_usage_extended(&self) -> Result<HashMap<String, (u64, u64, u64, u64)>> {
        let today = Utc::now().format("%Y-%m-%d").to_string();
        let week_start = (Utc::now() - chrono::Duration::days(6))
            .format("%Y-%m-%d")
            .to_string();
        let month_prefix = Utc::now().format("%Y-%m-").to_string() + "%";
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare(
                "SELECT server_id,
                        COALESCE(SUM(CASE WHEN day = ?1 THEN bytes ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN day >= ?2 THEN bytes ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN day LIKE ?3 THEN bytes ELSE 0 END), 0),
                        COALESCE(SUM(bytes), 0)
                 FROM server_usage GROUP BY server_id",
            )
            .map_err(|e| VeloError::Database(e.to_string()))?;
        let rows = stmt
            .query_map(params![today, week_start, month_prefix], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    (
                        r.get::<_, i64>(1)? as u64,
                        r.get::<_, i64>(2)? as u64,
                        r.get::<_, i64>(3)? as u64,
                        r.get::<_, i64>(4)? as u64,
                    ),
                ))
            })
            .map_err(|e| VeloError::Database(e.to_string()))?;
        let mut out = HashMap::new();
        for r in rows {
            let (k, v) = r.map_err(|e| VeloError::Database(e.to_string()))?;
            out.insert(k, v);
        }
        Ok(out)
    }

    pub fn rss_is_seen(&self, feed_id: &str, guid: &str) -> Result<bool> {
        let conn = self.conn.lock();
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(1) FROM rss_seen WHERE feed_id = ?1 AND guid = ?2",
                params![feed_id, guid],
                |r| r.get(0),
            )
            .map_err(|e| VeloError::Database(e.to_string()))?;
        Ok(count > 0)
    }

    pub fn rss_mark_seen(&self, feed_id: &str, guid: &str, title: &str, matched: bool) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT OR IGNORE INTO rss_seen (feed_id, guid, title, matched, seen_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![feed_id, guid, title, matched as i32, Utc::now().to_rfc3339()],
        )
        .map_err(|e| VeloError::Database(e.to_string()))?;
        Ok(())
    }

    pub fn history_totals(&self) -> Result<(u64, u64, u64, u64)> {
        let today = Utc::now().format("%Y-%m-%d").to_string() + "%";
        let week_cutoff = (Utc::now() - chrono::Duration::days(7)).to_rfc3339();
        let month = Utc::now().format("%Y-%m-").to_string() + "%";
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT
                COALESCE(SUM(CASE WHEN completed_at LIKE ?1 THEN downloaded_bytes ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN completed_at >= ?2 THEN downloaded_bytes ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN completed_at LIKE ?3 THEN downloaded_bytes ELSE 0 END), 0),
                COALESCE(SUM(downloaded_bytes), 0)
             FROM history",
            params![today, week_cutoff, month],
            |r| {
                Ok((
                    r.get::<_, i64>(0)? as u64,
                    r.get::<_, i64>(1)? as u64,
                    r.get::<_, i64>(2)? as u64,
                    r.get::<_, i64>(3)? as u64,
                ))
            },
        )
        .map_err(|e| VeloError::Database(e.to_string()))
    }
}

fn parse_dt(s: String) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(&s)
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or_else(|_| Utc::now())
}

fn map_job_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<JobRecord> {
    let tags_s: String = r.get(6)?;
    let status_s: String = r.get(11)?;
    let groups_s: String = r.get(27)?;
    let srv_s: String = r.get(35)?;
    let timings_s: String = r.get(36)?;
    let created_s: String = r.get(37)?;
    let started_s: Option<String> = r.get(38)?;
    let completed_s: Option<String> = r.get(39)?;

    Ok(JobRecord {
        id: r.get(0)?,
        nzo_id: r.get(1)?,
        name: r.get(2)?,
        original_name: r.get(3)?,
        nzb_filename: r.get(4)?,
        category: r.get(5)?,
        tags: serde_json::from_str(&tags_s).unwrap_or_default(),
        priority: r.get(7)?,
        pp_option: r.get(8)?,
        script: r.get(9)?,
        password: r.get(10)?,
        status: JobStatus::from_str_lossy(&status_s),
        queue_order: r.get(12)?,
        total_bytes: r.get::<_, i64>(13)? as u64,
        downloaded_bytes: r.get::<_, i64>(14)? as u64,
        par2_held_bytes: r.get::<_, i64>(15)? as u64,
        missing_bytes: r.get::<_, i64>(16)? as u64,
        total_segments: r.get::<_, i64>(17)? as u32,
        completed_segments: r.get::<_, i64>(18)? as u32,
        missing_segments: r.get::<_, i64>(19)? as u32,
        direct_unpack: r.get::<_, i32>(20)? != 0,
        direct_unpack_status: r.get(21)?,
        direct_unpack_progress: r.get(22)?,
        stage_message: r.get(23)?,
        stage_progress: r.get(24)?,
        avg_age_days: r.get(25)?,
        poster: r.get(26)?,
        groups: serde_json::from_str(&groups_s).unwrap_or_default(),
        source: r.get(28)?,
        output_dir_override: r.get(29)?,
        incomplete_path: r.get(30)?,
        final_path: r.get(31)?,
        bandwidth_limit_kbps: r.get::<_, Option<i64>>(32)?.map(|v| v as u64),
        duplicate_key: r.get(33)?,
        error_message: r.get(34)?,
        server_bytes: serde_json::from_str::<HashMap<String, u64>>(&srv_s).unwrap_or_default(),
        stage_timings_secs: serde_json::from_str::<HashMap<String, f64>>(&timings_s)
            .unwrap_or_default(),
        created_at: parse_dt(created_s),
        started_at: started_s.map(parse_dt),
        completed_at: completed_s.map(parse_dt),
    })
}

fn map_history_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryRecord> {
    let tags_s: String = r.get(5)?;
    let status_s: String = r.get(6)?;
    let srv_s: String = r.get(25)?;
    let log_s: String = r.get(26)?;
    let created_s: String = r.get(27)?;
    let completed_s: String = r.get(28)?;

    Ok(HistoryRecord {
        id: r.get(0)?,
        nzo_id: r.get(1)?,
        name: r.get(2)?,
        nzb_filename: r.get(3)?,
        category: r.get(4)?,
        tags: serde_json::from_str(&tags_s).unwrap_or_default(),
        status: JobStatus::from_str_lossy(&status_s),
        total_bytes: r.get::<_, i64>(7)? as u64,
        downloaded_bytes: r.get::<_, i64>(8)? as u64,
        missing_bytes: r.get::<_, i64>(9)? as u64,
        download_secs: r.get(10)?,
        avg_speed_bps: r.get::<_, i64>(11)? as u64,
        verify_secs: r.get(12)?,
        repair_secs: r.get(13)?,
        unpack_secs: r.get(14)?,
        script_secs: r.get(15)?,
        direct_unpacked: r.get::<_, i32>(16)? != 0,
        par2_repaired: r.get::<_, i32>(17)? != 0,
        par2_blocks_missing: r.get::<_, i64>(18)? as u32,
        par2_blocks_repaired: r.get::<_, i64>(19)? as u32,
        final_path: r.get(20)?,
        script: r.get(21)?,
        script_exit_code: r.get(22)?,
        script_log: r.get(23)?,
        error_message: r.get(24)?,
        server_bytes: serde_json::from_str(&srv_s).unwrap_or_default(),
        stage_log: serde_json::from_str::<Vec<StageLogEntry>>(&log_s).unwrap_or_default(),
        created_at: parse_dt(created_s),
        completed_at: parse_dt(completed_s),
        nzb_backup_path: r.get(29)?,
        archived: r.get::<_, i32>(30).unwrap_or(0) != 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archives_history_for_sab_while_preserving_in_ui() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("test.db")).unwrap();
        let now = Utc::now();
        let rec = HistoryRecord {
            id: "h1".into(),
            nzo_id: "VELONZB_nzo_1".into(),
            name: "Show.S01E01".into(),
            nzb_filename: "Show.S01E01.nzb".into(),
            category: "tv".into(),
            tags: vec![],
            status: JobStatus::Completed,
            total_bytes: 1000,
            downloaded_bytes: 1000,
            missing_bytes: 0,
            download_secs: 5.0,
            avg_speed_bps: 200,
            verify_secs: 0.1,
            repair_secs: 0.0,
            unpack_secs: 0.5,
            script_secs: 0.0,
            direct_unpacked: false,
            par2_repaired: false,
            par2_blocks_missing: 0,
            par2_blocks_repaired: 0,
            final_path: None,
            script: None,
            script_exit_code: None,
            script_log: None,
            error_message: None,
            server_bytes: HashMap::new(),
            stage_log: vec![],
            created_at: now,
            completed_at: now,
            nzb_backup_path: None,
            archived: false,
        };
        db.insert_history(&rec, "dup-key-1").unwrap();
        assert!(db.is_duplicate("dup-key-1").unwrap());
        assert_eq!(db.list_history(0, 10, None, None, false, false).unwrap().1, 1);

        // Simulate Sonarr calling mode=history&name=delete -> soft-archive
        db.archive_history("VELONZB_nzo_1").unwrap();
        assert_eq!(db.list_history(0, 10, None, None, false, false).unwrap().1, 0);
        let (ui_items, ui_total) = db.list_history(0, 10, None, None, false, true).unwrap();
        assert_eq!(ui_total, 1);
        assert!(ui_items[0].archived);
        // Archived items must not block a future re-download if user grabs it again
        assert!(!db.is_duplicate("dup-key-1").unwrap());
    }
}
