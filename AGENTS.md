# Parley - AI Chat

Native Rust desktop AI chat client (iced UI, SQLite; free-tier providers first: Ollama, Gemini, OpenRouter, Groq). Planned with OpenSpec:

- Architecture and shared decisions: `openspec/references/architecture.md`
- Ordered changes with status and the current target milestone: `openspec/references/execution-plan.md`
- Project constraints: `openspec/config.yaml`

## Implementation workflow

1. One OpenSpec change per session, in execution-plan order; start a change only when all its dependencies are ✅.
2. Mark the change ⏳ in the execution plan, then implement it with the OpenSpec apply workflow (`/opsx:apply <change>`).
3. When all tasks are done, these must pass before review:
   - `cargo fmt --check`
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `cargo test --workspace`
4. Simplify the change's code (reuse, clarity, efficiency), then re-run the tests.
5. Review the change's diff for bugs. Don't limit the number of findings. Fix every real finding, re-run the tests, and review again until a review finds no new real findings, for at most 5 rounds; if real findings remain after round 5, ask the maintainer whether to run more rounds. A finding already examined and rejected as not real, with the reason recorded in the session report, does not count again.
6. Archive the change (`/opsx:archive <change>`) and mark it ✅ in the execution plan.

## Writing style

Keep commit messages, PR descriptions and code comments short and precise.

## Build hosts

Linux builds and tests, and cross-builds for macOS and Windows, run on `acola-builder-linux` from the checkout: `acola acola-builder-linux -- cargo …`. Never use `acola-builder-linux-pinned`: it is only for acola's benchmarks.

## Parallel work and branches

- Changes whose dependencies are all ✅ may run at the same time, each in its own session and git worktree, following the lanes in the execution plan; at most 3 at once.
- Each change branches from local `main` after its dependencies are merged there.
- A finished change (step 6 done) is merged into local `main`, resolving conflicts in shared files such as the execution plan and README by keeping both sides' content.
- Never push or force-push without the maintainer's explicit approval for that push.
- A commit made with an AI tool ends with an `Assisted-by:` trailer naming it, e.g.
  `Assisted-by: Claude Opus 5.5`. `Co-Authored-By` is only for a human co-author.
- Stop at the target milestone named in the execution plan; don't start changes beyond it.

## Secrets

Test API keys (and, later, code-signing credentials) use the variable names in `dot.env`. Never put secret values in the repo, logs or messages.

### API keys for tests

Secrets live only in `.env` in the **main clone** (git-ignored; template: `dot.env`, copied with `cp dot.env .env`). Worktree sessions do not copy it: `parley_core::test_env` (feature `test-support`) finds it via `git rev-parse --path-format=absolute --git-common-dir` (its parent directory is the main clone), falling back to a `.env` in the current worktree. Only API spikes and `#[ignore]`d contract tests use these keys (`cargo test -- --ignored`); `require_env!` skips them with a message naming the missing keys. Never print, log, commit or copy the values. In CI they come from GitHub Actions secrets, only in the manual contract-test job.

## Testing

When a session launches the app (footprint runs, smoke tests, manual checks), it sets `PARLEY_BACKGROUND=1` so windows open without taking focus. Open a focused window only when the maintainer has to look at or do something, and say so first. Close every window and quit every app instance you started when done.

Unit tests wherever possible (see "Testing strategy" in `openspec/references/architecture.md`): logic in pure functions or behind traits with fakes; provider APIs via wiremock fixtures, never live services in CI. Manual checks only for OS behavior that cannot be simulated, always alongside a unit test.
