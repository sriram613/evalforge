# EvalForge — agent guide

EvalForge is a Rust CLI that unit-tests AI agents. A YAML suite lists scenarios (one message or a conversation) with plain-English rules and tool-call rules. EvalForge sends the messages to the agent (an Ollama model with mock tools, an HTTP endpoint, or a program), grades the exchange (a judge model for prose rules, exact code for tool rules), compares with the previous run, writes an HTML report, and exits non-zero on failure.

Read this file, then only the AGENTS.md of the module you are changing. Each lists its public API, invariants and change recipes, so you rarely need to read other modules' code.

## Commands

```sh
export PATH="/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH"   # macOS dev box
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test   # CI gates; must pass
cargo run --release -- run examples/support-bot.yaml -v                       # live run, needs Ollama + mimo-v2.6:9b
```

Unit tests need no network or model. Live runs need Ollama (`brew services start ollama`).

## Module map

| Module | Purpose |
|---|---|
| `main.rs` | Entry only: SIGPIPE reset, parse CLI, map result to exit code (0 pass, 1 fail, 2 setup error). |
| `cli.rs` | clap types, no behaviour. |
| `domain.rs` | Shared vocabulary: `Turn`, `ToolCallRecord`, `Check`. Depends on nothing internal. |
| [`suite/`](src/suite/AGENTS.md) | Load and validate the YAML suite into typed config. |
| [`agent/`](src/agent/AGENTS.md) | Talk to the agent under test; one `Session` per scenario. |
| [`grading/`](src/grading/AGENTS.md) | Turn an exchange into `Check`s: judge model + exact tool checks. |
| [`history/`](src/history/AGENTS.md) | Save runs as JSON, load the previous run, classify regressions. |
| [`report/`](src/report/AGENTS.md) | Render one self-contained HTML report. |
| [`runner/`](src/runner/AGENTS.md) | The `run` command: orchestrate everything, terminal output. |

## Dependency direction (keep it a DAG)

```
main → cli, runner
runner → suite, agent, grading, history, report
report → history, domain        grading → suite, domain
agent → suite, domain           history → domain
suite, domain → (nothing internal)
```

A new `use crate::x` that points up this graph is a design smell: move the shared type down (usually into `domain`).

## Conventions

- Follow the `rust-code-standards` skill (modules, SOLID, errors, tests, gates).
- `// RUST NOTE:` comments are deliberate: the maintainer is learning Rust. Keep them and add one when introducing a new language feature.
- Pass/fail is always computed in code; models only make per-rule yes/no calls with evidence.
- Every model, HTTP and process call has a timeout. Header values (secrets) are never printed or saved.
- README examples are real output; mark any edits ("shortened").
- Update the touched module's AGENTS.md in the same commit as API, invariant or file changes.
