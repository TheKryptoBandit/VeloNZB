# Changelog

All notable changes to **VeloNZB** will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.1] - 2027-01-01

### Fixed
- **NNTP `451` DMCA / Legal Takedown Handling:** Treated non-standard NNTP `451` responses (used by Giganews and other providers for DMCA-removed articles) as missing articles (`BodyResult::Missing` / `STAT` missing) alongside `430`, `423`, and `420`. Prevents `451` responses from falsely triggering `NntpProtocol` errors, downgrading pipelining to `1x`, or tripping the server circuit breaker and stalling queues.
- **Stale Reused Socket EOF Handling:** Extended `is_stale_idle_close` to recognize clean server-side keep-alive EOF (`server closed connection`) on reused pooled connections so idle disconnects recycle cleanly without penalizing server health or pipelining depth.

## [0.5.0] - 2026-12-18

### Added
- **Unified Shared Fleet Dashboard (`Fleet` page):** Dedicated single-pane dashboard aggregating live telemetry, rolling 2-minute combined & per-instance throughput graphs, instance health/storage cards, a **Unified Live Queue** (with instance filter pills, search, PAR2 margin meters, and working inline Pause/Resume/Delete across every linked instance), and **Unified Recent History** (chronologically merged with inline Retry & Delete across instances), plus **Pause All / Resume All**, per-instance quick speed limits, **Add NZB to Instance**, and **Update All Instances**.
- **Seamless In-Tab Instance Switching (Server-Side Fleet Proxy):** Clicking any linked sibling in the header Fleet Switcher or clicking **Manage** on a Fleet card switches your active browser tab directly into that sibling's full Dashboard, Queue, History, Servers, Rules, Automation, and Settings via a secure server-side reverse proxy (`ANY /api/v1/instances/{id}/proxy/{*rest}`) that injects sibling `X-Api-Key` credentials server-side (never exposing keys to the browser), enforces path-traversal & loop-hop protection, and streams live updates without opening a second tab.
- **Fleet Aggregator & Bulk Control API:** Added `GET /api/v1/instances/overview`, `POST /api/v1/instances/pause-all`, `POST /api/v1/instances/resume-all`, and `ANY /api/v1/instances/{id}/proxy/{*rest}` backed by pooled HTTP keep-alive clients, plus keyboard shortcut `G F` and `Ctrl+K` **Go to Shared Fleet Dashboard**.

## [0.4.0] - 2026-12-18

### Added
- **Unified Multi-Instance Fleet Switcher (`Settings → Instances` + Header Switcher):** Link sibling VeloNZB containers (e.g. `velonzb-tv` and `velonzb-movies`) via server-side proxied `[[instances]]` config with redacted API keys, inline connection testing, combined live speed & queue totals in the header, 1-click instance switching, **Check All Updates**, and **Update All Instances** (`/api/v1/instances/*`).
- **Collapsible Show Groups in Queue:** New **`Group Shows`** toggle in the Queue toolbar collapses queued episodes of the same TV/anime show into expandable group cards (`Charmed · 12 episodes · S01E01 → S02E05`) with aggregate progress bars and 1-click **Move Show to Top**, **Pause/Resume Show**, and **Delete Show** actions, plus crisp `S01E01` episode pills on individual rows.
- **Async Streaming Cross-Drive Move & Separate Move Pool:** Offloaded Stage 4 moves and Media Sorter moves onto `spawn_blocking` under a dedicated `move_sem` I/O pool (releasing the CPU-heavy PAR2/unpack `postproc_sem` worker immediately before cross-drive copies), using 4 MiB buffered atomic `.velotmp → rename` streaming writes with live `%`, `GiB`, and `MB/s` progress updates on Queue cards.
- **Live PAR2 Recovery Margin Meter:** Queue rows now display real-time PAR2 headroom (`PAR2: 12.4 MiB / 180.0 MiB` with a color-coded green/amber/red margin bar) whenever a downloading job encounters missing articles.

