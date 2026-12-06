# Glossar

- **Referenz-Image**: `docker.io/simonfr/tellytv:latest` (Go 1.17.6, Alpine 3.15). Verhaltensmassstab.
- **Drop-in**: Deployment unverändert, nur `image:` getauscht.
- **Differential-Test**: gleiche Requests an Referenz und neues Image, Antworten (Status, Header, Body) und Logs vergleichen.
- **Lineup**: Kanalliste, die Plex über `/lineup.json` liest (HDHomeRun-Emulation).
- **Discovery**: `/discover.json`, `/device.xml` und SSDP, damit Plex den Tuner findet.
- **Stream-Modus**: `redirect` (301 auf Upstream) oder `ffmpeg` (Remux nach MPEG-TS).
- **ENV-Compat**: `TELLY_ENV_COMPAT=true`, wirkt auf `TELLY_<SECTION>_<KEY>`-Variablen.
- **Full-Daten**: erweiterter Testdatensatz mit Randfällen (`test/data/full`).
