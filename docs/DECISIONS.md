# Decisions (ADR), Rust port

Source: tellytv/telly 1.1.0.8 (commit 6208fd1), behaviour measured against the reference image
`docker.io/simonfr/tellytv:latest` (digest pinned in `test/lib.sh`).
Yardstick: differential tests against the reference image (`test/10-differential.sh`), not the Go source alone.

## ADR-1 One crate, no FFI
Complete rewrite as one binary (crate at the repository root). No cgo or Go bridge, no Go code.
The earlier Go drop-in (patched original) remains in the Git history (commit 7d64a82).
Reason: the Go dependencies (gin, viper, logrus, packr) are unmaintained; FFI would keep them.

## ADR-2 Byte-exact compatibility instead of "idiomatic"
Everything Plex, probes or log parsers see is rebuilt:
routing incl. trailing-slash redirects (gin), CORS behaviour, 404 text, header order, chunked from 2048 bytes,
XML indentation (encoding/xml), JSON field order, FileServer semantics (/manage), log format (logrus), flags (pflag),
config (viper/mapstructure incl. weak decode), start-up error messages, exit codes.
Evidence: 24/24 base cases and 85/85 full-data cases identical, 9/9 start-up errors identical.
Since 2.1.0 the HTTP framing (header order and case, chunked from 2048 bytes, protocol error texts) is left to hyper (ADR-11).

## ADR-3 Deployment ENVs take effect (default), opt-out available
In the reference image the 6 deployment ENVs have no effect (viper without key replacer; only `TELLY_IPTV.PLAYLIST` etc. would be read).
Rust applies them by default: `TELLY_IPTV_PLAYLIST`, `TELLY_IPTV_STREAMS`, `TELLY_WEB_LISTEN_ADDRESS`, `TELLY_WEB_BASE_ADDRESS`,
`TELLY_DISCOVERY_FRIENDLYNAME`, `TELLY_DISCOVERY_DEVICEID` and every other `TELLY_<SECTION>_<KEY>`. The dot notation still works.
Priority as in viper: flag > ENV > config file > default.
- `TELLY_WEB_LISTEN_ADDRESS=<hostname>:<port>` (deployment: `telly:6077`): in Kubernetes `telly` is the service name and does
  not resolve to the pod IP. Rust therefore binds to all interfaces on the given port (log line). IP literals are used as given.
- `TELLY_IPTV_PLAYLIST` pointing to the same file as a `[[Source]]` of the config: no additional legacy provider (otherwise Plex
  sees duplicate channels). A different file is loaded as an additional source, as in viper.
- `TELLY_ENV_COMPAT=false` restores the reference behaviour (ENVs ignored).
Evidence: `test/02-env-mapping.sh` (A to E).

## ADR-4 Runtime
- HTTP: hyper 1 (HTTP/1 server, `server.rs`) since 2.1.0, see ADR-11. Up to 2.0.x an own rebuild of Go 1.17 `net/http`.
- Stream: gin `c.Stream` + `io.Copy` (32 KB reads), each read is one body frame.
- Upstream requests (playlist, EPG, Schedules Direct): reqwest blocking with rustls (ring provider, installed once at first use),
  user agent `Go-http-client/1.1`.
- ffmpeg mode: `ffmpeg -i <uri> -codec copy -f mpegts pipe:1`, the process ends when the client disconnects.
- SSDP: as go-ssdp (group 239.255.255.250:1900, alive every 15 s). Socket on 0.0.0.0:1900 like Go `listenDatagram` for a multicast address.
- Time: jiff (TZ variable and /usr/share/zoneinfo). chrono replaced because of RUSTSEC-2026-0543 (unmaintained).

## ADR-5 Security
`#![forbid(unsafe_code)]`, clippy `all = deny`, `cargo deny` (advisories incl. unmaintained and yanked, licenses, bans,
sources; `deny.toml`) in tests and CI, static musl binary, runtime UID 65532, runs with `--read-only --cap-drop ALL`.
Published images carry SBOM and provenance attestations (BuildKit), a GitHub artifact attestation and a trivy scan
(code scanning).

