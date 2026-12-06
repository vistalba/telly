# make test     Image aus ../.last-image (./build.sh), Ergebnisse in results/
# make quick    ohne Kubernetes-Soak
# make perf     Lasttest Referenz vs. neu
# Optional: EXTRA_CA=<bundle> bei TLS-inspizierendem Proxy, SOAK=<sek> (Default 300)
SHELL := /bin/bash
ROOT := $(abspath ..)
NEW_IMAGE ?= $(shell cat $(ROOT)/.last-image 2>/dev/null)
RESULTS ?= $(CURDIR)/results
export NEW_IMAGE RESULTS EXTRA_CA SOAK
QUICK := 02-env-mapping 10-differential 20-stream 30-security 40-timezone 60-plex
ALL := $(QUICK) 50-k8s
PERF := 70-perf

.PHONY: test quick perf $(ALL) $(PERF)
test: $(ALL)
quick: $(QUICK)
perf: $(PERF)
$(ALL) $(PERF):
	@mkdir -p $(RESULTS)
	@echo "== $@ ($(NEW_IMAGE))"
	@set -o pipefail; bash $@.sh 2>&1 | tee $(RESULTS)/$@.txt
