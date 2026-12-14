# make test     image from ../.last-image (./build.sh), results in results/
# make quick    without Kubernetes soak
# make perf     load test reference vs. new
# Optional: EXTRA_CA=<bundle> behind a TLS-inspecting proxy, SOAK=<sec> (default 300)
SHELL := /bin/bash
ROOT := $(abspath ..)
NEW_IMAGE ?= $(shell cat $(ROOT)/.last-image 2>/dev/null)
RESULTS ?= $(CURDIR)/results
export NEW_IMAGE RESULTS EXTRA_CA SOAK
QUICK := 02-env-mapping 10-differential 15-settings 20-stream 30-security 40-timezone 60-plex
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
