#!/usr/bin/env bash
# 5a Differential-Test: Referenz vs. neues Image, identische ENVs + Config + M3U/EPG
source "$(dirname "$0")/lib.sh"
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
