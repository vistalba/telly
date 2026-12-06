#!/usr/bin/env bash
# 5c + 5f Kubernetes (kind): Original-Deployment, nur image: getauscht; Probes, 5 min Soak, Ressourcen, securityContext, Rollback
source "$(dirname "$0")/lib.sh"
CLUSTER=${CLUSTER:-telly-test}; NS=telly-test; SOAK=${SOAK:-300}; K="kubectl --context kind-$CLUSTER -n $NS"
K8S="$TEST_DIR/k8s"; OUT="$RESULTS/k8s"; mkdir -p "$OUT"
kind get clusters 2>/dev/null | grep -qx "$CLUSTER" || kind create cluster --name "$CLUSTER" --config "$K8S/kind.yaml" --wait 180s
# eigener Import statt "kind load" (Docker 29 exportiert unvollstaendige Multi-Platform-Indizes)
for img in "$REF_IMAGE" "$NEW_IMAGE" python:3.14-alpine3.23 curlimages/curl:latest; do
  docker save --platform linux/amd64 "$img" | docker exec -i "$CLUSTER-control-plane" ctr -n k8s.io images import --platform linux/amd64 --snapshotter overlayfs - >/dev/null 2>&1 || { echo "Import $img fehlgeschlagen"; exit 1; }
done
docker exec "$CLUSTER-control-plane" crictl images | grep -E 'tellytv|python|curl'
kubectl --context kind-$CLUSTER create ns $NS --dry-run=client -o yaml | kubectl --context kind-$CLUSTER apply -f - >/dev/null
"$DATA/gen-ts.sh" >/dev/null
$K create configmap telly-media --from-file="$DATA/list.m3u" --from-file="$DATA/epg.xml" --dry-run=client -o yaml | $K apply --server-side --force-conflicts -f - >/dev/null
$K create secret generic telly-toml --from-file="$DATA/telly.config.toml" --dry-run=client -o yaml | $K apply --server-side --force-conflicts -f - >/dev/null
$K create configmap streamsrv-data --from-file="$DATA/streamserver.py" --from-file="$DATA/test.ts" --dry-run=client -o yaml | $K apply --server-side --force-conflicts -f - >/dev/null
$K apply -f "$K8S/streamsrv.yaml" >/dev/null
SECCTX=$(sed -n '/securityContext:/,$p' "$ROOT_DIR/examples/kubernetes-snippet.yaml")
render() { # render <image> [secctx]
  if [[ "${2:-}" == sec ]]; then sed "s#__IMAGE__#$1#" "$K8S/deployment.yaml" | awk -v s="$SECCTX" '/^#__SECURITYCONTEXT__/{print s; next} {print}'
  else sed "s#__IMAGE__#$1#; /^#__SECURITYCONTEXT__/d" "$K8S/deployment.yaml"; fi; }
pod() { $K get pod -l app=telly --field-selector=status.phase=Running -o jsonpath='{.items[0].metadata.name}'; }
deploy() { # deploy <label> <image> [sec]
  echo; echo "===== $1: $2 ${3:-}"
  render "$2" "${3:-}" > "$OUT/$1.yaml"
  $K apply -f "$OUT/$1.yaml" >/dev/null
  $K rollout status deploy/telly --timeout=180s
  sleep 3
  local p; p=$(pod); echo "Pod: $p Image: $($K get pod "$p" -o jsonpath='{.spec.containers[0].image}')"
}
check() { # check <label> -> Probes gruen, Restarts 0
  local p; p=$(pod)
  local st; st=$($K get pod "$p" -o jsonpath='ready={.status.containerStatuses[0].ready} started={.status.containerStatuses[0].started} restarts={.status.containerStatuses[0].restartCount}')
  local ev; ev=$($K get events --field-selector involvedObject.name="$p",reason=Unhealthy -o jsonpath='{range .items[*]}{.message}{"\n"}{end}')
  local startup live; startup=$(grep -c '^Startup probe failed' <<<"$ev" || true); live=$(grep -cE '^(Liveness|Readiness) probe failed' <<<"$ev" || true)
  echo "$1: $st startup_probe_failures=$startup liveness_readiness_failures=$live"
  # Startup-Probe-Fehlschlaege vor dem Lauschen sind vorgesehen (failureThreshold), nur ausweisen
  [[ "$st" == "ready=true started=true restarts=0" && $live -eq 0 ]] && pass "$1: Startup/Readiness/Liveness gruen, Restarts 0" || fail "$1: $st live/ready-Fehler=$live"
}
resources() { # Kubelet-Summary-API (Quelle von kubectl top) + cgroup-Werte aus dem Container
  local p; p=$(pod)
  kubectl --context kind-$CLUSTER get --raw "/api/v1/nodes/$CLUSTER-control-plane/proxy/stats/summary" | python3 -c '
import sys,json
d=json.load(sys.stdin)
for pd in d["pods"]:
  if pd["podRef"]["name"]==sys.argv[1]:
    c=pd["containers"][0]
    print("kubelet stats: cpu=%.2fm workingSet=%.1fMi rss=%.1fMi" % (c["cpu"]["usageNanoCores"]/1e6, c["memory"]["workingSetBytes"]/2**20, c["memory"].get("rssBytes",0)/2**20))' "$p"
  $K exec "$p" -- sh -c 'cd /sys/fs/cgroup; m=memory; c=cpu,cpuacct; [ -d cpu ] && c=cpu
    echo "cgroup: mem_limit=$(( $(cat $m/memory.limit_in_bytes)/1048576 ))Mi mem_usage=$(( $(cat $m/memory.usage_in_bytes)/1048576 ))Mi mem_peak=$(( $(cat $m/memory.max_usage_in_bytes)/1048576 ))Mi oom_kills=$(grep -c . $m/memory.oom_control >/dev/null; awk "/oom_kill /{print \$2}" $m/memory.oom_control) cpu_quota_us=$(cat $c/cpu.cfs_quota_us) cpu_period_us=$(cat $c/cpu.cfs_period_us) $(tr "\n" " " < $c/cpu.stat)"'
}
load() { # Last: HTTP-Abfragen + 4 parallele Streams (Redirect gefolgt) ueber die Service-IP
  $K delete pod loadgen --ignore-not-found >/dev/null
  $K run loadgen --image=curlimages/curl:latest --image-pull-policy=IfNotPresent --restart=Never --command -- sh -c "
    end=\$((\$(date +%s)+$1)); n=0; e=0
    while [ \$(date +%s) -lt \$end ]; do
      for u in lineup.json discover.json lineup_status.json epg.xml device.xml; do curl -sf -o /dev/null http://telly:6077/\$u && n=\$((n+1)) || e=\$((e+1)); done
      for i in 1 2 3 4; do curl -sfL -o /dev/null http://telly:6077/auto/v1000\$i & done; wait
      sleep 1
    done; echo requests_ok=\$n errors=\$e" >/dev/null
}
play() { # Abspielbarkeit wie Plex: /auto/v10000 -> Redirect -> TS, Groesse + Hash
  $K delete pod player --ignore-not-found >/dev/null
  $K run player --image=curlimages/curl:latest --image-pull-policy=IfNotPresent --restart=Never --command -- sh -c 'curl -sL -o /tmp/s.ts -w "http=%{http_code} bytes=%{size_download} redirects=%{num_redirects}\n" http://telly:6077/auto/v10000; sha256sum /tmp/s.ts | cut -c1-64' >/dev/null
  $K wait --for=jsonpath='{.status.phase}'=Succeeded pod/player --timeout=60s >/dev/null; $K logs player; $K delete pod player >/dev/null
}

