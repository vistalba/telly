#!/usr/bin/env bash
# Performance: Plex endpoints under load, reference vs. new; with the Kubernetes limits (50m CPU, 64Mi) and without
source "$(dirname "$0")/lib.sh"
net_up
HEY=${HEY_IMAGE:-williamyeh/hey:latest}
N=${PERF_N:-5000}; C=${PERF_C:-20}
run() { # run <label> <container> <path>
  docker run --rm --network "$NET" "$HEY" -n "$N" -c "$C" "http://$2:6077$3" 2>&1 \
    | awk -v l="$1 $3" '/Requests\/sec/{rps=$2} /Average:/{avg=$2} /99% in/{p99=$3} /\[200\]/{ok=$2}
        END{printf "%-28s req/s=%8.1f  avg=%6.4fs  p99=%6.4fs  200=%s\n", l, rps, avg, p99, ok}'
}
for limits in k8s none; do
  echo "===== Limits: $limits (n=$N, c=$C)"
  extra=(); [[ $limits == k8s ]] && extra=(--cpus 0.05 --memory 64m)
  for v in ref new; do
    img=$REF_IMAGE; [[ $v == new ]] && img=$NEW_IMAGE
    rmc perf-$v
    docker run -d --name perf-$v --network "$NET" "${extra[@]}" "${DEPLOY_ENV[@]}" -v "$DATA:/media:ro" \
      -v "$DATA/telly.config.perf.toml:/etc/telly/telly.config.toml:ro" "$img" >/dev/null
    for _ in $(seq 1 100); do docker run --rm --network "$NET" curlimages/curl:latest -sf -o /dev/null "http://perf-$v:6077/discover.json" 2>/dev/null && break; sleep 0.5; done
    for p in /discover.json /lineup.json /lineup_status.json; do run "$v" perf-$v "$p"; done | tee -a "$RESULTS/perf-$limits.txt"
    echo "$v: memory after load: $(docker stats --no-stream --format '{{.MemUsage}}' perf-$v)" | tee -a "$RESULTS/perf-$limits.txt"
    rmc perf-$v
  done
done
exit $FAILED
