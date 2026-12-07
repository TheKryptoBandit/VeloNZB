# Contributing to VeloNZB

Thanks for your interest in contributing to **VeloNZB**!

## Development Prerequisites

- **Rust** stable toolchain (edition 2021, tested with `rustc 1.95+`)
- **Node.js** 22+ and `npm`
- **Optional (for full post-processing / container builds):** Docker, `par2` (`par2cmdline-turbo`), `unrar`, `7z`

## Project Layout

- `crates/velonzb-core/` — SIMD yEnc, UUencode/Base64 fallback, NZB parser, native PAR2 verify (with rolling CRC32), SFV, archive encryption probe, pipelined NNTP client/pool, smart router, rule engine, token-bucket throttle, Media Sorter, PBKDF2/HMAC auth, `sabnzbd.ini` importer.
- `crates/velonzb-engine/` — SQLite WAL persistence, coalesced positional disk writer, Direct-Unpack runner, post-processing pipeline, RSS/scheduler/webhooks, download manager.
- `crates/velonzb-server/` — CLI entrypoint, Axum REST API (`/api/v1`), WebSocket telemetry, drop-in SABnzbd API (`/api`, `/sabnzbd/api`), Prometheus `/metrics`, embedded SPA via `rust-embed`.
- `web/` — React 19 + TypeScript + Vite + Tailwind CSS v4 frontend (bundled into `web/dist` and embedded into `velonzb`).

## Local Setup

```bash
# 1. Install & build the Web UI (rust-embed reads web/dist at compile time)
cd web
npm ci
npm run build
cd ..

# 2. Run the full Rust workspace test suite
cargo test --workspace

# 3. Run VeloNZB locally
cargo run --bin velonzb -- --config data/config.toml
```

For live frontend development against a running backend:

```bash
cd web && npm run dev
```

## Pull Request Checklist

1. Keep changes focused and minimal; avoid adding unnecessary dependencies.
2. Run `cd web && npm run build` (TypeScript strict check + Vite bundle) if you touched `web/`.
3. Run `cargo test --workspace` and ensure all tests pass with **zero compiler warnings**.
4. Never commit personal `config.toml`, `sabnzbd.ini`, `.db`, `.nzb`, `.tar`, or API keys/credentials.
5. Add unit or integration tests for new engine, protocol, parser, or API behaviors.
6. Update `CHANGELOG.md` and `config.example.toml` when adding user-facing features or config options.
