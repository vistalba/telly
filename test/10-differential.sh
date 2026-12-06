#!/usr/bin/env bash
# Differential test: reference vs. new image with the same effective input (ENVs, config, M3U/EPG).
# The reference ignores the deployment ENVs, Rust applies them (ADR-3). For the pure engine comparison Rust runs
# with TELLY_ENV_COMPAT=false here (unknown to the reference). Effect of the ENVs: 02-env-mapping, 60-plex.
source "$(dirname "$0")/lib.sh"
DEPLOY_ENV+=(-e TELLY_ENV_COMPAT=false)
net_up
echo "REF=$REF_IMAGE NEW=$NEW_IMAGE"
start_telly t-ref "$REF_IMAGE" 16077 telly.config.toml
start_telly t-new "$NEW_IMAGE" 26077 telly.config.toml
wait_http http://127.0.0.1:16077/lineup.json && wait_http http://127.0.0.1:26077/lineup.json || { docker logs t-ref; docker logs t-new; exit 1; }
python3 "$TEST_DIR/difftool.py" 16077 26077 && pass "Differential test: all endpoints identical" || fail "Differential test: differences (see above)"
for c in t-ref t-new; do
  echo "--- Log $c (time stamps removed)"; docker logs "$c" 2>&1 | sed -E 's/time="[^"]*" //' | tee "$RESULTS/log-$c.txt"
done
if diff <(sed -E 's/latency=[^ ]+ //' "$RESULTS/log-t-ref.txt") <(sed -E 's/latency=[^ ]+ //' "$RESULTS/log-t-new.txt"); then pass "Logs identical (without time stamps/latency)"; else echo "INFO: log differences, see diff above"; fi
echo "--- Determinism of the reference: /epg.xml over 8 restarts of the reference image"
for k in $(seq 1 8); do
  start_telly t-ref "$REF_IMAGE" 16077 telly.config.toml; wait_http http://127.0.0.1:16077/epg.xml
  curl -s http://127.0.0.1:16077/epg.xml | md5sum | cut -c1-32
