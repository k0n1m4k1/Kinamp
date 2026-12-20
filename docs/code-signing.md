# Code signing policy

Last updated: 16 December 2026.

**Kinamp releases are not signed with a code signing certificate yet.** This page will say when signing starts and who issues the certificate. Until then, Windows SmartScreen may warn you the first time you open it.

## What each release includes

- **Windows:** unsigned binaries. Their file properties show the author, the version and the license.
- **macOS (experimental):** an ad hoc signature, without a developer certificate or notarization.
- **Linux:** no code signing.
- **Every platform:** the SHA-256 of each zip in `SHA256SUMS.txt`, and a GitHub build attestation that ties it to the commit it was built from.

## How to check a download

1. Download Kinamp only from [GitHub Releases](https://github.com/k0n1m4k1/Kinamp/releases).
2. Compare the zip with `SHA256SUMS.txt`, or check where it was built:

```
gh attestation verify <zip> --repo k0n1m4k1/Kinamp
```

## How releases are built

Every release is built by GitHub Actions from the public source code of the [Kinamp repository](https://github.com/k0n1m4k1/Kinamp), at a tagged commit. Nothing built on a personal computer is published as a release. Third-party libraries are listed in `THIRD-PARTY-LICENSES.txt`, inside each zip, and in the [notices](https://github.com/k0n1m4k1/Kinamp/blob/HEAD/NOTICE.md).

## Team roles

| Role | Members |
|---|---|
| Committers and reviewers | [@k0n1m4k1](https://github.com/k0n1m4k1) |
| Approvers of releases | [@k0n1m4k1](https://github.com/k0n1m4k1) |

Contributions from other people are reviewed before they are merged.

## Uninstalling

Kinamp has no installer: [deleting its folder removes it](https://kinamp.es/manual/install-linux-windows/#uninstalling).

## Privacy

This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it. See the [privacy policy](https://kinamp.es/privacy/).
