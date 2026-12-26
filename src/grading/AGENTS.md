# grading — turn an exchange into checks

## Owns
- Producing one `domain::Check { expectation, evidence, met }` per rule. Not: deciding the scenario status (the runner does: pass iff every check is met).

## Public API
- `transcript(&[Turn]) -> String` — what the judge reads. A single turn without tool calls keeps the original two-part prompt, so old suites grade identically.
- `grade(judge_model, expectations, transcript, timeout) -> Result<Vec<Check>>` — plain-English rules, decided by a model.
- `tool_checks(&Scenario, &[Turn]) -> Vec<Check>` — `expect_tools` then `forbid_tools`, decided in code.

## Files
- `mod.rs` — facade and re-exports.
- `judge.rs` — prompt, request settings, retry, `parse_checks` validation.
- `tools.rs` — argument matching and evidence text for tool rules.

## Invariants
- The judge returns per-rule `{expectation, evidence, met}` only; never a score or overall pass. The schema puts `evidence` before `met` (needs serde_json `preserve_order`; a test guards it).
- Judge requests: temperature 0, `Reasoning::Off` (thinking models looped at temp 0), `max_tokens(1024)`, 2 attempts on malformed JSON, timeouts not retried. The reply must have exactly one check per expectation.
- Tool argument matching: listed args must be present and equal; strings compare trimmed and case-insensitive; extra args are ignored.
- Never ask a model something code can decide exactly.

## Depends on / used by
- Depends on: `suite`, `domain`. Used by: `runner`.

## Change recipes
- New deterministic rule type (e.g. `max_tool_calls`): field in `suite::Scenario`, function in `tools.rs` (or a new file) returning `Check`s, append in `runner/scenario.rs`, tests with hand-built `Turn`s.
- Changing the judge prompt: re-run `examples/support-bot.yaml` and `examples/order-bot.yaml` live and compare results before committing.

## Tests
- Parsing and transcript tests need no model; `tools.rs` tests build `Turn`s by hand.
