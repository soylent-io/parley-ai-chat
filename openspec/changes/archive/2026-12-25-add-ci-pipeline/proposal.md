# Proposal

## Why

The app targets three operating systems and two macOS architectures; breakage on a platform nobody runs locally must surface on every pull request, not at release time. License rules also need an automatic check.

## What Changes

Most files were imported from Lurky on 2026-12-07 (archived change `sync-lurky`); this change gets them green on GitHub and adds the contract tests.

- `.github/workflows/ci.yml` running on pushes to `main` and on pull requests:
  - `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo nextest run --workspace` on macOS (arm64, and x86_64 under Rosetta 2), Windows x64 and Linux x64
  - `cargo-deny` for licenses, advisories, bans and sources
- `.github/workflows/contract.yml`: manually triggered `#[ignore]`d provider contract tests (`tests/live.rs`) with API keys from GitHub Actions secrets.
- Build caching (`Swatinem/rust-cache`) and cancellation of superseded runs.
- Dependabot for Cargo dependencies and GitHub Actions.

## Capabilities

### New Capabilities

None. Tooling only; no user-visible behavior changes, so this change sets `skip_specs: true`.

### Modified Capabilities

None.

## Impact

- New files: `.github/workflows/ci.yml`, `.github/workflows/contract.yml`, `.github/actions/linux-deps/action.yml`, `.github/dependabot.yml`, `deny.toml`, `.config/nextest.toml`, `docs/ci.md`.
- Repository secrets for contract tests use the names in `dot.env`.
- Branch protection on `main` should require the CI jobs (repository setting, done by a maintainer).
- add-installers extends this setup with `release.yml`.
