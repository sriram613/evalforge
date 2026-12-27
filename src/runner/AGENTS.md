# runner — the `run` command

## Owns
- Orchestration: detect target → load suite → build agent and judge (via `provider::build`) → run scenarios with bounded concurrency → print rows as results arrive → summary → save history and report. And all terminal output.

## Public API
- `run(RunArgs) -> Result<bool>` — `Ok(true)` when every scenario passed; `Err` only for setup errors (bad suite, missing API key or env var, unwritable history).

## Files
- `mod.rs` — `run`: wiring, `buffered(jobs)` stream, regression tally, history and report writing.
- `scenario.rs` — `Runner::run(&Scenario) -> ScenarioRecord`: send each message, then grade; any failure becomes `Status::Error` on that scenario only.
- `output.rs` — `print_row` (aligned name column, `-v` details: turns, tool calls, evidence) and `print_summary`.

## Invariants
- Results print in suite order (`buffered`, not `buffer_unordered`), even with `--jobs > 1`.
- One scenario's error never stops the others. On error, completed turns are kept and checks are cleared (no half verdict).
- Status: `Pass` iff every check (judge + tool) is met. The judge is skipped when a scenario has no `expect` rules.
- The second judge runs concurrently with the first (`tokio::join!`). Its failure sets `second_judge_error` and leaves the scenario's status alone. Output: `⚖ judges split on N rules` on the row, the second verdict under each split rule with `-v`, and an agreement line plus the split rules in the summary.
- Exit codes are set in `main.rs` from this result: 0 pass, 1 any fail/error, 2 setup error.
- The header shows `target X (why)` only for suites with `local`/`ci` blocks; those runs are saved per target.

## Depends on / used by
- Depends on: `cli`, `suite`, `provider`, `agent`, `grading`, `history`, `report`. Used by: `main`.

## Change recipes
- New CLI flag: add to `cli::RunArgs` (doc comment = `--help` text), use it here, document it in README "Usage" (common flags) and `docs/guide.md` "Command-line details".
- New output detail: `output.rs` only; keep the one-line row readable without `-v`.

## Tests
- No unit tests yet (orchestration and printing). Verify with a live run of `examples/order-bot.yaml -v`, the command/HTTP examples, and `examples/targets.yaml` with and without `CI=1`.
