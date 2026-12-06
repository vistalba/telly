# Shared helpers for all tests
set -euo pipefail
TEST_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$TEST_DIR/.." && pwd)"
DATA="$TEST_DIR/data"
RESULTS="${RESULTS:-$TEST_DIR/results}"
mkdir -p "$RESULTS"
# Reference: docker.io/simonfr/tellytv:latest as of 2022-01-17, pinned by digest (CI uses a mirror on ghcr.io)
REF_DIGEST=sha256:f94143a7d666a1aa952f3922080a70d3c1825d4251777a9a86cf776561e21ce6
REF_IMAGE="${REF_IMAGE:-docker.io/simonfr/tellytv@$REF_DIGEST}"
NEW_IMAGE="${NEW_IMAGE:-$(cat "$ROOT_DIR/.last-image" 2>/dev/null || true)}"
NET=tellytest
[[ -n "$NEW_IMAGE" ]] || { echo "NEW_IMAGE unknown, run ./build.sh first" >&2; exit 1; }
# Exactly the environment variables of the deployment
DEPLOY_ENV=(-e TZ=Europe/Zurich -e TELLY_IPTV_PLAYLIST=/media/list.m3u -e TELLY_WEB_LISTEN_ADDRESS=telly:6077
            -e TELLY_IPTV_STREAMS=4 -e TELLY_DISCOVERY_FRIENDLYNAME=SwisscomTV -e TELLY_DISCOVERY_DEVICEID=12345678)
curl() { command curl --noproxy '*' "$@"; }
pass() { echo "PASS: $*"; }
fail() { echo "FAIL: $*"; FAILED=1; }
FAILED=0
net_up() { docker network inspect "$NET" >/dev/null 2>&1 || docker network create "$NET" >/dev/null; }
rmc() { docker rm -f "$@" >/dev/null 2>&1 || true; }
# start_telly <name> <image> <hostport> <configfile> [extra docker args...]
start_telly() {
  local name=$1 image=$2 port=$3 cfg=$4; shift 4
  rmc "$name"
  docker run -d --name "$name" --network "$NET" --network-alias "${name}" -p "127.0.0.1:${port}:6077" \
    "${DEPLOY_ENV[@]}" -v "$DATA:/media:ro" -v "$DATA/$cfg:/etc/telly/telly.config.toml:ro" "$@" "$image" >/dev/null
}
wait_http() { # wait_http <url> [timeout]
  local t=${2:-30}; for _ in $(seq 1 $((t*5))); do curl -sf -o /dev/null "$1" && return 0; sleep 0.2; done; return 1; }
start_streamserver() {
  rmc streamsrv
  "$DATA/gen-ts.sh" >/dev/null
  docker run -d --name streamsrv --network "$NET" -v "$DATA:/data:ro" -e RATE="${RATE:-131072}" \
    python:3.14-alpine3.23 python3 -u /data/streamserver.py >/dev/null
  for _ in $(seq 1 50); do docker exec streamsrv wget -qO- http://127.0.0.1:8000/stats >/dev/null 2>&1 && return 0; sleep 0.2; done
  return 1
}