## ADR-6 Dependabot, CI, release
As in the repository udpxy-source-code: Dependabot daily 05:00 Europe/Zurich (cargo, github-actions, docker), grouped,
patch/minor auto-merged after green CI (`dependabot-auto-merge.yml`, optional secret `AUTOMERGE_TOKEN`).
FROM lines literal with tag and digest. CI: `rust.yml` (fmt, clippy, tests with the toolchain from `rust-toolchain.toml`,
MSRV 1.88, cargo deny), `docker.yml` (differential tests against the reference image on every push and pull request;
native amd64/arm64 builds per variant pushed by digest, tags from `docker/metadata-action`; weekly rebuild of `:latest`;
on `v*` tags versions and a GitHub release), `reference.yml` (mirror of the reference image, see ADR-10).
Branches: `main` (release), `dev` (development), `rust-port` (frozen initial port).

## ADR-7 Deliberate differences to the reference image
| Area | Reference | Rust | Effect |
|---|---|---|---|
| `/metrics` | includes `go_*` (Go runtime) | without `go_*`, otherwise same names incl. `process_*` | monitoring only, Plex unaffected |
| `--version`, debug log "Build context" | `go1.17.6` | `rustc<version>` | text only |
| Schedules Direct | panics or drops data on errors (ADR-9) | fixed (ADR-9) | only with Schedules Direct credentials |
| `--log.requests` | no effect (ADR-9) | logs requests | logs only, off by default |
| `Udpxy`, `SortKey` | no effect / stops telly (ADR-9) | work as documented | only when set |
| Unresolvable `Base-Address` host | stops telly (ADR-9) | warning, starts | only with such a host name |
| `Favorites`, `FavoriteTag`, `CacheFiles`, `VideoOnDemand`, `--filter.regex-inclusive` | accepted, no effect | removed (ADR-9); keys ignored, the flag stops telly | `/debug.json` without these keys |
| Panics | Go stack trace | message without stack trace | logs only |
| EPG order | random per process start (Go map, measured: 3 variants in 8 starts) | always the most frequent reference variant, byte-identical | test: output must equal one reference variant |
| Chunk boundaries in the ffmpeg stream | depend on the pipe fill level, differ from request to request | same mechanism (32 KB reads, 2048 bufio) | headers and payload byte-identical |
| EPG serialisation | per request | once per scan | same content |
| Network error texts | Go net texts | approximated | logs only |
| Deployment ENVs | no effect | applied (ADR-3) | intended: M3U and tuner count from the deployment |

## ADR-8 Skill tools
`rust-anything` (`app record`/`replay`, `obligations --check`) is not available in this environment: **unverified**.
Replacement: differential tests against the running reference image (record/replay over HTTP, 85 cases + logs + start-up errors).

## ADR-9 Fixes of original bugs (2.0.0)
- **Schedules Direct** (`src/sd.rs`): port of the parts of `go.schedulesdirect` telly used (API 20141201: `POST /token` with
  the SHA-1 hex of the password, `/programs` in chunks of 5000, `/metadata/programs` in chunks of 500 with the 10-character
  program ID prefix, header `token`). Fixes: a failed login or request logs an error and the XMLTV data is used as is
  (original: panic at start-up or dropped source); programmes the service does not know or with an invalid `dd_progid` are kept
  (original: dropped); titles, keywords and descriptions merged without duplicates; ratings in stable order; absolute artwork
  URLs kept. Evidence: unit tests against a local mock server (`lineup::tests::schedules_direct_augmentation`, `sd::tests`).
  Against the real service: **unverified** (no account).
- **`--log.requests`**: telly 1.1.0.8 read the key `log.logrequests`, which no flag, ENV or config key sets. Now `log.requests`
  (`--log.requests`, `TELLY_LOG_REQUESTS`, `[Log] Requests`) and `log.logrequests` both enable the gin-style request log.
  Evidence: `test/10-differential.sh` ("--log.requests logs requests").
- **HTTPS sources**: reqwest is built with `rustls-no-provider`; without an installed crypto provider every HTTPS playlist,
  guide or Schedules Direct request panicked. The ring provider is now installed once (`lineup::init_tls`).
  Evidence: `lineup::tests::playlist_over_http` and the Schedules Direct tests use the same client set-up.

