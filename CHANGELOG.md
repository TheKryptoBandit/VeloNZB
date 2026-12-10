# Changelog

All notable changes to **VeloNZB** will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Fixed & Improved
- **Exact decoded file sizing (critical pre-allocation fix)**
  - Fixed `expected_size` pre-allocation in `manager.rs` / `disk.rs` to use the exact decoded yEnc `=ybegin size=` header instead of `.max(item.file_size)` (raw NZB `<segment bytes>` includes ~3% yEnc encoding overhead, which previously padded downloaded files with trailing `0x00` bytes and broke exact-length PAR2 signatures and SFV CRC32 checks). Added final flush truncation to exact decoded length as defense-in-depth.
- **Obfuscated `-xpost` PAR2 & archive handling**
  - Skipped quoted numeric/counter tokens (`"1/14"`, `"14"`) in NZB subject filename extraction (`nzb.rs`).
  - Expanded yEnc/UUencode `=ybegin name=` header filename upgrade (both pre-write and safe post-flush) to handle extensionless/counter names (`1_14`, `14`, etc.), not just `file_*.bin`.
  - Added magic-byte `PAR2\0PKT` detection and auto-renaming (`reveal_obfuscated_par2_files`) so extensionless PAR2 index & recovery files trigger full 16 KiB MD5 + IFSC slice-fallback deobfuscation and `par2` cleanup.
  - Added extensionless **SFV CRC32 deobfuscation** (`sfv::deobfuscate_from_sfv`) using parallel hardware `crc32fast` + `rayon` to rename PAR2-less obfuscated RAR4/split volumes (`.rar`, `.r00`, `.r01`, ...) from embedded `.sfv` files.
  - Guarded against promoting a small extensionless sample `.mkv` to the episode name or marking a job `Completed` when larger unextracted archive volumes remain.
  - Passed sibling non-index files directly to `par2cmdline-turbo` repair so damaged obfuscated files can still be matched and recovered.
  - Added magic-byte fallback sniffing for PAR2-less releases (single RAR/7z/ZIP, RAR5 multi-volume header part-number ordering, and extensionless MKV/MP4/AVI/FLAC/OGG/MPEG-TS) plus `.rar.001` split joining.
- **Post-processing output eligibility guard**
  - Automatically fails jobs (`pp_option >= 2`) instead of marking them `Completed` when output folders are empty, contain leftover unextracted archives (by extension or magic bytes), hold only unrecognized obfuscated files, or contain only metadata/non-media junk in media categories — letting Sonarr/Radarr immediately blocklist and grab the next candidate instead of piling up stuck imports.
- **NNTP connection pool, history preservation & abort polish**
  - Added `preserve_history_on_arr_delete` (default `true`): when Sonarr/Radarr calls SABnzbd `mode=history&name=delete`, VeloNZB deletes files if requested and hides the row from the SAB API while keeping the full record (`*arr archived`) in VeloNZB's History UI until manually purged or `history_retention_days` expires.
  - Classified transient `500 server error` NNTP replies as retryable (`ServerUnavailable`) instead of protocol errors so occasional provider hiccups no longer downgrade pipelining to `1x` or trip circuit breakers.
  - Hardened early-abort on obfuscated multi-file NZBs: aborts dead 0%-completed posts after 15 misses (~2s), while allowing up to 10% missing once articles are actively downloading so hidden PAR2 volumes can repair small gaps.
  - Fixed failed downloads always recording `0.0s` by flushing active `download_start` elapsed time inside `finalize_failed_job`.
  - Transparently retries batches when a reused idle TLS socket closes without `close_notify` (`UnexpectedEof` / `ConnectionReset` / `BrokenPipe`) instead of counting a failed article, and tightened default idle socket TTL to `45s`.
  - Included the exact NNTP error reply in `auto_pipeline_fallback` warnings and mirrored Smart PAR2 Hold / repair milestones directly to `docker logs`.

## [0.1.0] - 2026-12-07

Initial public release of **VeloNZB** — a high-performance, SIMD-accelerated Usenet NZB downloader written in Rust with an embedded React + TypeScript Web UI and drop-in SABnzbd API compatibility.

