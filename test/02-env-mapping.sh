#!/usr/bin/env bash
# Wirkung der 6 Deployment-ENVs: Referenz ignoriert sie, Rust wendet sie an
source "$(dirname "$0")/lib.sh"
net_up
q() { docker exec "$1" wget -qO- "http://127.0.0.1:6077/$2" 2>/dev/null || docker exec "$1" wget -qO- "http://telly:6077/$2"; }
summary() { # Kurzfassung: FriendlyName, TunerCount, DeviceID, Kanalanzahl, Listen-Socket
  local c=$1
  local d; d=$(q "$c" discover.json)
  local n; n=$(q "$c" lineup.json | python3 -c 'import sys,json;print(len(json.load(sys.stdin)))')
  local l; l=$(docker exec "$c" netstat -tln 2>/dev/null | awk '$4 ~ /:6077$/ {print $4}')
  python3 -c 'import sys,json;d=json.loads(sys.argv[1]);print("FriendlyName=%s TunerCount=%s DeviceID=%s channels=%s listen=%s" % (d["FriendlyName"], d["TunerCount"], d["DeviceID"], sys.argv[2], sys.argv[3]))' "$d" "$n" "$l"
}
run() { # run <name> <image> [docker args]
  local name=$1 img=$2; shift 2; rmc "$name"
  docker run -d --name "$name" --network "$NET" --network-alias telly -v "$DATA:/media:ro" "$@" "$img" >/dev/null
  for _ in $(seq 1 50); do q "$name" discover.json >/dev/null 2>&1 && break; sleep 0.2; done
}
LISTEN_ANY='^(0\.0\.0\.0|::|:::|\[::\]):6077$'
want() { [[ "$1" == "FriendlyName=SwisscomTV TunerCount=4 DeviceID=12345678 channels=6 listen="* ]] && [[ "${1##*listen=}" =~ $LISTEN_ANY ]]; }

echo "== A) Deployment-ENVs (underscore), keine Config"
run e-ref "$REF_IMAGE" "${DEPLOY_ENV[@]}"; A_REF=$(summary e-ref); rmc e-ref
run e-new "$NEW_IMAGE" "${DEPLOY_ENV[@]}"; A_NEW=$(summary e-new); docker logs e-new 2>&1 | grep -E 'TELLY_|listening|Loaded' | sed -E 's/time="[^"]*" //'; rmc e-new
echo "ref: $A_REF"; echo "new: $A_NEW"
echo "Referenz ignoriert die ENVs (viper ohne Key-Replacer), Rust wendet sie an."
want "$A_NEW" && pass "A: Rust setzt alle 6 Deployment-ENVs um (Bind auf alle Interfaces, Port 6077)" || fail "A: ENVs wirken nicht wie erwartet"

echo "== B) Gleiche Werte mit viper-Schreibweise (Punkt/Bindestrich), von beiden gelesen"
DOT_ENV=(-e TELLY_IPTV.PLAYLIST=/media/list.m3u -e TELLY_IPTV.STREAMS=4 -e TELLY_WEB.LISTEN-ADDRESS=0.0.0.0:6077
         -e TELLY_WEB.BASE-ADDRESS=192.0.2.10:6077 -e TELLY_DISCOVERY.DEVICE-FRIENDLY-NAME=SwisscomTV -e TELLY_DISCOVERY.DEVICE-ID=12345678)
run e-ref "$REF_IMAGE" "${DOT_ENV[@]}"; B_REF=$(summary e-ref); rmc e-ref
run e-new "$NEW_IMAGE" "${DOT_ENV[@]}"; B_NEW=$(summary e-new); rmc e-new
echo "ref: $B_REF"; echo "new: $B_NEW"
[[ "$B_REF" == "$B_NEW" ]] && pass "B: identisch" || fail "B: unterschiedlich"
[[ "$A_NEW" == "${B_NEW%listen=*}listen=${A_NEW##*listen=}" ]] && pass "A=B: Deployment-ENVs ergeben in Rust dieselbe Wirkung wie die Referenz mit viper-Schreibweise" || fail "A und B unterschiedlich"

echo "== C) Opt-out TELLY_ENV_COMPAT=false: Verhalten wie Referenz"
run e-new "$NEW_IMAGE" "${DEPLOY_ENV[@]}" -e TELLY_ENV_COMPAT=false; C_NEW=$(summary e-new); rmc e-new
echo "ref: $A_REF"; echo "new: $C_NEW"
[[ "$A_REF" == "$C_NEW" ]] && pass "C: Opt-out identisch zur Referenz" || fail "C: Opt-out weicht ab"

echo "== D) Kubernetes: 'telly' ist der Service-Name und loest NICHT auf den Pod auf"
rmc e-svc; docker run -d --name e-svc --network "$NET" --network-alias telly python:3.14-alpine3.23 sleep 600 >/dev/null
rmc e-new; docker run -d --name e-new --network "$NET" -v "$DATA:/media:ro" "${DEPLOY_ENV[@]}" "$NEW_IMAGE" >/dev/null
for _ in $(seq 1 50); do docker exec e-new wget -qO- http://127.0.0.1:6077/discover.json >/dev/null 2>&1 && break; sleep 0.2; done
D_NEW=$(summary e-new); D_IP=$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' e-new)
D_POD=$(docker run --rm --network "$NET" curlimages/curl:latest -s -o /dev/null -w '%{http_code}' "http://$D_IP:6077/lineup.json")
echo "new: $D_NEW, Pod-IP $D_IP /lineup.json: $D_POD"
rmc e-new e-svc
want "$D_NEW" && [[ $D_POD == 200 ]] && pass "D: startet und ist ueber Pod-IP erreichbar (Probes, Plex)" || fail "D: nicht erreichbar"

echo "== E) Config-Datei mit derselben M3U plus TELLY_IPTV_PLAYLIST: keine doppelten Sender"
run e-new "$NEW_IMAGE" "${DEPLOY_ENV[@]}" -v "$DATA/telly.config.toml:/etc/telly/telly.config.toml:ro"
E_NEW=$(summary e-new); docker logs e-new 2>&1 | grep -E 'already configured|Legacy' | sed -E 's/time="[^"]*" //'; rmc e-new
echo "new: $E_NEW"
[[ "$E_NEW" == *"channels=6 "* ]] && pass "E: 6 Sender, nicht doppelt" || fail "E: Senderzahl falsch"
exit $FAILED
