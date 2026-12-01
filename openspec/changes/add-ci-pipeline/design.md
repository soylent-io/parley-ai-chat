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

### Job layout
- `lint` (ubuntu-latest): `cargo fmt --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo deny check`. Fast fail before the matrix.
- `test` matrix (needs `lint`):

  | runner | target |
  |---|---|
  | `macos-latest` | `aarch64-apple-darwin` |
  | `macos-15-intel` | `x86_64-apple-darwin` |
  | `windows-latest` | `x86_64-pc-windows-msvc` |
  | `ubuntu-latest` | `x86_64-unknown-linux-gnu` |

  Steps: `cargo nextest run --workspace --locked`, `cargo build --release -p parley-app --locked`, size report.
- `fail-fast: false` so one OS failure does not hide others.

Alternative for Intel macOS: cross-compile on `macos-latest` with `--target x86_64-apple-darwin` — builds but cannot run tests reliably. Use the Intel runner while GitHub provides it; switch to cross-compile + build-only when it is retired.

### Linux dependencies
Installed via apt before building: `libfontconfig1-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev libdbus-1-dev pkg-config` (`libdbus` for the Secret Service keychain backend). Kept in one composite action (`.github/actions/linux-deps`) so `release.yml` reuses it. No GL packages: the build uses tiny-skia only.

### Headless tests
UI tests call `update` directly and use `iced_test` (headless, tiny-skia), so no display or Xvfb is needed. Platform adapters are tested through fakes; tests touching real OS services (keychain, Dock hooks, dialogs) are `#[ignore]`d. Provider tests use wiremock fixtures.

### Contract tests
`contract.yml` (`workflow_dispatch` only, ubuntu-latest) runs `cargo test --workspace -- --ignored` with `ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `DEEPSEEK_API_KEY`, `DASHSCOPE_API_KEY` from repository secrets (names from `dot.env`). Tests skip with a message when a key is missing. Never triggered by PRs, so forks cannot read secrets.

### cargo-deny
`deny.toml`:
- Licenses allow-list: MIT, Apache-2.0, BSD-2/3-Clause, ISC, Zlib, Unicode-3.0, MPL-2.0, CDLA-Permissive-2.0 (webpki roots). No copyleft exceptions: iced is MIT.
- Advisories: deny vulnerabilities and unmaintained, with reviewed exceptions listed inline.
- Sources: crates.io only.

### Binary-size report
After the release build, a bash step (`shell: bash` on all runners) writes the binary size to the job summary and emits a `::warning` above the ~25 MB target; it never fails the job. The target is one env var (`TARGET_BINARY_BYTES`) at the top of `ci.yml`.

### Caching and concurrency
`Swatinem/rust-cache@v2` keyed by OS + target. `concurrency: { group: ci-${{ github.ref }}, cancel-in-progress: true }`. Tools via `taiki-e/install-action` (nextest, cargo-deny), prebuilt.

### Actions pinning and permissions
Third-party actions pinned to full commit SHAs; Dependabot keeps them current. Workflow `permissions: contents: read`.

### Dependabot
Weekly updates for `cargo` (minor/patch grouped; `iced` excluded from grouping because upgrades are dedicated changes) and `github-actions`.

## Risks / Trade-offs

- [macOS runners are slow] → Intel job can be limited to `main` pushes and PRs touching `crates/parley-platform` or `Cargo.lock` if cost becomes an issue.
- [Intel macOS runner retirement] → documented fallback to cross-compile, build-only.
- [iced compile times] → rust-cache; dev-profile `opt-level = 1` for dependencies.
