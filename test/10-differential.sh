#!/usr/bin/env bash
# Differential-Test: Referenz vs. neues Image, identische effektive Eingaben (ENVs + Config + M3U/EPG).
# Die Referenz ignoriert die Deployment-ENVs; Rust wendet sie an (ADR-3). Fuer den reinen Engine-Vergleich
# laeuft Rust hier mit TELLY_ENV_COMPAT=false (Referenz kennt die Variable nicht). ENV-Wirkung: 02-env-mapping, 60-plex.
source "$(dirname "$0")/lib.sh"
DEPLOY_ENV+=(-e TELLY_ENV_COMPAT=false)
net_up
echo "REF=$REF_IMAGE NEW=$NEW_IMAGE"
start_telly t-ref "$REF_IMAGE" 16077 telly.config.toml
start_telly t-new "$NEW_IMAGE" 26077 telly.config.toml
wait_http http://127.0.0.1:16077/lineup.json && wait_http http://127.0.0.1:26077/lineup.json || { docker logs t-ref; docker logs t-new; exit 1; }
python3 "$TEST_DIR/difftool.py" 16077 26077 && pass "Differential-Test: alle Endpunkte identisch" || fail "Differential-Test: Abweichungen (siehe oben)"
for c in t-ref t-new; do
  echo "--- Log $c (Zeitstempel entfernt)"; docker logs "$c" 2>&1 | sed -E 's/time="[^"]*" //' | tee "$RESULTS/log-$c.txt"
done
if diff <(sed -E 's/latency=[^ ]+ //' "$RESULTS/log-t-ref.txt") <(sed -E 's/latency=[^ ]+ //' "$RESULTS/log-t-new.txt"); then pass "Logs identisch (ohne Zeitstempel/Latenz)"; else echo "INFO: Log-Unterschiede siehe diff oben"; fi
echo "--- Determinismus der Referenz: /epg.xml ueber 8 Neustarts des Referenz-Images"
for k in $(seq 1 8); do
  start_telly t-ref "$REF_IMAGE" 16077 telly.config.toml; wait_http http://127.0.0.1:16077/epg.xml
  curl -s http://127.0.0.1:16077/epg.xml | md5sum | cut -c1-32
done | sort | uniq -c | tee "$RESULTS/ref-epg-md5.txt"
[[ $(wc -l < "$RESULTS/ref-epg-md5.txt") -gt 1 ]] && echo "INFO: Referenz liefert epg.xml nicht deterministisch (Reihenfolge der programme)"
echo "--- /metrics (nur informativ, nicht Teil des Vergleichs)"
echo "ref: $(curl -s http://127.0.0.1:16077/metrics | grep -c '^[a-z]') Zeilen, new: $(curl -s http://127.0.0.1:26077/metrics | grep -c '^[a-z]') Zeilen"
echo "--- Randfaelle mit Full-Testdaten (Sonderzeichen, doppelte Nummern, Zeitzonen, Routing, /manage, Range, CORS)"
start_telly f-ref "$REF_IMAGE" 16078 full/telly.config.toml
start_telly f-new "$NEW_IMAGE" 26078 full/telly.config.toml
wait_http http://127.0.0.1:16078/lineup.json && wait_http http://127.0.0.1:26078/lineup.json || { docker logs f-ref; docker logs f-new; exit 1; }
python3 "$TEST_DIR/difftool.py" 16078 26078 --extended && pass "Differential-Test Full-Daten + Randfaelle: identisch" || fail "Differential-Test Full-Daten: Abweichungen"
for c in f-ref f-new; do docker logs "$c" 2>&1 | sed -E 's/time="[^"]*" //' > "$RESULTS/log-$c.txt"; done
if diff "$RESULTS/log-f-ref.txt" "$RESULTS/log-f-new.txt"; then pass "Logs Full-Daten identisch"; else fail "Logs Full-Daten unterschiedlich"; fi
rmc f-ref f-new
echo "--- Debug-Level: Logs inkl. Konfigurations-Dump und gin-Debugausgaben"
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
if diff <(grep -v "Build context" "$RESULTS/log-debug-ref.txt") <(grep -v "Build context" "$RESULTS/log-debug-new.txt"); then pass "Debug-Logs identisch (ohne Zeile Build context: Compiler-Version)"; else fail "Debug-Logs unterschiedlich"; fi
rmc d-ref d-new
echo "--- Startfehler: gleiche Meldung, gleicher Exit-Code (Go-Stacktrace nicht verglichen)"
cmpstart() { # cmpstart <args...>
  local r1=0 r2=0
  docker run --rm "${DEPLOY_ENV[@]}" -v "$DATA:/media:ro" -v "$DATA/full/telly.config.toml:/etc/telly/telly.config.toml:ro" "$REF_IMAGE" "$@" >/dev/null 2>"$RESULTS/st-ref.txt" || r1=$?
  docker run --rm "${DEPLOY_ENV[@]}" -v "$DATA:/media:ro" -v "$DATA/full/telly.config.toml:/etc/telly/telly.config.toml:ro" "$NEW_IMAGE" "$@" >/dev/null 2>"$RESULTS/st-new.txt" || r2=$?
  local a b
  a=$(sed -E 's/time="[^"]*" //; /^panic: /q' "$RESULTS/st-ref.txt" | sed -E 's/0x[0-9a-f]+/0xADDR/')
  b=$(sed -E 's/time="[^"]*" //; /^panic: /q' "$RESULTS/st-new.txt" | sed -E 's/0x[0-9a-f]+/0xADDR/')
  if [[ "$a" == "$b" && $r1 == "$r2" ]]; then pass "Start '$*': exit=$r1, Meldung identisch"; else fail "Start '$*': ref exit=$r1 new exit=$r2"; diff <(echo "$a") <(echo "$b") || true; fi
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
echo "--- --version / --help Vergleich (stdout und stderr getrennt, Exit-Code)"
cmpcli() { # cmpcli <args> <filter>
  local args=$1 filt=$2 r n
  for img in "$REF_IMAGE" "$NEW_IMAGE"; do
    r=0; docker run --rm "$img" $args >"$RESULTS/cli.out" 2>"$RESULTS/cli.err" || r=$?
    printf 'exit=%s\n--stdout--\n%s\n--stderr--\n%s\n' "$r" "$(grep -v "$filt" "$RESULTS/cli.out")" "$(grep -v "$filt" "$RESULTS/cli.err")"
    echo "@@"
  done > "$RESULTS/cli.both"
  if diff <(awk 'BEGIN{RS="@@\n"} NR==1' "$RESULTS/cli.both") <(awk 'BEGIN{RS="@@\n"} NR==2' "$RESULTS/cli.both"); then pass "CLI '$args' identisch (Filter: '$filt')"; else fail "CLI '$args' unterschiedlich"; fi
}
cmpcli --version "go version:"
cmpcli --help "^$^"
docker run --rm "$REF_IMAGE" --version 2>&1 | grep 'go version'; docker run --rm "$NEW_IMAGE" --version 2>&1 | grep 'go version'
rm -f "$RESULTS"/cli.*
rmc t-ref t-new
exit $FAILED
