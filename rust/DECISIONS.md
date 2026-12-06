# Entscheidungen (ADR) Rust-Port

Quelle: tellytv/telly 1.1.0.8 (Commit 6208fd1), Verhalten gemessen am Referenz-Image `docker.io/simonfr/tellytv:latest`.
Massstab: Differential-Test gegen das Referenz-Image (`test/10-differential.sh`), nicht der Go-Quellcode allein.

## ADR-1 Eine Crate, kein FFI
Kompletter Neubau als ein Binary (`rust/app`). Keine cgo- oder Go-Bridge.
Grund: Go-Abhängigkeiten (gin, viper, logrus, packr) sind unmaintained; FFI würde sie mitschleppen.

## ADR-2 Byte-genaue Kompatibilität statt "idiomatisch"
Alles, was Plex, Probes oder Logs-Parser sehen, ist nachgebaut:
Routing inkl. Trailing-Slash-Redirects (gin), CORS-Verhalten, 404-Text, Header-Reihenfolge, Chunked ab 2048 Bytes,
XML-Einrückung (encoding/xml), JSON-Feldreihenfolge, FileServer-Semantik (/manage), Logformat (logrus), Flags (pflag),
Config (viper/mapstructure inkl. weak decode), Fehlermeldungen beim Start, Exit-Codes.
Beleg: 24/24 Basis-Fälle und 85/85 Full-Daten-Fälle identisch, 9/9 Startfehler identisch.

## ADR-3 ENV-Verhalten wie Referenz, Mapping nur Opt-in
Die 6 Deployment-ENVs wirken im Referenz-Image nicht (Viper ohne Key-Replacer). Rust bildet das nach.
`TELLY_ENV_COMPAT=true` aktiviert das Mapping (identisch zum Go-Image). Beleg: `02-env-mapping`.

## ADR-4 Laufzeit
- HTTP: eigene HTTP/1.x-Schicht auf tokio (`gohttp.rs`), Nachbau von Go 1.17 `net/http`: Request-Parsing und Fehlerantworten (400/431/501/505/417),
  `chunkWriter.writeHeader` (Header-Reihenfolge, Content-Length vs. chunked, Connection-Logik), 2048-Byte-Puffer, Chunk-Grössen in Kleinbuchstaben-Hex,
  Keep-Alive, Pipelining, Request-Body-Verwerfen (256 KB). Grund: hyper schreibt Chunk-Grössen gross (`D99` statt `d99`) und ordnet
  `Content-Length: 0`/`Connection: close` anders; beides nicht konfigurierbar. Plex-Antworten müssen byte-identisch sein.
- Stream: Nachbau von gin `c.Stream` + `io.Copy` (32 KB Lesepuffer) in den 2048-Byte-bufio, Flush am Ende.
- Upstream-Requests (Playlist, EPG): reqwest blocking mit rustls (ring), User-Agent `Go-http-client/1.1`.
- ffmpeg-Modus: `ffmpeg -i <uri> -codec copy -f mpegts pipe:1`, Prozess wird bei Client-Abbruch beendet.
- SSDP: wie go-ssdp (Gruppe 239.255.255.250:1900, Alive alle 15 s). Socket auf 0.0.0.0:1900 wie Go `listenDatagram` bei Multicast-Adresse.
- Zeit: jiff (TZ-Variable und /usr/share/zoneinfo). chrono ersetzt, da RUSTSEC-2026-0543 (unmaintained).

## ADR-5 Sicherheit
`#![forbid(unsafe_code)]`, Clippy `all = deny`, `cargo audit --deny warnings` in Test und CI,
statisches musl-Binary, Runtime UID 65532, läuft mit `--read-only --cap-drop ALL`.

## ADR-6 Dependabot
Cargo (`/rust/app`), Docker (`/rust`, `/`), gomod (`/overlay`), GitHub Actions. FROM-Zeilen sind literal mit Tag und Digest
gepinnt, `build.sh` liest Versionen daraus (eine Quelle). CI (`.github/workflows/rust.yml`) prüft jeden Dependabot-PR.

## ADR-7 Bewusste Abweichungen zum Referenz-Image
| Bereich | Referenz | Rust | Wirkung |
|---|---|---|---|
| `/metrics` | enthält `go_*` (Go-Runtime) | ohne `go_*`, sonst gleiche Namen inkl. `process_*` | nur Monitoring, Plex unberührt |
| `--version`, Debug-Log "Build context" | `go1.17.6` | `rustc<version>` | nur Text |
| Schedules Direct | unterstützt | nicht unterstützt, Warnung im Log | Deployment nutzt es nicht (ungeprüft für andere Setups) |
| Panics | Go-Stacktrace | Meldung ohne Stacktrace | nur Logs |
| EPG-Reihenfolge | je Prozessstart zufällig (Go-Map, gemessen: 3 Varianten in 8 Starts) | immer die häufigste Referenz-Variante, byte-gleich | Test: Ausgabe muss einer Referenz-Variante entsprechen |
| Chunk-Grenzen im ffmpeg-Stream | abhängig vom Pipe-Füllstand, schon von Abruf zu Abruf verschieden | gleicher Mechanismus (32 KB-Lesen, 2048-bufio) | Kopf und Nutzdaten byte-identisch |
| EPG-Serialisierung | pro Request | einmal beim Scan | gleicher Inhalt |
| Netzwerk-Fehlertexte | Go-net-Texte | angenähert | nur Logs |
| SortKey-Panic bei ungültigem Feld | Go-reflect-Panic | angenähert | nur bei Fehlkonfiguration |

## ADR-8 Skill-Werkzeuge
`rust-anything` (`app record`/`replay`, `obligations --check`) ist in dieser Umgebung nicht verfügbar: **ungeprüft**.
Ersatz: Differential-Test gegen das laufende Referenz-Image (record/replay über HTTP, 85 Fälle + Logs + Startfehler).
