# grading — turn an exchange into checks

## Owns
- Producing one `domain::Check { expectation, evidence, met }` per rule. Not: deciding the scenario status (the runner does: pass iff every check is met).

## Public API
- `transcript(&[Turn]) -> String` — what the judge reads. A single turn without tool calls keeps the original two-part prompt, so old suites grade identically.
- `Judge { Model { model, failure }, Agent(Agent) }` — a model call with structured output, or an `http`/`command` judge reached through `agent::Agent`.
- `grade(&Judge, expectations, transcript, timeout) -> Result<Vec<Check>>` — plain-English rules, decided by the judge.
- `attach_second(&mut [Check], Vec<Check>)` — put a second judge's verdicts on the primary checks, by position. `Check::disagrees()` (in `domain`) tells if they differ.
- `tool_checks(&Scenario, &[Turn]) -> Vec<Check>` — `expect_tools` then `forbid_tools`, decided in code.

## Files
- `mod.rs` — facade and re-exports.
- `judge.rs` — prompt, request settings, retry, `parse_checks` validation.
- `tools.rs` — argument matching and evidence text for tool rules.

## Invariants
- The judge returns per-rule `{expectation, evidence, met}` only; never a score or overall pass. The schema puts `evidence` before `met` (needs serde_json `preserve_order`; a test guards it).
- Judge requests: temperature 0, `Reasoning::Off` (thinking models looped at temp 0), `max_tokens(1024)`, `OnUnsupported::Ignore` (hosted models that can't honour a setting skip it instead of failing), 2 attempts on malformed JSON, timeouts not retried. The reply must have exactly one check per expectation.
- `Agent` judges get one message: `JUDGE_SYSTEM`, the JSON Schema, then the task (`text_prompt`). `parse_checks` falls back to the outermost `{...}` for replies wrapped in a code fence or sentence.
- Tool argument matching: listed args must be present and equal; strings compare trimmed and case-insensitive; extra args are ignored.
- Never ask a model something code can decide exactly.
- The second judge never changes `met`; it only fills `Check.second`. Tool checks never get a second opinion.

## Depends on / used by
- Depends on: `agent` (for `Judge::Agent`), `suite`, `domain`. Used by: `runner`.

## Change recipes
- New deterministic rule type (e.g. `max_tool_calls`): field in `suite::Scenario`, function in `tools.rs` (or a new file) returning `Check`s, append in `runner/scenario.rs`, tests with hand-built `Turn`s.
- Changing the judge prompt: re-run `examples/support-bot.yaml` and `examples/order-bot.yaml` live and compare results before committing.

## Tests
- Parsing and transcript tests need no model; `tools.rs` tests build `Turn`s by hand.
