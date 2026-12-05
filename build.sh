#!/usr/bin/env bash
# Reproduzierbarer Build des Telly Drop-in Images.
# Tag-Schema: <telly-version>-g<commit7>-go<go>-alpine<alpine>-r<revision>   (nie :latest)
#
# Variablen:
#   IMAGE_REPO   Ziel-Repository (Default: localhost/tellytv)
#   REVISION     Image-Revision, bei jedem Rebuild mit geaenderten Inhalten erhoehen (Default: 1)
#   EXTRA_CA     Optional: Pfad zu zusaetzlichem CA-Bundle (TLS-Proxy), wird als Build-Secret gereicht
#   PUSH=1       Nach dem Build pushen
set -euo pipefail
cd "$(dirname "$0")"

TELLY_VERSION=1.1.0.8
TELLY_COMMIT=6208fd136453a8584ec60c034bc4a65b6823a185
GO_VERSION=1.27.4
ALPINE_VERSION=3.25.0
GO_IMAGE="golang:${GO_VERSION}-alpine3.24@sha256:70bd7ddea8b6cbe5d6943cde279d6b67feb10cc924fb9100d1d8757c1575b280"
RUNTIME_IMAGE="alpine:${ALPINE_VERSION}@sha256:69447917796609cfd4bc55d0e4989e311549510ca3c5ee4eb768e25dce5f78bc"
REVISION="${REVISION:-1}"
IMAGE_REPO="${IMAGE_REPO:-localhost/tellytv}"
TAG="${TELLY_VERSION}-g${TELLY_COMMIT:0:7}-go${GO_VERSION}-alpine${ALPINE_VERSION}-r${REVISION}"

[[ "$TAG" == *latest* ]] && { echo "latest ist verboten" >&2; exit 1; }

# Commit-Datum als SOURCE_DATE_EPOCH (2021-11-02T16:59:49+01:00)
export SOURCE_DATE_EPOCH=1635868789

secret_args=()
if [[ -n "${EXTRA_CA:-}" ]]; then
  secret_args=(--secret "id=extra_ca,src=${EXTRA_CA}")
fi

docker buildx build \
  --load \
  --provenance=false \
  --platform linux/amd64 \
  --build-arg GO_IMAGE="$GO_IMAGE" \
  --build-arg RUNTIME_IMAGE="$RUNTIME_IMAGE" \
  --build-arg TELLY_COMMIT="$TELLY_COMMIT" \
  --build-arg SOURCE_DATE_EPOCH \
  --label org.opencontainers.image.source=https://github.com/tellytv/telly \
  --label org.opencontainers.image.revision="$TELLY_COMMIT" \
  --label org.opencontainers.image.version="$TAG" \
  "${secret_args[@]}" \
  -t "${IMAGE_REPO}:${TAG}" \
  .

echo "${IMAGE_REPO}:${TAG}" > .last-image
echo "Gebaut: ${IMAGE_REPO}:${TAG}"
docker image inspect "${IMAGE_REPO}:${TAG}" --format 'ID={{.Id}} Size={{.Size}}'

if [[ "${PUSH:-0}" == "1" ]]; then
  docker push "${IMAGE_REPO}:${TAG}"
fi
