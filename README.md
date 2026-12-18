<div align="center">

<img src="assets/banner.png" alt="VeloNZB — SIMD-Accelerated Usenet Engine" width="100%" />

<br />

**A high-performance, SIMD-accelerated, deeply customizable Usenet NZB downloader written in Rust — with an embedded React Web UI and drop-in SABnzbd API compatibility.**

[![CI](https://github.com/TheKryptoBandit/VeloNZB/actions/workflows/ci.yml/badge.svg)](https://github.com/TheKryptoBandit/VeloNZB/actions/workflows/ci.yml)
[![Docker Release](https://github.com/TheKryptoBandit/VeloNZB/actions/workflows/docker.yml/badge.svg)](https://github.com/TheKryptoBandit/VeloNZB/actions/workflows/docker.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-22d3ee.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-2021-818cf8.svg)](#local-development)
[![Platforms](https://img.shields.io/badge/Docker-amd64%20%7C%20arm64-38bdf8.svg)](#quick-start-docker)

[Features](#features) • [Why VeloNZB](#why-velonzb-over-sabnzbd) • [Quick Start](#quick-start-docker) • [Migrate from SABnzbd](#migrate-from-sabnzbd) • [\*arr Setup](#connecting-sonarr--radarr--arr-apps) • [Observability & Auth](#authentication--prometheus-metrics) • [Local Dev](#local-development)

</div>

---

## Why VeloNZB over SABnzbd?

VeloNZB is engineered as a fast, low-overhead drop-in replacement for SABnzbd (`Sonarr`, `Radarr`, `Lidarr`, `Readarr`, `Prowlarr`, `Whisparr`, `Cleanuparr`) without Python runtime or GIL bottlenecks.

| Area | VeloNZB | Stock SABnzbd |
|---|---|---|
| **Runtime** | Single compiled Rust binary (`~13 MiB`) with embedded SPA | Python interpreter + external web templates |
| **Idle RAM (observed)** | `~14–15 MiB` idle in Docker | `~60+ MiB` idle in Docker |
| **yEnc Decoding** | Runtime-dispatched **AVX2 / SSE2 / NEON** + HW CRC32 (`1,889 MB/s` bare-metal / `1,083 MB/s` WSL2 Docker, 64 MiB bench) | C extension (`sabctools`) behind Python coordinator |
| **PAR2 Verification** | Native parallel `rayon` MD5 + `O(1)` GF(2) rolling CRC32 shifted-slice scan + **Smart PAR2 Hold** + bundled `par2cmdline-turbo v1.5.0` | External `par2` verification/repair |
| **Pre-Queue Inspection** | Built-in **NZB Inspector Preview** (size, PAR2 savings, duplicate check, rule dry-run, server retention, sorter path, file tree) | No native pre-queue inspector |
| **Automation Rules** | Visual **14-condition / 12-action** rule engine with live dry-run simulator | Pre-queue Python scripts required for advanced rules |
| **Multi-Server Analytics** | `7d` / `14d` / `30d` stacked daily usage charts, avg latency, completion %, and block-account burn-rate ETA | Basic per-server byte counters |
| **Metrics** | Native Prometheus `GET /metrics` (`text/plain; version=0.0.4`) | Requires external exporter container |
| **Auth / SSO** | PBKDF2-HMAC-SHA256 login (`HttpOnly` signed cookies) + trusted reverse-proxy headers (`Remote-User` / `X-Auth-Request-User`) | Basic HTTP / form auth |
| **Web UI** | Real-time WebSocket React 19 SPA, installable **PWA**, customizable themes/widgets, live password-prompt toast | Polling template UI |

> **Honest status note (`v0.5.x`):** VeloNZB has been verified on real Usenet feeds and automated test suites, including graceful runtime SSE2 fallback and live NNTP auto-pipeline fallback. Running it side-by-side with SABnzbd first (see [Side-by-Side Testing](#side-by-side-testing-in-an-existing-stack)) is recommended before fully retiring a long-running setup.

---

## Features

### Core High-Speed Engine
- **SIMD yEnc + Hardware CRC32** — Runtime-detected `x86_64` AVX2 / SSE2 and `aarch64` NEON decoding with scalar fallback, plus automatic **UUencode** and **Base64** decoding fallbacks and a built-in benchmark (`--benchmark-yenc 64`).
- **Pipelined NNTP with Auto-Fallback** — Batches `1–16` `BODY <msg-id>` commands per TLS connection; automatically downgrades to `1x` sequential `BODY` if a provider rejects pipelining.
- **Coalesced RAM Write Cache & Positional I/O** — Out-of-order segments merge in a bounded `BTreeMap` cache (up to 32 MiB contiguous writes), pre-allocated on disk and written via positional `pwrite`/`seek_write`.
- **Smart Multi-Server Routing** — `smart_score`, `strict_priority`, and `round_robin` routing across primary and backup/fill pools with retention filtering, monthly quotas, EWMA latency scoring, `400`/`502`/`503` connection-limit backoff (while reusing healthy idle sockets), and exponential circuit breakers (`5s → 60s`) that defer queued jobs cleanly without falsely marking articles missing.
- **Per-Job Bandwidth Caps & Fast Dead-Post Abort** — Throttle individual downloads alongside global caps, timed pause, idle connection spilling, optional pre-download `STAT` sampling, and early abort when missing bytes exceed available PAR2 recovery.
- **Season-Order Episode Prioritization & Collapsible Show Groups** — Optional per-show chronological queue ordering (`S01E01 → S01E02 → S02E01`, supporting TV, season packs, dated shows, and anime numbering) that immediately preempts later in-progress episodes with zero lost progress, paired with collapsible per-show Queue group cards (1-click Move to Top, Pause/Resume, and Delete Show) and live per-job **PAR2 recovery margin** meters.
- **Async Streaming Cross-Drive Moves** — Instant atomic rename on the same mount, or 4 MiB buffered atomic `.velotmp → rename` streaming copy across drives (e.g. NVMe/RAM `/incomplete` → HDD `/complete`) on a dedicated I/O move pool with live `%` and `MB/s` progress so PAR2/unpack workers never stall behind slow disk writes.

### Verification, Repair & Post-Processing
- **Smart PAR2 Hold** — Defers downloading `.volXX+YY.par2` recovery volumes unless damage is actually detected, then releases only the exact blocks needed.
- **Streaming Direct-Unpack** — Launches mid-set RAR extraction (`unrar -vp`) as soon as volume 1 lands, with early RAR4/RAR5/ZIP/7z encryption probing.
- **Full Archive Pipeline** — Native Rust ZIP + bundled `par2cmdline-turbo v1.5.0`, `unrar`, and `7z`; recursive nested archive unpacking, `.001` binary split joining, parallel SFV verification, heuristic media deobfuscation, unwanted-extension guard, and optional POSIX `chmod`.
- **Media Sorter Templates** — Plex/Jellyfin naming templates (`tv`, `movie`, `date`, `generic`) with sidecar subtitle rename, `BDMV`/`VIDEO_TS`/`CERTIFICATE` preservation, and live dry-run preview *(disabled by default so `*arr` apps keep control of renaming)*.

### Web UI, Automation & Observability
- **Pre-Queue NZB Inspector** — Inspect local `.nzb`/`.nzb.gz` files or URLs before queueing (`POST /api/v1/queue/inspect` & `/inspect-url`).
- **Full Automation Suite** — Visual Rule Engine, RSS/Atom/Newznab feed watchers with dry-run preview, 7×24 weekly bandwidth scheduler, signed webhooks (Discord, Slack, Gotify, Pushover, generic JSON with HMAC-SHA256), watched folders, and SABnzbd-compatible post-processing scripts (`SAB_NZO_ID`, `SAB_FINAL_NAME`, `SAB_COMPLETE_DIR`, etc.).
- **Customizable SPA + Installable PWA** — 6 curated themes (`Obsidian Neon`, `Midnight Amber`, `Nordic Slate`, `Terminal Emerald`, `Crimson Forge`, `Daylight Crisp`), live color pickers, border-radius & density controls, 3 navigation layouts, draggable dashboard widgets, `Ctrl+K` command palette, desktop notifications, and an interactive floating prompt when an encrypted archive needs a password mid-download.
- **Historical Server Analytics** — SQLite WAL-backed daily byte usage, article completion %, average latency, and block-account burn-rate / ETA (`7d`, `14d`, `30d`).
- **Verified In-App Self-Updates & Shared Fleet Dashboard** — Check GitHub Releases from **Settings → Updates**, apply SHA-256 verified native Linux (`amd64`/`arm64`) binary updates (or auto-update when idle) with automatic crash rollback, and link sibling VeloNZB containers in **Settings → Instances** for a unified **Shared Fleet Dashboard** (combined throughput graph, merged live queue & history, fleet-wide Pause/Resume & **Update All**) plus seamless **in-tab instance switching** via server-side API proxying.

---

## Quick Start (Docker)

### Pull from GitHub Container Registry (`amd64` & `arm64`)

```yaml
services:
  velonzb:
    image: ghcr.io/thekryptobandit/velonzb:latest
    container_name: velonzb
    restart: unless-stopped
    ports:
      - "8080:8080"
    environment:
      - PUID=1000
      - PGID=1000
      - TZ=UTC
      - VELONZB_LOG=info # set velonzb=debug when troubleshooting
      - VELONZB_LOG_JSON=false
    volumes:
      - ./config:/config
      - ./incomplete:/incomplete # put on NVMe/SSD for best Direct-Unpack speed
      - ./downloads:/downloads   # same filesystem as media library for atomic moves
      - ./watched:/watched
    healthcheck:
      test: ["CMD", "curl", "-fsS", "http://127.0.0.1:8080/health"]
      interval: 30s
      timeout: 5s
      retries: 3
```

### Build Locally from Source

```bash
git clone https://github.com/TheKryptoBandit/VeloNZB.git
cd VeloNZB
docker compose up -d --build
```

> The bundled [docker-compose.yml](docker-compose.yml) defaults to host port **`8085`** (`VELONZB_HOST_PORT=8080` overrides it) to avoid clashing with services already bound to `:8080`.

Retrieve your auto-generated SABnzbd API key from **Settings → API & \*arr Apps** (or `/config/config.toml`; startup logs mask the key).

### Side-by-Side Testing in an Existing Stack

If you want to evaluate VeloNZB next to SABnzbd safely:
1. Run VeloNZB on a separate port (e.g. `8281:8080`) with its own `/config` volume.
2. Mount the same `/data` media drive, but set VeloNZB's **Directories** to dedicated subfolders (`/data/velonzb/incomplete` and `/data/velonzb/complete`) and do not share SABnzbd's watched folder.
3. Split your provider's max NNTP connections across SABnzbd and VeloNZB.
4. When migrating `sabnzbd.ini` for side-by-side use, **uncheck** *Reuse SABnzbd API keys* and *Directory paths*.
5. Add VeloNZB in Sonarr/Radarr with priority `1` (and SABnzbd at `2` as automatic fallback).

---

## Migrate from SABnzbd

### Web UI (1-Click)
Open **Settings → Benchmark & Backup → 1-Click Migrate from SABnzbd (`sabnzbd.ini`)**, upload or paste your `sabnzbd.ini`, choose what to import (servers, categories, tuning, optional API key reuse, optional directory paths), and click import.

### CLI (Zero `*arr` Reconfiguration for In-Place Swap)
```bash
docker cp /path/to/sabnzbd.ini velonzb:/tmp/sabnzbd.ini
docker exec velonzb velonzb \
  --config /config/config.toml \
  --import-sabnzbd-ini /tmp/sabnzbd.ini \
  --import-api-keys \
  --import-paths
docker restart velonzb
```
Delete any temporary exported `sabnzbd.ini` afterward since it contains Usenet server passwords.

---

## Connecting Sonarr / Radarr / \*arr Apps

Add a Download Client of type **SABnzbd**:
- **Host:** `velonzb` (same Docker network), `host.docker.internal` (Docker Desktop cross-stack), or your server LAN IP
- **Port:** `8080` (internal network) or your published host port
- **URL Base:** *(blank)* — both `/api` and `/sabnzbd/api` are served (`GET`, `POST` form/multipart, JSONP)
- **API Key:** copy from **Settings → API & \*arr Apps**

---

## Authentication & Prometheus Metrics

### Authentication (`[http]` in `config.toml` or **Settings → API & \*arr Apps**)
- **API Key:** `X-Api-Key`, `Authorization: Bearer <key>`, or `?apikey=<key>` (used by `*arr` apps & REST clients).
- **Web UI Account:** Set a username and password (hashed with **PBKDF2-HMAC-SHA256**, `100,000` iterations) to enable signed `HttpOnly; SameSite=Lax` session cookies (`Secure` set automatically behind `X-Forwarded-Proto: https`).
- **Reverse-Proxy SSO:** Configure `trusted_proxy_header` (e.g. `Remote-User` or `X-Auth-Request-User`) and optional `trusted_proxy_users` allowlist for Authelia, Authentik, Traefik, or Caddy. See [SECURITY.md](SECURITY.md) before enabling.

### Prometheus `/metrics`
Enabled by default at `GET /metrics` (optional auth toggle via `metrics_require_auth = true`):

```yaml
scrape_configs:
  - job_name: velonzb
    static_configs:
      - targets: ["velonzb:8080"]
    metrics_path: /metrics
```

---

## CLI Reference

| Flag / Env | Description |
|---|---|
| `--config <PATH>` (`VELONZB_CONFIG`) | Path to TOML config file (default `data/config.toml`, `/config/config.toml` in Docker) |
| `--host` / `--port` (`VELONZB_HOST`, `VELONZB_PORT`) | Override HTTP bind address and port |
| `--tab-title <TITLE>` (`VELONZB_TAB_TITLE`) | Override browser tab title / instance label (editable live in Web UI) |
| `--log-level` (`VELONZB_LOG`) | `tracing` filter (e.g. `info`, `velonzb=debug`) |
| `--log-json` (`VELONZB_LOG_JSON`) | Emit structured JSON logs for Loki / Vector / Grafana |
| `--generate-config` | Write a default config file and exit |
| `--benchmark-yenc <MB>` | Run built-in SIMD vs. scalar yEnc + CRC32 benchmark |
| `--import-sabnzbd-ini <PATH>` | Migrate servers, categories, and tuning from `sabnzbd.ini` |
| `--import-api-keys` / `--import-paths` | Also import `api_key`/`nzb_key` or directory paths during migration |

See [config.example.toml](config.example.toml) for all configuration options.

---

## Local Development

**Prerequisites:** Rust stable (edition 2021) and Node.js 22+.

```bash
# 1. Build the embedded React Web UI (required before compiling velonzb-server)
cd web
npm ci
npm run build
cd ..

# 2. Run the full workspace test suite (unit + integration + E2E tests)
cargo test --workspace

# 3. Run VeloNZB locally
cargo run --release --bin velonzb -- --config data/config.toml

# Optional: benchmark SIMD vs. scalar yEnc (64 MiB payload)
cargo run --release --bin velonzb -- --benchmark-yenc 64

# Optional: hot-reload frontend dev server
cd web && npm run dev
```

### Workspace Structure

```text
├── assets/                   # Brand banner, social preview (1280×640), and icon (512×512)
├── Cargo.toml                # Rust workspace manifest
├── Dockerfile                # Multi-stage Node 22 + Rust + Debian Bookworm Slim (par2cmdline-turbo, unrar, 7z)
├── docker-compose.yml
├── config.example.toml
├── crates/
│   ├── velonzb-core/         # SIMD yEnc, UU/Base64, NZB, PAR2 + rolling CRC32, SFV, probe, NNTP, router, rules, sorter, auth, sab_import
│   ├── velonzb-engine/       # SQLite WAL DB, coalesced disk writer, Direct-Unpack, post-proc, RSS, scheduler, webhooks, manager
│   └── velonzb-server/       # CLI, Axum REST API (/api/v1), WebSocket, SABnzbd API (/api), Prometheus /metrics, embedded SPA
└── web/                      # React 19 + TypeScript + Vite + Tailwind CSS v4 PWA Web UI
```

---

## Contributing, Security & License

- Contributions welcome — see [CONTRIBUTING.md](CONTRIBUTING.md).
- Release history — see [CHANGELOG.md](CHANGELOG.md).
- Vulnerability reporting & hardening — see [SECURITY.md](SECURITY.md).
- Licensed under the [MIT License](LICENSE).
