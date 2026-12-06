# Security policy

## Supported versions

Only the latest release and the `latest` image tag receive fixes. The image is rebuilt every
week to pick up Alpine security updates.

## Reporting a vulnerability

Please report vulnerabilities privately through GitHub:
*Security → Report a vulnerability* in this repository. Do not open a public issue.
You get an answer within 7 days. Include the image tag or digest, the configuration (without
credentials or real stream URLs) and the steps to reproduce.

## Verifying images

Every published image has an SBOM and a build provenance attestation (BuildKit) and, for the
public repository, a GitHub artifact attestation:

```bash
gh attestation verify oci://ghcr.io/vistalba/telly:latest --owner vistalba
docker buildx imagetools inspect ghcr.io/vistalba/telly:latest --format '{{ json .SBOM }}'
```

## Hardening

* Pure Rust, `#![forbid(unsafe_code)]`, statically linked (musl), non-root (UID 65532).
* Works with a read-only root filesystem, all capabilities dropped and `no-new-privileges`.
* CI: `cargo deny` (RustSec advisories, licenses, sources), trivy scan of every published image
  (results in *Security → Code scanning*), Dependabot for crates, actions and base images.
