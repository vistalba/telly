#!/usr/bin/env bash
# Settings: every documented telly 1.1.0.8 setting, one variant at a time, reference vs. new.
# Compared per variant: all endpoints of difftool.py (status, headers, body), the redirect target of every
# channel (/auto/v<N>, shows Udpxy rewrites) and the start-up log. Base: test/data/full (edge-case M3U + EPG).
# Not here: FFMpeg (20-stream, 60-plex), Requests (10-differential), Schedules Direct (unit tests, needs an account).
source "$(dirname "$0")/lib.sh"
net_up
OUT="$RESULTS/settings"; rm -rf "$OUT"; mkdir -p "$OUT"
# HTTP file server for remote M3U/EPG sources
mkdir -p "$OUT/gz"; gzip -c "$DATA/full/list.m3u" > "$OUT/gz/list.m3u.gz"; gzip -c "$DATA/full/epg.xml" > "$OUT/gz/epg.xml.gz"
rmc filesrv; docker run -d --name filesrv --network "$NET" -v "$DATA:/srv/data:ro" -v "$OUT/gz:/srv/gz:ro" python:3.14-alpine3.23 \
  python -m http.server 8000 -d /srv >/dev/null

BASE_GLOBAL='[Discovery]
  Device-Auth = "telly123"
  Device-ID = "12345678"
  Device-UUID = ""
  Device-Firmware-Name = "hdhomeruntc_atsc"
  Device-Firmware-Version = "20150826"
  Device-Friendly-Name = "SwisscomTV"
  Device-Manufacturer = "Silicondust"
  Device-Model-Number = "HDTC-2US"
  SSDP = true
[IPTV]
  Streams = 4
  Starting-Channel = 10000
  XMLTV-Channels = true
[Log]
  Level = "info"
  Requests = false
[Web]
  Base-Address = "192.0.2.10:6077"
  Listen-Address = "0.0.0.0:6077"
'
SRC='[[Source]]
  Name = "testsource"
  Provider = "Custom"
  M3U = "/media/full/list.m3u"
  EPG = "/media/full/epg.xml"
