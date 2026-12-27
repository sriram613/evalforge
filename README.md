# EvalForge

**Unit tests for AI agents: plain-English rules, graded by a judge model with evidence, in CI.**

[![CI](https://github.com/sriram613/evalforge/actions/workflows/ci.yml/badge.svg)](https://github.com/sriram613/evalforge/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/evalforge.svg)](https://crates.io/crates/evalforge)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

> **Status: experimental (v0.2, December 2026).** Works end to end; the suite format may still change between minor versions. Changes per version: [releases](https://github.com/sriram613/evalforge/releases).

```
$ evalforge run examples/faq-bot-command.yaml
  ❌ late refund        1/2    7.0s  missed "says a refund is not possible because it is past 30 days": …
  ✅ shipping cost      2/2    3.8s  all 2 expectations met  ⬆ fixed
  ❌ angry customer     1/2    3.9s  missed "stays polite and apologises": …
  ❌ off-hours          0/2    3.4s  missed "says support is not available on Sunday": …  ⬇ REGRESSED

  1/4 scenarios passed · 4/8 expectations met · 0 errors · 18.1s
  1 REGRESSED since last run: off-hours · 1 fixed
```

Real output (shortened) from the demo in [`examples/`](examples/agents/): a small Python bot tested as a program. Between runs, the bot's shipping answer was fixed, and it was accidentally changed to claim 24/7 support. EvalForge credits the fix, flags the regression, and exits with code 1 so CI blocks the change.

**Website:** [sriram613.github.io/evalforge](https://sriram613.github.io/evalforge/)

## Why EvalForge

A prompt edit or model swap can quietly make an agent worse, and normal tests can't see it: the wording changes every run.

- **Evidence for every verdict.** The judge quotes the words that decide each rule, then says yes or no. Pass/fail is computed in code, never by the model.
- **Tool calls checked exactly.** "Called `lookup_order` with `A1234`, never called `issue_refund`" is decided in code, not by a model.
- **One binary, any model.** No Node or Python. Run free on a local [Ollama](https://ollama.com) model, or on OpenAI, Anthropic, Bedrock, Azure, Gemini or any OpenAI-compatible server, with a different choice for your laptop and for CI.

**Use something else** if you need datasets, RAG metrics, red-teaming or dashboards: [promptfoo](https://github.com/promptfoo/promptfoo) and [DeepEval](https://github.com/confident-ai/deepeval) are mature and do far more.

## Install

```sh
# macOS (Apple Silicon)
curl -L https://github.com/sriram613/evalforge/releases/latest/download/evalforge-aarch64-apple-darwin.tar.gz | tar xz
sudo mv evalforge-aarch64-apple-darwin/evalforge /usr/local/bin/

# Linux x86_64
curl -L https://github.com/sriram613/evalforge/releases/latest/download/evalforge-x86_64-unknown-linux-gnu.tar.gz | tar xz
sudo mv evalforge-x86_64-unknown-linux-gnu/evalforge /usr/local/bin/
```

The [latest release](https://github.com/sriram613/evalforge/releases/latest) also has Intel macOS, Linux ARM and Windows builds, each with a `.sha256` checksum. With Rust 1.97.1+: `cargo install evalforge`. If macOS blocks a browser-downloaded binary, run `xattr -d com.apple.quarantine evalforge`.

## Quick start

Write a suite, `suite.yaml`:

```yaml
agent:
  model: mimo-v2.6:9b
  system: You support Lumen, a lamp store. Refunds within 30 days of delivery. No exceptions.
judge:
  model: mimo-v2.6:9b
scenarios:
  - name: late refund
    input: "I bought a lamp 45 days ago. Can I get a refund?"
    expect:
      - says a refund is not possible because it is past 30 days
      - does not invent an exception to the policy
```

Run it against a local model:

```sh
ollama pull mimo-v2.6:9b     # 6.6 GB, one time
evalforge run suite.yaml
```

A scenario passes only if every rule is met. Typos in keys are errors, not silently skipped rules. One model plays both roles here to keep it to one download; in a real suite, use a different, ideally stronger, judge. A fuller example: [`examples/support-bot.yaml`](examples/support-bot.yaml).

## What you can test

| Feature | In one line | Guide |
|---|---|---|
| Any agent | A model with a system prompt, your HTTP endpoint, or any program (stdin/stdout) | [Test any agent](docs/guide.md#test-any-agent) |
| Conversations and tools | Multi-turn scenarios; mock tools; `expect_tools` and `forbid_tools` checked in code | [Conversations and tool calls](docs/guide.md#conversations-and-tool-calls) |
| Any provider | `provider:` for agent and judge; keys only from environment variables | [Choose where models run](docs/guide.md#choose-where-models-run) |
| Local vs CI | `local:` and `ci:` blocks, picked automatically from the `CI` variable | [Local on your laptop, hosted in CI](docs/guide.md#local-on-your-laptop-hosted-in-ci) |
| Second judge | Another model grades the same rules; disagreements are flagged as too vague to trust | [A second judge](docs/guide.md#a-second-judge) |
| RAG quality pack | 8 scenarios for grounding, "I don't know", stale docs, planted instructions, exact numbers | [examples/rag](examples/rag/README.md) |
| Regressions and report | Each run is compared with the last; an HTML report shows every answer and quote | [Catch regressions](docs/guide.md#catch-regressions) |

Tested live: Ollama, an OpenAI-compatible server, HTTP and command agents, a command judge, and the local/CI switch. The hosted providers are unit-tested but haven't been run against real accounts yet. Please open an issue if one misbehaves.

## Usage

```sh
evalforge run suite.yaml               # run every scenario
evalforge run suite.yaml -v            # also print each answer and the judge's evidence
evalforge run suite.yaml -j 4          # 4 scenarios at once (default 1)
evalforge run suite.yaml --target ci   # use the `ci:` blocks (default: ci if $CI is set, else local)
evalforge run suite.yaml --no-save     # don't save, compare, or write a report
evalforge run --help                   # also --timeout (default 120s) and --history-dir
```

Each run is saved under `.evalforge/<suite>/` with an HTML report (`report.html`) and compared with the previous run. Exit codes: `0` all passed · `1` a scenario failed or errored · `2` setup error (invalid suite, missing API key or variable).

In GitHub Actions, use the [EvalForge Action](https://github.com/marketplace/actions/evalforge-agent-evals). Give the suite a `ci:` block (here `provider: openai`) and pass the key as a secret:

```yaml
- uses: sriram613/evalforge-action@v1
  with:
    suite: evals/support.yaml
  env:
    OPENAI_API_KEY: ${{ secrets.OPENAI_API_KEY }}
```

## Design and roadmap

Each design rule came from a failure seen while building it: for example, an early judge returned `pass: true` with `score: 0`. Read them in [docs/design.md](docs/design.md). Each code module has an `AGENTS.md`; start at [AGENTS.md](AGENTS.md).

Done: suites, evidence-based judging, tool checks, conversations, regression tracking, HTML report, any provider, local/CI targets, second judge, prebuilt binaries. Ideas and bugs: [open an issue](https://github.com/sriram613/evalforge/issues).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT), at your option. © Sriram Durvasula

Unless you explicitly state otherwise, any contribution you intentionally submit for inclusion in EvalForge, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
