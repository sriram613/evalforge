# Design notes

Each rule here came from a failure seen while building the tool:

- **Per-rule decisions, computed verdict.** The first version asked the judge for `pass`, a `score` and a `reason`. It returned `score: 100` on a 0-10 scale, then `pass: true` with `score: 0`. Now the judge returns one `{expectation, evidence, met}` per rule, and the code decides pass/fail.
- **Evidence before decision.** The JSON schema orders `evidence` before `met`, so the model commits to what the answer says before ruling on it. A unit test guards the order.
- **Thinking off for the judge.** With a reasoning model at temperature 0, the judge sometimes looped in its reasoning until killed. A trivial prompt that ran 57 seconds and then failed returns in about 0.2 seconds with reasoning disabled, and the hangs stopped.
- **Nothing waits forever.** Every model call has a timeout and a token cap. A malformed judge reply is retried once; one broken scenario becomes an error row and the rest of the suite still runs.
- **Never ask a model what code can decide.** "Was `lookup_order` called with A1234?" has an exact answer, so tool checks are computed from the recorded calls. The judge only handles rules that need reading comprehension.
- **A typo must not pass a test.** Unknown YAML keys are rejected, and every tool named in a scenario must be declared. Otherwise `forbid_tools: [issue_refnud]` would pass forever.

The code is split into small modules with a one-way dependency graph. Each module folder has an `AGENTS.md` describing its API, invariants and change recipes, so a coding agent (or a person) can work on one module without reading the rest. Start at [`AGENTS.md`](../AGENTS.md).

Back to the [README](../README.md).
