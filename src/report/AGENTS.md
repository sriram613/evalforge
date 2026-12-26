# report — the HTML report

## Owns
- Rendering one self-contained HTML file for a run: summary stats, change badges, and per-scenario conversation, tool calls and evidence. Not: saving it (runner does).

## Public API
- `render(&RunRecord, &Baseline) -> Result<String>`

## Files
- `mod.rs` — builds a serializable `View` and renders it with minijinja.
- `report.html` — the template, embedded at compile time with `include_str!`. Inline CSS, no JavaScript, no external assets.

## Invariants
- The template name ends in `.html`, which turns on minijinja's HTML auto-escaping. Agent answers, tool arguments and evidence are untrusted text; tests assert `<script>` and tool arguments are escaped. Never use `|safe` on them.
- Follows `prefers-color-scheme` (light and dark); failed scenarios render `open`.
- Change badges appear only when there is a previous run.
- minijinja needs features `serde` (for `Value::from(Serde(..))`) and `json` (for `tojson`).

## Depends on / used by
- Depends on: `history`, `domain`. Used by: `runner`.

## Change recipes
- New field in the report: add it to `View`/`Row` (or the record), use it in `report.html`, and assert on a structural marker in tests (e.g. `class="badge c-regressed"`), not on a word that also appears in CSS.
- Visual changes: render a real run and check it in a browser in both light and dark mode.
