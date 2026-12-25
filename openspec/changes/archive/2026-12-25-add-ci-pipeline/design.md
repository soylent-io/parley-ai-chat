# Design

## Context

Workspace layout, platforms and testing strategy: `openspec/references/architecture.md`. Footprint targets: `openspec/config.yaml`. Repository: `soylent-io/parley-ai-chat` on GitHub. Motivation: see proposal.md.

## Goals / Non-Goals

**Goals:**
- Every PR is built, linted and tested on every supported OS/arch.
- License and advisory problems fail the build.
- A typical cached PR run finishes in under 15 minutes.
- Live provider APIs are never called on PRs.

**Non-Goals:**
- Packaging, signing and releases (add-installers).
- GUI end-to-end tests; UI logic is covered by `update` unit tests and `iced_test` view tests.

## Decisions

### Imported from Lurky
`ci.yml`, `.github/actions/linux-deps`, `.github/dependabot.yml`, `deny.toml`, `.config/nextest.toml` and `docs/ci.md` come from Lurky (`802abd2`, synced 2026-12-07, archived as `sync-lurky`) and pass locally (fmt, clippy for all targets, nextest, cargo-deny, actionlint). This change adds the contract-test workflow; the decisions below describe the imported setup. The first run on GitHub follows once the maintainer pushes; the tasks that need it stay open in tasks.md.

### Job layout
- `lint` (ubuntu-latest): `cargo fmt --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo deny check`. Fast fail before the matrix.
- `test` matrix (needs `lint`):

  | runner | target |
  |---|---|
  | `macos-latest` | `aarch64-apple-darwin` |
  | `macos-latest` (Rosetta 2, `CARGO_BUILD_TARGET`) | `x86_64-apple-darwin` |
  | `windows-latest` | `x86_64-pc-windows-msvc` |
  | `ubuntu-latest` | `x86_64-unknown-linux-gnu` |

  Steps: `cargo nextest run --workspace --locked --profile ci`, JUnit upload, `cargo build --release -p parley-app`.
- `fail-fast: false` so one OS failure does not hide others.

No Intel runner (GitHub retires them in August 2027): the x86_64 job builds for `x86_64-apple-darwin` on Apple Silicon and runs the tests under Rosetta 2, with its own cache key.

### Linux dependencies
Installed via apt in one composite action (`.github/actions/linux-deps`) so `release.yml` reuses it: `pkg-config libfontconfig1-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev libxss-dev libdbus-1-dev libgl1-mesa-dev` (`libdbus` also serves the Secret Service keychain backend).

### Headless tests
UI tests call `update` directly and use `iced_test` (headless, tiny-skia), so no display or Xvfb is needed. Platform adapters are tested through fakes; tests touching real OS services (keychain, Dock hooks, dialogs) are `#[ignore]`d. Provider tests use wiremock fixtures.

### Contract tests
`contract.yml` (`workflow_dispatch` only, ubuntu-latest) runs `cargo test --workspace --locked --test live -- --ignored --show-output`. Never triggered by PRs. Forks don't get repository secrets; anyone with write access can use them from a branch, which is accepted for test keys (alternative: a GitHub environment limited to `main`, a repository setting).

- **Only `tests/live.rs` targets, not every `#[ignore]`d test:** a plain `--ignored` run would also run the redraw benchmark, the OS keychain test (no Secret Service on the runner) and the `ignore`d doc examples. A provider crate puts its live tests in `tests/live.rs`. Until change 5 is merged no such target exists and the workflow fails ("no test target named `live`") instead of passing with nothing tested.
- **`--show-output`:** the test harness hides the output of passing tests, and a skip passes; without it the skip messages would not appear.
- **All seven `dot.env` keys are mapped from repository secrets now**, including those of changes 6 and 23. An unset secret becomes an empty variable, which `test_env` treats as missing, so later changes only add tests. The keys are set only on the test step, not on the build or on third-party actions. The build cache is saved even when a live test fails.
- **`OLLAMA_BASE_URL` is not passed:** no Ollama server is reachable from the runner, so its test skips.

### cargo-deny
`deny.toml`:
- Licenses allow-list: 0BSD, MIT, Apache-2.0, BSD-2/3-Clause, BSL-1.0, CC0-1.0, ISC, Zlib, Unicode-3.0, MPL-2.0; add-provider-framework adds CDLA-Permissive-2.0 (webpki roots) when reqwest arrives. No copyleft exceptions: iced is MIT.
- Advisories: deny vulnerabilities, unmaintained (all, not only direct) and yanked crates, with reviewed exceptions listed inline.
- Sources: crates.io only.

### Caching and concurrency
`Swatinem/rust-cache@v2` keyed by OS + target. `concurrency: { group: ci-${{ github.ref }}, cancel-in-progress: true }`. Tools via `taiki-e/install-action` (nextest, cargo-deny), prebuilt.

### Actions pinning and permissions
Third-party actions pinned to full commit SHAs; Dependabot keeps them current. Workflow `permissions: contents: read`.

### Dependabot
Weekly updates for `cargo` (minor/patch grouped; `objc2*` ignored because it must match winit's versions; iced upgrades are dedicated changes) and `github-actions`.

## Risks / Trade-offs

- [macOS runners are slow] → Intel job can be limited to `main` pushes and PRs touching `crates/parley-platform` or `Cargo.lock` if cost becomes an issue.
- [iced compile times] → rust-cache; dev-profile `opt-level = 1` for dependencies.
