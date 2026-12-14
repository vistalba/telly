#!/usr/bin/env bash
# Plex: requests like Plex Media Server (libcurl) on TCP level, reference vs. new. Since 2.1.0 (hyper)
# compared semantically (plexwire.py): status, headers, body; header order and framing may differ.
source "$(dirname "$0")/lib.sh"
net_up
RATE=1048576 start_streamserver || { echo "stream server does not start"; exit 1; }
for mode in redirect ffmpeg; do
  cfg=telly.config.toml; [[ $mode == ffmpeg ]] && cfg=telly.config.ffmpeg.toml
  echo; echo "===== Mode $mode: Plex API on TCP level"
  start_telly px-ref "$REF_IMAGE" 16090 "$cfg"
  start_telly px-new "$NEW_IMAGE" 26090 "$cfg"
  wait_http http://127.0.0.1:16090/discover.json 30 && wait_http http://127.0.0.1:26090/discover.json 30 || { docker logs px-new; exit 1; }
  sleep 1
  if python3 "$TEST_DIR/plexwire.py" 127.0.0.1:16090 127.0.0.1:26090 api | tee "$RESULTS/plexwire-$mode.txt"; then
    pass "Plex API ($mode): status, headers and body identical (header order and framing free, plexwire.py)"
  else
    fail "Plex API ($mode): differences"
  fi
  if [[ $mode == redirect ]]; then
    echo "===== HTTP edge cases on TCP level"
    if python3 "$TEST_DIR/plexwire.py" 127.0.0.1:16090 127.0.0.1:26090 proto | tee "$RESULTS/plexwire-proto.txt"; then
      pass "HTTP edge cases: same status codes; 2xx identical; hyper parser differences listed in plexwire.py KNOWN"
    else
      fail "HTTP edge cases: differences"
    fi
  fi
  if [[ $mode == ffmpeg ]]; then
    echo "===== Stream ffmpeg: head byte by byte, body"
    if python3 "$TEST_DIR/plexwire.py" 127.0.0.1:16090 127.0.0.1:26090 stream 1048576 | tee "$RESULTS/plexwire-stream.txt"; then
      pass "Plex stream (ffmpeg): headers identical, payload byte-identical"
    else
      fail "Plex stream (ffmpeg): differences"
    fi
  fi
  docker logs px-ref 2>&1 | sed -E 's/time="[^"]*" //; s/latency=[^ ]* //; s/ +"?[0-9.]+(µs|ms|s)"? / /' > "$RESULTS/log-plex-$mode-ref.txt"
  docker logs px-new 2>&1 | sed -E 's/time="[^"]*" //; s/latency=[^ ]* //; s/ +"?[0-9.]+(µs|ms|s)"? / /' > "$RESULTS/log-plex-$mode-new.txt"
  rmc px-ref px-new
done
echo; echo "===== /epg.xml: order of the reference per process start (Go map iteration)"
declare -A seen
for i in 1 2 3 4 5 6 7 8; do
  start_telly epg-ref "$REF_IMAGE" 16095 telly.config.ffmpeg.toml
  wait_http http://127.0.0.1:16095/epg.xml 30
  h=$(curl -s http://127.0.0.1:16095/epg.xml | sha256sum | cut -c1-16); seen[$h]=$(( ${seen[$h]:-0} + 1 ))
done
rmc epg-ref
for h in "${!seen[@]}"; do echo "reference variant $h: ${seen[$h]}x of 8 starts"; done
newh=""
for i in 1 2 3; do
  start_telly epg-new "$NEW_IMAGE" 26095 telly.config.ffmpeg.toml
  wait_http http://127.0.0.1:26095/epg.xml 30
  newh="$newh $(curl -s http://127.0.0.1:26095/epg.xml | sha256sum | cut -c1-16)"
done
rmc epg-new
echo "new (3 starts):$newh"
ok=1; for h in $newh; do [[ -n "${seen[$h]:-}" ]] || ok=0; done
[[ $ok == 1 ]] && pass "/epg.xml: new output is byte-identical to a reference variant (stable across starts)" || fail "/epg.xml: output matches no reference variant"
echo; echo "===== SSDP: M-SEARCH responses and NOTIFY (35 s), raw comparison"
for v in ref new; do
  img=$REF_IMAGE; [[ $v == new ]] && img=$NEW_IMAGE
  port=16096; [[ $v == new ]] && port=26096
  start_telly ssdp-$v "$img" $port telly.config.toml
done
sleep 2
for v in ref new; do
  ip=$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' ssdp-$v)
  docker run --rm --network "$NET" -v "$TEST_DIR/ssdpprobe.py:/p.py:ro" python:3.14-alpine3.23 python3 /p.py "$ip" 35 > "$RESULTS/ssdp-$v.txt" 2>&1 &
done
wait
rmc ssdp-ref ssdp-new
cat "$RESULTS/ssdp-ref.txt"
if [[ -s "$RESULTS/ssdp-ref.txt" ]] && grep -q '^REPLY' "$RESULTS/ssdp-ref.txt" && grep -q '^MCAST' "$RESULTS/ssdp-ref.txt" \
   && diff "$RESULTS/ssdp-ref.txt" "$RESULTS/ssdp-new.txt"; then
  pass "SSDP: M-SEARCH response and NOTIFY byte-identical"
else
  fail "SSDP: differences"
fi
rmc streamsrv
exit $FAILED
