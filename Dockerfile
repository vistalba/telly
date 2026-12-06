# syntax=docker/dockerfile:1.7
#
# Telly (Rust-Port) als Drop-in Ersatz fuer docker.io/simonfr/tellytv:latest
# Gleicher ENTRYPOINT, gleiche Pfade, gleiche Ports; statisches musl-Binary.
#

# ---------------------------------------------------------------- builder
# Basis-Images mit Tag und Digest gepinnt; Dependabot aktualisiert beides.
FROM rust:1.100.1-alpine3.24@sha256:18f976945a72e7862f00f6aa3b3c96e4abb0db4316dbb098498b0eb1b936c915 AS builder
WORKDIR /src
RUN apk add --no-cache musl-dev
COPY Cargo.toml Cargo.lock build.rs /src/
COPY src /src/src
COPY frontend /src/frontend
# Optionales Build-Secret "extra_ca" (z.B. TLS-inspizierender Proxy). Landet nicht im Image.
RUN --mount=type=secret,id=extra_ca,required=false \
    --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    set -e; \
    if [ -s /run/secrets/extra_ca ]; then cat /etc/ssl/certs/ca-certificates.crt /run/secrets/extra_ca > /tmp/ca.crt; export CARGO_HTTP_CAINFO=/tmp/ca.crt SSL_CERT_FILE=/tmp/ca.crt; fi; \
    cargo build --release --locked; \
    mkdir -p /out && cp target/release/telly /out/telly; \
    rm -f /tmp/ca.crt; \
    ! ldd /out/telly 2>/dev/null | grep -q '=>'

# ---------------------------------------------------------------- runtime
FROM alpine:3.25.0@sha256:69447917796609cfd4bc55d0e4989e311549510ca3c5ee4eb768e25dce5f78bc
RUN --mount=type=secret,id=extra_ca,required=false \
    set -e; \
    if [ -s /run/secrets/extra_ca ]; then cat /etc/ssl/certs/ca-certificates.crt /run/secrets/extra_ca > /tmp/ca.crt; export SSL_CERT_FILE=/tmp/ca.crt; fi; \
    apk upgrade --no-cache; \
    apk add --no-cache ca-certificates tzdata ffmpeg; \
    rm -f /tmp/ca.crt; \
    addgroup -S -g 65532 telly; \
    adduser -S -D -H -u 65532 -G telly -h /nonexistent -s /sbin/nologin telly
COPY --from=builder --chown=0:0 --chmod=0755 /out/telly /telly
COPY --chown=0:0 LICENSE NOTICE frontend/3rdpartylicenses.txt /usr/share/licenses/telly/
WORKDIR /
USER 65532:65532
# 8080 wie Referenz-Image (nur Metadaten), 6077 ist der tatsaechliche Telly-Port
EXPOSE 8080 6077
ENTRYPOINT ["/telly"]
