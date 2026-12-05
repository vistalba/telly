#!/usr/bin/env bash
# 5b Stream-Test: lokaler Stream-Server, Abruf ueber /auto/v<N>, Redirect- und ffmpeg-Modus, 5 parallele Verbindungen
source "$(dirname "$0")/lib.sh"
net_up
RATE=131072 start_streamserver || { echo "streamserver startet nicht"; docker logs streamsrv; exit 1; }
SRC_SHA=$(sha256sum "$DATA/test.ts" | cut -d' ' -f1)
echo "Quelle: test.ts sha256=$SRC_SHA ($(stat -c %s "$DATA/test.ts") Bytes)"
incurl() { docker run --rm --user 0 --network "$NET" -v "$RESULTS:/out" curlimages/curl:latest "$@"; }
reset_stats() { docker restart streamsrv >/dev/null; for _ in $(seq 1 50); do docker exec streamsrv wget -qO- http://127.0.0.1:8000/stats >/dev/null 2>&1 && return; sleep 0.2; done; }
stats() { docker exec streamsrv wget -qO- http://127.0.0.1:8000/stats | python3 -c 'import sys,json;d=json.load(sys.stdin);print("max_parallel=%d total=%d" % (d["max_active"], d["total"]))'; }
# parallel <container> <n>: n gleichzeitige Abrufe von /auto/v10000..; Ausgabe: je Verbindung http-code und sha/bytes
parallel() {
  local host=$1 n=$2 follow=$3
  incurl sh -c "for i in \$(seq 1 $n); do ch=\$((10000 + (i-1) % 6)); curl -s $follow -o /out/p\$i.ts -w \"conn=\$i ch=\$ch http=%{http_code} redirect=%{redirect_url} bytes=%{size_download}\n\" http://$host:6077/auto/v\$ch & done; wait" | sort
}
probe() { docker run --rm --entrypoint ffprobe -v "$RESULTS:/out:ro" "$NEW_IMAGE" -v error -count_frames \
  -show_entries stream=codec_name,width,height,nb_read_frames -of csv=p=0 "/out/$1" 2>&1 | tr '\n' ' '; }

for mode in redirect ffmpeg; do
  cfg=telly.config.toml; [[ $mode == ffmpeg ]] && cfg=telly.config.ffmpeg.toml
  echo; echo "===== Modus: $mode ($cfg)"
  for v in ref new; do
    img=$REF_IMAGE; [[ $v == new ]] && img=$NEW_IMAGE
    rmc "s-$v"
    docker run -d --name "s-$v" --network "$NET" "${DEPLOY_ENV[@]}" -v "$DATA:/media:ro" \
      -v "$DATA/$cfg:/etc/telly/telly.config.toml:ro" "$img" >/dev/null
    for _ in $(seq 1 50); do incurl -sf -o /dev/null "http://s-$v:6077/discover.json" 2>/dev/null && break; sleep 0.3; done
    echo "--- $v: Einzelabruf /auto/v10000"
    reset_stats
    if [[ $mode == redirect ]]; then
      incurl -s -o /dev/null -w "ohne -L: http=%{http_code} location=%{redirect_url}\n" "http://s-$v:6077/auto/v10000" | tee "$RESULTS/single-$mode-$v.txt"
      incurl -s -L -o /out/single-$v.ts "http://s-$v:6077/auto/v10000"
      sha=$(sha256sum "$RESULTS/single-$v.ts" | cut -d' ' -f1); echo "mit -L: sha256=$sha"
      [[ $sha == "$SRC_SHA" ]] && pass "$mode/$v: Stream byte-identisch zur Quelle" || fail "$mode/$v: Stream weicht ab"
    else
      incurl -s -D /out/hdr-$v.txt -o /out/single-$v.ts -w "http=%{http_code} content_type=%{content_type} bytes=%{size_download}\n" "http://s-$v:6077/auto/v10000" | tee "$RESULTS/single-$mode-$v.txt"
      echo "ffprobe: $(probe single-$v.ts)" | tee -a "$RESULTS/single-$mode-$v.txt"
    fi
    echo "--- $v: 5 parallele Verbindungen (TELLY_IPTV_STREAMS=4, Config Streams=4)"
    reset_stats
    follow=""; [[ $mode == redirect ]] && follow="-L"
    parallel "s-$v" 5 "$follow" | tee "$RESULTS/par-$mode-$v.txt"
    echo "Stream-Server: $(stats)" | tee -a "$RESULTS/par-$mode-$v.txt"
    echo "TunerCount in discover.json: $(incurl -s http://s-$v:6077/discover.json | python3 -c 'import sys,json;print(json.load(sys.stdin)["TunerCount"])')"
    docker logs "s-$v" 2>&1 | sed -E 's/time="[^"]*" //' | grep -vE 'Offending URI|ffmpeg version|built with|configuration:|lib[a-z]+ +[0-9]|^ +(Stream|Duration|Program|Metadata|service_|Input|Output|encoder)|Press \[q\]|frame=|size=|video:|Stream mapping|->' > "$RESULTS/log-stream-$mode-$v.txt" || true
    rmc "s-$v"
  done
  # Vergleich ref vs new (Statuscodes, Bytes je Verbindung)
  norm() { sed -E 's/redirect=http:\/\/[^ ]*//' "$1" | grep -v 'Stream-Server'; }
  if [[ $mode == redirect ]]; then
    diff "$RESULTS/single-$mode-ref.txt" "$RESULTS/single-$mode-new.txt" && pass "$mode: 301 + Location identisch"  || fail "$mode: Redirect unterschiedlich"
    diff <(cat "$RESULTS/par-$mode-ref.txt") <(cat "$RESULTS/par-$mode-new.txt") && pass "$mode: 5 parallele Verbindungen identisch behandelt" || fail "$mode: parallele Verbindungen unterschiedlich"
  else
    diff <(cut -d' ' -f1-2 "$RESULTS/single-$mode-ref.txt") <(cut -d' ' -f1-2 "$RESULTS/single-$mode-new.txt") && pass "$mode: Status und Content-Type identisch" || fail "$mode: Status/Content-Type unterschiedlich"
    diff <(grep ffprobe "$RESULTS/single-$mode-ref.txt") <(grep ffprobe "$RESULTS/single-$mode-new.txt") && pass "$mode: Remux-Ergebnis gleiche Streams/Frames (ffprobe)" || fail "$mode: ffprobe unterschiedlich"
    diff <(sed -E 's/bytes=[0-9]+//' "$RESULTS/par-$mode-ref.txt") <(sed -E 's/bytes=[0-9]+//' "$RESULTS/par-$mode-new.txt") && pass "$mode: 5 parallele Verbindungen identisch behandelt (Status, Parallelitaet)" || fail "$mode: parallele Verbindungen unterschiedlich"
  fi
done
rm -f "$RESULTS"/*.ts
rmc streamsrv
exit $FAILED