### Added
- **Core Download Engine**
  - Runtime-dispatched SIMD yEnc decoder (`x86_64` AVX2 / SSE2, `aarch64` NEON, scalar fallback) with hardware CRC32, plus automatic UUencode and Base64 fallbacks.
  - Built-in yEnc benchmark via CLI (`--benchmark-yenc <MB>`) and Web UI (**Settings → Benchmark & Backup**).
  - Pipelined NNTP `BODY` fetching (1–16 deep) with automatic fallback to `1x` sequential `BODY` when a server rejects batched commands.
  - Bounded `BTreeMap` in-memory article write-coalescing cache, positional writes (`pwrite` / `seek_write`), file pre-allocation, per-job bandwidth caps, global token-bucket throttling, and idle connection spilling across queued jobs.
  - Graceful `400`/`502`/`503` connection-limit classification and brief dialing backoff while reusing healthy idle sockets.
  - Smart multi-server routing (`smart_score`, `strict_priority`, `round_robin`) with backup pools, retention-day awareness, monthly quotas, EWMA latency scoring, and per-window exponential circuit breakers (`5s → 10s → 20s → 40s → 60s`) that defer queued jobs cleanly during cooldown.
  - Optional pre-download NNTP `STAT` probe and early abort on unrepairable missing-byte bursts.
- **Verification, Repair & Post-Processing**
  - Native parallel PAR2 2.0 packet parsing & verification (`rayon`), `O(1)` GF(2) rolling CRC32 shifted-slice scanning, 16 KiB MD5 obfuscation renaming, and Smart PAR2 Hold (defers `.volXX+YY.par2` recovery downloads until needed).
  - Bundled `par2cmdline-turbo v1.5.0`, `unrar`, and `7z` in the Docker image, plus native Rust ZIP extraction.
  - Mid-set streaming RAR Direct-Unpack (`unrar -vp`), early RAR4/RAR5/ZIP/7z encryption detection, recursive nested archive extraction, `.001` binary split joining, parallel SFV checks, heuristic media deobfuscation, unwanted-extension guard, and optional POSIX `chmod`.
  - Media Sorter templates (Plex/Jellyfin naming expressions for TV, Movie, Date, and Generic) with sidecar subtitle moves, `BDMV`/`VIDEO_TS` preservation, and live dry-run preview.
- **Drop-In SABnzbd API & Migration**
  - Compatible `/api` and `/sabnzbd/api` endpoints (`GET`, `multipart`, `x-www-form-urlencoded` `POST`, JSONP) for Sonarr, Radarr, Lidarr, Readarr, Prowlarr, Whisparr, and Cleanuparr (`queue`, `history`, `qstatus`, `addfile`, `addurl`, `get_config`, `set_config`, `del_config`, `server_stats`, `sort`, `delete_nzf`, `retry_all`, `mark_as_completed`, `restart`, timed pause).
  - 1-click `sabnzbd.ini` migrator (both CLI `--import-sabnzbd-ini` and Web UI) supporting servers, categories, tuning, optional API key reuse, and optional path import.
- **Web UI, Auth & Observability**
  - Single embedded React 19 + TypeScript + Tailwind CSS v4 SPA with real-time WebSocket updates, 6 curated themes, customizable colors/layout/widgets, `Ctrl+K` command palette, drag-and-drop NZB upload, and live console drawer.
  - Pre-queue **NZB Inspector Preview** (`POST /api/v1/queue/inspect` & `/inspect-url`) showing PAR2 overhead, held recovery savings, duplicate status, rule dry-run results, server retention coverage, sorter preview, and collapsible file tree.
  - Visual Automation Rule Engine, RSS/Newznab watchers, 7×24 bandwidth scheduler, signed webhooks (Discord, Slack, Gotify, Pushover, generic JSON), and SABnzbd-compatible post-processing scripts.
  - Per-server historical daily analytics (`7d`/`14d`/`30d` stacked SVG usage chart, completion %, average latency, block-account burn-rate ETA).
  - Native Prometheus `/metrics` endpoint (`text/plain; version=0.0.4`) with optional auth toggle and copy-ready `prometheus.yml` snippet.
  - RFC 2898 PBKDF2-HMAC-SHA256 Web UI accounts (`100,000` iterations) with HMAC-SHA256 signed `HttpOnly; SameSite=Lax` cookies, plus trusted reverse-proxy SSO header auth (`Remote-User` / `X-Auth-Request-User` with optional allowlist).
  - Installable standalone PWA (`/manifest.webmanifest`, service worker), dynamic `theme-color`, browser desktop notifications, and interactive mid-download `PasswordRequired` prompt toast.
  - Structured container logging (`docker logs`) with mirrored engine events, optional JSON output (`VELONZB_LOG_JSON=true`), and masked startup API key display.
