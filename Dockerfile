# syntax=docker/dockerfile:1.7
#
# Drop-in Ersatz fuer docker.io/simonfr/tellytv:latest
# Quelle: github.com/tellytv/telly, Commit 6208fd1 (= Go-Code des Referenz-Binaries)
#
ARG TELLY_COMMIT=6208fd136453a8584ec60c034bc4a65b6823a185

# ---------------------------------------------------------------- builder
# Basis-Images mit Tag und Digest gepinnt; Dependabot aktualisiert beides.
FROM golang:1.27.4-alpine3.24@sha256:70bd7ddea8b6cbe5d6943cde279d6b67feb10cc924fb9100d1d8757c1575b280 AS builder
ARG TELLY_COMMIT
WORKDIR /src
ADD --keep-git-dir=false https://github.com/tellytv/telly.git#${TELLY_COMMIT} /src
COPY overlay/go.mod overlay/go.sum /src/
COPY patches/ /patches/
# Optionales Build-Secret "extra_ca" (z.B. TLS-inspizierender Proxy). Landet nicht im Image.
RUN --mount=type=secret,id=extra_ca,required=false \
    --mount=type=cache,target=/root/go/pkg/mod \
    set -e; \
    if [ -s /run/secrets/extra_ca ]; then cat /etc/ssl/certs/ca-certificates.crt /run/secrets/extra_ca > /tmp/ca.crt; export SSL_CERT_FILE=/tmp/ca.crt; fi; \
    apk add --no-cache patch; \
    for p in /patches/*.patch; do echo "apply $p"; patch -p1 --no-backup-if-mismatch < "$p"; done; \
    go mod download && go mod verify; \
    CGO_ENABLED=0 GOOS=linux GOARCH=amd64 go build -mod=readonly -trimpath -buildvcs=false \
      -ldflags "-s -w -buildid=" -o /out/telly . ; \
    rm -f /tmp/ca.crt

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
WORKDIR /
USER 65532:65532
# 8080 wie Referenz-Image (nur Metadaten), 6077 ist der tatsaechliche Telly-Port
EXPOSE 8080 6077
ENTRYPOINT ["/telly"]
