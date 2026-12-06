# Configuration reference

Complete reference of every setting of telly 1.1.0.8 as implemented in this image. Self-contained:
it does not depend on the upstream README or wiki (tellytv/telly). Behaviour is the one of the
reference image `docker.io/simonfr/tellytv:latest` (commit 6208fd1) unless marked **2.0.0** or
**2.0.1** (fixes, ADR-9).

Each setting lists the test that compares it against the reference image (`test/`):

* `settings:<variant>`: `test/15-settings.sh`, the variant runs in the reference and in this image;
  all endpoints (`/discover.json`, `/lineup.json`, `/lineup.xml`, `/device.xml`, `/epg.xml`, ...),
  the redirect target of every channel and the start-up log must be identical.
* `settings:env-<variant>`: same, but this image gets the value as environment variable and the
  reference as config value.
* `settings:<variant> (fixed)`: settings fixed in 2.0.1; the reference behaves differently, so this
  image is checked against the expected result (channel order, redirect target, log line).
* other names: the test script of that name (`10-differential`, `20-stream`, `60-plex`, ...).
* `unit`: Rust unit tests only (no reference comparison possible).

## Sources of configuration

Highest priority first: command-line flag, environment variable, config file, default.

* **Config file**: `telly.config.toml` (or `.json`) in `/etc/telly/`, `$HOME/.telly/`, the working
  directory (in this order), or `-c <file>`. Keys are case-insensitive. YAML, HCL and properties are
  not supported (start-up error as in the reference). Tested: `10-differential` (start-up errors).
* **Environment variables** (**2.0.0**, ADR-3): `TELLY_` + key in upper case, `.` and `-` replaced by
  `_`, e.g. `iptv.starting-channel` → `TELLY_IPTV_STARTING_CHANNEL`. Also accepted:
  `TELLY_DISCOVERY_FRIENDLYNAME`, `TELLY_DISCOVERY_DEVICEID` (names used by existing deployments) and
  the original dot notation (`TELLY_IPTV.STARTING-CHANNEL`). Sources (`[[Source]]`) cannot be set by
  environment variable; use `TELLY_IPTV_PLAYLIST` for one playlist. `TELLY_ENV_COMPAT=false` turns the
  underscore variables off (reference behaviour). With `-c <file>` no environment variables are read
  (as in the reference). Tested: `02-env-mapping`, `settings:env-*`.
