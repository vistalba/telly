# REPORT Rust-Port (Branch `rust-port`)

Image: `localhost/tellytv:1.1.0.8-rust1.1.0-8-rustc1.100.1-alpine3.25.0-r3`
Build: `rust/build.sh` (Tag-Schema fest, nie `:latest`). Tests: `cd test && make test IMPL=rust`.
Rohausgaben: `test/results/rust/*.txt`.

## Ergebnis
**Drop-in: ja.** Deployment unverändert, nur `image:` getauscht.

## Beweise
| Test | Ergebnis | Datei |
|---|---|---|
| ENV-Mapping (6 Deployment-ENVs) | identisch zur Referenz (wirken dort nicht); Opt-in `TELLY_ENV_COMPAT=true` setzt alle 6 | 02-env-mapping.txt |
| Differential Basis | 24/24 Endpunkte identisch (Status, Header, Body), Logs identisch | 10-differential.txt |
| Differential Full-Daten + Randfälle | 85/85 identisch, Logs identisch | 10-differential.txt |
| Debug-Logs | identisch bis auf Zeile "Build context" (Compiler-Version) | 10-differential.txt |
| Startfehler | 9/9 gleiche Meldung, Exit 2 | 10-differential.txt |
| `--help`, `--version` | identisch (ausser Go-Version-Zeile) | 10-differential.txt |
| Stream redirect (Plex-Pfad `/auto/vN`) | byte-identisch zur Quelle, 301 + Location identisch, 5. Verbindung identisch behandelt | 20-stream.txt |
| Stream ffmpeg | Status/Content-Type identisch, ffprobe gleiche Streams/Frames, 5 parallele identisch | 20-stream.txt |
| trivy HIGH/CRITICAL | Referenz 121/17, Rust **0/0** | trivy-summary.txt |
| cargo audit (RustSec, inkl. unmaintained) | 0 Advisories | cargo-audit.txt |
| unsafe | `#![forbid(unsafe_code)]` | 30-security.txt |
| non-root / read-only / cap-drop ALL | UID 65532, Lineup, Rescan und ffmpeg-Stream ok | 30-security.txt |
| Zeitzone | Logs in Europe/Zurich (+01:00), EPG unverändert | 40-timezone.txt |
| K8s (kind) Original-Manifest, nur image | Probes grün, 300 s Soak mit Last (970 Requests, 0 Fehler), Restarts 0 | 50-k8s.txt |
| K8s securityContext | grün | 50-k8s.txt |
| Rollback auf Referenz und wieder vorwärts | grün | 50-k8s.txt |

## Ressourcen (K8s, gleiche Last, Limits 50m/64Mi)
| Image | CPU | Working Set | Peak |
|---|---|---|---|
| Referenz | ca. 3 mCPU | 6 bis 7 MiB | 7 MiB |
| Go neu | ca. 3 mCPU | ca. 8 MiB | 9 MiB |
| Rust | ca. 1.5 mCPU | ca. 2 MiB | 4 bis 5 MiB |

Image-Grösse (unkomprimiert): Referenz 135 MB, Go neu 249 MB, Rust 220 MB. Der Grossteil ist ffmpeg (Alpine 3.25).

## Plex
- Alle Endpunkte, die Plex für HDHomeRun nutzt (`/discover.json`, `/lineup_status.json`, `/lineup.json`, `/device.xml`, `/epg.xml`, `/auto/vN`) sind byte-identisch zum Referenz-Image.
- SSDP-Announcements: im Code wie go-ssdp nachgebaut, im Test nicht gegen die Referenz verglichen (**ungeprüft**).
- Ein Stream aus der m3u-Datei wird im Cluster abgespielt und kommt byte-identisch an.
- **Ungeprüft:** echter Plex-Server Ende-zu-Ende. Ein Plex Media Server (1.43.6) lief im Test, er verweigert die Tuner-API (`/media/grabbers/devices`) ohne Plex-Konto mit 403. Für die DVR-Funktion braucht es ausserdem Plex Pass.

## Abweichungen
Siehe `DECISIONS.md` ADR-7. Keine betrifft Plex, Probes oder das Deployment.

## Dependabot
`.github/dependabot.yml`: cargo (`/rust/app`), docker (`/rust`, `/`), gomod (`/overlay`), github-actions.
FROM-Zeilen literal mit Tag und Digest, `build.sh` liest Versionen daraus.
CI `.github/workflows/rust.yml` (fmt, clippy, test, cargo audit, Image-Build und Smoke-Test). **Ungeprüft:** Die CI ist hier nicht gelaufen, es gibt kein GitHub-Remote.

## Unit-Tests / Lints
`cargo test`: 32 bestanden. `cargo clippy --all-targets -D warnings`: sauber. `cargo fmt --check`: sauber.
