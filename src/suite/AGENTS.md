# suite — load and validate the YAML suite

## Owns
- Parsing the suite file into typed config and rejecting anything ambiguous before a run starts. Not: talking to agents, grading.

## Public API
- `Suite::load(path)` — read, parse, validate. All setup errors surface here (exit code 2).
- `Suite { agent: AgentConfig, judge: JudgeConfig, scenarios: Vec<Scenario> }`
- `AgentConfig::kind() -> AgentKind` — the strict form: `Model { model, system, tools } | Http(HttpAgent) | Command(argv)`.
- `MockTool`, `HttpAgent`, `Scenario` (`messages()`, `expect`, `expect_tools`, `forbid_tools`, `tool_results`), `ToolExpectation` (`name()`, `args()`).
- `expand_env(value, lookup)` — `${NAME}` substitution for header values.
- `result_text(&Value)` — strings as is, other JSON as text (tool results, HTTP answers).

## Files
- `mod.rs` — `Suite`, `JudgeConfig`, `load`, cross-field validation (`validate`, `validate_tool_checks`), most tests.
- `agent_config.rs` — `AgentConfig` → `AgentKind`, `MockTool`, `HttpAgent` and defaults.
- `scenario.rs` — `Scenario`, `ToolExpectation`.
- `env.rs` — `expand_env` and its test.

## Invariants
- Every config struct has `#[serde(deny_unknown_fields)]`: typos are errors.
- Exactly one agent kind; exactly one of `input` / `conversation`; scenario names unique (they key regression tracking).
- Every tool name in `expect_tools` / `forbid_tools` / `tool_results` must be declared in `agent.tools` (model agents), so a typo can't make a `forbid_tools` check pass silently.
- Tool checks are only allowed where tool calls are observable: model agents with `tools`, HTTP agents with `tool_calls_pointer`. Never command agents.

## Depends on / used by
- Depends on: nothing internal. Used by: `agent`, `grading`, `runner`.

## Change recipes
- New suite field: add it with `#[serde(default)]` if optional, validate in `validate`, add a parse test and a rejection test, document it in README "Write a suite" / "Test any agent".
- New agent kind: variant in `AgentKind`, field in `AgentConfig`, arm in `kind()`, then follow `agent/AGENTS.md`.

## Tests
- `mod.rs` tests parse inline YAML through `parse()`; no files or network.