* **Flags**: see [Command line](#command-line).

## [Discovery]

How telly presents itself to Plex as HDHomeRun tuner.

| Key | Default | Effect | Tested |
|---|---|---|---|
| `Device-ID` | `12345678` | device ID in `/discover.json`, `/device.xml`; must differ per instance | `settings:discovery-identity`, `settings:env-device-id-and-name` |
| `Device-Friendly-Name` | `telly` | name shown in Plex | `02-env-mapping`, `settings:env-device-id-and-name` |
| `Device-UUID` | empty | used in the SSDP announcement (`USN: uuid:<UUID>::upnp:rootdevice`) only; `/device.xml` uses `Device-ID` | endpoints: `settings:discovery-uuid`, `settings:env-device-fields`; SSDP packets with a UUID: not tested |
| `Device-Auth` | `telly123` | `DeviceAuth` in `/discover.json` | `settings:discovery-device-fields`, `settings:env-device-fields` |
| `Device-Manufacturer` | `Silicondust` | `/device.xml` | same |
| `Device-Model-Number` | `HDTC-2US` | `ModelNumber` | same |
| `Device-Firmware-Name` | `hdhomeruntc_atsc` | `FirmwareName` | same |
| `Device-Firmware-Version` | `20150826` | `FirmwareVersion` | same |
| `SSDP` | `true` | announce the tuner on the LAN (UDP 1900, multicast); Plex finds it without entering the address | `60-plex` (packets), `settings:discovery-ssdp-off`, `settings:env-ssdp-off` |

Several instances: change `Device-ID`, `Device-UUID` (if set) and the port.

## [IPTV]

| Key | Default | Effect | Tested |
|---|---|---|---|
| `Streams` | `1` | `TunerCount`: parallel streams Plex may open | `settings:iptv-streams-1`, `settings:env-streams`, `02-env-mapping` |
| `Starting-Channel` | `10000` | first number for channels without one | `settings:iptv-starting-channel`, `settings:env-starting-channel` |
| `XMLTV-Channels` | `true` | use the M3U channel number (`tvg-chno` or `ChannelNumberKey`); `false`: number all channels from `Starting-Channel` | `settings:iptv-xmltv-channels-off`, `settings:env-xmltv-channels` |
| `FFMpeg` | not set | `true`: stream through `ffmpeg -i <url> -codec copy -f mpegts pipe:1`; not set or `false`: redirect (`301`) | `20-stream`, `60-plex`, `30-security` |
| `Playlist` | empty | legacy: one M3U (file or URL) as extra source "Legacy provider ...", filtered by `[Filter] Regex` on the whole `#EXTINF` line. Not added again if a `[[Source]]` has the same M3U (**2.0.0**) | `settings:iptv-playlist-legacy`, `02-env-mapping` |

Notes:
* A channel number exists once in the lineup; a later track with the same number replaces the
  earlier one (`/lineup.json`), the guide keeps both entries.
* More than about 420 channels make Plex hang; filter them.
* Older wiki pages say "do not set `FFMpeg = false`". That applied to older versions; in 1.1.0.8 and
  here, `false` means redirect.
* The ffmpeg image variant is the default; `-slim` images have no ffmpeg (`FFMpeg = true` then fails
  per stream).

## [Filter]

| Key | Default | Effect | Tested |
|---|---|---|---|
| `Regex` | `.*` | filter for the legacy `Playlist` source only, matched against the whole `#EXTINF` line | `settings:iptv-playlist-legacy-filter-regex` |

## [Log]

| Key | Default | Effect | Tested |
|---|---|---|---|
| `Level` | `info` | `debug`, `info`, `warn`, `error`, `fatal`; invalid values stop telly | `settings:log-level-*`, `settings:env-log-level`, `10-differential` |
| `Requests` | `false` | **2.0.0**: log every HTTP request (gin style). Had no effect in 1.1.0.8; configs copied from the upstream example often contain `Requests = true` | `10-differential` (`--log.requests`) |

## [Web]

| Key | Default | Effect | Tested |
|---|---|---|---|
| `Listen-Address` | `localhost:6077` | address and port telly listens on; in a container use `0.0.0.0:6077`. **2.0.0**: a host name (e.g. the Kubernetes service `telly:6077`) listens on all interfaces | `02-env-mapping`, `10-differential` |
| `Base-Address` | `localhost:6077` | address Plex uses to reach telly: `BaseURL`, `LineupURL`, stream URLs. **2.0.1**: a host name that does not resolve in the container only logs a warning (1.1.0.8 stopped); Plex must be able to resolve it. An invalid port still stops telly | `settings:web-base-address-hostname`, `settings:web-base-address-unresolvable` (fixed), `settings:env-base-address` |

## [Misc]

| Key | Default | Effect | Tested |
|---|---|---|---|
| `Ignore-EPG-Icons` | `false` | `true`: replace the guide's channel icons by the M3U logo instead of adding it | `settings:misc-ignore-epg-icons`, `settings:env-ignore-epg-icons` |

## [SchedulesDirect]

| Key | Default | Effect | Tested |
|---|---|---|---|
| `Username`, `Password` | empty | **2.0.0** (fixed, ADR-9): enrich programmes carrying a `dd_progid` episode number from the Schedules Direct JSON API (titles, descriptions, keywords, ratings, episode numbers, artwork). Errors are logged, the guide stays usable | `unit` (mock server); real service unverified |

## [[Source]] (one block per playlist)

| Key | Default | Effect | Tested |
|---|---|---|---|
| `Name` | empty | used in log lines only ("Loaded N channels ... from <Name>") | all |
| `Provider` | `Custom` | every value behaves like `Custom` | `settings:source-provider-name` |
| `M3U` | required | playlist: file path or `http(s)` URL; a URL ending in `.gz` or served as `application/x-gzip` is unpacked | `settings:source-remote-http`, `settings:source-remote-gzip` |
| `EPG` | empty | XMLTV guide: file path or URL (gzip as for `M3U`); without it there is no guide for the channels | `settings:source-no-epg`, `settings:source-remote-http`, `settings:source-remote-gzip` |
| `Filter` | empty | regex; a track is kept if it matches the value of `FilterKey`. A track without that tag is matched as empty string (the warning of the original never fires) | `settings:source-filter-group`, `settings:source-filter-key-missing` |
| `FilterKey` | empty | M3U tag for `Filter`, e.g. `group-title`, `tvg-id` | same |
| `FilterRaw` | `false` | `true`: match `Filter` against the whole `#EXTINF` line | `settings:source-filter-raw` |
| `IncludeOnly` | empty | list of values; a track that has `IncludeOnlyTag` is kept only if the value is listed. A track without the tag goes through `Filter` (no `Filter`: kept) | `settings:source-include-only` |
| `IncludeOnlyTag` | empty | tag for `IncludeOnly` | same |
| `NameKey` | track name | tag used as channel name, e.g. `tvg-name` | `settings:source-keys` |
| `LogoKey` | `tvg-logo` | tag used as logo | same |
| `ChannelNumberKey` | `tvg-chno` | tag used as channel number | same |
| `EPGMatchKey` | `tvg-id` | tag matched against the guide's channel ids | same |
| `Udpxy` | empty | `host:port` of a udpxy proxy; multicast stream URLs (`udp://239.x.x.x:port`, also `udp://@...`) are streamed as `http://<udpxy>/udp/<group>:<port>/` (redirect and ffmpeg). Other URLs are unchanged. **2.0.1**: no effect in 1.1.0.8 | `settings:source-udpxy (fixed)` |
| `SortKey`, `SortReverse` | empty | M3U tag to sort the tracks by before numbering, ascending (`SortReverse = true`: descending), stable; tracks without the tag sort as empty. Affects the numbers assigned from `Starting-Channel`, not numbers from the M3U. A tag no track has: order kept, warning. **2.0.1**: in 1.1.0.8 an existing tag stopped telly at start-up | `settings:source-sort-key*` (fixed) |
| `Username`, `Password` | empty | accepted, no effect with the `Custom` provider; put credentials into the URLs | `settings:source-credentials` |
| `Favorites`, `FavoriteTag`, `CacheFiles`, `VideoOnDemand` | | **removed in 2.1.0** (no effect in 1.1.0.8); ignored like any unknown key, an old config still starts | `settings:source-removed-keys` |

Several `[[Source]]` blocks are loaded one after the other (`settings:source-two-sources`).
Upstream README examples use `Sort = ...`; the actual key is `SortKey`.

## Command line

`/telly --help` lists all flags (identical to the reference, tested: `10-differential`).

| Flag | Config key | Note |
|---|---|---|
| `-c`, `--config.file` | | config file; disables environment variables |
| `-l`, `--web.listen-address` | `web.listen-address` | |
| `-b`, `--web.base-address` | `web.base-address` | |
| `--log.level` | `log.level` | |
| `--log.requests` | `log.requests` | **2.0.0**: works (no effect in 1.1.0.8) |
| `--version` | | prints version information |
| `--discovery.*`, `--iptv.*`, `--filter.regex` | as named | deprecated in 1.1.0.8 (warning), still work |
| `--filter.regex-inclusive` | `filter.regex-inclusive` | deprecated, no effect; still accepted so that an existing command line starts |

## Not covered by `15-settings`

* `FFMpeg` (own tests `20-stream`, `60-plex`), `Requests` (`10-differential`), Schedules Direct (`unit`).
* `--filter.regex-inclusive`: no effect, not tested.
* SSDP packets with a non-empty `Device-UUID` (`60-plex` compares SSDP with an empty UUID).
* Gzip-compressed local files (only URLs are unpacked, as in the original).

## Original behaviour that was kept

Fixed in 2.0.0/2.0.1 (ADR-9): `--log.requests`, Schedules Direct, `Udpxy`, `SortKey`, `Base-Address`.
Still as in 1.1.0.8:

* `Filter` with a missing `FilterKey` tag: the track is matched as empty string.
* `--filter.regex-inclusive`: accepted, no effect (removing it would stop telly on an existing command line).

Removed in 2.1.0: `Favorites`, `FavoriteTag`, `CacheFiles`, `VideoOnDemand` (unfinished features of 1.1.0.8
without a defined behaviour). Config files that still set them start unchanged.