## [0.3.0] - 2026-12-18

### Added
- **Verified In-App Self-Update & Rollback (`Settings → Updates`):** Check GitHub Releases automatically or on demand, view release notes, and apply 1-click updates right inside VeloNZB without manual Portainer/Docker redeploys. Downloads the native `linux/amd64` or `linux/arm64` binary, verifies its SHA-256 digest against `SHA256SUMS.txt`, smoke-tests `--version`, optionally waits for active downloads and post-processing to finish, atomically installs into `/config/bin/velonzb` (preserving `.prev` for 1-click rollback), and restarts cleanly while open browser tabs auto-reload onto the new version.
- **Zero-Brick Docker Entrypoint Supervisor:** Upgraded `docker-entrypoint.sh` to handle in-container re-exec on self-update/rollback (exit code `75`), automatically roll back to the previous override or base image if a newly installed binary fails to bind HTTP on boot, and automatically clean up stale overrides whenever a newer Docker image is pulled later.
- **Optional Auto-Update on Idle & Update Badges:** Added `[updates]` configuration (`check_enabled`, `check_interval_hours`, `auto_update_on_idle`, `include_prereleases`, `github_repo`), REST endpoints (`/api/v1/system/updates`, `/check`, `/apply`, `/cancel`, `/rollback`), sidebar/top-nav update badges, and a `Ctrl+K` **Check for VeloNZB Updates** action.
- **Release Binary Assets in CI:** Added a `binary-export` stage in `Dockerfile` and updated `.github/workflows/docker.yml` so every GitHub Release automatically attaches native `velonzb-linux-amd64`, `velonzb-linux-arm64`, and `SHA256SUMS.txt` alongside the multi-arch GHCR Docker image.

## [0.2.0] - 2026-12-18

### Added
- **Prioritize episodes by season order (`prioritize_episodes_by_season_order`):** Opt-in queue mode that groups queued TV and anime episodes per show at each show's earliest queue slot and orders them chronologically (`S01E01 → S01E02 → S02E01`, full season packs after individual episodes of the same season, `S00` specials after regular seasons, plus `1x02`, `Season N Episode M`, dated `YYYY.MM.DD`, and anime `[Group] Title - 01` / `EP01` formats) while keeping movies, obfuscated jobs, and priority tiers untouched.
- **Immediate preemption of later episodes:** When an earlier episode arrives (e.g. Sonarr queuing seasons out of order) or Season Order is enabled, actively downloading later episodes with remaining pending segments are cleanly yielded back to `Queued` (preserving all downloaded segments, disk buffers, and accurate elapsed timing) so connections switch straight to `S01E01` for faster watch-as-you-download playback.
- **Queue toolbar toggle, one-click sort & Command Palette actions:** Toggle **Season Order: ON/OFF** directly in the **Queue** toolbar, **Settings → Engine**, `POST /api/v1/queue/season-order`, or **`Ctrl+K`**, and sort any existing queue on demand via **Sort queue → Season & Episode (S01E01 → ...)** (`POST /api/v1/queue/sort` with `sort: "episode"` or SABnzbd `mode=queue&name=sort&sort=episode`).

### Fixed
- **Active-job `queue_order` persistence on reorder:** `reorder_jobs` now updates in-memory `queue_order` on active jobs as well as SQLite so the 1-second checkpoint loop never reverts manual drags, queue sorts, or season-order preemptions.
- **Dispatcher idle-slot spilling:** Gated `fill_idle_connections` spilling on actual idle primary dispatch slots (`has_idle_dispatch_slot`) so lower-ordered or preempted episodes stay `Queued` while the top episode saturates server connections.

## [0.1.4] - 2026-12-14

