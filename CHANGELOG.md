# Changelog

All notable changes to **VeloNZB** will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0] - 2026-12-10

Initial release of **VeloNZB** — a high-performance, SIMD-accelerated Usenet NZB downloader written in Rust with an embedded React + TypeScript Web UI and drop-in SABnzbd API compatibility.

### Hardening & Live-Soak Improvements Included in v0.1.0
- **Exact decoded file sizing:** Pre-allocates output files to the exact decoded yEnc `=ybegin size=` header (with final-flush truncation) instead of raw NZB `<segment bytes>`, ensuring bit-exact PAR2 MD5/length matching and SFV CRC32 verification.
- **Obfuscated `-xpost` PAR2, SFV & archive handling:** Skips quoted counter tokens (`"1/14"`, `"14"`), upgrades extensionless names via yEnc headers, detects extensionless `PAR2\0PKT` files by magic bytes, adds extensionless parallel hardware CRC32 **SFV deobfuscation**, passes sibling files to `par2cmdline-turbo` repair, adds RAR5 volume-header ordering + standalone media magic sniffing + `.rar.001` split joining, and guards against promoting a small sample `.mkv` over unextracted archives.
- **Post-processing output eligibility guard:** Fails jobs (`pp_option >= 2`) cleanly instead of reporting `Completed` when output is empty, contains leftover unextracted archives, holds only obfuscated unknown blobs, or contains only metadata/non-media junk in media categories.
- **Soft-archived full history (`preserve_history_on_arr_delete = true`):** When Sonarr/Radarr calls SABnzbd `mode=history&name=delete`, deletes files if requested and hides the row from the SAB API while keeping the full record (`*arr archived`) in VeloNZB's History tab.
- **NNTP pool & abort polish:** Retries stale reused idle TLS sockets (`UnexpectedEof`/`ConnectionReset`/`BrokenPipe`, `45s` TTL) and transient `500 server error` replies without penalizing server health or downgrading pipelining; aborts dead 0%-complete posts after 15 misses while allowing up to 10% missing on actively downloading obfuscated multi-file posts; fixes failed-job `download_secs`; logs exact pipeline-fallback replies and PAR2 milestones to `docker logs`.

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
