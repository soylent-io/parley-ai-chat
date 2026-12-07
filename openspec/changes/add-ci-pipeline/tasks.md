# Tasks

## 1. Lint job

- [x] 1.1 Add `.github/workflows/ci.yml` with `lint` job (fmt check, clippy `-D warnings`, `--locked`), `permissions: contents: read`, concurrency cancel (imported from Lurky); verify a PR with a formatting error fails the job
- [x] 1.2 Add `deny.toml` (permissive license allow-list, advisories, sources) and `cargo deny check` step (imported); verified it passes on the current lockfile; verify it fails when a GPL crate is added in a test branch

## 2. Test matrix

- [ ] 2.1 `.github/actions/linux-deps` (imported); verify the Linux job builds `parley-app` on GitHub
- [ ] 2.2 `test` matrix (imported: macos-latest arm64, macos-latest x86_64 under Rosetta, windows-latest, ubuntu-latest) running `cargo nextest run --workspace --locked --profile ci` with `fail-fast: false`; verify all four jobs pass on `main`
- [ ] 2.3 `.config/nextest.toml` (imported) and JUnit upload; verify the report appears on a run
- [ ] 2.4 `Swatinem/rust-cache` and `taiki-e/install-action` (imported); verify a second run on the same branch restores the cache

## 3. Contract tests

- [ ] 3.1 Add `.github/workflows/contract.yml` (`workflow_dispatch` only) running `cargo test --workspace -- --ignored` with the `dot.env` key names from secrets; verify a manual run passes with no secrets set (tests report skipped) and the workflow has no PR trigger

## 4. Maintenance

- [ ] 4.1 Actions pinned to commit SHAs and `.github/dependabot.yml` (imported); verify Dependabot shows both ecosystems in the repo Insights tab
- [ ] 4.2 `docs/ci.md` (imported): add the contract-test workflow; verify the local commands run as written
