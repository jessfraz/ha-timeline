FROM rust:1.100.0-bookworm AS compiler
RUN apt-get update && apt-get install --no-install-recommends -y cmake pkg-config \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.toml Cargo.lock build.rs ./
COPY src src
COPY migrations migrations
COPY web web
RUN cargo build --locked --release && target/release/timeline --openapi > /dev/null

FROM ghcr.io/astral-sh/uv:0.13.9 AS uv
FROM python:3.12-slim-bookworm AS models
COPY --from=uv /uv /usr/local/bin/uv
WORKDIR /opt/timeline
COPY pyproject.toml uv.lock ./
ENV UV_HTTP_TIMEOUT=240
RUN uv sync --no-dev --frozen --no-cache --no-install-project

FROM python:3.12-slim-bookworm
ARG BUILD_VERSION=dev
LABEL org.opencontainers.image.source="https://github.com/jessfraz/ha-timeline" \
      org.opencontainers.image.licenses="MIT AND Apache-2.0" \
      io.hass.version="${BUILD_VERSION}" io.hass.type="app" io.hass.arch="aarch64|amd64"
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates ffmpeg gosu libgl1 libglib2.0-0 libgomp1 \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 10001 timeline \
    && useradd --uid 10001 --gid timeline --no-create-home --shell /usr/sbin/nologin timeline \
    && install -d -o timeline -g timeline -m 0700 /data
WORKDIR /opt/timeline
COPY --from=models /opt/timeline/.venv /opt/timeline/.venv
COPY worker/identify.py worker/identify.py
COPY --from=compiler /src/target/release/timeline /usr/local/bin/timeline
COPY --chmod=755 docker-entrypoint.sh /usr/local/bin/docker-entrypoint.sh
WORKDIR /data
ENTRYPOINT ["/usr/local/bin/docker-entrypoint.sh"]
