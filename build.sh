#!/usr/bin/env bash
# Local image build for development and the test suite (CI builds with .github/workflows/docker.yml).
#
#   IMAGE       image reference (default: localhost/telly:dev)
#   PLATFORM    target platform (default: linux/amd64)
#   TARGET      Dockerfile target: full (default, with ffmpeg) or slim
#   EXTRA_CA    optional CA bundle for a TLS-inspecting proxy, passed as build secret (not in the image)
#   PUSH=1      push after the build
set -euo pipefail
cd "$(dirname "$0")"
IMAGE="${IMAGE:-localhost/telly:dev}"
secret_args=()
[[ -n "${EXTRA_CA:-}" ]] && secret_args=(--secret "id=extra_ca,src=${EXTRA_CA}")
docker buildx build --load --provenance=false --platform "${PLATFORM:-linux/amd64}" \
  --label org.opencontainers.image.source=https://github.com/vistalba/telly \
  --label org.opencontainers.image.revision="$(git rev-parse HEAD 2>/dev/null || echo unknown)" \
  --label org.opencontainers.image.licenses=MIT \
  --target "${TARGET:-full}" "${secret_args[@]}" -t "$IMAGE" .
echo "$IMAGE" > .last-image
docker image inspect "$IMAGE" --format "Built: $IMAGE ID={{.Id}} Size={{.Size}}"
[[ "${PUSH:-0}" == "1" ]] && docker push "$IMAGE"
exit 0