deploy "01-original-ref" "$REF_IMAGE"; check "01-original-ref"
deploy "02-new" "$NEW_IMAGE"
echo "--- Manifest-Diff Original -> Neu (nur image: darf abweichen):"
diff "$OUT/01-original-ref.yaml" "$OUT/02-new.yaml" | tee "$OUT/manifest-diff.txt" || true
[[ $(grep -c '^[<>]' "$OUT/manifest-diff.txt") -eq 2 && $(grep -c '^[<>].*image:' "$OUT/manifest-diff.txt") -eq 2 ]] && pass "Manifest unterscheidet sich nur in image:" || fail "Manifest-Diff mehr als image:"
echo "--- Abspielen im Cluster (Plex-Pfad /auto/v10000):"; play | tee "$OUT/play-new.txt"
grep -q "http=200 bytes=616828 redirects=1" "$OUT/play-new.txt" && grep -q "$(sha256sum "$DATA/test.ts" | cut -c1-64)" "$OUT/play-new.txt" && pass "Stream im Cluster abspielbar, byte-identisch" || fail "Stream im Cluster"
echo "--- Soak ${SOAK}s mit Last"; load "$SOAK"
for t in $(seq 60 60 "$SOAK"); do sleep 60; echo "t=${t}s $($K get pod "$(pod)" -o jsonpath='restarts={.status.containerStatuses[0].restartCount} ready={.status.containerStatuses[0].ready}')"; resources | sed 's/^/    /'; done
$K wait --for=jsonpath='{.status.phase}'=Succeeded pod/loadgen --timeout=120s >/dev/null; echo "Lastgenerator: $($K logs loadgen)"
check "02-new nach ${SOAK}s"
resources | tee "$OUT/resources-new.txt"
peak=$(grep -o 'mem_peak=[0-9]*' "$OUT/resources-new.txt" | cut -d= -f2); oom=$(grep -o 'oom_kills=[0-9]*' "$OUT/resources-new.txt" | cut -d= -f2)
[[ $peak -lt 64 && ${oom:-0} -eq 0 ]] && pass "Speicher-Peak ${peak}Mi < 64Mi Limit, keine OOM-Kills" || fail "Speicher: peak=$peak oom=$oom"
echo "--- Vergleich: Referenz-Image unter gleicher Last (60s)"
deploy "01b-ref-load" "$REF_IMAGE"; load 60; sleep 62; resources | tee "$OUT/resources-ref.txt"; $K delete pod loadgen --ignore-not-found >/dev/null

deploy "03-new-securitycontext" "$NEW_IMAGE" sec; sleep 60; check "03-new-securitycontext"; play | tee "$OUT/play-sec.txt"
$K exec "$(pod)" -- sh -c 'id; touch /x 2>&1 || true'
deploy "04-rollback-ref" "$REF_IMAGE"; sleep 60; check "04-rollback-ref (Original-Manifest)"
deploy "05-rollback-ref-securitycontext" "$REF_IMAGE" sec; sleep 60; check "05-rollback-ref mit securityContext"
deploy "06-forward-new" "$NEW_IMAGE"; sleep 30; check "06-erneut neues Image"
exit $FAILED
