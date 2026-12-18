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

# Optional export target used by CI to attach verified native Linux binaries to GitHub Releases
FROM scratch AS binary-export
COPY --from=rust-builder /src/target/release/velonzb /velonzb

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

# Lightweight entrypoint supporting LinuxServer-style PUID/PGID mapping, verified in-app
# self-updates persisted in /config/bin/velonzb, automatic startup crash rollback, and
# automatic preference for newer Docker image pulls.
RUN cat <<'EOF' > /usr/local/bin/docker-entrypoint.sh
#!/bin/sh
set -eu
PUID="${PUID:-1000}"
PGID="${PGID:-1000}"
CFG="${VELONZB_CONFIG:-/config/config.toml}"
IMAGE_BIN="/usr/local/bin/velonzb"
BIN_DIR="/config/bin"
OVERRIDE_BIN="${BIN_DIR}/velonzb"
PREV_BIN="${BIN_DIR}/velonzb.prev"
UNVERIFIED_FLAG="${BIN_DIR}/.unverified"
BOOT_TRIED_FLAG="${BIN_DIR}/.boot_tried"

mkdir -p /config "$BIN_DIR" /config/nzb-backup /config/scripts /incomplete /downloads /watched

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
fi

IMAGE_VER="$("$IMAGE_BIN" --version 2>/dev/null | sed -n 's/^velonzb //p' | head -n 1 || true)"
export VELONZB_MANAGED_BIN="$OVERRIDE_BIN"
export VELONZB_IMAGE_VERSION="$IMAGE_VER"

is_semver_gt() {
  python3 -c '
import re, sys
def parse(s):
    m = re.search(r"(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?", s or "")
    if not m:
        return (0, 0, 0, 0, "")
    return (int(m.group(1)), int(m.group(2)), int(m.group(3)), 0 if m.group(4) else 1, m.group(4) or "")
sys.exit(0 if parse(sys.argv[1]) > parse(sys.argv[2]) else 1)
' "$1" "$2"
}

rollback_override() {
  echo "[velonzb-entrypoint] $1" >&2
  rm -f "$UNVERIFIED_FLAG" "$BOOT_TRIED_FLAG"
  if [ -f "$OVERRIDE_BIN" ]; then
    mv -f "$OVERRIDE_BIN" "${OVERRIDE_BIN}.failed" 2>/dev/null || rm -f "$OVERRIDE_BIN"
  fi
  if [ -f "$PREV_BIN" ]; then
    mv -f "$PREV_BIN" "$OVERRIDE_BIN"
    chmod +x "$OVERRIDE_BIN" 2>/dev/null || true
    echo "[velonzb-entrypoint] Restored previous override binary." >&2
  fi
}

pick_binary() {
  if [ -f "$OVERRIDE_BIN" ]; then
    chmod +x "$OVERRIDE_BIN" 2>/dev/null || true
    if [ -f "$UNVERIFIED_FLAG" ] && [ -f "$BOOT_TRIED_FLAG" ]; then
      rollback_override "Self-updated binary failed to complete startup; rolling back."
    fi
  fi

  if [ -f "$OVERRIDE_BIN" ]; then
    OVERRIDE_VER="$("$OVERRIDE_BIN" --version 2>/dev/null | sed -n 's/^velonzb //p' | head -n 1 || true)"
    if [ -z "$OVERRIDE_VER" ]; then
      rollback_override "Override binary failed --version check; rolling back."
    elif [ -n "$IMAGE_VER" ] && is_semver_gt "$IMAGE_VER" "$OVERRIDE_VER"; then
      echo "[velonzb-entrypoint] Docker image ($IMAGE_VER) is newer than override ($OVERRIDE_VER); removing stale override." >&2
      rm -f "$OVERRIDE_BIN" "$PREV_BIN" "$UNVERIFIED_FLAG" "$BOOT_TRIED_FLAG"
    fi
  fi

  if [ -f "$OVERRIDE_BIN" ]; then
    if [ -f "$UNVERIFIED_FLAG" ]; then
      touch "$BOOT_TRIED_FLAG" 2>/dev/null || true
      if [ "$(id -u)" = "0" ] && [ "$PUID" != "0" ]; then
        chown "$PUID:$PGID" "$BOOT_TRIED_FLAG" "$OVERRIDE_BIN" 2>/dev/null || true
      fi
    fi
    echo "$OVERRIDE_BIN"
  else
    echo "$IMAGE_BIN"
  fi
}

CHILD_PID=""
handle_term() {
  if [ -n "$CHILD_PID" ]; then
    kill -TERM "$CHILD_PID" 2>/dev/null || true
    wait "$CHILD_PID" 2>/dev/null || true
  fi
  exit 0
}
trap handle_term TERM INT

while true; do
  BIN="$(pick_binary)"
  if [ "$(id -u)" = "0" ] && [ "$PUID" != "0" ]; then
    gosu "$PUID:$PGID" "$BIN" "$@" &
  else
    "$BIN" "$@" &
  fi
  CHILD_PID=$!
  set +e
  wait "$CHILD_PID"
  RC=$?
  set -e
  CHILD_PID=""

  if [ "$RC" -eq 75 ]; then
    echo "[velonzb-entrypoint] Relaunching after self-update/rollback (exit 75)..." >&2
    continue
  fi
  if [ "$RC" -ne 0 ] && [ -f "$UNVERIFIED_FLAG" ]; then
    echo "[velonzb-entrypoint] Unverified update exited ($RC); triggering automatic rollback..." >&2
    continue
  fi
  exit "$RC"
done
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
