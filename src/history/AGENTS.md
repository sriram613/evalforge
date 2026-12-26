# history — saved runs and regression detection

## Owns
- The on-disk run format, finding the previous run, and classifying each scenario as regressed / fixed / new / unchanged. Not: rendering (report, runner).

## Public API
- `History::new(root, suite_path, target: Option<Target>)`, `.latest() -> Option<RunRecord>`, `.save(&RunRecord)`, `.report_path()`.
- `RunRecord`, `ScenarioRecord { name, turns, status, checks, error, seconds }`, `Status { Pass, Fail, Error }`.
- `Baseline::new(Option<&RunRecord>)`, `.change(name, status) -> Option<Change>` (`None` on a first run), `.started_at()`.
- `Change { Regressed, Fixed, New, Unchanged }`.

## Files
- `mod.rs` — `History` store, `FORMAT_VERSION`, version-aware `load`.
- `record.rs` — serialized types.
- `baseline.rs` — `Change`, the private `change` rule, `Baseline`.

## Invariants
- Layout: `<history-dir>/<suite-file-stem>/runs/<YYYYmmdd-HHMMSS.mmm>.json` and `.../report.html`. Timestamped names sort chronologically as strings. A suite with `local`/`ci` blocks passes `Some(target)` and uses `<stem>-local/` or `<stem>-ci/`, so runs on different models are never compared.
- `RunRecord.target`, `RunRecord.second_judge`, `ScenarioRecord.second_judge_error` and `Check.second` are optional (`skip_serializing_if`), so adding them did not need a format bump. `ScenarioRecord::disagreements()` counts split rules.
- Any change to `record.rs` or `domain` types that breaks old files must bump `FORMAT_VERSION` (now 2). `latest()` treats an older version as "start a new baseline" with a single note, never an error.
- Regressed = passed before and not now (fail or error). `Baseline` is the only place this is decided.
- Scenarios are matched across runs by name.

## Depends on / used by
- Depends on: `suite` (`Target`), `domain`. Used by: `runner`, `report`.

## Tests
- `saves_and_finds_latest_run` uses a temp dir unique per process; `baseline.rs` tests cover every transition.
