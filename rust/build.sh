#!/usr/bin/env bash
# Reproduzierbarer Build des Telly Rust-Images.
# Tag-Schema: <telly-version>-rust<port-version>-rustc<rust>-alpine<alpine>-r<revision>   (nie :latest)
#
# Variablen:
#   IMAGE_REPO   Ziel-Repository (Default: localhost/tellytv)
#   REVISION     Image-Revision, bei jedem Rebuild mit geaenderten Inhalten erhoehen (Default: 1)
#   EXTRA_CA     Optional: Pfad zu zusaetzlichem CA-Bundle (TLS-Proxy), wird als Build-Secret gereicht
#   PUSH=1       Nach dem Build pushen
set -euo pipefail
cd "$(dirname "$0")"

TELLY_VERSION=1.1.0.8
PORT_VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' app/Cargo.toml | head -1)
# Versionen aus den FROM-Zeilen (einzige Quelle, von Dependabot gepflegt)
RUST_VERSION=$(sed -n 's/^FROM rust:\([0-9.]*\)-alpine.*/\1/p' Dockerfile)
ALPINE_VERSION=$(sed -n 's/^FROM alpine:\([0-9.]*\)@.*/\1/p' Dockerfile)
[[ -n "$RUST_VERSION" && -n "$ALPINE_VERSION" ]] || { echo "Versionen nicht aus Dockerfile lesbar" >&2; exit 1; }
REVISION="${REVISION:-1}"
IMAGE_REPO="${IMAGE_REPO:-localhost/tellytv}"
TAG="${TELLY_VERSION}-rust${PORT_VERSION}-rustc${RUST_VERSION}-alpine${ALPINE_VERSION}-r${REVISION}"

[[ "$TAG" == *latest* ]] && { echo "latest ist verboten" >&2; exit 1; }

export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct 2>/dev/null || echo 1635868789)}"

secret_args=()
if [[ -n "${EXTRA_CA:-}" ]]; then
  secret_args=(--secret "id=extra_ca,src=${EXTRA_CA}")
fi

docker buildx build \
  --load \
  --provenance=false \
  --platform linux/amd64 \
  --build-arg SOURCE_DATE_EPOCH \
  --label org.opencontainers.image.source=https://github.com/tellytv/telly \
  --label org.opencontainers.image.version="$TAG" \
  --label org.opencontainers.image.description="telly Rust port, drop-in for simonfr/tellytv" \
  "${secret_args[@]}" \
  -t "${IMAGE_REPO}:${TAG}" \
  .

echo "${IMAGE_REPO}:${TAG}" > ../.last-image-rust
echo "Gebaut: ${IMAGE_REPO}:${TAG}"
docker image inspect "${IMAGE_REPO}:${TAG}" --format 'ID={{.Id}} Size={{.Size}}'

if [[ "${PUSH:-0}" == "1" ]]; then
  docker push "${IMAGE_REPO}:${TAG}"
fi