### Fixed
- **Rename Browser Tab modal input reset:** Fixed an unstable `onClose` dependency in `RenameTabModal` that re-ran the modal initialization effect on every 1-second WebSocket telemetry tick, clearing typed input and re-selecting text while editing.
- **Automatic Web UI reload & cache busting after container upgrades:** Open browser tabs now check `/api/v1/system/info` upon WebSocket reconnect and automatically reload when the backend version changes; updated the PWA Service Worker (`velonzb-shell-v2`) and server `Cache-Control` headers (`no-store, no-cache, must-revalidate` for `index.html`, `sw.js`, and `manifest.webmanifest`) so Portainer/Docker updates don't serve stale cached UI versions.

## [0.1.3] - 2026-12-14

### Changed
- **Zero-touch automated releases on `main`:** Unified `.github/workflows/docker.yml` so every push to `main` automatically runs Web UI + Rust workspace tests, builds and publishes native `linux/amd64` + `linux/arm64` GHCR manifests (`:latest`, `:main`, `:sha-...`, plus `:<version>` and `:<major>.<minor>`), creates and pushes the annotated `v<version>` Git tag from `Cargo.toml`, and publishes the formatted GitHub Release from `CHANGELOG.md` via `.github/scripts/release_notes.py` without manual tagging or release drafting.

## [0.1.2] - 2026-12-14

### Added
- **Per-instance custom browser tab titles:** Rename any running VeloNZB instance's browser tab to tell multiple instances apart — via **Customize Studio → Browser Tab Title** (with live tab preview), the sidebar/header brand quick-rename dialog, **`Ctrl+K` → Rename Browser Tab / Instance**, `config.toml` (`[ui].tabTitle`), or `--tab-title` / `VELONZB_TAB_TITLE`.
- **Server-side HTML, PWA manifest & multi-tab sync:** Persists the sanitized tab title per instance, injects it into served `index.html` (`<title>`, `apple-mobile-web-app-title`) and `/manifest.webmanifest` (so standalone PWAs and locked login screens display the custom name before hydration), combines cleanly with live speed/paused/queue prefixes, includes the instance name in desktop notifications and sidebar/login branding, and syncs live across multiple open tabs of the same instance via WebSocket.

## [0.1.1] - 2026-12-10

### Changed
- **Native multi-arch Docker CI:** Switched `.github/workflows/docker.yml` from QEMU emulation to native `ubuntu-latest` (`linux/amd64`) and `ubuntu-24.04-arm` (`linux/arm64`) parallel builds with a manifest-merge job, cutting multi-arch GHCR publish time from ~65 minutes to ~5 minutes.
- **High-RAM write-cache tuning:** Increased coalesced contiguous disk write spans from `8 MiB` to `32 MiB` (`disk.rs`) and replaced the `2048 MiB`-capped slider in **Settings → Engine** with a numeric input (up to `64 GiB`) plus quick-preset chips (`Off`, `256M`, `1G`, `2G`, `4G`, `8G`, `16G`).
- **History pagination:** Added paginated navigation (`50` records per page with range indicator and Previous/Next controls) in **History** so full `*arr`-archived histories can be browsed past the previous 100-item cap.

### Fixed
- **Obfuscated `.par2` recovery counting & DMCA fast-abort:** Counts oversized `Par2Index` files (`>= 512 KiB`, common in obfuscated posts where recovery volumes omit `.volXX+YY`) toward available PAR2 recovery bytes, and adds a high missing-ratio guard (`>= 40%` missing across `>= 15` misses and `> 4 MiB`) so heavily DMCA'd obfuscated posts still abort quickly without falsely tripping on healthy releases.
- **Friendly server names in History → Server Share:** Resolves server UUIDs to their configured display names (with ID tooltip and fallback for removed servers).
- **Periodic history retention pruning:** Runs `prune_old_history(history_retention_days)` every 24 hours in the background tick loop instead of only once at startup, preventing unbounded SQLite growth on long-running containers.
- **Live SABnzbd sorter flags:** `mode=get_config` now reports live enabled status for `enable_tv_sorting`, `enable_movie_sorting`, and `enable_date_sorting` from configured Media Sorters instead of hardcoded `false`.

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
