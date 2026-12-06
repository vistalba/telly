#!/usr/bin/env bash
# Generates a synthetic 10 s MPEG-TS test stream (test pattern + sine tone), no real content.
set -euo pipefail
cd "$(dirname "$0")"
[[ -s test.ts ]] && exit 0
docker run --rm --entrypoint ffmpeg -v "$PWD:/out" docker.io/simonfr/tellytv:latest \
  -hide_banner -loglevel error -f lavfi -i testsrc=duration=10:size=320x240:rate=25 \
  -f lavfi -i sine=frequency=1000:duration=10 -c:v mpeg2video -b:v 400k -c:a mp2 -b:a 64k \
  -fflags +bitexact -flags +bitexact -f mpegts /out/test.ts
ls -l test.ts
