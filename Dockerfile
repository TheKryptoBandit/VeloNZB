# Stage 1: Build customizable React/TypeScript Web UI
FROM node:22-bookworm-slim AS web-builder
WORKDIR /src/web
COPY web/package.json web/package-lock.json* ./
RUN npm ci --no-audit --no-fund || npm install --no-audit --no-fund
COPY web/ ./
RUN npm run build

# Stage 2: Build optimized single-binary Rust server (with embedded web/dist)
FROM rust:1-bookworm AS rust-builder
WORKDIR /src
COPY Cargo.toml Cargo.lock* ./
COPY crates/ ./crates/
COPY --from=web-builder /src/web/dist ./web/dist
RUN cargo build --release --bin velonzb

# Stage 3: Minimal Debian runtime with par2cmdline-turbo (SIMD PAR2), unrar, 7z, tini, and gosu
FROM debian:bookworm-slim AS runtime
ARG TARGETARCH
ARG PAR2_TURBO_VERSION=1.5.0

RUN set -eux; \
    if [ -f /etc/apt/sources.list.d/debian.sources ]; then \
      sed -i 's/Components: main/Components: main contrib non-free non-free-firmware/g' /etc/apt/sources.list.d/debian.sources; \
    fi; \
    apt-get update; \
    apt-get install -y --no-install-recommends \
      ca-certificates \
      curl \
      gosu \
      p7zip-full \
      par2 \
      python3 \
      tini \
      tzdata \
    ; \
    (apt-get install -y --no-install-recommends unrar || apt-get install -y --no-install-recommends unrar-free); \
    rm -rf /var/lib/apt/lists/*; \
    ARCH="${TARGETARCH:-$(dpkg --print-architecture)}"; \
    case "$ARCH" in \
      amd64|arm64|armhf) \
        URL="https://github.com/animetosho/par2cmdline-turbo/releases/download/v${PAR2_TURBO_VERSION}/par2cmdline-turbo-${PAR2_TURBO_VERSION}-linux-${ARCH}.zip"; \
        if curl -fsSL "$URL" -o /tmp/par2turbo.zip; then \
          python3 -c "import zipfile, os; z=zipfile.ZipFile('/tmp/par2turbo.zip'); z.extract('par2', '/usr/local/bin'); os.chmod('/usr/local/bin/par2', 0o755)"; \
          rm -f /tmp/par2turbo.zip; \
        fi ;; \
    esac

COPY --from=rust-builder /src/target/release/velonzb /usr/local/bin/velonzb
COPY config.example.toml /etc/velonzb/default-config.toml

# Lightweight entrypoint supporting LinuxServer-style PUID/PGID ownership mapping
RUN cat <<'EOF' > /usr/local/bin/docker-entrypoint.sh
#!/bin/sh
set -eu
PUID="${PUID:-1000}"
PGID="${PGID:-1000}"
CFG="${VELONZB_CONFIG:-/config/config.toml}"

mkdir -p /config /config/nzb-backup /config/scripts /incomplete /downloads /watched

if [ ! -f "$CFG" ] && [ -f /etc/velonzb/default-config.toml ]; then
  mkdir -p "$(dirname "$CFG")"
  cp /etc/velonzb/default-config.toml "$CFG"
fi

if [ "$(id -u)" = "0" ] && [ "$PUID" != "0" ]; then
  if ! getent group velonzb >/dev/null 2>&1; then
    groupadd -o -g "$PGID" velonzb
  fi
  if ! id -u velonzb >/dev/null 2>&1; then
    useradd -o -u "$PUID" -g "$PGID" -d /config -s /sbin/nologin velonzb
  fi
  chown -R "$PUID:$PGID" /config /incomplete /downloads /watched || true
  exec gosu "$PUID:$PGID" /usr/local/bin/velonzb "$@"
fi

exec /usr/local/bin/velonzb "$@"
EOF
RUN chmod +x /usr/local/bin/docker-entrypoint.sh

WORKDIR /config

ENV VELONZB_CONFIG=/config/config.toml \
    VELONZB_DATA_DIR=/config \
    VELONZB_HOST=0.0.0.0 \
    VELONZB_PORT=8080 \
    VELONZB_LOG=info \
    PUID=1000 \
    PGID=1000 \
    TZ=UTC

VOLUME ["/config", "/incomplete", "/downloads", "/watched"]
EXPOSE 8080

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD curl -fsS http://127.0.0.1:${VELONZB_PORT}/health || exit 1

ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/docker-entrypoint.sh"]
CMD ["--config", "/config/config.toml"]
