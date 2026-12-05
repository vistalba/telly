#!/usr/bin/env bash
# 5e Zeitzone: TZ=Europe/Zurich muss im neuen Image wirken (Log-Zeitstempel), EPG unveraendert
source "$(dirname "$0")/lib.sh"
net_up
for v in ref new; do
  img=$REF_IMAGE; [[ $v == new ]] && img=$NEW_IMAGE
  start_telly "tz-$v" "$img" $([[ $v == ref ]] && echo 16078 || echo 26078) telly.config.toml
done
wait_http http://127.0.0.1:16078/epg.xml; wait_http http://127.0.0.1:26078/epg.xml
firstts() { local l; l=$(docker logs "$1" 2>&1); sed -n '1s/.*\(time="[^"]*"\).*/\1/p' <<<"$l"; }
UTC_NOW=$(date -u +%Y-%m-%dT%H:%M)
echo "Host UTC jetzt: $UTC_NOW"
for v in ref new; do
  ts=$(firstts "tz-$v")
  echo "$v erster Logeintrag: $ts"
  echo "$v zoneinfo im Image: $(docker exec "tz-$v" sh -c 'ls /usr/share/zoneinfo/Europe/Zurich 2>&1')"
done
NEW_TS=$(firstts tz-new | cut -d'"' -f2)
REF_TS=$(firstts tz-ref | cut -d'"' -f2)
# erwarteter Offset fuer Europe/Zurich zum aktuellen Zeitpunkt (Host-tzdata)
EXP_OFF=$(TZ=Europe/Zurich date +%:z)
[[ "$NEW_TS" == *"$EXP_OFF" ]] && pass "new: Log-Zeitstempel in Europe/Zurich ($EXP_OFF)" || fail "new: TZ wirkt nicht ($NEW_TS, erwartet $EXP_OFF)"
[[ "$REF_TS" == *Z ]] && echo "INFO: ref ignoriert TZ (kein tzdata im Referenz-Image), Zeitstempel in UTC"
# gleicher Zeitpunkt? Differenz in Sekunden
python3 - "$REF_TS" "$NEW_TS" <<'PY'
import sys, datetime as d
a = d.datetime.fromisoformat(sys.argv[1].replace("Z", "+00:00")); b = d.datetime.fromisoformat(sys.argv[2])
print(f"Zeitdifferenz ref/new (absolut): {abs((a-b).total_seconds()):.0f} s (nur Darstellung unterscheidet sich)")
PY
curl -s http://127.0.0.1:16078/epg.xml > "$RESULTS/epg-ref.xml"; curl -s http://127.0.0.1:26078/epg.xml > "$RESULTS/epg-new.xml"
python3 "$TEST_DIR/epgcanon.py" "$RESULTS/epg-ref.xml" "$RESULTS/epg-new.xml" && pass "EPG-Zeiten identisch (TZ veraendert epg.xml nicht)" || fail "epg.xml unterschiedlich"
curl -s http://127.0.0.1:26078/epg.xml | grep -o 'start="[^"]*"' | head -3
echo "--- ohne TZ: neues Image loggt UTC"
docker run --rm --entrypoint date "$NEW_IMAGE" +%Z; docker run --rm -e TZ=Europe/Zurich --entrypoint date "$NEW_IMAGE" +%Z
rmc tz-ref tz-new
exit $FAILED
