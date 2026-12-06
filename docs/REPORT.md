# Report: telly 2.1.0 (Rust)

Measured images: `localhost/telly:2.1.0` (full, default) and `localhost/telly:2.1.0-slim`, built from branch `dev`
with `./build.sh`. Reference: `docker.io/simonfr/tellytv@sha256:f94143a7...21ce6` (`:latest`, 2022-01-17).
Tests: `cd test && make test` (load test: `make perf`). Raw output: `test/results/*.txt`.

## Result
**Drop-in: yes.** Deployment unchanged, only `image:` replaced.
The deployment ENVs take effect (no effect in the reference), see ADR-3. With config file and ENVs every Plex
response has the same status, headers and body as the reference; since 2.1.0 (hyper, ADR-11) header order and
framing may differ. Changes against the reference beyond ADR-3 only affect logs
(`--log.requests`) and setups with Schedules Direct credentials or HTTPS sources (ADR-9).

## Evidence
| Test | Result | File |
|---|---|---|
| ENVs without config (A) | Rust: SwisscomTV, 4 tuners, ID 12345678, 6 channels from the M3U, bind 0.0.0.0:6077. Reference: ignored, 0 channels | 02-env-mapping.txt |
| ENVs = viper notation of the reference (B) | same effect | 02-env-mapping.txt |
| Opt-out `TELLY_ENV_COMPAT=false` (C) | identical to the reference | 02-env-mapping.txt |
| K8s: `telly` = service name, not pod IP (D) | starts, 200 via pod IP | 02-env-mapping.txt |
| Config with the same M3U + `TELLY_IPTV_PLAYLIST` (E) | 6 channels, no duplicates | 02-env-mapping.txt |
| Differential, base data | 24/24 endpoints identical (status, headers, body; framing compared semantically, ADR-11), logs identical | 10-differential.txt |
| Differential, full data + edge cases | 85/85 identical, logs identical | 10-differential.txt |
| Debug logs | identical except the "Build context" line (compiler version) and the removed `regex-inclusive` key | 10-differential.txt |
| Keys removed in 2.1.0 (`Favorites`, `FavoriteTag`, `CacheFiles`, `VideoOnDemand`) | ignored, same result; `/debug.json` identical without these keys (IDENT~) | 15-settings.txt, 10-differential.txt |
| Every setting (25 config variants: Discovery, IPTV, Filter, Log, Web, Misc, every `[[Source]]` key, remote and gzip sources) | identical: all endpoints, redirect of every channel, start-up log | 15-settings.txt |
| Settings as environment variables (9 variants) | same effect as the config value in the reference | 15-settings.txt |
| Settings fixed in 2.0.1 (`Udpxy`, `SortKey`, `SortReverse`, missing `SortKey`, unresolvable `Base-Address`) | expected result: udpxy redirect for multicast, numbering in sort order, warnings instead of a stop | 15-settings.txt |
| Start-up errors | 9/9 same message, exit 2 | 10-differential.txt |
| `--help`, `--version` | identical (except the Go version line) | 10-differential.txt |
| `--log.requests` | new: request lines logged; reference: none (fix, ADR-9) | 10-differential.txt |
| Stream redirect (Plex path `/auto/vN`) | byte-identical to the source, 301 + Location identical, 5th connection handled identically | 20-stream.txt |
| Stream ffmpeg | status/Content-Type identical, ffprobe same streams/frames, 5 parallel identical | 20-stream.txt |
| trivy HIGH/CRITICAL | reference 121/17, full **0/0**, slim **0/0** | trivy-summary.txt |
| cargo deny (advisories incl. unmaintained/yanked, licenses, bans, sources) | ok | cargo-deny.txt |
| unsafe | `#![forbid(unsafe_code)]` | 30-security.txt |
| non-root / read-only / cap-drop ALL | UID 65532, lineup, rescan and ffmpeg stream ok | 30-security.txt |
| Time zone | logs in Europe/Zurich (+01:00), EPG unchanged | 40-timezone.txt |
| Plex wire level | see below, 6/6 | 60-plex.txt |
| HTTP server hyper (2.1.0) | Plex API 62+62 and stream semantically identical; 38 protocol edge cases: same status or listed in `KNOWN` (8, ADR-11) | 60-plex.txt |
| K8s (kind) original manifest, only image changed | probes green, 300 s soak under load, memory peak 5 MiB, restarts 0 | 50-k8s.txt |
| K8s securityContext, rollback to reference and forward | green | 50-k8s.txt |
| Slim variant | no ffmpeg, UID 65532, read-only, 6 channels, `/auto/v10000` 301 | CI job drop-in (smoke test) |
| Unit tests | 39 passed (incl. Schedules Direct against a mock server) | `cargo test` |
| fmt, clippy `-D warnings` (rustc 1.100.1), build with MSRV 1.88 | clean | `rust.yml` |

## Resources (K8s, same load, limits 50m/64Mi)
| Image | CPU | Working set | Peak |
|---|---|---|---|
| Reference | about 3 mCPU | 6 to 7 MiB | 7 MiB |
| Rust 2.0.0 | 1.5 to 1.8 mCPU | 2 to 4 MiB | 5 MiB |
| Rust 2.1.0 (hyper) | not measured | 4 MiB (300 s soak) | 5 MiB |

Image size (uncompressed): reference 135 MB, full 222 MB (mostly ffmpeg), slim 26 MB.

## Plex
Test `60-plex`: requests as sent by Plex Media Server 1.43.6 (libcurl, paths from the Plex binary), raw TCP responses
compared, only `Date` masked. Since 2.1.0 compared semantically: status line, header set, body (ADR-11). Both images with config file **and** the 6 deployment ENVs.
- Plex API (`/discover.json`, `/lineup_status.json`, `/lineup.json`, `/device.xml`, `/auto/vN`, ...) in redirect and ffmpeg mode: identical status, headers and body.
- HTTP edge cases (keep-alive, HEAD, HTTP/1.0, error responses): same status codes; 8 hyper parser differences for requests Plex does not send (`KNOWN`).
- ffmpeg stream: headers identical, payload byte-identical.
- `/epg.xml`: byte-identical to the most frequent reference variant (reference order random per start).
- SSDP (M-SEARCH response, NOTIFY): byte-identical.
- A stream from the M3U is played in the cluster and arrives byte-identical (`50-k8s`).
- Real Plex server end to end: confirmed by the operator in their cluster with 1.1.0.8-rust r6; not repeated for 2.0.0 and 2.1.0 (hyper): **unverified** until `v2.1.0-rc1` is tested.
- Schedules Direct against the real service: **unverified** (no account).

## Differences
See `DECISIONS.md` ADR-7. None affects Plex, probes or the deployment.

## CI and release
See `README.md` (Development) and ADR-6/ADR-10. Releases: tag `v<version>` on `main`.
Before 2.0.0 (branch `rust-port`, frozen): releases `rust-v1.1.0-8-r5` and `rust-v1.1.0-8-r6`.
