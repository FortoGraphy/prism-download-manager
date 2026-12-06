# syntax=docker/dockerfile:1
#
# Prism on a server: the download manager runs in a container and its interface opens in a
# web browser (crates/prism-server). Guide: docs/guide/server.md
#
#   docker build -t prism-server .
#   docker run -d -p 8800:8800 -v prism-config:/config -v ~/Downloads/Prism:/downloads prism-server
#
# Then open http://<server>:8800 and create your account with the setup code from `docker logs`.

# ---- the interface (app/dist) -------------------------------------------------------------
FROM node:24-trixie-slim AS ui
WORKDIR /src/app
COPY app/package.json app/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY app/ ./
RUN npm run build

# ---- the server ---------------------------------------------------------------------------
FROM rust:1-trixie AS server
RUN apt-get update \
 && apt-get install -y --no-install-recommends pkg-config libssl-dev cmake \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates/ crates/
COPY app/src-tauri/ app/src-tauri/
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p prism-server \
 && cp target/release/prism-server /usr/local/bin/prism-server

# ---- what runs ----------------------------------------------------------------------------
FROM debian:trixie-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates libssl3t64 tzdata \
 && rm -rf /var/lib/apt/lists/* \
 && mkdir -p /config /downloads
COPY --from=server /usr/local/bin/prism-server /app/prism-server
COPY --from=ui /src/app/dist /app/web
COPY packaging/docker/entrypoint.sh /app/entrypoint.sh

# Settings, database, logs and the video tools Prism fetches (yt-dlp, ffmpeg) live in /config;
# downloads go to /downloads until another folder is chosen in Settings.
ENV PRISM_DATA_DIR=/config \
    PRISM_DOWNLOAD_DIR=/downloads \
    PRISM_WEB_DIR=/app/web \
    PRISM_LISTEN=0.0.0.0:8800 \
    HOME=/config
VOLUME ["/config", "/downloads"]
EXPOSE 8800
# Prism runs as PUID:PGID (1000:1000 unless set), which gets both volumes' folders.
ENV PUID=1000 PGID=1000
HEALTHCHECK --interval=30s --timeout=10s --start-period=20s CMD ["/app/prism-server", "--healthcheck"]
ENTRYPOINT ["/app/entrypoint.sh"]
