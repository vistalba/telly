#!/usr/bin/env bash
# Schritt 2: Wirkung der 6 Deployment-ENVs (ohne Config-Datei, damit nur ENVs wirken)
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
echo "== A) Deployment-ENVs (underscore), keine Config"
run e-ref "$REF_IMAGE" "${DEPLOY_ENV[@]}"; A_REF=$(summary e-ref); rmc e-ref
run e-new "$NEW_IMAGE" "${DEPLOY_ENV[@]}"; A_NEW=$(summary e-new); rmc e-new
echo "ref: $A_REF"; echo "new: $A_NEW"
[[ "$A_REF" == "$A_NEW" ]] && pass "A: Verhalten identisch (ENVs wirken in beiden Images nicht)" || fail "A: unterschiedlich"

echo "== B) Gleiche Werte mit viper-Schreibweise (Punkt/Bindestrich) als Beweis fuer die Ursache"
DOT_ENV=(-e TELLY_IPTV.PLAYLIST=/media/list.m3u -e TELLY_IPTV.STREAMS=4 -e TELLY_WEB.LISTEN-ADDRESS=0.0.0.0:6077
         -e TELLY_WEB.BASE-ADDRESS=192.0.2.10:6077 -e TELLY_DISCOVERY.DEVICE-FRIENDLY-NAME=SwisscomTV -e TELLY_DISCOVERY.DEVICE-ID=12345678)
run e-ref "$REF_IMAGE" "${DOT_ENV[@]}"; B_REF=$(summary e-ref); rmc e-ref
run e-new "$NEW_IMAGE" "${DOT_ENV[@]}"; B_NEW=$(summary e-new); rmc e-new
echo "ref: $B_REF"; echo "new: $B_NEW"
[[ "$B_REF" == "$B_NEW" ]] && pass "B: identisch, viper liest TELLY_<key> ohne Key-Replacer" || fail "B: unterschiedlich"

echo "== C) Neues Image mit Opt-in TELLY_ENV_COMPAT=true (nicht Default)"
run e-new "$NEW_IMAGE" "${DEPLOY_ENV[@]}" -e TELLY_ENV_COMPAT=true -e TELLY_WEB_BASE_ADDRESS=192.0.2.10:6077
C_NEW=$(summary e-new); C_IP=$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' e-new); echo "new+compat: $C_NEW (Container-IP $C_IP, 'telly' loest auf diese IP auf)"; docker logs e-new 2>&1 | grep -E 'ENV_COMPAT|Loaded' | sed -E 's/time="[^"]*" //'
rmc e-new
echo "Hinweis: TELLY_WEB_LISTEN_ADDRESS=telly:6077 bindet nur auf die IP, auf die 'telly' aufloest (nicht 0.0.0.0, nicht Loopback)."
[[ "$C_NEW" == "FriendlyName=SwisscomTV TunerCount=4 DeviceID=12345678 channels=6 listen=$C_IP:6077" ]] && pass "C: Opt-in setzt alle 6 ENVs um" || fail "C: Opt-in wirkt nicht wie erwartet"
exit $FAILED
