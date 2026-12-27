# EvalForge — agent guide

EvalForge is a Rust CLI that unit-tests AI agents. A YAML suite lists scenarios (one message or a conversation) with plain-English rules and tool-call rules. EvalForge sends the messages to the agent (a model on any provider with mock tools, an HTTP endpoint, or a program), grades the exchange (a judge for prose rules, which can be any of those three; exact code for tool rules), compares with the previous run, writes an HTML report, and exits non-zero on failure.

Read this file, then only the AGENTS.md of the module you are changing. Each lists its public API, invariants and change recipes, so you rarely need to read other modules' code.

## Commands

```sh
export PATH="/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH"   # macOS dev box
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test   # CI gates; must pass
cargo run --release -- run examples/support-bot.yaml -v                       # live run, needs Ollama + mimo-v2.6:9b
```

Unit tests need no network or model. Live runs need Ollama (`brew services start ollama`). `--no-default-features` builds without Bedrock (the AWS SDK adds ~6 MB); CI should check both builds.

## Module map

| Module | Purpose |
|---|---|
| `main.rs` | Entry only: SIGPIPE reset, parse CLI, map result to exit code (0 pass, 1 fail, 2 setup error). |
| `cli.rs` | clap types, no behaviour. |
| `domain.rs` | Shared vocabulary: `Turn`, `ToolCallRecord`, `Check`. Depends on nothing internal. |
| [`suite/`](src/suite/AGENTS.md) | Load and validate the YAML suite into typed config; `local`/`ci` targets; `ModelSpec`. |
| [`provider/`](src/provider/AGENTS.md) | Build a rig model from a `ModelSpec` (Ollama, OpenAI, Anthropic, Bedrock, Azure, …). The only provider-aware code. |
| [`agent/`](src/agent/AGENTS.md) | Talk to the agent under test; one `Session` per scenario. |
| [`grading/`](src/grading/AGENTS.md) | Turn an exchange into `Check`s: judge (model, HTTP or program) + exact tool checks. |
| [`history/`](src/history/AGENTS.md) | Save runs as JSON, load the previous run, classify regressions. |
| [`report/`](src/report/AGENTS.md) | Render one self-contained HTML report. |
| [`runner/`](src/runner/AGENTS.md) | The `run` command: orchestrate everything, terminal output. |

## Website

`site/` is the project website (plain HTML/CSS/JS, no build), deployed to https://sriram613.github.io/evalforge/ by `.github/workflows/site.yml` on every push to `main` that touches it. Its examples are real EvalForge output; keep them true when behaviour changes. Excluded from the crate. The link-preview image `site/og.png` (1200×630, also uploaded as the GitHub repo social preview) is a screenshot of `docs/og.html`; re-render it if the tagline changes.

## Dependency direction (keep it a DAG)

```
main → cli, runner               cli → suite
runner → suite, provider, agent, grading, history, report
report → history, domain        grading → agent, domain
agent → suite, domain           history → suite, domain
provider → suite
suite, domain → (nothing internal)
```

A new `use crate::x` that points up this graph is a design smell: move the shared type down (usually into `domain`).

## Releasing

Bump `version` in `Cargo.toml`, commit, push, then push a matching tag (`git tag -a v0.2.0 -m "..." && git push origin v0.2.0`). `.github/workflows/release.yml` publishes to crates.io with **trusted publishing** (no stored token; crates.io requires it for new versions, and only `v*` tags may use the `release` environment), creates the GitHub Release, and attaches binaries for 5 platforms as each build finishes. A build stuck in GitHub's macOS queue can be re-run alone. Running the workflow by hand builds without publishing.

## Conventions

- Follow the `rust-code-standards` skill (modules, SOLID, errors, tests, gates).
- `// RUST NOTE:` comments are deliberate: the maintainer is learning Rust. Keep them and add one when introducing a new language feature.
- Pass/fail is always computed in code; models only make per-rule yes/no calls with evidence.
- Every model, HTTP and process call has a timeout. Header values (secrets) are never printed or saved.
- README is the short landing page (keep it under ~1,000 words); detail lives in `docs/guide.md` (writing suites) and `docs/design.md` (design rules). Examples in all three are real output; mark any edits ("shortened"). A new feature gets a row in the README's "What you can test" table and a section in the guide.
- Update the touched module's AGENTS.md in the same commit as API, invariant or file changes.
