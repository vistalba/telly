# Glossary

- **Reference image**: `docker.io/simonfr/tellytv:latest` (Go 1.17.6, Alpine 3.15), pinned by digest. Behavioural yardstick.
- **Drop-in**: deployment unchanged, only `image:` replaced.
- **Differential test**: same requests to the reference and the new image; responses (status, headers, body) and logs are compared.
- **Lineup**: channel list Plex reads from `/lineup.json` (HDHomeRun emulation).
- **Discovery**: `/discover.json`, `/device.xml` and SSDP, so Plex finds the tuner.
- **Stream mode**: `redirect` (301 to the upstream URL) or `ffmpeg` (remux to MPEG-TS).
- **ENV compat**: `TELLY_ENV_COMPAT=true` (default), applies `TELLY_<SECTION>_<KEY>` variables.
- **Full data**: extended test data set with edge cases (`test/data/full`).
- **Slim**: image variant without ffmpeg (`-slim` tags).
