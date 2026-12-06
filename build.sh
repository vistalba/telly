#!/usr/bin/env bash
# Reproduzierbarer Build des Telly Rust-Images.
# Tag-Schema: <telly-version>-rust<port-version>-rustc<rust>-alpine<alpine>-r<revision>   (nie :latest)
#
# Variablen:
#   IMAGE_REPO   Ziel-Repository (Default: localhost/tellytv)
#   REVISION     Image-Revision (Default: Inhalt der Datei RELEASE; erhoehen loest auf GitHub ein Release aus)
#   EXTRA_CA     Optional: Pfad zu zusaetzlichem CA-Bundle (TLS-Proxy), wird als Build-Secret gereicht
#   PUSH=1       Nach dem Build pushen
#   PLATFORM     Zielplattform (Default: linux/amd64), z.B. linux/arm64 auf einem arm64-Host
#   TAG_SUFFIX   Anhang an den Tag, z.B. -arm64 fuer Einzelplattform-Images vor dem Multi-Arch-Manifest
#   PRINT_TAG=1  Nur den Tag ausgeben (fuer CI), nichts bauen
set -euo pipefail
cd "$(dirname "$0")"

TELLY_VERSION=1.1.0.8
PORT_VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# Versionen aus den FROM-Zeilen (einzige Quelle, von Dependabot gepflegt)
RUST_VERSION=$(sed -n 's/^FROM rust:\([0-9.]*\)-alpine.*/\1/p' Dockerfile)
ALPINE_VERSION=$(sed -n 's/^FROM alpine:\([0-9.]*\)@.*/\1/p' Dockerfile)
[[ -n "$RUST_VERSION" && -n "$ALPINE_VERSION" ]] || { echo "Versionen nicht aus Dockerfile lesbar" >&2; exit 1; }
REVISION="${REVISION:-$(tr -dc 0-9 < RELEASE)}"
IMAGE_REPO="${IMAGE_REPO:-localhost/tellytv}"
TAG="${TELLY_VERSION}-rust${PORT_VERSION}-rustc${RUST_VERSION}-alpine${ALPINE_VERSION}-r${REVISION}"

[[ "$TAG" == *latest* ]] && { echo "latest ist verboten" >&2; exit 1; }
if [[ "${PRINT_TAG:-0}" == "1" ]]; then echo "$TAG"; exit 0; fi
PLATFORM="${PLATFORM:-linux/amd64}"
IMAGE_SOURCE="${IMAGE_SOURCE:-https://github.com/vistalba/telly}"
REF="${IMAGE_REPO}:${TAG}${TAG_SUFFIX:-}"

export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct 2>/dev/null || echo 1635868789)}"

secret_args=()
if [[ -n "${EXTRA_CA:-}" ]]; then
  secret_args=(--secret "id=extra_ca,src=${EXTRA_CA}")
fi

docker buildx build \
  --load \
  --provenance=false \
  --platform "$PLATFORM" \
  --build-arg SOURCE_DATE_EPOCH \
  --label org.opencontainers.image.source="$IMAGE_SOURCE" \
  --label org.opencontainers.image.licenses=MIT \
  --label org.opencontainers.image.version="$TAG" \
  --label org.opencontainers.image.description="telly Rust port, drop-in for simonfr/tellytv" \
  "${secret_args[@]}" \
  -t "$REF" \
  .

echo "$REF" > .last-image
echo "Gebaut: $REF"
docker image inspect "$REF" --format 'ID={{.Id}} Size={{.Size}}'

if [[ "${PUSH:-0}" == "1" ]]; then
  docker push "$REF"
fi
