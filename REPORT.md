# REPORT Telly Drop-in (Go)

Image: `localhost/tellytv:1.1.0.8-g6208fd1-go1.27.4-alpine3.25.0-r1`
Build: `./build.sh`. Tests: `cd test && make test` (Ergebnisse `test/results/go/`).
Rust-Port: Branch `rust-port`, siehe `rust/REPORT.md`.

## Ergebnis
**Drop-in: ja**, für das bestehende Deployment (Plex, Probes, ENVs, Mounts, Ressourcen).
Abweichungen nur in Randfällen ausserhalb des Plex-Pfads (siehe unten).

## Referenz-Image `docker.io/simonfr/tellytv:latest`
| | Referenz | Neu |
|---|---|---|
| Basis | Alpine 3.15.0 | Alpine 3.25.0 |
| Go | 1.17.6 | 1.27.4 |
| User | root | 65532 |
| EXPOSE | 8080 | 8080, 6077 |
| ffmpeg / tzdata | ja / nein | ja / ja |
| trivy HIGH/CRITICAL | 121/17 | 0/0 |

## ENV-Mapping
Die 6 Deployment-ENVs wirken im Referenz-Image **nicht** (Viper 1.1.0 `AutomaticEnv` ohne Key-Replacer, `TELLY_IPTV_PLAYLIST` wird nicht auf `iptv.playlist` gemappt).
Konfiguration kommt aus `/etc/telly/telly.config.toml` (Secret). Neues Image verhält sich gleich.
Opt-in `TELLY_ENV_COMPAT=true` aktiviert das Mapping. Beleg: `02-env-mapping.txt`.

## Beweise (test/results/go)
| Test | Ergebnis |
|---|---|
| 02 ENV | A, B, C PASS |
| 10 Differential Basis | 24/24 identisch, Logs identisch |
| 10 Full-Daten/Randfälle | 75/85 identisch, 10 Abweichungen (unten) |
| 10 Startfehler | 8/9 identisch, 1 Fehlertext abweichend |
| 20 Stream | redirect byte-identisch, ffmpeg gleiche Streams/Frames, 5. Verbindung identisch behandelt |
| 30 Sicherheit | trivy 0/0, govulncheck Quellcode und Binary ohne Befund, UID 65532, read-only Root-FS inkl. ffmpeg |
| 40 Zeitzone | Logs in Europe/Zurich, EPG unverändert |
| 50 K8s | Original-Manifest nur image getauscht, 300 s Soak (970 Requests, 0 Fehler), Peak 9 MiB < 64 MiB, securityContext, Rollback und vorwärts grün |

## Abweichungen Go-Image (Ursache: neuere Go/gin-Versionen)
| Fall | Referenz | Neu |
|---|---|---|
| XML-Antworten > 2 KB (`/epg.xml`, `?a.xml`) | chunked | Content-Length (gleicher Body) |
| `/manage/favicon.ico` | `image/x-icon` | `image/vnd.microsoft.icon` |
| `/manage/assets/` Verzeichnisliste | `<pre>` | mit `<!doctype html>` |
| 404 unter `/manage/...` | "404 page not found" | leerer Body |
| Debug-Log | | zusätzliche gin-Warnung "trusted all proxies", Redirect-Text |
| Start mit `--web.base-address=localhost:x` | `address tcp/x: unknown port` | `lookup tcp/x: unknown port` |

Keiner dieser Fälle betrifft Plex, Probes oder das Deployment. Lösung, falls nötig: Rust-Image (alle Fälle identisch) oder weitere Patches.

## Tests ausführen
`cd test && make test` (Go) bzw. `make test IMPL=rust`. `EXTRA_CA=<bundle>` bei TLS-Proxy. `make quick` ohne K8s.