done | sort | uniq -c | tee "$RESULTS/ref-epg-md5.txt"
[[ $(wc -l < "$RESULTS/ref-epg-md5.txt") -gt 1 ]] && echo "INFO: the reference does not serve epg.xml deterministically (order of the programmes)"
echo "--- /metrics (informational, not compared)"
echo "ref: $(curl -s http://127.0.0.1:16077/metrics | grep -c '^[a-z]') lines, new: $(curl -s http://127.0.0.1:26077/metrics | grep -c '^[a-z]') lines"
echo "--- Edge cases with the full test data (special characters, duplicate numbers, time zones, routing, /manage, Range, CORS)"
start_telly f-ref "$REF_IMAGE" 16078 full/telly.config.toml
start_telly f-new "$NEW_IMAGE" 26078 full/telly.config.toml
wait_http http://127.0.0.1:16078/lineup.json && wait_http http://127.0.0.1:26078/lineup.json || { docker logs f-ref; docker logs f-new; exit 1; }
python3 "$TEST_DIR/difftool.py" 16078 26078 --extended && pass "Differential test full data + edge cases: identical" || fail "Differential test full data: differences"
for c in f-ref f-new; do docker logs "$c" 2>&1 | sed -E 's/time="[^"]*" //' > "$RESULTS/log-$c.txt"; done
if diff "$RESULTS/log-f-ref.txt" "$RESULTS/log-f-new.txt"; then pass "Logs full data identical"; else fail "Logs full data differ"; fi
rmc f-ref f-new
echo "--- Debug level: logs including the configuration dump and gin debug output"
for side in ref:16079 new:26079; do
  n=${side%%:*}; p=${side##*:}; img=$REF_IMAGE; [[ $n == new ]] && img=$NEW_IMAGE
  rmc "d-$n"
  docker run -d --name "d-$n" --network "$NET" -p "127.0.0.1:${p}:6077" "${DEPLOY_ENV[@]}" -v "$DATA:/media:ro" \
    -v "$DATA/full/telly.config.toml:/etc/telly/telly.config.toml:ro" "$img" --log.level=debug >/dev/null
  wait_http "http://127.0.0.1:$p/lineup.json"
  for u in /discover.json /auto/vx /auto/v42 /nope /lineup.json/ "/lineup.post?scan=start"; do
    if [[ $u == /lineup.post* ]]; then curl -s -X POST -o /dev/null "http://127.0.0.1:$p$u"; else curl -s -o /dev/null "http://127.0.0.1:$p$u"; fi
  done
  sleep 0.5
  docker logs "d-$n" 2>&1 | sed -E 's/time="[^"]*" //' > "$RESULTS/log-debug-$n.txt"
done
# --filter.regex-inclusive was removed in 2.1.0: dropped from the reference's configuration dump.
if diff <(grep -v "Build context" "$RESULTS/log-debug-ref.txt" | sed -E 's/,\\n +\\\"regex-inclusive\\\": (true|false)//') <(grep -v "Build context" "$RESULTS/log-debug-new.txt"); then pass "Debug logs identical (without the Build context line and the removed regex-inclusive key)"; else fail "Debug logs differ"; fi
rmc d-ref d-new
echo "--- Start errors: same message, same exit code (Go stack trace not compared)"
cmpstart() { # cmpstart <args...>
  local r1=0 r2=0
  docker run --rm "${DEPLOY_ENV[@]}" -v "$DATA:/media:ro" -v "$DATA/full/telly.config.toml:/etc/telly/telly.config.toml:ro" "$REF_IMAGE" "$@" >/dev/null 2>"$RESULTS/st-ref.txt" || r1=$?
  docker run --rm "${DEPLOY_ENV[@]}" -v "$DATA:/media:ro" -v "$DATA/full/telly.config.toml:/etc/telly/telly.config.toml:ro" "$NEW_IMAGE" "$@" >/dev/null 2>"$RESULTS/st-new.txt" || r2=$?
  local a b
  a=$(sed -E 's/time="[^"]*" //; /^panic: /q' "$RESULTS/st-ref.txt" | sed -E 's/0x[0-9a-f]+/0xADDR/')
  b=$(sed -E 's/time="[^"]*" //; /^panic: /q' "$RESULTS/st-new.txt" | sed -E 's/0x[0-9a-f]+/0xADDR/')
  if [[ "$a" == "$b" && $r1 == "$r2" ]]; then pass "Start '$*': exit=$r1, message identical"; else fail "Start '$*': ref exit=$r1 new exit=$r2"; diff <(echo "$a") <(echo "$b") || true; fi
}
cmpstart --web.base-address=0.0.0.0:6077
cmpstart --web.base-address=1.2.3.4
cmpstart --web.base-address=localhost:x
cmpstart --log.level=foo
cmpstart --web.listen-address=1.2.3.4:6077
cmpstart --iptv.streams=abc
cmpstart --bogus
cmpstart -c /nonexistent.toml
cmpstart -c /etc/telly/telly.config.yaml
rm -f "$RESULTS"/st-*.txt
echo "--- --version / --help (stdout and stderr separately, exit code)"
cmpcli() { # cmpcli <args> <filter>
  local args=$1 filt=$2 r n
  for img in "$REF_IMAGE" "$NEW_IMAGE"; do
    r=0; docker run --rm "$img" $args >"$RESULTS/cli.out" 2>"$RESULTS/cli.err" || r=$?
    printf 'exit=%s\n--stdout--\n%s\n--stderr--\n%s\n' "$r" "$(grep -v "$filt" "$RESULTS/cli.out")" "$(grep -v "$filt" "$RESULTS/cli.err")"
    echo "@@"
  done > "$RESULTS/cli.both"
  if diff <(awk 'BEGIN{RS="@@\n"} NR==1' "$RESULTS/cli.both") <(awk 'BEGIN{RS="@@\n"} NR==2' "$RESULTS/cli.both"); then pass "CLI '$args' identical (filter: '$filt')"; else fail "CLI '$args' differs"; fi
}
cmpcli --version "go version:"
cmpcli --help "^$^"
docker run --rm "$REF_IMAGE" --version 2>&1 | grep 'go version'; docker run --rm "$NEW_IMAGE" --version 2>&1 | grep 'go version'
rm -f "$RESULTS"/cli.*
echo "--- --log.requests (fixed in 2.0.0: telly 1.1.0.8 never logged requests)"
for n in ref new; do
  img=$REF_IMAGE; p=16079; [[ $n == new ]] && img=$NEW_IMAGE p=26079
  rmc "r-$n"
  docker run -d --name "r-$n" --network "$NET" -p "127.0.0.1:${p}:6077" "${DEPLOY_ENV[@]}" -v "$DATA:/media:ro" \
    -v "$DATA/telly.config.toml:/etc/telly/telly.config.toml:ro" "$img" --log.requests >/dev/null
  wait_http "http://127.0.0.1:$p/lineup.json"
  curl -s -A plexwire -o /dev/null "http://127.0.0.1:$p/discover.json"; sleep 0.5
  docker logs "r-$n" 2>&1 | grep -c 'path=/discover.json' > "$RESULTS/log-requests-$n.txt" || true
  rmc "r-$n"
done
echo "request log lines for /discover.json: ref=$(cat "$RESULTS/log-requests-ref.txt") new=$(cat "$RESULTS/log-requests-new.txt")"
[[ $(cat "$RESULTS/log-requests-new.txt") -ge 1 ]] && pass "--log.requests logs requests (reference: none, documented fix)" || fail "--log.requests logs nothing"
rmc t-ref t-new
exit $FAILED
