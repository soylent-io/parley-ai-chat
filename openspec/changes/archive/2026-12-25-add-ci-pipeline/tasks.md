# Tasks

Unticked tasks are implemented; their check on GitHub is open. First green run on `main`: 2026-12-25 (5e9521c).

## 1. Lint job

- [ ] 1.1 Add `.github/workflows/ci.yml` with `lint` job (fmt check, clippy `-D warnings`, `--locked`), `permissions: contents: read`, concurrency cancel (imported from Lurky); verify a PR with a formatting error fails the job (locally `cargo fmt --all --check` fails on a formatting error)
- [x] 1.2 Add `deny.toml` (permissive license allow-list, advisories, sources) and `cargo deny check` step (imported); verified it passes on the current lockfile; verified in a scratch copy that it fails when a GPL crate is added

## 2. Test matrix

- [x] 2.1 `.github/actions/linux-deps` (imported); verify the Linux job builds `parley-app` on GitHub
- [x] 2.2 `test` matrix (imported: macos-latest arm64, macos-latest x86_64 under Rosetta, windows-latest, ubuntu-latest) running `cargo nextest run --workspace --locked --profile ci` with `fail-fast: false`; verify all four jobs pass on `main`
- [x] 2.3 `.config/nextest.toml` (imported) and JUnit upload; verify the report appears on a run (the file is written locally)
- [ ] 2.4 `Swatinem/rust-cache` and `taiki-e/install-action` (imported); verify a second run on the same branch restores the cache

## 3. Contract tests

- [ ] 3.1 Add `.github/workflows/contract.yml` (`workflow_dispatch` only) running the `tests/live.rs` targets (`cargo test --workspace --locked --test live -- --ignored --show-output`) with the `dot.env` key names from secrets; verify a manual run passes with no secrets set (tests report skipped) and the workflow has no PR trigger (workflow added, no PR trigger, skip output checked locally; the manual run also needs change 5)

## 4. Maintenance

- [x] 4.1 Actions pinned to commit SHAs and `.github/dependabot.yml` (imported); verify Dependabot shows both ecosystems in the repo Insights tab (pinned SHAs checked against their tags)
- [x] 4.2 `docs/ci.md` (imported): add the contract-test workflow; verified the local commands run as written (macOS x86_64 on an Intel Mac, not under Rosetta; the live-test command with a temporary `tests/live.rs`, since change 5 adds the real one)