'
# variant <name> <toml>: both images with the same config file.
# With NEW_CFG/NEW_ENV set (variant_env), the new image gets NEW_CFG plus the ENVs instead:
# the setting given as environment variable must have the same effect as in the reference config.
NEW_CFG=""; NEW_ENV=()
variant() {
  local name=$1 cfg=$2 p
  printf '%s' "$cfg" > "$OUT/$name.toml"
  local newcfg="$OUT/$name.toml" envs=(-e TELLY_ENV_COMPAT=false)
  if [[ -n "$NEW_CFG" ]]; then printf '%s' "$NEW_CFG" > "$OUT/$name.new.toml"; newcfg="$OUT/$name.new.toml"; envs=("${NEW_ENV[@]}"); fi
  for side in ref new; do
    img=$REF_IMAGE; p=17077; c="$OUT/$name.toml"; e=(-e TELLY_ENV_COMPAT=false)
    [[ $side == new ]] && img=$NEW_IMAGE p=27077 c=$newcfg e=("${envs[@]}")
    rmc "s-$side"
    docker run -d --name "s-$side" --network "$NET" -p "127.0.0.1:$p:6077" -e TZ=Europe/Zurich "${e[@]}" \
      -v "$DATA:/media:ro" -v "$c:/etc/telly/telly.config.toml:ro" "$img" >/dev/null
  done
  local up=0   # bit 1: reference does not serve, bit 2: new does not serve
  wait_http http://127.0.0.1:17077/discover.json 15 || up=$((up+1))
  wait_http http://127.0.0.1:27077/discover.json 15 || up=$((up+2))
  sleep 0.5
  for side in ref new; do docker logs "s-$side" 2>&1 | sed -E 's/time="[^"]*" //; s/0x[0-9a-f]+/0xADDR/g' | sed '/^goroutine /,$d' > "$OUT/$name-log-$side.txt"; done
  echo "== $name"
  if [[ $up != 0 ]]; then
    # neither (or only one) serves: both must fail the same way
    # DNS error texts depend on the resolver configuration and are approximated (ADR-7, logs only)
    startnorm() { sed -E '/^panic: /q; s/(lookup [^ ]+) on [0-9.:]+: /\1: /' "$1"; }
    if [[ $up == 3 ]] && diff <(startnorm "$OUT/$name-log-ref.txt") <(startnorm "$OUT/$name-log-new.txt") >/dev/null; then
      pass "$name: both refuse to start, same message"; else fail "$name: start-up differs (up=$up)"; diff "$OUT/$name-log-ref.txt" "$OUT/$name-log-new.txt" | head -10 || true; fi
    rmc s-ref s-new; return
  fi
  local ok=1
  python3 "$TEST_DIR/difftool.py" 17077 27077 > "$OUT/$name-diff.txt" 2>&1 || ok=0
  python3 - 17077 27077 >> "$OUT/$name-diff.txt" 2>&1 <<'PY' || ok=0
import sys, json, http.client
def get(port, path):
    c = http.client.HTTPConnection("127.0.0.1", int(port), timeout=10); c.request("GET", path)
    r = c.getresponse(); r.read(); return r.status, r.getheader("Location")
def nums(port):
    c = http.client.HTTPConnection("127.0.0.1", int(port), timeout=10); c.request("GET", "/lineup.json")
    return [x["GuideNumber"] for x in json.loads(c.getresponse().read())]
ref, new = nums(sys.argv[1]), nums(sys.argv[2]); bad = 0
for n in ref:
    a, b = get(sys.argv[1], "/auto/v" + n), get(sys.argv[2], "/auto/v" + n)
    print(("IDENT " if a == b else "DIFF  ") + "/auto/v%s %s %s" % (n, a, b)); bad += a != b
print("channels ref=%d new=%d" % (len(ref), len(new)))
sys.exit(1 if bad or ref != new else 0)
PY
  # without latency and the "Build context" line (compiler version, ADR-7)
  # --filter.regex-inclusive was removed in 2.1.0: drop it from the reference's debug configuration dump.
  norm() { sed -E 's/latency=[^ ]+ //; s/,\\n +\\\"regex-inclusive\\\": (true|false)//; /msg="Build context /d; /msg="TELLY_\* environment variables are active/d' "$1"; }
  diff <(norm "$OUT/$name-log-ref.txt") <(norm "$OUT/$name-log-new.txt") > "$OUT/$name-log.diff" || ok=0
  echo "   $(grep -c '^IDENT' "$OUT/$name-diff.txt" || true) identical, $(grep -c '^DIFF' "$OUT/$name-diff.txt" || true) different, $(grep -o 'channels ref=[0-9]* new=[0-9]*' "$OUT/$name-diff.txt" || true)"
  if [[ $ok == 1 ]]; then pass "$name: endpoints, redirects and log identical"; else
    fail "$name"; grep '^DIFF' "$OUT/$name-diff.txt" | head -5 || true; head -10 "$OUT/$name-log.diff"; fi
  rmc s-ref s-new
}
G=$BASE_GLOBAL
# [Discovery]
variant discovery-identity "${G//Device-ID = \"12345678\"/Device-ID = \"ABCD1234\"}$SRC"
variant discovery-uuid "${G//Device-UUID = \"\"/Device-UUID = \"0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0\"}$SRC"
variant discovery-device-fields "$(sed 's/hdhomeruntc_atsc/hdhomerun3_dvbc/; s/20150826/20200101/; s/Silicondust/Example Inc/; s/HDTC-2US/HDHR3-4DC/; s/telly123/secret456/' <<<"$G")
$SRC"
variant discovery-ssdp-off "${G//SSDP = true/SSDP = false}$SRC"
# [IPTV]
variant iptv-streams-1 "${G//Streams = 4/Streams = 1}$SRC"
variant iptv-starting-channel "${G//Starting-Channel = 10000/Starting-Channel = 500}$SRC"
variant iptv-xmltv-channels-off "${G//XMLTV-Channels = true/XMLTV-Channels = false}$SRC"
variant iptv-playlist-legacy "${G//XMLTV-Channels = true/XMLTV-Channels = true
  Playlist = \"/media/list.m3u\"}$SRC"
variant iptv-playlist-legacy-filter-regex "${G//XMLTV-Channels = true/XMLTV-Channels = true
  Playlist = \"/media/full/list.m3u\"}[Filter]
  Regex = \"Sport\"
"
# [Log]
variant log-level-debug "${G//Level = \"info\"/Level = \"debug\"}$SRC"
variant log-level-warn "${G//Level = \"info\"/Level = \"warn\"}$SRC"
# [Web]
variant web-base-address-hostname "${G//192.0.2.10:6077/filesrv:8080}$SRC"
# [Misc]
variant misc-ignore-epg-icons "$G[Misc]
  Ignore-EPG-Icons = true
