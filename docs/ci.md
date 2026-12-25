# CI

`.github/workflows/ci.yml` runs on pushes to `main` and on pull requests. A newer push to the same branch cancels the running workflow.

## Jobs

| Job | Runner | Steps |
|---|---|---|
| `lint` | `ubuntu-latest` | `cargo fmt --check`, clippy with `-D warnings`, `cargo deny check` |
| `test (aarch64-apple-darwin)` | `macos-latest` | nextest, release build |
| `test (x86_64-pc-windows-msvc)` | `windows-latest` | same |
| `test (x86_64-unknown-linux-gnu)` | `ubuntu-latest` | same |
| `test (x86_64-apple-darwin)` | `macos-latest` | nextest (under Rosetta 2) and release build for x86_64 |

The `test` jobs start after `lint` passes and don't cancel each other when one fails. Each uploads its JUnit report (`junit-<target>`).

No job uses an Intel runner (GitHub retires them in August 2027). The x86_64 macOS job sets `CARGO_BUILD_TARGET` on Apple Silicon and installs Rosetta 2 if the image lacks it. Each `test` job caches under its own key (the target), since both macOS jobs share runner OS and architecture.

Linux system packages come from the composite action `.github/actions/linux-deps`, which other workflows reuse. Actions are pinned to commit SHAs; Dependabot (`.github/dependabot.yml`) updates them and Cargo dependencies weekly. cargo-deny and cargo-nextest versions are pinned in `ci.yml` and bumped by hand.

## Contract tests

`.github/workflows/contract.yml` runs the live provider tests on `ubuntu-latest`. It starts only by hand (Actions → Contract tests → Run workflow), so pull requests never call live providers. GitHub withholds repository secrets from forks; anyone who can push a branch can use them in a workflow.

Live tests are `#[ignore]`d tests in `tests/live.rs` of their crate and take keys with `require_env!`. Other `#[ignore]`d tests (benchmarks, OS keychain) don't belong there and don't run in this workflow.

Keys come from repository secrets (Settings → Secrets and variables → Actions) with the names from `dot.env`. A test without its key is skipped and names it in the log, so check there what a green run tested. Ollama is always skipped: it needs a local server. When `dot.env` gains a provider key, add it to `contract.yml` too.

The same tests locally, with keys from `.env`:

```bash
cargo test --workspace --locked --test live -- --ignored --show-output
```

## Release

`.github/workflows/release.yml` builds the installers for `v*` tags; see [release.md](release.md).

## Run locally

Tools: see "Build from source" in the README. Then:

```bash
cargo fmt --all --check
```

```bash
cargo deny --locked check
```

```bash
cargo clippy --workspace --all-targets --locked -- -D warnings
```

```bash
cargo nextest run --workspace --locked
```

x86_64 macOS tests on an Apple Silicon Mac (needs Rosetta 2 and `rustup target add x86_64-apple-darwin`):

```bash
cargo nextest run --workspace --locked --target x86_64-apple-darwin
```

`--profile ci` also writes `target/nextest/ci/junit.xml` (profile in `.config/nextest.toml`).

Clippy for another OS (check only; needs the target from the README):

```bash
cargo clippy --workspace --all-targets --locked --target x86_64-pc-windows-msvc -- -D warnings
```

The TLS library (aws-lc) also compiles C code for the target, so clippy for Windows from another OS needs a C compiler for it, such as `clang-cl` with the Windows SDK.

To lint the workflows, run `actionlint` in the repository root (uses ShellCheck when installed).

## cargo-deny

`deny.toml` allows only the permissive licenses it lists, denies vulnerable, unmaintained and yanked crates and allows crates.io as the only source. Reviewed advisory exceptions go into `[advisories] ignore` with a reason.

## Branch protection

A maintainer sets every job in the table above as a required status check on `main` (Settings → Branches).
