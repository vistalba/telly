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
- HTTP: hyper 1 + tokio (multi-thread). Streams als Body-Stream, kein Puffern ganzer Streams.
- Upstream-Requests (Playlist, EPG): reqwest blocking mit rustls (ring), User-Agent `Go-http-client/1.1`.
- ffmpeg-Modus: `ffmpeg -i <uri> -codec copy -f mpegts pipe:1`, Prozess wird bei Client-Abbruch beendet.
- SSDP: wie go-ssdp (Gruppe 239.255.255.250:1900, Alive alle 15 s).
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
| EPG-Reihenfolge | zufällig (Go-Map) | deterministisch | Test vergleicht kanonisiert |
| EPG-Serialisierung | pro Request | einmal beim Scan | gleicher Inhalt |
| Netzwerk-Fehlertexte | Go-net-Texte | angenähert | nur Logs |
| SortKey-Panic bei ungültigem Feld | Go-reflect-Panic | angenähert | nur bei Fehlkonfiguration |

## ADR-8 Skill-Werkzeuge
`rust-anything` (`app record`/`replay`, `obligations --check`) ist in dieser Umgebung nicht verfügbar: **ungeprüft**.
Ersatz: Differential-Test gegen das laufende Referenz-Image (record/replay über HTTP, 85 Fälle + Logs + Startfehler).