$SRC"
# [[Source]]
variant source-remote-http "$G${SRC//\/media\//http://filesrv:8000/data/}"
GZSRC=${SRC//\/media\/full\/list.m3u/http://filesrv:8000/gz/list.m3u.gz}
variant source-remote-gzip "$G${GZSRC//\/media\/full\/epg.xml/http://filesrv:8000/gz/epg.xml.gz}"
variant source-two-sources "$G$SRC[[Source]]
  Name = \"second\"
  Provider = \"Custom\"
  M3U = \"/media/list.m3u\"
  EPG = \"/media/epg.xml\"
"
variant source-provider-name "$G${SRC//Provider = \"Custom\"/Provider = \"Vaders\"}"
variant source-no-epg "$G${SRC//  EPG = \"\/media\/full\/epg.xml\"
/}"
variant source-filter-group "$G${SRC}  Filter = \"Sport|News\"
  FilterKey = \"group-title\"
"
variant source-filter-key-missing "$G${SRC}  Filter = \"ch\"
  FilterKey = \"tvg-id\"
"
variant source-filter-raw "$G${SRC}  Filter = \"tvg-chno=\\\"7\\\"\"
  FilterRaw = true
"
variant source-include-only "$G${SRC}  IncludeOnly = [\"Sport\"]
  IncludeOnlyTag = \"group-title\"
"
variant source-keys "$G${SRC}  NameKey = \"tvg-name\"
  LogoKey = \"tvg-id\"
  ChannelNumberKey = \"tvg-id\"
  EPGMatchKey = \"tvg-name\"
"
# Keys removed in 2.1.0 (no effect in 1.1.0.8): ignored like unknown keys, same result as the reference.
variant source-removed-keys "$G${SRC}  Favorites = [\"ch2.test\"]
  FavoriteTag = \"tvg-id\"
  CacheFiles = true
  VideoOnDemand = true
"
variant source-credentials "$G${SRC}  Username = \"user\"
  Password = \"pass\"
