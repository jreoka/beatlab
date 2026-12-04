# syntax=docker/dockerfile:1

FROM rust:1-bookworm AS builder
# WebAuthn passkey verification needs OpenSSL development headers at build time.
RUN apt-get update && apt-get install -y --no-install-recommends \
        libssl-dev pkg-config \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app

# Pre-compile dependencies first to maximize Docker layer caching
COPY Cargo.toml Cargo.lock ./
RUN mkdir -p src && printf 'fn main() {}\n' > src/main.rs && \
    cargo build --release --locked && \
    rm -rf src target/release/.fingerprint/beatlab-*

# Build Beatlab release binary (includes embedded web UI assets)
COPY src ./src
RUN touch src/main.rs && cargo build --release --locked

FROM debian:bookworm-slim AS runtime

RUN apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates \
        curl \
        ffmpeg \
        libssl3 \
    && apt-get clean \
    && rm -rf /var/lib/apt/lists/*

COPY --from=builder /app/target/release/beatlab /usr/local/bin/beatlab

RUN mkdir -p /data

ENV BEATLAB_ADDR=0.0.0.0:4533 \
    BEATLAB_DATA=/data \
    RUST_LOG=info

WORKDIR /data
VOLUME ["/data"]
EXPOSE 4533

ENV BEATLAB_ADDR="0.0.0.0:4533"
ENV BEATLAB_CACHE_GB="10"
ENV URL="https://beatlab.dill.moe"
ENV BEATLAB_ORIGIN="https://beatlab.dill.moe"
ENV ADMIN_USERNAME="cross"
ENV BEATLAB_S3_BUCKET="beatlab"
ENV BEATLAB_S3_REGION="auto"
ENV BEATLAB_S3_MAX_GB="100"
ENV BEATLAB_LLM_ENDPOINT="https://openrouter.ai/api/v1"
ENV BEATLAB_LLM_MODEL="baidu/ernie-5.5-flash-preview:free"
ENV MALLOC_ARENA_MAX="2"

HEALTHCHECK --interval=30s --timeout=5s --start-period=15s --retries=3 \
    CMD curl -fsS http://127.0.0.1:4533/health >/dev/null || exit 1

CMD ["beatlab"]
