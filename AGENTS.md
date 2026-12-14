# AGENTS.md: working on telly (Rust)

User documentation: [`README.md`](README.md). This file is for developers and coding agents.

## Goals and constraints

* Drop-in for `docker.io/simonfr/tellytv:latest` (telly 1.1.0.8): Plex must not notice a difference.
  Every response Plex sees is byte-identical to the reference image; the differential tests in
  `test/` are the measure, not the Go source alone.
* Deployment ENVs work (deliberate difference, `TELLY_ENV_COMPAT=false` restores the reference).
* Pure Rust, `#![forbid(unsafe_code)]`, clippy clean with `-D warnings`, `cargo deny check` clean (deny.toml).
* No secrets or real streams in code, tests, logs or images.

## Branches

`main` release (default, `:latest`), `dev` work in progress, `rust-port` frozen initial port.

## Layout

| Path | Content |
|---|---|
| `src/` | the binary; Go-to-Rust mapping in [`docs/MAP.md`](docs/MAP.md) |
| `frontend/` | prebuilt web UI of telly 1.1.0.8 (served under `/manage/`) |
| `test/` | differential tests against the reference image (`make quick`, `make test`, `make perf`) |
| `examples/` | Kubernetes and config examples |
| `docs/` | configuration reference, decisions (ADR), test report, mapping, glossary |

## Rules

* A change that alters a response Plex sees needs a reason in `docs/DECISIONS.md` (ADR-7 table).
* Run `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, then `./build.sh`
  and `cd test && make quick` before pushing behaviour changes.
* Keep FROM lines as `image:tag@digest` (Dependabot updates both).
