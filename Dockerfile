# syntax=docker/dockerfile:1.7
#
# telly (Rust port), drop-in replacement for docker.io/simonfr/tellytv:latest.
# Same ENTRYPOINT, paths and ports; static musl binary.
#
# Targets:
#   full (default)  with ffmpeg, for FFMpeg = true
#   slim            without ffmpeg (redirect mode only), docker build --target slim
#

# ---------------------------------------------------------------- builder
# Base images pinned by tag and digest; Dependabot updates both.
FROM rust:1.100.1-alpine3.24@sha256:18f976945a72e7862f00f6aa3b3c96e4abb0db4316dbb098498b0eb1b936c915 AS builder
WORKDIR /src
RUN apk add --no-cache musl-dev
COPY Cargo.toml Cargo.lock build.rs /src/
COPY src /src/src
COPY frontend /src/frontend
# Optional build secret "extra_ca" (e.g. TLS-inspecting proxy). Not stored in the image.
RUN --mount=type=secret,id=extra_ca,required=false \
    --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    set -e; \
    if [ -s /run/secrets/extra_ca ]; then cat /etc/ssl/certs/ca-certificates.crt /run/secrets/extra_ca > /tmp/ca.crt; export CARGO_HTTP_CAINFO=/tmp/ca.crt SSL_CERT_FILE=/tmp/ca.crt; fi; \
    cargo build --release --locked; \
    mkdir -p /out && cp target/release/telly /out/telly; \
    rm -f /tmp/ca.crt; \
    ! ldd /out/telly 2>/dev/null | grep -q '=>'

# ---------------------------------------------------------------- runtime base
FROM alpine:3.25.0@sha256:69447917796609cfd4bc55d0e4989e311549510ca3c5ee4eb768e25dce5f78bc AS runtime
RUN --mount=type=secret,id=extra_ca,required=false \
    set -e; \
    if [ -s /run/secrets/extra_ca ]; then cat /etc/ssl/certs/ca-certificates.crt /run/secrets/extra_ca > /tmp/ca.crt; export SSL_CERT_FILE=/tmp/ca.crt; fi; \
    apk upgrade --no-cache; \
    apk add --no-cache ca-certificates tzdata; \
    rm -f /tmp/ca.crt; \
    addgroup -S -g 65532 telly; \
    adduser -S -D -H -u 65532 -G telly -h /nonexistent -s /sbin/nologin telly
COPY --from=builder --chown=0:0 --chmod=0755 /out/telly /telly
COPY --chown=0:0 LICENSE NOTICE frontend/3rdpartylicenses.txt /usr/share/licenses/telly/
WORKDIR /
# 8080 as in the reference image (metadata only), 6077 is the port telly listens on
EXPOSE 8080 6077
ENTRYPOINT ["/telly"]

# ---------------------------------------------------------------- slim
FROM runtime AS slim
USER 65532:65532

# ---------------------------------------------------------------- full (default)
FROM runtime AS full
RUN --mount=type=secret,id=extra_ca,required=false \
    set -e; \
    if [ -s /run/secrets/extra_ca ]; then cat /etc/ssl/certs/ca-certificates.crt /run/secrets/extra_ca > /tmp/ca.crt; export SSL_CERT_FILE=/tmp/ca.crt; fi; \
    apk add --no-cache ffmpeg; \
    rm -f /tmp/ca.crt
USER 65532:65532
