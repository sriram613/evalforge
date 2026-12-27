# provider — build a model from a ModelSpec

## Owns
- Turning `suite::ModelSpec` into a rig `DynModel<Completion>`: API keys, base URLs, regions, per-provider clients. The only module that names individual providers. Not: prompts, retries, timeouts (agent, grading).

## Public API
- `build(&ModelSpec, env) -> Result<DynModel<Completion>>` — fails before any call when a required key or `${VAR}` is missing. `env` is a lookup closure so tests never touch the real environment.
- `failure_hint(&ModelSpec) -> String` — appended to call errors ("is Ollama running?", "check AWS credentials…").

## Files
- `mod.rs` — everything; Bedrock behind the `bedrock` Cargo feature (default on).

## Invariants
- Keys: `api_key: ${NAME}` if set, else `Provider::key_env()` (the provider's usual variable). Errors name the variable, never the value.
- `openai-compatible` and `azure` use the Chat Completions route (`.chat()`), the one every compatible server and Azure deployment serves. Other OpenAI-shaped providers use rig's default route for their dialect.
- Ollama without `base_url` uses rig's `OllamaConfig::from_env` (`OLLAMA_API_BASE_URL`, else localhost:11434).
- `Provider::key_env()` names must equal rig's `Dialect::api_key_env`; `our_key_variables_match_rigs` guards this.

## Depends on / used by
- Depends on: `suite` (`ModelSpec`, `Provider`, `expand_env`), rig-core, rig-bedrock (optional). Used by: `runner`.

## Change recipes
- New provider: variant in `suite::Provider` (+ `name`, `key_env`), any setting rules in `ModelSpec::validate`, an arm in `build`, add it to `builds_every_provider_without_network`, a row in `docs/guide.md` "Choose where models run". For an OpenAI-shaped vendor, `openai_shaped(&rig_dialect, …)` is usually all it needs.

## Tests
- No network: building a rig model makes no request. Live checks: `examples/targets.yaml` locally, `openai-compatible` against Ollama's `/v1`.