- **`Udpxy`** (2.0.1): the original rewrote multicast URLs into `ProviderChannel.StreamURL` but the
  stream handler used `Track.URI`, so the setting had no effect. The handler now uses the stream URL
  (redirect and ffmpeg). Format kept: `http://<udpxy>/udp/<group>:<port>/`; udpxy accepts the
  trailing slash (`rparse.c`: `atoi` stops at `/`). Evidence: `settings:source-udpxy`.
- **`SortKey`** (2.0.1): the original stopped telly when the tag existed (inverted check) and sorted
  by empty strings otherwise. Now a stable sort by the tag value, ascending, `SortReverse`
  descending (the upstream README: "sort alphabetically"); a tag no track has logs a warning.
  Evidence: `settings:source-sort-key*`.
- **`Base-Address`** (2.0.1): a host name that did not resolve stopped telly at start-up; the resolved
  address is only used for plausibility checks (0.0.0.0, localhost). Now a warning; Plex resolves the
  name itself. Syntax errors (invalid port) still stop, identical to the reference.
  Evidence: `settings:web-base-address-unresolvable`, `10-differential` (start-up errors).
- Kept as in 1.1.0.8: `Filter` matching a missing tag as empty string.
- Removed in 2.1.0: `Favorites`, `FavoriteTag`, `CacheFiles`, `VideoOnDemand` (no effect in 1.1.0.8, no defined
  behaviour). Unknown keys are ignored, so old config files start unchanged; only the debug dump of the source
  configuration changes (`/debug.json`, not used by Plex). The deprecated flag `--filter.regex-inclusive` (no effect)
  is removed: passing it stops telly with `unknown flag` (exit 2).
  Evidence: `settings:source-removed-keys`.

## ADR-10 Versioning and reference image
- Own Semantic Versioning from 2.0.0 (1.x would be confused with telly 1.1.0.8). `--version` stays empty as in the reference
  image (built without version ldflags), so the CLI output remains identical. Changes: `CHANGELOG.md`.
- The reference image is pinned by digest in `test/lib.sh`. `reference.yml` copies it with the same digest to
  `ghcr.io/<owner>/telly-reference`; the drop-in job uses the mirror when it can pull it, else Docker Hub.
- Image variants: `full` (default, with ffmpeg) and `slim` (`-slim` tags, without ffmpeg, redirect mode only).

## ADR-11 HTTP server: hyper instead of an own net/http rebuild (2.1.0)
- Up to 2.0.x `gohttp.rs` (about 1100 lines) rebuilt Go 1.17 `net/http` byte for byte. It had to be maintained here, including
  every security fix in request parsing. Since 2.1.0 hyper 1 serves HTTP/1 (`server.rs`, about 300 lines): connections,
  keep-alive, pipelining, parsing, framing. Routing, gin behaviour, handlers and bodies are unchanged (`web.rs`). hyper was
  already in the dependency tree (reqwest), so Dependabot and cargo deny cover it.
- Kept from Go on top of hyper: `400 Bad Request: missing required Host header` / `malformed Host header`, two `Host` headers,
  `417` for an unknown `Expect`, 1 MiB + 4 KiB request head, `Content-Type` sniffing fallback, headers sorted by name, `Host`
  removed from the header map, title-case header names.
- Differences (Plex unaffected): header order and case on the wire, `Content-Length` instead of chunked for bodies over 2048 bytes,
  error texts of malformed requests, and the parser cases in `test/plexwire.py` `KNOWN` (HTTP/2.0 and unknown transfer codings 400
  instead of 505/501, HTTP/1.2 and obsolete line folding rejected, a leading empty line and a `#fragment` accepted, HTTP/1.0
  keep-alive confirmed with a header).
- Tests compare semantically since 2.1.0: status line, header set without `Date` and framing (a reference `Content-Length` must have
  the same value), body byte for byte (`difftool.py` IDENTf, `plexwire.py` SAME/ERRTXT/KNOWN).
- Real Plex end to end with 2.1.0: **unverified** until the operator tests `v2.1.0-rc1` in the cluster.
