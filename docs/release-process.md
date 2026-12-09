# Release process

This page describes the release policy and the steps for cutting a PotatoLang release. The release workflow builds and attaches artifacts when a matching `vX.Y.Z` tag is pushed; maintainers should review the completed GitHub Release before announcing it.

## Versions and compatibility

PotatoLang uses Semantic Versioning for release tags and the `potatolang` crate version. Tags have the form `vMAJOR.MINOR.PATCH`; the tag without its leading `v` must match `potato_lang/Cargo.toml`.

- A patch release fixes bugs or security issues without intentionally changing supported behavior.
- A minor release adds compatible CLI, library, or tooling capabilities.
- A major release may change public interfaces or remove deprecated capabilities.
- A prerelease uses a SemVer suffix such as `-rc.1` and is not marked as the latest stable release.

Language compatibility is also governed by editions. The `2026` edition is the current supported edition. A compiler update preserves the meaning of code in an edition it still supports; language changes that alter meaning belong in a new edition. An edition is deprecated for at least two years before removal, as described in the language design. Packages can depend on code from different editions because each file is compiled under its declared edition.

## Stable and experimental surfaces

The supported language edition, its documented semantics, and the meaning of published diagnostic codes are stable within a major version. Diagnostic codes do not change meaning. Release artifacts and the package lock's SHA-256 verification are part of the supported install and dependency workflow.

Implementation tiers and new integrations can change more quickly. Unless a feature's documentation explicitly gives it a compatibility promise, treat JIT and native-bake optimizations, tensor/autodiff additions, Python interop, MCP/LSP integrations, and newly introduced CLI commands as experimental. An experimental implementation may be revised or temporarily disabled without changing the language meaning promised by an edition. Mark features as stable in their documentation before promising broader compatibility.

## Support policy

- The latest patch release in the current major line is supported. Users should upgrade to that patch before reporting a fixed issue.
- Security fixes are made for the current major line; no older major line or long-term-support branch is promised unless a release explicitly announces one.
- Supported editions remain buildable with unchanged meaning while they are listed as supported. Edition deprecation requires at least two years' notice before removal.
- Bug reports should include the PotatoLang version, operating system and architecture, a minimal source example, and the exact command/output. Do not include secrets or private source in a public issue.
- CI, release artifacts, checksums, and the dependency SBOM are produced for every stable release. Maintainers should correct or withdraw a broken artifact and publish a patch release when needed.

## Cutting a release

1. Merge the release changes to `main`. Update `CHANGELOG.md`, the version in `potato_lang/Cargo.toml`, and `potato_lang/Cargo.lock` as needed.
2. Confirm generated diagnostics, spec fixtures, and documentation are current: `python3 scripts/codes.py --check`, `python3 scripts/spec.py verify`, and `uv run --no-project --with tiktoken==0.14.0 python3 scripts/docs.py verify`.
3. Review the CI, Yukon docs, Yukon ML, and Pages workflows on the commit to release. Resolve failures before tagging.
4. Create an annotated tag whose version matches the crate, for example `git tag -a v2.0.1 -m "PotatoLang 2.0.1"`, and push the commit and tag.
5. The Release workflow builds Linux x86-64 glibc and musl, Linux ARM64, macOS Intel and Apple silicon, and Windows x86-64 artifacts. Unix archives include the binary, `README.md`, `LANGUAGE.md`, `LICENSE`, `libpotatolang.a`, and the matching `ptl_rt` static archive(s). The workflow also packages the VS Code extension, writes a cargo-metadata SBOM, and publishes SHA-256 checksums.
6. Review the draft release notes and attached files. Download and verify at least one archive for each supported installer family, inspect `SHA256SUMS` and the SBOM, and confirm `potato --version`, `potato spec`, and (on Linux with GCC) a small `potato bake --to exe` example work. Publish/announce only after this review.

The workflow runs from the tag; never create a release by changing the tag to point at a different commit after publication. Publish a corrected patch version instead.

## Security reporting

**Owner action required before public launch:** replace this placeholder with a monitored private security contact or GitHub Security Advisories configuration: **[SECURITY CONTACT TO BE FILLED IN]**.

Until that contact is configured, do not put vulnerability details, exploit code, or sensitive user data in a public issue. The owner should add a response-time target and supported-version scope alongside the private contact.
