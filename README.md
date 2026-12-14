# telly (Rust)

**telly** is an IPTV proxy for **Plex Live TV**: it reads M3U playlists and XMLTV guides and
presents them to Plex as an HDHomeRun network tuner. This is a rewrite in pure Rust of
[tellytv/telly](https://github.com/tellytv/telly) 1.1.0.8 and a drop-in replacement for the
image `docker.io/simonfr/tellytv:latest`.

Rust port by **vistalba**, based on telly by Tom Bowditch. MIT License (see [License](#license)).

* Plex sees the same device: every response Plex requests (`discover.json`, `lineup.json`,
  `lineup_status.json`, `device.xml`, `epg.xml`, streams, SSDP) has the same status, headers and
  content as the reference image, tested on TCP level with Plex's own request patterns. Since 2.1.0
  the HTTP layer is [hyper](https://hyper.rs); header order and framing may differ ([ADR-11](docs/DECISIONS.md)).
* The existing deployment environment variables (`TELLY_IPTV_PLAYLIST`, `TELLY_IPTV_STREAMS`, ...)
  **work**. In the reference image they were silently ignored.
* Pure Rust (no Go, no C code; musl libc linked statically), `#![forbid(unsafe_code)]`, non-root,
  runs with a read-only root filesystem. 0 HIGH/CRITICAL findings (trivy) versus 138 in the
  reference image.
* About 2 MiB memory and 1.5 mCPU at idle with a few clients (reference: 6 to 7 MiB, 3 mCPU).
* Fixes bugs of telly 1.1.0.8: Schedules Direct, `--log.requests`, HTTPS sources (see [CHANGELOG](CHANGELOG.md)).

| Image | Source | Content |
|---|---|---|
| `ghcr.io/vistalba/telly:latest` | branch `main` | current state, rebuilt weekly |
| `ghcr.io/vistalba/telly:2`, `:2.0`, `:2.0.0` | tag `v2.0.0` | releases ([Semantic Versioning](https://semver.org/)) |
| `...:latest-slim`, `...:2.0.0-slim` | as above | without ffmpeg (redirect mode only) |
| `ghcr.io/vistalba/telly:1.1.0.8-rust1.1.0-8-rustc1.100.1-alpine3.25.0-r6` | branch `rust-port` | frozen initial port |

Platforms: `linux/amd64`, `linux/arm64`. Every image has an SBOM and provenance attestations
([SECURITY.md](SECURITY.md)). The branch `dev` holds work in progress.

## Quick start

### Kubernetes

Change only the image of the existing deployment:

```yaml
containers:
  - name: telly
    image: ghcr.io/vistalba/telly:latest   # was: docker.io/simonfr/tellytv:latest
```

Ports, mounts (`/media`, `/etc/telly`), environment variables, probes and resource limits stay
unchanged; a full example is in [`examples/kubernetes.yaml`](examples/kubernetes.yaml).
Optional hardening (tested): [`examples/kubernetes-snippet.yaml`](examples/kubernetes-snippet.yaml).
Rollback: `kubectl rollout undo deployment/telly`.

### Docker

```yaml
services:
  telly:
    image: ghcr.io/vistalba/telly:latest
    restart: unless-stopped
    ports: ["6077:6077"]
    volumes:
      - ./media:/media:ro                   # playlist and guide
      - ./telly.config.toml:/etc/telly/telly.config.toml:ro
    environment:
      TZ: Europe/Zurich
```

Then add the tuner in Plex: *Settings → Live TV & DVR → Set up Plex DVR*. If it is not found
automatically, enter `<host>:6077`. As guide, choose XMLTV with `http://<host>:6077/epg.xml`.

## Configuration

Sources of configuration, highest priority first: command-line flag, environment variable,
config file, default.

### Config file

Searched as `telly.config.toml` (or `.json`) in `/etc/telly/`, `$HOME/.telly/` and the working
directory, in this order, or given with `-c <file>`. YAML, HCL and properties files are not supported.
With `-c`, environment variables are not read (as in telly 1.1.0.8). Example: [`examples/telly.config.toml`](examples/telly.config.toml).

```toml
[Discovery]
  Device-ID = "12345678"              # HDHomeRun device ID shown in Plex
  Device-Friendly-Name = "telly"
  SSDP = true                         # announce the tuner on the LAN (UDP 1900)

[IPTV]
  Streams = 4                         # tuner count = parallel streams Plex may open
  Starting-Channel = 10000            # first number for channels without one
  XMLTV-Channels = true               # use channel numbers from tvg-chno / the guide
  FFMpeg = false                      # true: remux through ffmpeg instead of redirecting Plex

[Web]
  Listen-Address = "0.0.0.0:6077"
  Base-Address = "192.0.2.10:6077"    # address Plex uses to reach telly (BaseURL, stream URLs)

[Log]
  Level = "info"                      # debug, info, warn, error, fatal
  Requests = false                    # true: log every HTTP request

# [SchedulesDirect]                   # optional: enrich the guide (programmes with dd_progid)
#   Username = "user"
#   Password = "secret"

[[Source]]                            # one block per playlist
  Name = "provider"
  Provider = "Custom"
  M3U = "/media/list.m3u"             # file path or http(s) URL
  EPG = "/media/epg.xml"              # optional XMLTV guide, file path or URL
  # Filter = "Sport|News"             # regex; with FilterRaw = true on the whole #EXTINF line,
  # FilterKey = "group-title"         #   otherwise on the value of FilterKey
  # IncludeOnly = ["CH"]              # tracks with IncludeOnlyTag: keep only listed values
  # IncludeOnlyTag = "group-title"
  # Udpxy = "udpxy:4022"              # stream udp:// multicast URLs through http://<udpxy>/udp/<group>:<port>/
```

Further `[[Source]]` keys: `NameKey`, `LogoKey`, `ChannelNumberKey`, `EPGMatchKey` (M3U tag to use
instead of the track name, `tvg-logo`, `tvg-chno`, `tvg-id`). Only the `Custom` provider exists (as in
telly 1.1.0.8, other names behave like `Custom`). More than 420 channels make Plex hang: filter them.

**Every setting** (defaults, effect, original bugs that were kept, which test compares it against
the reference image): [`docs/CONFIGURATION.md`](docs/CONFIGURATION.md). It does not depend on the
upstream documentation.

### Environment variables

Every config key can be set as `TELLY_<SECTION>_<KEY>` (dots and dashes become underscores):

| Variable | Config key | Example |
|---|---|---|
| `TELLY_IPTV_PLAYLIST` | `iptv.playlist` | `/media/list.m3u`: playlist without a config file |
| `TELLY_IPTV_STREAMS` | `iptv.streams` | `4` |
| `TELLY_IPTV_FFMPEG` | `iptv.ffmpeg` | `true` |
| `TELLY_WEB_LISTEN_ADDRESS` | `web.listen-address` | `0.0.0.0:6077` |
| `TELLY_WEB_BASE_ADDRESS` | `web.base-address` | `192.0.2.10:6077` |
| `TELLY_DISCOVERY_FRIENDLYNAME` | `discovery.device-friendly-name` | `SwisscomTV` |
| `TELLY_DISCOVERY_DEVICEID` | `discovery.device-id` | `12345678` |
| `TELLY_LOG_LEVEL` | `log.level` | `debug` |
| `TELLY_LOG_REQUESTS` | `log.requests` | `true` |
| `TZ` | | `Europe/Zurich` (log time stamps) |
| `TELLY_ENV_COMPAT` | | `false`: ignore the underscore variables, exactly like the reference image |

* `TELLY_WEB_LISTEN_ADDRESS` with a host name (e.g. `telly:6077`, a Kubernetes service name)
  listens on all interfaces on that port. IP addresses are used as given.
* `TELLY_IPTV_PLAYLIST` that points to a file already configured as `[[Source]]` is not loaded
  a second time. A different file is added as an extra source.
* The original dot notation (`TELLY_IPTV.PLAYLIST`, `TELLY_WEB.LISTEN-ADDRESS`) still works.
* The startup log lists the active variables. Kubernetes service variables such as
  `TELLY_SERVICE_HOST` are no config keys and are ignored.

### Command line

`/telly --help`: `-c/--config.file`, `-l/--web.listen-address`, `-b/--web.base-address`,
`--log.level`, `--log.requests`, `--version`, and the deprecated flags of telly 1.1.0.8.

## Streaming

* **Redirect** (default): `/auto/v<channel>` answers with `301` to the stream URL from the
  playlist; Plex fetches the stream itself.
* **ffmpeg** (`FFMpeg = true`): telly runs `ffmpeg -i <url> -codec copy -f mpegts pipe:1` and
  streams the result; the process ends when Plex disconnects. ffmpeg is in the default image,
  not in the `-slim` variant.
* `Streams` limits parallel streams; Plex shows it as tuner count.

## Schedules Direct

With `[SchedulesDirect] Username` and `Password` telly logs in to the Schedules Direct JSON API at
start-up and enriches the programmes of the XMLTV guides that carry a `dd_progid` episode number:
titles, descriptions, keywords, ratings, episode numbers and artwork. If the login or a request
fails, an error is logged and the guide is used as is. Tested against a mock of the API; against
the real service: unverified (no account).

## Endpoints

| Path | Content |
|---|---|
| `/discover.json`, `/device.xml`, `/` | HDHomeRun device description |
| `/lineup.json`, `/lineup.xml`, `/lineup_status.json` | channel list and scan status |
| `POST /lineup.post?scan=start` | reload playlists and guides |
| `/epg.xml` | XMLTV guide of all channels |
| `/auto/v<number>` | stream of a channel |
| `/manage/` | web interface of telly 1.1.0.8 |
| `/metrics` | Prometheus metrics |
| `/debug.json` | lineup state |

Port 6077 (TCP), SSDP on UDP 1900 (multicast, needs host network or a LAN-reachable pod for
auto-discovery; manual entry in Plex works without).

## Container

* User `65532:65532`, no shell needed; works with `readOnlyRootFilesystem`, `drop: [ALL]`,
  `allowPrivilegeEscalation: false`, `seccompProfile: RuntimeDefault`.
* Entry point `/telly`; same paths and ports as the reference image.
* Licenses in `/usr/share/licenses/telly/`.

## Differences to the reference image

| Area | Reference | This image |
|---|---|---|
| Deployment ENVs (`TELLY_IPTV_PLAYLIST`, ...) | ignored | applied (`TELLY_ENV_COMPAT=false` restores the old behaviour) |
| `/metrics` | includes `go_*` | without `go_*`, otherwise the same names |
| `--version` | Go version | Rust version |
| Schedules Direct | panics on login errors, drops programmes | errors logged, guide kept, fixed merge |
| `--log.requests` | no effect | logs requests |
| `Udpxy` | no effect | multicast URLs streamed through udpxy |
| `SortKey` | stops telly if the tag exists | sorts the tracks |
| `/epg.xml` order | random per start | stable (the most frequent order of the reference) |
| Security findings (trivy HIGH/CRITICAL) | 138 | 0 |

Details and evidence: [`docs/REPORT.md`](docs/REPORT.md), decisions: [`docs/DECISIONS.md`](docs/DECISIONS.md).

## Development

```bash
cargo test                       # unit tests (toolchain from rust-toolchain.toml)
cargo deny check                 # advisories, licenses, sources (deny.toml)
./build.sh                       # local image localhost/telly:dev (→ .last-image), TARGET=slim for the slim variant
cd test && make quick            # differential tests against docker.io/simonfr/tellytv (pinned digest)
                                 # incl. 15-settings: every config key and ENV against the reference
cd test && make test             # plus Kubernetes (kind) soak with the original manifest
```

Layout and Go-to-Rust mapping: [`docs/MAP.md`](docs/MAP.md), terms: [`docs/GLOSSARY.md`](docs/GLOSSARY.md).

CI (`.github/workflows/`):

* `rust.yml`: fmt, clippy (`-D warnings`), tests, MSRV 1.88, cargo deny.
* `docker.yml`: image build and the differential tests against the reference image on every
  push and pull request. On `main` and weekly: native amd64 and arm64 builds (full and slim)
  with SBOM and provenance, `:latest` and `:sha-<commit>`, trivy scan to code scanning, artifact
  attestation. On a tag `v1.2.3`: `:1.2.3`, `:1.2`, `:1` (each also `-slim`) and a GitHub release.
* `reference.yml`: copies the reference image (same digest) to `ghcr.io/vistalba/telly-reference`,
  used by the tests if Docker Hub no longer has it.
* `dependabot-auto-merge.yml`: Dependabot (crates, actions, base images; daily) patch and minor
  updates are merged once all checks pass.

Release: update [`CHANGELOG.md`](CHANGELOG.md) and the version in `Cargo.toml`, then
`git tag v1.2.3 && git push origin v1.2.3`, or on GitHub *Releases → Draft a new release* with a new tag
`v1.2.3` on `main` (the workflow adds the image section to the notes).
Security issues: [`SECURITY.md`](SECURITY.md).

## License

MIT, see [`LICENSE`](LICENSE) and [`NOTICE`](NOTICE). Based on telly © 2018 Tom Bowditch.
