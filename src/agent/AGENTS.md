# agent — talk to the agent under test

## Owns
- Sending user messages to the agent and recording what came back: the answer and any tool calls. Not: deciding if the answer is good.

## Public API
- `Agent::new(kind, make_model)` — built once per run. `make_model` builds a rig model from a name (Ollama today), so this module doesn't depend on a provider.
- `Agent::session(&tool_results) -> Session` — one per scenario; holds the conversation.
- `Session::send(input, timeout) -> Result<Turn>` — one user message in, one `Turn` out. The timeout covers the whole turn, including tool rounds.

## Files
- `mod.rs` — `Agent`, `Session`, shared helpers `history_json`, `truncate`, the test-only `Agent::ask`.
- `model.rs` — rig request loop: answer tool calls from mock results, up to `MAX_TOOL_ROUNDS` (8), until a text reply.
- `http.rs` — reqwest client with `${ENV}` headers, POST body, JSON Pointer extraction of answer and tool calls (plain and OpenAI shapes).
- `command.rs` — spawn per message; stdin = message, stdout = answer, `EVALFORGE_HISTORY` = earlier turns as JSON.

## Invariants
- Model sessions keep rig's full message list (tool calls and results included), so later turns can use earlier tool results.
- HTTP: history is sent only when there are earlier turns; header values are marked sensitive and never appear in errors.
- Command: stdin is written while stdout is read (`tokio::join!`) to avoid pipe deadlocks; `BrokenPipe` on stdin is ignored so the exit status is reported; `kill_on_drop(true)` so a timeout leaves no process behind.
- A tool call the suite didn't declare gets `{"error": "unknown tool X"}`, as a real runtime would.

## Depends on / used by
- Depends on: `suite`, `domain`. Used by: `runner`.

## Change recipes
- New agent kind: 1) variant in `suite::AgentKind`, 2) variant in `Agent` + arm in `Agent::new`, 3) new file with `pub(super) async fn ask(..)`, 4) arm in `Session::send_inner`, 5) round-trip test with a local fake.
- New HTTP response shape: extend `tool_calls_from` / `parse_reply` in `http.rs` and add a case to `reads_tool_calls_in_both_shapes`.

## Tests
- No real network or model: HTTP tests use a one-shot local `TcpListener`; command tests use `sh`, `tr`, `cat`, `sleep`. The model loop is exercised only by live runs (`examples/order-bot.yaml`).
