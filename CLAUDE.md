# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project overview

**libtea-rs** is an independent Rust implementation of the consumer side of the Transparency Exchange API (TEA) 1.0.0, maintained under sbomify. It is the Rust counterpart of [py-libtea](https://github.com/sbomify/py-libtea). Apache-2.0.

```text
libtea-cli       crates/tea-cli     the `libtea` binary: commands, offline conformance report
  -> libtea-client crates/tea-client  async HTTP: discovery, auth, retries, cache, downloads, signatures
       -> libtea-core crates/tea-core   no I/O: TEI, versions, models, checksums, destination policy, purl/vers/CLE
libtea-doctests  crates/doctests    unpublished; compiles the README snippets
fuzz/            cargo-fuzz targets with committed corpora (outside the workspace)
```

`docs/architecture.md` has the request path, timeouts and extensibility rules; `docs/security.md` the threat model.

## Commands

The gate from `CONTRIBUTING.md`; all of it must pass before a pull request:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --all-targets --all-features --locked
cargo test --workspace --doc --all-features --locked
cargo +1.89.0 test --workspace --all-targets --all-features --locked    # MSRV
RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps --locked
./scripts/check-non-exhaustive-guards.sh
cargo deny check
```

Also gating in CI: `cargo audit`, `cargo semver-checks`, coverage (`cargo llvm-cov --workspace --all-features --locked --summary-only --fail-under-lines 90`) and fuzzing (`(cd fuzz && cargo +nightly fuzz run <target> -- -max_total_time=30)`). After editing a workflow or shell script, run `actionlint` and `shellcheck scripts/*.sh scripts/action/*.sh`.

Single test: `cargo test -p libtea-core --test constructors`, or `cargo test -p libtea-client --test auth -- token`. Some `tea-cli` tests drive shell scripts that use `sort`/`comm`; run them with `LC_ALL=C` as CI does.

## Versioning: CalVer

Every sbomify repository uses CalVer **`YY.MM.MICRO`** ([ADR-0002](https://github.com/sbomify/adr/blob/master/0002-adopt-calver-versioning.md)):

- `YY`: two-digit year. `MM`: month, **never zero-padded** (`26.7.0`, not `26.07.0`, which is invalid SemVer). `MICRO`: release counter within the month, from 0.
- One version for the whole workspace, in `[workspace.package]` of the root `Cargo.toml`. `libtea-core`, `libtea-client` and `libtea-cli` inherit it (`version.workspace = true`), and `[workspace.dependencies]` names the same version. Never give a crate its own version.
- Releases are tagged `v<version>` (for example `v26.12.0`) on a `master` commit. `scripts/check-release-tag.sh` rejects a tag that is not CalVer or differs from the workspace version; the tag starts `.github/workflows/release.yml`. The old `libs-v*` tags and the 0.x versions are history; do not create new ones.
- The release PR sets the version to the release month and runs `cargo update -w` here and in `fuzz/`, so both lock files follow. The full process is `docs/release-checklist.md`.
- The version says when, not what. There is no SemVer compatibility contract, so any API break in `libtea-core` or `libtea-client` is marked **breaking** in `CHANGELOG.md` and the release notes. `cargo semver-checks` still runs and shows what changed.

## Practices

- **`master` is the primary branch.** Workflows, scripts and docs refer to `master`; `main` only appears for upstream repositories (the TEA spec).
- **Commits are signed** (SSH or GPG) and **signed off** (`git commit -s`, DCO; the sign-off matches the author). PRs are merged with merge commits only.
- **One concern per pull request**, with the PR template filled in. A fix comes with a test that fails without it. Never weaken a check, skip a test or loosen a policy test to get green.
- **Changelog.** Every user-visible change gets a line under `## Unreleased` in `CHANGELOG.md`, naming the crate (and **Experimental** items as such).
- **Lock files** are changed only with Cargo (`cargo update`, `cargo update -w`); never edit `Cargo.lock` or `fuzz/Cargo.lock` by hand.
- **Pinned supply chain.** Every third-party action is pinned by full commit SHA with a `# vX.Y.Z` comment, tool versions are exact (`docs/release-pins.md`, enforced by `scripts/check-pins.sh` and `crates/tea-cli/tests/workflow_policy.rs`). Workflows start with `permissions: {}` or read-only and grant per job.
- **Public repository.** Commit messages, branch names, PR titles and bodies are public and their edit history stays visible: no internal tracker ids, customer or usage figures, real names or emails, or logs from real data. Fixtures use `example.com`.
- **Pull requests** are watched for review comments (Copilot included); fix them and resolve the threads.

## Code rules

- `#![forbid(unsafe_code)]` and `#![warn(missing_docs)]` in every crate. MSRV 1.89, edition 2021; keep `rust-version` and the `rust 1.89.0` CI job in step.
- `libtea-core` does no I/O: no Tokio, reqwest, filesystem or process-global state.
- Public structs and enums are `#[non_exhaustive]`. Each new public type gets a `Guard`/`Control` doctest pair in its crate's `non_exhaustive_guards.rs` (`scripts/check-non-exhaustive-guards.sh`). Values are built with `new(...)` constructors taking the schema's required fields; optional fields are set afterwards.
- OpenAPI enums keep unknown values (`Other(String)`); unknown TEI types and checksum algorithms parse and stay valid.
- Every URL the client contacts passes `DestinationPolicy`, including DNS answers. The bearer token is sent only under the versioned API prefix. Downloads stream through a size cap and are hashed after content decoding.
- The pinned TEA specification is vendored under `spec/` with hashes (`spec/PINNED.md`, `spec/RE-PINNING.md`); change it only by re-pinning.

## Docs

`docs/` holds the user and maintainer documentation (auth, cache, CLI JSON and exit codes, compatibility, installing, interop runs, lock file, release checklist and pins, security) and `docs/design/` the design records. `SKILLS.md` documents the CLI for agents and is checked by tests.
