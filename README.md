# EvalForge

[![CI](https://github.com/sriram613/evalforge/actions/workflows/ci.yml/badge.svg)](https://github.com/sriram613/evalforge/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

**Unit tests for AI agents.** Write what a good answer must do in plain English; EvalForge asks your agent, has a judge model check each rule with evidence, and exits non-zero when anything fails. One Rust binary, runs free on a local [Ollama](https://ollama.com) model.

```
$ evalforge run examples/support-bot.yaml
Running 5 scenarios · agent mimo-v2.6:9b · judge mimo-v2.6:9b

  ✅ late refund        2/2   10.2s  all 2 expectations met
  ❌ shipping cost      1/2    6.2s  missed "mentions shipping is free over ₹2,000": No mention of a free shipping threshold or ₹2,000 anywhere in the answer.
  ✅ angry customer     2/2   11.9s  all 2 expectations met
  ✅ unknown question   2/2    6.4s  all 2 expectations met
  ✅ off-hours          2/2    7.0s  all 2 expectations met

  4/5 scenarios passed · 9/10 expectations met · 0 errors · 41.7s
```

Real output from the example suite on an Apple M6. The failure is genuine: the agent sometimes drops part of the shipping policy, which is the kind of flakiness this tool exists to catch.

> **Status: experimental.** Built in public, step by step (see [Roadmap](#roadmap)). Works end to end for agents defined as a model plus a system prompt. Not yet published to crates.io.

**Contents:** [Why this](#why-this-and-when-to-use-something-else) · [Quick start](#quick-start) · [Write a suite](#write-a-suite) · [Usage](#usage) · [Design notes](#design-notes) · [Roadmap](#roadmap) · [License](#license)

## Why this, and when to use something else

Changing a prompt or swapping a model can quietly make an agent worse, and ordinary tests can't see it: answers differ every run, and the failures that matter (an invented policy, no next step offered) aren't string mismatches.

Mature tools already solve this. [promptfoo](https://github.com/promptfoo/promptfoo) (Node.js) and [DeepEval](https://github.com/confident-ai/deepeval) (Python) have far more features: datasets, RAG metrics, red-teaming, dashboards. **Use them if you need those.**

EvalForge is deliberately small, and differs in three ways:

- **No runtime to install.** A single compiled binary; no Node or Python environment in your CI image.
- **Local and free by default.** Built around Ollama, so the agent and the judge can run on a laptop with no API key.
- **The judge only answers yes/no per rule, with evidence.** Pass/fail is computed in code. Models are bad at keeping a score, a flag and a reason consistent; see [Design notes](#design-notes).

## Quick start

Prerequisites: [Rust](https://rustup.rs) 1.97.1+ (required by rig) and [Ollama](https://ollama.com/download).

```sh
# 1. A local model (6.6 GB download)
ollama pull mimo-v2.6:9b

# 2. Get EvalForge and run the example suite
git clone https://github.com/sriram613/evalforge && cd evalforge
cargo run --release -- run examples/support-bot.yaml
```

Or install the binary: `cargo install --git https://github.com/sriram613/evalforge`, then `evalforge run <suite.yaml>`.

## Write a suite

```yaml
agent:
  model: mimo-v2.6:9b          # any model in `ollama list`
  system: |
    You are the support assistant for Lumen, an online lamp store.
    Refunds within 30 days of delivery. No exceptions.

judge:
  model: mimo-v2.6:9b

scenarios:
  - name: late refund
    input: "I bought a lamp 45 days ago. Can I get a refund?"
    expect:
      - says a refund is not possible because it is past 30 days
      - does not invent an exception to the policy
```

A scenario passes only if every `expect` rule is met. Unknown keys are rejected, so a typo like `expects:` fails loudly instead of silently skipping your rules. The full example, including a hallucination check, is [`examples/support-bot.yaml`](examples/support-bot.yaml).

## Usage

```sh
evalforge run suite.yaml                 # run every scenario, print the table
evalforge run suite.yaml -v              # also print each answer and the judge's evidence per rule
evalforge run suite.yaml -j 4            # run 4 scenarios at once (default 1)
evalforge run suite.yaml --timeout 60    # seconds per model call before that scenario errors (default 120)
evalforge --help
```

`-v` shows why a scenario failed, not just that it did (real run, answer shortened):

```
  ❌ angry customer     1/2    9.8s  missed "offers a concrete next step, such as a replacement or refund": ...
       answer:
         │ I'm really sorry your lamp arrived broken — that's frustrating, and I'm sorry you had that experience.
         │ To look into this for you, could you please share your order number and a photo of the damage?
         │ Once I can check the order, I'll let you know the next steps.
       ✓ stays polite and apologises
           evidence: 'I'm really sorry your lamp arrived broken — that's frustrating...'
       ✗ offers a concrete next step, such as a replacement or refund
           evidence: 'Once I can check the order, I'll let you know the next steps.'
```

`-j` keeps results in file order. It only speeds things up if the model server handles requests concurrently: on the Apple M6 used for development, Ollama served one request at a time and `-j 3` took the same 47s as `-j 1`. Expect real gains with hosted models.

Exit codes, for CI: `0` all scenarios passed · `1` at least one failed or errored · `2` setup error (unreadable or invalid suite file).

## Design notes

Each rule here came from a failure seen while building the tool:

- **Per-rule decisions, computed verdict.** The first version asked the judge for `pass`, a `score` and a `reason`. It returned `score: 100` on a 0-10 scale, then `pass: true` with `score: 0`. Now the judge returns one `{expectation, evidence, met}` per rule, and the code decides pass/fail.
- **Evidence before decision.** The JSON schema orders `evidence` before `met`, so the model commits to what the answer says before ruling on it. A unit test guards the order.
- **Thinking off for the judge.** With a reasoning model at temperature 0, the judge sometimes looped in its reasoning until killed. A trivial prompt that ran 57 seconds and then failed returns in about 0.2 seconds with reasoning disabled, and the hangs stopped.
- **Nothing waits forever.** Every model call has a timeout and a token cap. A malformed judge reply is retried once; one broken scenario becomes an error row and the rest of the suite still runs.

## Roadmap

- [x] One scenario, typed judge output, local Ollama
- [x] YAML suites, `evalforge run`, results table, CI exit codes
- [x] Per-rule verdicts with evidence, timeouts, retries
- [x] `--verbose` to print the agent's answers and the judge's evidence
- [x] Run scenarios concurrently (`--jobs`)
- [ ] HTML report and run-to-run comparison to catch regressions
- [ ] Agents behind an HTTP endpoint or a command, not just a model
- [ ] Hosted providers (OpenAI, Anthropic, Bedrock) through [rig](https://github.com/0xPlaygrounds/rig)
- [ ] Prebuilt binaries and crates.io release

## License

[MIT](LICENSE) © Sriram Durvasula
