# suite — load and validate the YAML suite

## Owns
- Parsing the suite file into typed config and rejecting anything ambiguous before a run starts. Not: talking to agents, grading.

## Public API
- `Suite::load(path, target)` / `Suite::parse(text, target)` — read, parse, merge the `target` blocks, validate. All setup errors surface here (exit code 2).
- `Suite { agent: AgentConfig, judge: AgentConfig, second_judge: Option<AgentConfig>, scenarios: Vec<Scenario>, targeted: bool }` — judges use the same config type as the agent. `second_judge` must differ from `judge` (by label) and may have `local`/`ci` blocks.
- `AgentConfig::kind() -> AgentKind` — the strict form: `Model { model: ModelSpec, system, tools } | Http(HttpAgent) | Command(argv)`. `judge_kind()` is the same but rejects `system` and `tools`.
- `AgentConfig::for_target(target, role)` — merge the chosen `local`/`ci` block into the surrounding settings.
- `Target { Local, Ci }`, `Target::detect(flag, env)` — `--target`, else `ci` when `CI` is set (not `0`/`false`/`no`).
- `ModelSpec { provider, name, base_url, api_key, region, api_version }`, `.validate(role)`, `.label()`; `Provider` (`ollama` default, `openai`, `openai-compatible`, `anthropic`, `azure`, `gemini`, `bedrock`, `groq`, `mistral`, `openrouter`, `together`, `deepseek`), `Provider::key_env()`.
- `MockTool`, `HttpAgent`, `Scenario` (`messages()`, `expect`, `expect_tools`, `forbid_tools`, `tool_results`), `ToolExpectation` (`name()`, `args()`).
- `expand_env(value, lookup)` — `${NAME}` substitution for header values, API keys, base URLs, regions and HTTP URLs. Errors name the variable only; callers add where it was used.
- `result_text(&Value)` — strings as is, other JSON as text (tool results, HTTP answers).

## Files
- `mod.rs` — `Suite`, `load`/`parse`, cross-field validation (`validate`, `validate_tool_checks`), most tests.
- `agent_config.rs` — `AgentConfig` → `AgentKind`, `for_target` merge, `MockTool`, `HttpAgent` and defaults.
- `model_spec.rs` — `Provider`, `ModelSpec` and per-provider setting rules.
- `target.rs` — `Target` and its detection.
- `scenario.rs` — `Scenario`, `ToolExpectation`.
- `env.rs` — `expand_env` and its test.

## Invariants
- Every config struct has `#[serde(deny_unknown_fields)]`: typos are errors.
- Exactly one agent kind; exactly one of `input` / `conversation`; scenario names unique (they key regression tracking).
- Every tool name in `expect_tools` / `forbid_tools` / `tool_results` must be declared in `agent.tools` (model agents), so a typo can't make a `forbid_tools` check pass silently.
- Tool checks are only allowed where tool calls are observable: model agents with `tools`, HTTP agents with `tool_calls_pointer`. Never command agents.
- YAML is parsed straight into typed structs (never through `serde_json::Value`), so unquoted `yes`/`no` stay text in rules and inputs. A test guards this.
- `local`/`ci`: both blocks required, no nesting, a setting lives either outside or inside the block, never both. When a suite has blocks, the other target is validated too (errors prefixed "in the `ci` settings").
- `api_key` must be a `${NAME}` reference; literal keys are rejected. Provider-specific settings (`region` → bedrock, `api_version` → azure, `base_url` required for azure and openai-compatible) are checked in `ModelSpec::validate`.

## Depends on / used by
- Depends on: nothing internal. Used by: `agent`, `grading`, `runner`.

## Change recipes
- New suite field: add it with `#[serde(default)]` if optional, validate in `validate`, add a parse test and a rejection test, document it in `docs/guide.md` "Write a suite" / "Test any agent".
- New agent kind: variant in `AgentKind`, field in `AgentConfig`, arm in `kind_for()`, add it to the `merge!` list in `for_target`, then follow `agent/AGENTS.md`.
- New model setting: field in `AgentConfig`, copy into `ModelSpec` in `kind_for`, add to `merge!` and to `model_only`'s list, validate in `ModelSpec::validate`, use it in `provider`.
- New provider: see `provider/AGENTS.md`.

## Tests
- `mod.rs` tests parse inline YAML through `parse()`; no files or network.
