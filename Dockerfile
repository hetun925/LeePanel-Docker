# syntax=docker/dockerfile:1.7
# LeePanel-Docker: unofficial Docker/Web port of LeePanel.
# Stage 1: build the React frontend.
# Global build args must be declared before the first FROM.
ARG NODE_VERSION=24
ARG RUST_VERSION=1
FROM node:${NODE_VERSION}-bookworm-slim AS frontend

ENV CI=true
WORKDIR /build

COPY package.json package-lock.json ./
RUN npm ci --no-audit --no-fund

COPY index.html tsconfig.json vite.config.ts ./
COPY public ./public
COPY src ./src
# The web build aliases @tauri-apps/* to src/lib/web/* (HTTP/WS bridge).
RUN npm run build:web


# Stage 2: build the headless Rust server (no Tauri/GTK/WebKit).
FROM rust:${RUST_VERSION}-bookworm AS rust-builder

WORKDIR /build

# rusqlite is built with the bundled SQLite feature; cc/pkg-config are provided
# by the official Rust image. libssl-dev is kept for optional TLS backends.
RUN apt-get update \
    && apt-get install -y --no-install-recommends pkg-config libssl-dev \
    && rm -rf /var/lib/apt/lists/*

COPY src-tauri ./src-tauri
WORKDIR /build/src-tauri

RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/build/src-tauri/target \
    cargo build --release --locked --no-default-features --features web --bin leepanel-server \
    && cp target/release/leepanel-server /build/leepanel-server


# Stage 3: runtime. No Node.js, no Rust toolchain.
FROM debian:bookworm-slim AS runtime

ARG LEEPANEL_UID=10001
ARG LEEPANEL_GID=10001

ENV DEBIAN_FRONTEND=noninteractive

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates tzdata libgcc-s1 libssl3 passwd \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid "${LEEPANEL_GID}" leepanel \
    && useradd --uid "${LEEPANEL_UID}" --gid leepanel --no-create-home \
         --home-dir /app --shell /usr/sbin/nologin leepanel \
    && install -d -o "${LEEPANEL_UID}" -g "${LEEPANEL_GID}" -m 0755 /app /app/dist \
    && install -d -o "${LEEPANEL_UID}" -g "${LEEPANEL_GID}" -m 0700 /data

LABEL org.opencontainers.image.title="LeePanel-Docker" \
      org.opencontainers.image.description="Unofficial Docker/Web port of LeePanel (SSH server management panel)" \
      org.opencontainers.image.licenses="MIT" \
      org.opencontainers.image.source="https://github.com/ht845259223-ship-it/LeePanel-Docker" \
      org.opencontainers.image.url="https://github.com/ht845259223-ship-it/LeePanel-Docker"

COPY --from=rust-builder --chown=10001:10001 /build/leepanel-server /app/leepanel-server
COPY --from=frontend --chown=10001:10001 /build/dist /app/dist
COPY --chown=10001:10001 LICENSE NOTICE /app/
COPY --chown=10001:10001 docs/THIRD_PARTY_LICENSES.md /app/THIRD_PARTY_LICENSES.md

ENV LEEPANEL_DATA_DIR=/data \
    LEEPANEL_STATIC_DIR=/app/dist \
    LEEPANEL_PORT=8080 \
    RUST_LOG=info

WORKDIR /app
USER 10001:10001

EXPOSE 8080
VOLUME ["/data"]

# The server implements a `healthcheck` subcommand that requests /healthz on
# the configured local port (127.0.0.1:8080 by default).
HEALTHCHECK --interval=30s --timeout=5s --start-period=30s --retries=3 \
    CMD ["/app/leepanel-server", "healthcheck"]

ENTRYPOINT ["/app/leepanel-server"]
