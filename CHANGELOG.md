# Changelog

All notable changes to this project. Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
versions: [Semantic Versioning](https://semver.org/). Image tags follow the version
(`2.0.0`, `2.0`, `2`; `-slim` without ffmpeg).

## [2.1.0] - unreleased

### Security
* `serde_json` 1.0.157 (RUSTSEC-2026-0649, -0650, -0659). In telly it parses Schedules Direct responses and JSON config files.
* `serde`/`serde_core` 1.0.230: 1.0.229 was yanked (cargo deny failed).

### Changed
* HTTP server: hyper instead of the own rebuild of Go `net/http` (ADR-11). Plex requests get the same status,
  headers and body; header order, `Content-Length` instead of chunked for larger bodies and the handling of
  malformed requests may differ.

### Removed
* `[[Source]]` keys `Favorites`, `FavoriteTag`, `CacheFiles`, `VideoOnDemand`: no effect in telly 1.1.0.8.
  They are ignored like unknown keys, existing config files start unchanged. The debug log of the
  source configuration and `/debug.json` no longer list them.
* Deprecated flag `--filter.regex-inclusive`: no effect in telly 1.1.0.8. Passing it now stops telly
  (`unknown flag`, exit 2).

## [2.0.1] - unreleased

### Fixed
* `Udpxy`: multicast stream URLs are now streamed through udpxy (`http://<udpxy>/udp/<group>:<port>/`).
  telly 1.1.0.8 rewrote the URL but streamed the original `udp://` address.
* `SortKey`/`SortReverse`: tracks are sorted by the tag (ascending, stable; `SortReverse`: descending)
  before numbering. telly 1.1.0.8 stopped at start-up when the tag existed and did nothing otherwise.
* `Base-Address` with a host name that does not resolve in the container: warning instead of
  stopping at start-up (Plex resolves the name itself).

### Added
* `docs/CONFIGURATION.md`: reference of every setting, independent of the upstream docs.
* `test/15-settings.sh`: every setting and its environment variable compared against the reference
  image; fixed settings checked against the expected behaviour.

## [2.0.0] - 2026-12-06

First release with its own version number. Before, images were tagged after telly 1.1.0.8
(`1.1.0.8-rust...-r6`). The HTTP behaviour towards Plex is unchanged.

### Added
* Schedules Direct: with `schedulesdirect.username` and `schedulesdirect.password` the guide is
  enriched from the Schedules Direct JSON API (titles, descriptions, ratings, episode numbers,
  artwork), as intended in telly 1.1.0.8.
* Image variant without ffmpeg: `:<version>-slim`, `:latest-slim` (redirect mode only).
* SBOM and provenance attestations, GitHub artifact attestation, trivy results in code scanning.
* Weekly rebuild of `:latest`; mirror of the reference image for the drop-in tests.
* `cargo deny` (advisories, licenses, sources), `rust-toolchain.toml`, `SECURITY.md`.

### Fixed
* `--log.requests` and `log.requests = true` log HTTP requests. telly 1.1.0.8 read a key that
  was never set, so the option had no effect. `log.logrequests` still works.
* Remote playlists and guides over HTTPS (`M3U = "https://..."`) failed with a panic
  ("no rustls crypto provider").

### Changed
* Tags are created by `docker/metadata-action`: `latest`, `<version>`, `<major>.<minor>`,
  `<major>`, `sha-<commit>`, each also with `-slim`.
* Tests, docs and comments are in English.

## [1.1.0.8-rust-r6] - 2026-12-06

Rust port of telly 1.1.0.8 as drop-in replacement for `docker.io/simonfr/tellytv:latest`
(branch `rust-port`). Byte-identical Plex responses, deployment environment variables applied,
0 HIGH/CRITICAL findings.

[2.0.1]: https://github.com/vistalba/telly/compare/v2.0.0...dev
[2.0.0]: https://github.com/vistalba/telly/compare/rust-port...v2.0.0
[1.1.0.8-rust-r6]: https://github.com/vistalba/telly/tree/rust-port