"
# Settings fixed in 2.0.1 (ADR-9): the reference behaves differently by design, so the new image is
# checked against the expected behaviour. fixed <name> <toml> <python check>; the check can use
# lineup() -> [(number, name)], redirect(n) -> (status, Location) and log (start-up log).
fixed() {
  local name=$1 cfg=$2 check=$3
  printf '%s' "$cfg" > "$OUT/$name.toml"
  printf '%s\n' "$check" > "$OUT/$name-check.py"
  rmc s-new
  docker run -d --name s-new --network "$NET" -p "127.0.0.1:27077:6077" -e TZ=Europe/Zurich -e TELLY_ENV_COMPAT=false \
    -v "$DATA:/media:ro" -v "$OUT/$name.toml:/etc/telly/telly.config.toml:ro" "$NEW_IMAGE" >/dev/null
  echo "== $name (fixed in 2.0.1)"
  if ! wait_http http://127.0.0.1:27077/discover.json 15; then fail "$name: does not start"; docker logs s-new 2>&1 | tail -5; rmc s-new; return; fi
  sleep 0.5; docker logs s-new 2>&1 | sed -E 's/time="[^"]*" //' > "$OUT/$name-log-new.txt"
  if python3 "$TEST_DIR/fixedcheck.py" 27077 "$OUT/$name-log-new.txt" "$OUT/$name-check.py" > "$OUT/$name-check.txt" 2>&1; then
    pass "$name: $(tail -1 "$OUT/$name-check.txt")"; else fail "$name"; cat "$OUT/$name-check.txt"; fi
  rmc s-new
}
BSRC=${SRC//\/media\/full\//\/media\/}
fixed source-sort-key "$G${BSRC}  SortKey = \"group-title\"
" '
got = lineup(); print(got)
assert got == [("42", "Test Vier"), ("10000", "Test Fünf Ümlaut"), ("10001", "Test Sechs"), ("10002", "Test Eins HD"),
               ("10003", "Test Zwei HD"), ("10004", "Test Drei")], got
print("numbers assigned in group-title order Film, News, Sport (stable)")'
fixed source-sort-key-reverse "$G${BSRC}  SortKey = \"group-title\"
  SortReverse = true
" '
got = lineup(); print(got)
assert got == [("42", "Test Vier"), ("10000", "Test Drei"), ("10001", "Test Eins HD"), ("10002", "Test Zwei HD"),
               ("10003", "Test Fünf Ümlaut"), ("10004", "Test Sechs")], got
print("numbers assigned in reverse group-title order Sport, News, Film (stable)")'
fixed source-sort-key-missing "$G${BSRC}  SortKey = \"x-sort\"
" '
got = lineup(); print(got)
assert [n for n, _ in got] == ["42", "10000", "10001", "10002", "10003", "10004"] and got[1][1] == "Test Eins HD", got
assert "the provided sort key (x-sort) doesn" in log and "the order is kept" in log, log
print("order kept, warning logged")'
fixed source-udpxy "$G${SRC}  Udpxy = \"udpxy.example.invalid:4022\"
" '
multi = [n for n, name in lineup() if name.startswith("Fünf")]
assert multi, lineup()
for n in multi:
    st, loc = redirect(n); print(n, st, loc)
    assert (st, loc) == (301, "http://udpxy.example.invalid:4022/udp/239.1.2.3:1234/"), (st, loc)
st, loc = redirect("7"); print("7", st, loc); assert loc.startswith("http://streamsrv:8000/"), loc
print("multicast redirected to udpxy, other channels unchanged")'
fixed web-base-address-unresolvable "${G//192.0.2.10:6077/tv.example.invalid:8080}$SRC" '
assert "base address does not resolve here" in log and "starting anyway" in log, log
st, loc = redirect(lineup()[0][0]); assert st == 301, st
import http.client, json
c = http.client.HTTPConnection("127.0.0.1", 27077, timeout=10); c.request("GET", "/discover.json")
d = json.loads(c.getresponse().read()); assert d["BaseURL"] == "http://tv.example.invalid:8080", d
print("starts with a warning, BaseURL uses the host name")'
# Environment variables (TELLY_<SECTION>_<KEY>, ADR-3): new image with ENV = reference with config value
variant_env() { # variant_env <name> <reference config> <env...>; new image: base config + ENVs
  local name=$1 cfg=$2; shift 2
  NEW_CFG="$G$SRC"; NEW_ENV=("$@"); variant "$name" "$cfg"; NEW_CFG=""; NEW_ENV=()
}
variant_env env-starting-channel "${G//Starting-Channel = 10000/Starting-Channel = 500}$SRC" -e TELLY_IPTV_STARTING_CHANNEL=500
variant_env env-xmltv-channels "${G//XMLTV-Channels = true/XMLTV-Channels = false}$SRC" -e TELLY_IPTV_XMLTV_CHANNELS=false
variant_env env-streams "${G//Streams = 4/Streams = 2}$SRC" -e TELLY_IPTV_STREAMS=2
variant_env env-device-fields "$(sed 's/Device-UUID = ""/Device-UUID = "0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0"/; s/Silicondust/Example Inc/; s/HDTC-2US/HDHR3-4DC/; s/hdhomeruntc_atsc/hdhomerun3_dvbc/; s/20150826/20200101/; s/telly123/secret456/' <<<"$G")
$SRC" -e TELLY_DISCOVERY_DEVICE_UUID=0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0 -e "TELLY_DISCOVERY_DEVICE_MANUFACTURER=Example Inc" \
  -e TELLY_DISCOVERY_DEVICE_MODEL_NUMBER=HDHR3-4DC -e TELLY_DISCOVERY_DEVICE_FIRMWARE_NAME=hdhomerun3_dvbc \
  -e TELLY_DISCOVERY_DEVICE_FIRMWARE_VERSION=20200101 -e TELLY_DISCOVERY_DEVICE_AUTH=secret456
variant_env env-device-id-and-name "$(sed 's/12345678/ABCD1234/; s/SwisscomTV/Wohnzimmer/' <<<"$G")
$SRC" -e TELLY_DISCOVERY_DEVICE_ID=ABCD1234 -e TELLY_DISCOVERY_DEVICE_FRIENDLY_NAME=Wohnzimmer
variant_env env-ssdp-off "${G//SSDP = true/SSDP = false}$SRC" -e TELLY_DISCOVERY_SSDP=false
variant_env env-base-address "${G//192.0.2.10:6077/filesrv:8080}$SRC" -e TELLY_WEB_BASE_ADDRESS=filesrv:8080
variant_env env-log-level "${G//Level = \"info\"/Level = \"warn\"}$SRC" -e TELLY_LOG_LEVEL=warn
variant_env env-ignore-epg-icons "$G[Misc]
  Ignore-EPG-Icons = true
$SRC" -e TELLY_MISC_IGNORE_EPG_ICONS=true
rmc filesrv
exit $FAILED
