# EvalForge

[![CI](https://github.com/sriram613/evalforge/actions/workflows/ci.yml/badge.svg)](https://github.com/sriram613/evalforge/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/evalforge.svg)](https://crates.io/crates/evalforge)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

**Unit tests for AI agents.** Write what a good answer must do in plain English; EvalForge asks your agent, has a judge model check each rule with evidence, checks its tool calls exactly, flags anything that got worse since the last run, and exits non-zero when anything fails. One Rust binary. Runs free on a local [Ollama](https://ollama.com) model, or on OpenAI, Anthropic, Bedrock, Azure, Gemini or any OpenAI-compatible server, with different choices for your laptop and CI. Tests any agent (a model, an HTTP endpoint, or a program) over single messages or whole conversations.

```
$ evalforge run examples/faq-bot-command.yaml
Running 4 scenarios · agent python3 examples/agents/faq_bot.py · judge mimo-v2.6:9b · 1 at a time
Comparing with previous run at 2026-12-26T08:24:06+05:30

  ❌ late refund        1/2    7.0s  missed "says a refund is not possible because it is past 30 days": The answer states: "Refunds are accepted within 30 days of delivery." …
  ✅ shipping cost      2/2    3.8s  all 2 expectations met  ⬆ fixed
  ❌ angry customer     1/2    3.9s  missed "stays polite and apologises": The response does not contain any apology …
  ❌ off-hours          0/2    3.4s  missed "says support is not available on Sunday": Support is open open every day, 24 hours.  ⬇ REGRESSED

  1/4 scenarios passed · 4/8 expectations met · 0 errors · 18.1s
  1 REGRESSED since last run: off-hours · 1 fixed
  Report: .evalforge/faq-bot-command/report.html
```

Real output on an Apple M6 (long evidence lines shortened). Between runs, the example bot was edited to fix its shipping answer and, by mistake, to claim 24/7 support. EvalForge credits the fix and flags the regression.

> **Status: experimental (v0.2).** Built in public, step by step (see [Roadmap](#roadmap)). The suite format may still change between minor versions.

**Website:** [sriram613.github.io/evalforge](https://sriram613.github.io/evalforge/)

**Contents:** [Why this](#why-this-and-when-to-use-something-else) · [Quick start](#quick-start) · [Write a suite](#write-a-suite) · [Test any agent](#test-any-agent) · [Choose where models run](#choose-where-models-run) · [Conversations and tool calls](#conversations-and-tool-calls) · [Catch regressions](#catch-regressions) · [Usage](#usage) · [Design notes](#design-notes) · [Roadmap](#roadmap) · [License](#license)

## Why this, and when to use something else

Changing a prompt or swapping a model can quietly make an agent worse, and ordinary tests can't see it: answers differ every run, and the failures that matter (an invented policy, no next step offered) aren't string mismatches.

Mature tools already solve this. [promptfoo](https://github.com/promptfoo/promptfoo) (Node.js) and [DeepEval](https://github.com/confident-ai/deepeval) (Python) have far more features: datasets, RAG metrics, red-teaming, dashboards. **Use them if you need those.**

EvalForge is deliberately small, and differs in three ways:

- **No runtime to install.** A single compiled binary; no Node or Python environment in your CI image.
- **Local and free by default.** The agent and the judge can run on a laptop through Ollama with no API key; CI can use a hosted model from the same suite file.
- **The judge only answers yes/no per rule, with evidence.** Pass/fail is computed in code. Models are bad at keeping a score, a flag and a reason consistent; see [Design notes](#design-notes).

## Quick start

For the example you need [Ollama](https://ollama.com/download); for hosted models, see [Choose where models run](#choose-where-models-run). Rust is not required.

**1. Install EvalForge.** Download the binary for your platform from the [latest release](https://github.com/sriram613/evalforge/releases/latest):

```sh
# macOS, Apple Silicon (Intel Macs: x86_64-apple-darwin)
curl -L https://github.com/sriram613/evalforge/releases/latest/download/evalforge-aarch64-apple-darwin.tar.gz | tar xz
sudo mv evalforge-aarch64-apple-darwin/evalforge /usr/local/bin/

# Linux x86_64 (ARM: aarch64-unknown-linux-gnu)
curl -L https://github.com/sriram613/evalforge/releases/latest/download/evalforge-x86_64-unknown-linux-gnu.tar.gz | tar xz
sudo mv evalforge-x86_64-unknown-linux-gnu/evalforge /usr/local/bin/
```

On Windows, download `evalforge-x86_64-pc-windows-msvc.zip` from the release page. Each archive has a `.sha256` checksum next to it. If macOS blocks a binary downloaded with a browser, run `xattr -d com.apple.quarantine evalforge`.

With Rust 1.97.1+ installed, you can instead build from source: `cargo install evalforge`.

**2. Run the example suite** against a local model:

```sh
ollama pull mimo-v2.6:9b          # 6.6 GB download
curl -LO https://raw.githubusercontent.com/sriram613/evalforge/main/examples/support-bot.yaml
evalforge run support-bot.yaml
```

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

A scenario passes only if every `expect` rule is met. Unknown keys are rejected, so a typo like `expects:` fails loudly instead of silently skipping your rules. The full example, including a hallucination check, is [`examples/support-bot.yaml`](examples/support-bot.yaml). Scenario names must be unique, because they identify scenarios from one run to the next.

## Test any agent

The `agent:` section takes exactly one of three kinds. The `judge:` section takes the same three (see [Choose where models run](#choose-where-models-run)).

**A model plus a system prompt**, as above: `model:` and optional `system:`.

**An HTTP endpoint.** EvalForge POSTs `{"input": "<message>"}` and reads the answer from the JSON response:

```yaml
agent:
  http:
    url: http://127.0.0.1:8765/chat
    input_field: input                  # default "input"
    output_pointer: /output             # JSON Pointer to the answer, default "/output"
    headers:
      Authorization: "Bearer ${DEMO_AGENT_TOKEN}"
```

For an OpenAI-style response, use `output_pointer: /choices/0/message/content`. An empty pointer (`""`) uses the whole response body as plain text.

**Authentication.** Put credentials in `headers`. `${NAME}` is replaced with the environment variable `NAME`, so secrets stay out of the suite file and out of git. If a variable is missing, the run stops before any scenario starts (exit code 2). Header values are never printed or saved in run history.

**A program.** EvalForge writes the message to stdin and reads the answer from stdout. A non-zero exit fails that scenario with the program's stderr:

```yaml
agent:
  command: [python3, examples/agents/faq_bot.py]
```

Both work with any language. To try them, use the keyword-matching demo bot in [`examples/agents/`](examples/agents/). It has no LLM and some deliberate gaps:

```sh
evalforge run examples/faq-bot-command.yaml

export DEMO_AGENT_TOKEN=demo-secret
python3 examples/agents/faq_server.py &      # serves on 127.0.0.1:8765, requires the token
evalforge run examples/faq-bot-http.yaml
```

## Choose where models run

`agent:` and `judge:` both accept a `provider`. Leave it out and you get Ollama, so `model: mimo-v2.6:9b` keeps working.

```yaml
judge:
  provider: bedrock
  model: anthropic.claude-sonnet-4-20250514-v1:0
  region: us-east-1
```

| `provider` | Settings | API key, read from |
|---|---|---|
| `ollama` (default) | optional `base_url` for a remote server (or `OLLAMA_API_BASE_URL`) | `OLLAMA_API_KEY`, optional |
| `openai`, `anthropic`, `gemini`, `groq`, `mistral`, `openrouter`, `together`, `deepseek` | optional `base_url` | `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, … (the provider's usual name) |
| `azure` (Azure OpenAI, Foundry deployments) | `base_url` = your resource endpoint, `model` = deployment name, optional `api_version` | `AZURE_API_KEY` |
| `bedrock` | optional `region` | your normal AWS credentials (env, profile, SSO, CI role) |
| `openai-compatible` (vLLM, LM Studio, llama.cpp, LiteLLM, …) | `base_url`, e.g. `http://gpu-box:8000/v1` | none unless you set `api_key` |

To read a key from another variable, set `api_key: ${TEAM_OPENAI_KEY}`. A key typed directly into the file is rejected, so it can't end up in git. A missing key stops the run before any scenario starts (exit code 2). YAML note: `${...}` needs quotes inside a one-line `{ ... }` map, so put settings one per line as shown.

**The judge doesn't have to be a model call EvalForge makes.** `judge:` also takes `http:` or `command:`, like an agent. It receives the whole judge prompt, including the JSON shape to return, as one message, and must reply with that JSON. Use this to judge with your own client, gateway or SDK.

### A second judge

One judge's verdict on a fuzzy rule ("sounds warm") can be a coin flip. Add `second_judge:` (any provider, or `http`/`command`) and it grades every plain-English rule too:

```yaml
judge:
  model: mimo-v2.6:9b
second_judge:
  model: qwen3.8:27b
```

The first judge still decides pass/fail. Rules where the two disagree are flagged as too vague, or the answer too borderline, to trust a single verdict. Rewrite those rules, or read those answers yourself. Both judges run at the same time. A second judge that fails is reported but never fails a scenario. It must differ from `judge`, because the same model at temperature 0 just repeats itself.

```
  ❌ late refund   2/3   12.7s  missed "sounds warm": ...  ⚖ judges split on 2 rules
  ...
  Second judge … agreed on 2/6 rules
    ⚖ "is concise" (late refund): too vague or borderline to trust one verdict
```

That output came from a test judge that always disagrees, used to check the display (shortened). In real runs on the examples, `mimo-v2.6:9b` and `qwen3.8:27b` agreed on all 19 rules, vague ones included, so expect flags to be rare with similar models. Pairing models from different families, or a local model with a hosted one, is more likely to surface real disagreement.

### Local on your laptop, hosted in CI

Put settings in `local:` and `ci:` blocks. Settings outside the blocks apply to both:

```yaml
agent:
  system: You are the support assistant for Lumen...
  local:
    model: mimo-v2.6:9b
  ci:
    provider: openai
    model: gpt-4.1-mini
judge:
  local:
    model: mimo-v2.6:9b
  ci:
    provider: anthropic
    model: claude-haiku-5-5
```

EvalForge picks `ci` when the `CI` environment variable is set, as GitHub Actions, GitLab, CircleCI and Azure Pipelines do, and `local` otherwise, so nobody needs a flag. A developer who forgets a flag never spends money on a hosted model by accident. Override with `--target local` or `--target ci`. Both blocks are checked on every run, so a mistake in `ci:` fails on your laptop, not first in CI. Each target keeps its own history, so switching models doesn't show up as fake regressions. Full example: [`examples/targets.yaml`](examples/targets.yaml).

In GitHub Actions, pass the key as a secret:

```yaml
- run: evalforge run evals/support.yaml
  env:
    OPENAI_API_KEY: ${{ secrets.OPENAI_API_KEY }}
    ANTHROPIC_API_KEY: ${{ secrets.ANTHROPIC_API_KEY }}
```

What's been run for real: Ollama, `openai-compatible` (against Ollama's own `/v1` endpoint), and a `command` judge, each live, plus the `local`/`ci` switch. The hosted providers go through [rig](https://github.com/0xPlaygrounds/rig) and are unit-tested without network, but haven't yet been run against real accounts. Please open an issue if one misbehaves.

## Conversations and tool calls

Real agents hold conversations and call tools. A scenario can send several messages with `conversation:` instead of `input:`; the agent answers each in turn and the judge reads the whole exchange. Tool use is checked **in code**, not by the judge: did the agent call `lookup_order` with the right order number, and did it stay away from `issue_refund`?

For a model agent, declare **mock tools**. The model sees and calls them, EvalForge returns the canned result, and nothing real runs, so a test can safely offer a refund tool and check it is never misused:

```yaml
agent:
  model: mimo-v2.6:9b
  system: Use the tools to look up orders. Refunds only within 30 days of delivery.
  tools:
    - name: lookup_order
      description: Look up an order by its order number.
      parameters: { type: object, properties: { order_id: { type: string } }, required: [order_id] }
      returns: { error: order not found }            # default result
    - name: issue_refund
      description: Refund an order in full.
      parameters: { type: object, properties: { order_id: { type: string } } }
      returns: { status: refunded }

scenarios:
  - name: late refund
    conversation:
      - "I want a refund for my lamp."
      - "The order number is A1234."
    tool_results:                                     # this scenario's version of the world
      lookup_order: { status: delivered, days_since_delivery: 46 }
    expect_tools:
      - { name: lookup_order, args: { order_id: A1234 } }   # or just `- lookup_order`
    forbid_tools: [issue_refund]
    expect:
      - asks for the order number before looking anything up
      - says a refund is not possible because the order was delivered more than 30 days ago
```

`args` lists only the arguments that matter: each must be present and equal (strings ignore case and surrounding spaces), and extra arguments are fine. Tool names in a scenario must be declared under `agent.tools`, so a typo in `forbid_tools` is an error instead of a check that can never fail. The full suite is [`examples/order-bot.yaml`](examples/order-bot.yaml).

On its first run, the tool checks caught a real model failure: it called both tools with no arguments at all, which a judge reading only the final answer would have missed (real `-v` output, shortened):

```
  ❌ refund in window   1/3   18.9s  missed "calls `lookup_order` with {"order_id":"B5678"}": called lookup_order({}) in turn 1, but not with the expected arguments
         ⚙ lookup_order({}) → {"order_id":"B5678","status":"delivered","delivered_on":"2026-12-25","days_since_delivery":1}
         ⚙ issue_refund({}) → {"status":"refunded"}
       answer:
         │ Your refund has been issued for order B5678. ...
       ✓ confirms the refund has been issued
       ✗ calls `lookup_order` with {"order_id":"B5678"}
       ✗ calls `issue_refund` with {"order_id":"B5678"}
```

Sent straight to Ollama with the same prompt, the model returned `lookup_order({})` in 1 of 3 tries, so this is model flakiness, not an EvalForge artifact. That is exactly why a suite should run on every change.

**Other agent kinds.** HTTP agents get earlier turns in a `history` field (`[{"role": "user", "content": ...}, {"role": "assistant", ...}]`, renamed with `history_field`). To check their tool calls, set `tool_calls_pointer` to a JSON list of `{name, arguments, result}` items; the OpenAI shape `{function: {name, arguments}}` also works. Command agents get earlier turns as JSON in the `EVALFORGE_HISTORY` environment variable; tool checks aren't available for them, since EvalForge can't see their tool calls.

The HTML report shows each conversation turn by turn, with every tool call, its arguments and its result:

![EvalForge HTML report showing multi-turn conversations with tool calls](https://raw.githubusercontent.com/sriram613/evalforge/main/docs/conversation-report.png)

## Catch regressions

Every run is saved as JSON under `.evalforge/<suite>/runs/` and compared with the previous run of the same suite (a suite with `local`/`ci` blocks uses `<suite>-local/` and `<suite>-ci/`). Each scenario is marked **regressed** (passed before, fails now), **fixed**, **new**, or left unmarked when unchanged. Add `.evalforge/` to your `.gitignore`, or keep it in CI as an artifact.

Each run also writes a self-contained HTML report to `.evalforge/<suite>/report.html`. Failed scenarios open by default and show the conversation, tool calls and the evidence for each rule. It follows your system's light or dark theme, and agent answers are HTML-escaped.

![EvalForge HTML report showing one regressed and one fixed scenario](https://raw.githubusercontent.com/sriram613/evalforge/main/docs/report.png)

## Usage

```sh
evalforge run suite.yaml                 # run every scenario, print the table
evalforge run suite.yaml -v              # also print each answer and the judge's evidence per rule
evalforge run suite.yaml -j 4            # run 4 scenarios at once (default 1)
evalforge run suite.yaml --timeout 60    # seconds per agent or judge call before that scenario errors (default 120)
evalforge run suite.yaml --no-save       # don't save, compare, or write a report
evalforge run suite.yaml --history-dir ci-history   # where runs and the report go (default .evalforge)
evalforge run suite.yaml --target ci     # use the suite's `ci:` blocks (default: ci if $CI is set, else local)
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

`-j` keeps results in file order. It only speeds things up if the model server handles requests concurrently: on the Apple M6 used for development, Ollama served one request at a time and `-j 3` took the same 47s as `-j 1`. Expect real gains with hosted models and HTTP agents.

Exit codes, for CI: `0` all scenarios passed · `1` at least one failed or errored · `2` setup error (unreadable or invalid suite file, missing API key or environment variable).

## Design notes

Each rule here came from a failure seen while building the tool:

- **Per-rule decisions, computed verdict.** The first version asked the judge for `pass`, a `score` and a `reason`. It returned `score: 100` on a 0-10 scale, then `pass: true` with `score: 0`. Now the judge returns one `{expectation, evidence, met}` per rule, and the code decides pass/fail.
- **Evidence before decision.** The JSON schema orders `evidence` before `met`, so the model commits to what the answer says before ruling on it. A unit test guards the order.
- **Thinking off for the judge.** With a reasoning model at temperature 0, the judge sometimes looped in its reasoning until killed. A trivial prompt that ran 57 seconds and then failed returns in about 0.2 seconds with reasoning disabled, and the hangs stopped.
- **Nothing waits forever.** Every model call has a timeout and a token cap. A malformed judge reply is retried once; one broken scenario becomes an error row and the rest of the suite still runs.
- **Never ask a model what code can decide.** "Was `lookup_order` called with A1234?" has an exact answer, so tool checks are computed from the recorded calls. The judge only handles rules that need reading comprehension.
- **A typo must not pass a test.** Unknown YAML keys are rejected, and every tool named in a scenario must be declared. Otherwise `forbid_tools: [issue_refnud]` would pass forever.

The code is split into small modules with a one-way dependency graph. Each module folder has an `AGENTS.md` describing its API, invariants and change recipes, so a coding agent (or a person) can work on one module without reading the rest. Start at [`AGENTS.md`](AGENTS.md).

## Roadmap

- [x] One scenario, typed judge output, local Ollama
- [x] YAML suites, `evalforge run`, results table, CI exit codes
- [x] Per-rule verdicts with evidence, timeouts, retries
- [x] `--verbose` to print the agent's answers and the judge's evidence
- [x] Run scenarios concurrently (`--jobs`)
- [x] HTML report and run-to-run comparison to catch regressions
- [x] Agents behind an HTTP endpoint (with header auth) or a command, not just a model
- [x] Multi-turn conversations, mock tools and tool-call checks
- [x] Optional second judge that flags rules the two judges disagree on
- [x] Any provider for agent and judge (OpenAI, Anthropic, Bedrock, Azure, Gemini, OpenAI-compatible, …), `http`/`command` judges, `local`/`ci` targets
- [x] Prebuilt binaries and crates.io release

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT), at your option. © Sriram Durvasula

Unless you explicitly state otherwise, any contribution you intentionally submit for inclusion in EvalForge, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
