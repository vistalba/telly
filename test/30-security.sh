#!/usr/bin/env bash
# Security: trivy (ref vs new), cargo deny, forbid(unsafe), non-root, read-only root FS
source "$(dirname "$0")/lib.sh"
net_up
TRIVY_IMAGE="${TRIVY_IMAGE:-aquasec/trivy:0.77.0}"
CACHE="$RESULTS/.cache"; mkdir -p "$CACHE"
# Optional: TLS-inspecting proxy (EXTRA_CA=<bundle>), otherwise direct access
PROXY_ARGS=(); if [[ -n "${EXTRA_CA:-}" ]]; then PROXY_ARGS=(--network host -e HTTPS_PROXY="${HTTPS_PROXY:-}" -e SSL_CERT_FILE=/ca.crt -v "$EXTRA_CA:/ca.crt:ro"); fi

echo "===== trivy (HIGH,CRITICAL)"
docker run --rm "$TRIVY_IMAGE" --version | head -1
for v in ref new; do
  img=$REF_IMAGE; [[ $v == new ]] && img=$NEW_IMAGE
  docker save "$img" -o "$CACHE/$v.tar"
  docker run --rm "${PROXY_ARGS[@]}" -v "$CACHE:/root/.cache" -v "$CACHE/$v.tar:/img.tar:ro" "$TRIVY_IMAGE" \
    image --quiet --input /img.tar --severity HIGH,CRITICAL --format json -o "/root/.cache/trivy-$v.json"
  rm -f "$CACHE/$v.tar"
  cp "$CACHE/trivy-$v.json" "$RESULTS/trivy-$v.json"
done
python3 - "$RESULTS/trivy-ref.json" "$RESULTS/trivy-new.json" <<'PY' | tee "$RESULTS/trivy-summary.txt"
import json, sys, collections
def load(p):
    d = json.load(open(p)); rows = []
    for r in d.get("Results", []):
        for v in r.get("Vulnerabilities") or []:
            rows.append((r["Target"].replace("/img.tar ", ""), r.get("Type"), v["Severity"], v["VulnerabilityID"], v["PkgName"], v.get("InstalledVersion", "")))
    return d.get("Metadata", {}).get("OS", {}), rows
for name, p in (("ref", sys.argv[1]), ("new", sys.argv[2])):
    os_, rows = load(p)
    c = collections.Counter((t, s) for _, t, s, *_ in rows)
    print(f"{name}: OS={os_.get('Family')} {os_.get('Name')}  HIGH={sum(1 for r in rows if r[2]=='HIGH')} CRITICAL={sum(1 for r in rows if r[2]=='CRITICAL')}  " +
          ", ".join(f"{t}/{s}={n}" for (t, s), n in sorted(c.items())))
_, ref = load(sys.argv[1])
top = collections.Counter(r[4] for r in ref if r[2] == "CRITICAL")
print("ref CRITICAL by package:", ", ".join(f"{k}({v})" for k, v in top.most_common()))
_, new = load(sys.argv[2])
sys.exit(1 if new else 0)
PY
[[ ${PIPESTATUS[0]} -eq 0 ]] && pass "trivy: new image without HIGH/CRITICAL" || fail "trivy: new image has HIGH/CRITICAL"

echo "===== cargo deny (RustSec advisories, licenses, bans, sources; deny.toml)"
RUST_IMAGE="${RUST_IMAGE:-$(sed -n "s/^FROM \(rust:[^@ ]*\).*/\1/p" "$ROOT_DIR/Dockerfile")}"
CA="export RUSTUP_TOOLCHAIN=\$(rustup default | cut -d' ' -f1) GIT_SSL_CAINFO=\${SSL_CERT_FILE:-/etc/ssl/certs/ca-certificates.crt} && (test -x /tools/bin/cargo-deny || cargo install --locked --root /tools cargo-deny@0.22.3 >/dev/null 2>&1) && export PATH=/tools/bin:\$PATH && cargo deny --version && cd /src && cargo deny --locked check"
docker run --rm "${PROXY_ARGS[@]}" -v "$ROOT_DIR:/src:ro" -v "$CACHE/cargo:/usr/local/cargo/registry" -v "$CACHE/cargo-tools:/tools" "$RUST_IMAGE" \
  sh -c "apk add -q musl-dev git >/dev/null; $CA" 2>&1 | tee "$RESULTS/cargo-deny.txt"
[[ ${PIPESTATUS[0]} -eq 0 ]] && pass "cargo deny: advisories, licenses, bans, sources ok" || fail "cargo deny"
echo "===== unsafe code"
grep -q '^#!\[forbid(unsafe_code)\]' "$ROOT_DIR/src/main.rs" && pass "forbid(unsafe_code) set" || fail "unsafe not forbidden"
echo "===== non-root"
echo "Image USER: '$(docker inspect -f '{{.Config.User}}' "$NEW_IMAGE")' (ref: '$(docker inspect -f '{{.Config.User}}' "$REF_IMAGE")')"
start_telly sec-new "$NEW_IMAGE" 26079 telly.config.toml --read-only --cap-drop ALL --security-opt no-new-privileges
wait_http http://127.0.0.1:26079/lineup.json 20 || { docker logs sec-new; }
pid_uid=$(docker exec sec-new sh -c 'awk "/^Uid:/{print \$2}" /proc/1/status')
echo "PID 1 UID in the container: $pid_uid"
[[ "$pid_uid" != "0" && -n "$pid_uid" ]] && pass "runs as non-root (UID $pid_uid)" || fail "runs as root"
echo "===== read-only root FS (--read-only, cap-drop ALL, no-new-privileges)"
code=$(curl -s -o /dev/null -w '%{http_code}' http://127.0.0.1:26079/lineup.json)
[[ $code == 200 ]] && pass "read-only root FS: /lineup.json 200" || fail "read-only root FS: /lineup.json $code"
docker exec sec-new sh -c 'touch /probe 2>&1 || true'
code=$(curl -s -X POST -o /dev/null -w '%{http_code}' 'http://127.0.0.1:26079/lineup.post?scan=start')
[[ $code == 200 ]] && pass "read-only root FS: Rescan 200" || fail "read-only root FS: Rescan $code"
rmc sec-new
echo "===== read-only + ffmpeg mode (remux needs no writable FS)"
RATE=1048576 start_streamserver
rmc sec-ff; docker run -d --name sec-ff --network "$NET" --read-only --cap-drop ALL --security-opt no-new-privileges "${DEPLOY_ENV[@]}" \
  -v "$DATA:/media:ro" -v "$DATA/telly.config.ffmpeg.toml:/etc/telly/telly.config.toml:ro" "$NEW_IMAGE" >/dev/null
sleep 2
res=$(docker run --rm --network "$NET" curlimages/curl:latest -s -o /dev/null -w '%{http_code} %{size_download}' http://sec-ff:6077/auto/v10000)
echo "ffmpeg stream read-only: $res"
[[ $res == "200 "* && ${res#* } -gt 100000 ]] && pass "read-only root FS: ffmpeg stream ok" || fail "read-only + ffmpeg"
rmc sec-ff streamsrv
exit $FAILED
