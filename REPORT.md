# REPORT telly in Rust (Branch `rust-port`)

Reines Rust, kein Go-Code (der Go-Drop-in liegt weiter auf `main`).
Image: `localhost/tellytv:1.1.0.8-rust1.1.0-8-rustc1.100.1-alpine3.25.0-r5`
Build: `./build.sh` (Tag-Schema fest, nie `:latest`). Tests: `cd test && make test` (Last: `make perf`).
Rohausgaben: `test/results/*.txt`.

## Ergebnis
**Drop-in: ja.** Deployment unverändert, nur `image:` getauscht.
Die Deployment-ENVs wirken jetzt (in der Referenz wirkungslos), siehe ADR-3. Mit Config-Datei und ENVs sind alle Plex-Antworten byte-identisch zur Referenz.

## Beweise
| Test | Ergebnis | Datei |
|---|---|---|
| ENVs ohne Config (A) | Rust: SwisscomTV, 4 Tuner, ID 12345678, 6 Sender aus der m3u, Bind 0.0.0.0:6077. Referenz: ignoriert, 0 Sender | 02-env-mapping.txt |
| ENVs = viper-Schreibweise der Referenz (B) | gleiche Wirkung | 02-env-mapping.txt |
| Opt-out `TELLY_ENV_COMPAT=false` (C) | identisch zur Referenz | 02-env-mapping.txt |
| K8s: `telly` = Service-Name, nicht Pod-IP (D) | startet, über Pod-IP 200 | 02-env-mapping.txt |
| Config mit gleicher m3u + `TELLY_IPTV_PLAYLIST` (E) | 6 Sender, nicht doppelt | 02-env-mapping.txt |
| Differential (Engine, mit Opt-out für gleiche effektive Eingaben) Basis | 24/24 Endpunkte identisch (Status, Header, Body), Logs identisch | 10-differential.txt |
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
| K8s (kind) Original-Manifest, nur image | Probes grün, 300 s Soak mit Last, Speicher-Peak 5 MiB, Restarts 0 | 50-k8s.txt |
| K8s securityContext | grün | 50-k8s.txt |
| Rollback auf Referenz und wieder vorwärts | grün | 50-k8s.txt |

## Ressourcen (K8s, gleiche Last, Limits 50m/64Mi)
| Image | CPU | Working Set | Peak |
|---|---|---|---|
| Referenz | ca. 3 mCPU | 6 bis 7 MiB | 7 MiB |
| Rust | ca. 1.5 mCPU | ca. 2 MiB | 4 bis 5 MiB |

Image-Grösse (unkomprimiert): Referenz 135 MB, Rust 220 MB. Der Grossteil ist ffmpeg (Alpine 3.25).

## Plex
Test `60-plex`: Anfragen wie Plex Media Server 1.43.6 (libcurl, Pfade aus dem Plex-Binary), rohe TCP-Antworten verglichen, nur `Date` maskiert.
Beide Images mit Config-Datei **und** den 6 Deployment-ENVs (in Rust aktiv).
- Plex-API (`/discover.json`, `/lineup_status.json`, `/lineup.json`, `/device.xml`, `/auto/vN`, ...) in redirect- und ffmpeg-Modus: byte-identisch.
- HTTP-Randfälle (Keep-Alive, HEAD, HTTP/1.0, Fehlerantworten 400/431/501/505): byte-identisch.
- Stream ffmpeg: Kopf und Nutzdaten byte-identisch (Chunk-Grenzen schon in der Referenz zufällig).
- `/epg.xml`: byte-gleich der häufigsten Referenz-Variante (Referenz-Reihenfolge je Start zufällig).
- SSDP (M-SEARCH-Antwort, NOTIFY): byte-identisch.
- Ein Stream aus der m3u wird im Cluster abgespielt und kommt byte-identisch an (`50-k8s`).
- **Ungeprüft:** echter Plex-Server Ende-zu-Ende (Tuner-API braucht Plex-Konto, DVR braucht Plex Pass).

## Abweichungen
Siehe `DECISIONS.md` ADR-7. Keine betrifft Plex, Probes oder das Deployment.

## Dependabot / CI
`.github/dependabot.yml`: cargo (`/`), docker (`/`), github-actions.
FROM-Zeilen literal mit Tag und Digest, `build.sh` und CI lesen die Versionen daraus (CI-Toolchain = Rust-Version im Dockerfile).
CI `.github/workflows/rust.yml`: fmt, clippy `-D warnings`, test, cargo audit, Image-Build, Smoke-Test mit den Deployment-ENVs.
CI auf GitHub (vistalba/telly, Branch rust-port): grün (Commit 0db9a22).

## Unit-Tests / Lints
`cargo test`: 34 bestanden. `cargo clippy --all-targets -D warnings` und `cargo fmt --check` mit rust:1.100.1: sauber.

## Release
Workflow `.github/workflows/release.yml`, ausgelöst durch die Datei `RELEASE` (Revision) auf `rust-port` oder einen Tag `rust-v<Cargo-Version>-r<Revision>`:
baut amd64 und arm64 nativ, pusht `ghcr.io/vistalba/telly:<Tag-Schema>` und `:<Git-Tag>` (Multi-Arch, nie `:latest`),
Smoke-Test mit den Deployment-ENVs aus der Registry, erstellt das GitHub-Release mit Image-Digest.
Neues Release: Zahl in der Datei `RELEASE` erhöhen und auf `rust-port` pushen (oder Tag `rust-v<Version>-r<N>` pushen). Existiert das Release schon, passiert nichts.
