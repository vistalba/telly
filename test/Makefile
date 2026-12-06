# make test              Go-Image (.last-image), Ergebnisse in results/go
# make test IMPL=rust    Rust-Image (.last-image-rust), Ergebnisse in results/rust
# make quick             ohne Kubernetes-Soak
# Optional: EXTRA_CA=<bundle> bei TLS-inspizierendem Proxy, SOAK=<sek> (Default 300)
IMPL ?= go
SHELL := /bin/bash
ROOT := $(abspath ..)
ifeq ($(IMPL),rust)
NEW_IMAGE ?= $(shell cat $(ROOT)/.last-image-rust 2>/dev/null)
else
NEW_IMAGE ?= $(shell cat $(ROOT)/.last-image 2>/dev/null)
endif
RESULTS ?= $(CURDIR)/results/$(IMPL)
export IMPL NEW_IMAGE RESULTS EXTRA_CA SOAK
QUICK := 02-env-mapping 10-differential 20-stream 30-security 40-timezone 60-plex
ALL := $(QUICK) 50-k8s

.PHONY: test quick $(ALL)
test: $(ALL)
quick: $(QUICK)
$(ALL):
	@mkdir -p $(RESULTS)
	@echo "== $@ ($(IMPL): $(NEW_IMAGE))"
	@set -o pipefail; bash $@.sh 2>&1 | tee $(RESULTS)/$@.txt
