//! A test suite: which agent to test, which model judges, and the scenarios.
//! Loaded from a YAML file like `examples/support-bot.yaml`.

use std::collections::HashSet;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

mod agent_config;
mod env;
mod model_spec;
mod scenario;
mod target;

pub use agent_config::{AgentConfig, AgentKind, HttpAgent, MockTool, result_text};
pub use env::expand_env;
pub use model_spec::{ModelSpec, Provider};
pub use scenario::{Scenario, ToolExpectation};
pub use target::Target;

// RUST NOTE: `pub` makes a type or field visible outside this module (file).
// Without it, main.rs could not read `suite.scenarios`.
#[derive(Debug, Deserialize)]
// Reject unknown keys, so a typo like `expects:` is an error, not silently ignored.
#[serde(deny_unknown_fields)]
pub struct Suite {
    pub agent: AgentConfig,
    /// Same shape as `agent`: a model (any provider), an HTTP endpoint or a
    /// program. Model judges get structured output; the others must reply
    /// with the JSON described in their prompt.
    pub judge: AgentConfig,
    /// An optional second judge, any kind, that grades every plain-English
    /// rule again. It never changes pass/fail; rules where the two judges
    /// disagree are flagged as too vague, or the answer too borderline, to
    /// trust one verdict.
    #[serde(default)]
    pub second_judge: Option<AgentConfig>,
    // RUST NOTE: `Vec<T>` is a growable list, like a Python list but of one type.
    pub scenarios: Vec<Scenario>,
    /// True when the file has `local`/`ci` blocks, so the two targets may use
    /// different models and need separate history.
    // RUST NOTE: `skip` means serde never reads this from YAML; it gets its
    // Default (false) and is set after parsing.
    #[serde(skip)]
    pub targeted: bool,
}

impl Suite {
    /// Read and validate a suite file for `target`.
    // RUST NOTE: `impl AsRef<Path>` accepts a &str, String or PathBuf, anything
    // that can be viewed as a path. Functions without `self` are called as
    // `Suite::load(...)`, similar to a static method.
    pub fn load(path: impl AsRef<Path>, target: Target) -> Result<Suite> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("cannot read suite file {}", path.display()))?;
        Suite::parse(&text, target)
            .with_context(|| format!("invalid suite file {}", path.display()))
    }

    /// Parse YAML text. When the file has `local`/`ci` blocks, the other
    /// target is validated too, so a mistake in the `ci` block fails on a
    /// developer's machine instead of first showing up in CI.
    pub fn parse(text: &str, target: Target) -> Result<Suite> {
        let mut suite: Suite = serde_saphyr::from_str(text)?;
        suite.targeted = suite.agent.has_split()
            || suite.judge.has_split()
            || suite
                .second_judge
                .as_ref()
                .is_some_and(AgentConfig::has_split);
        if suite.targeted {
            let other = target.other();
            suite
                .resolved(other)
                .and_then(|s| s.validate())
                .with_context(|| format!("in the `{other}` settings"))?;
        }
        let resolved = suite.resolved(target)?;
        resolved.validate()?;
        Ok(resolved)
    }

    /// A copy with the `target` blocks merged in everywhere.
    fn resolved(&self, target: Target) -> Result<Suite> {
        Ok(Suite {
            agent: self.agent.for_target(target, "agent")?,
            judge: self.judge.for_target(target, "judge")?,
            // RUST NOTE: `map` + `transpose` turns Option<Result<T>> into
            // Result<Option<T>>, so `?` works on an optional value.
            second_judge: self
                .second_judge
                .as_ref()
                .map(|j| j.for_target(target, "second_judge"))
                .transpose()?,
            scenarios: self.scenarios.clone(),
            targeted: self.targeted,
        })
    }

    fn validate(&self) -> Result<()> {
        validate(&self.agent, &self.judge, &self.scenarios)?;
        if let Some(second) = &self.second_judge {
            let second = second.judge_kind().context("second_judge")?;
            if second.label() == self.judge.judge_kind()?.label() {
                bail!(
                    "second_judge must differ from judge; the same judge at temperature 0 just repeats itself"
                );
            }
        }
        Ok(())
    }
}

fn validate(agent: &AgentConfig, judge: &AgentConfig, scenarios: &[Scenario]) -> Result<()> {
    let kind = agent.kind()?;
    judge.judge_kind()?;
    if scenarios.is_empty() {
        bail!("suite has no scenarios");
    }
    let mut seen = HashSet::new();
    // RUST NOTE: `.iter()` borrows each item without moving it out of the Vec.
    for s in scenarios.iter() {
        // Names identify scenarios across runs, so duplicates would make
        // regression tracking ambiguous.
        if !seen.insert(s.name.as_str()) {
            bail!("duplicate scenario name '{}'", s.name);
        }
        // RUST NOTE: a closure that captures `s`, used to prefix errors.
        let fail = |msg: String| anyhow::anyhow!("scenario '{}': {msg}", s.name);
        match (&s.input, &s.conversation) {
            (Some(_), Some(_)) => {
                return Err(fail("set `input` or `conversation`, not both".into()));
            }
            (None, None) => return Err(fail("needs `input` or `conversation`".into())),
            (None, Some(c)) if c.is_empty() => {
                return Err(fail("`conversation` is empty".into()));
            }
            _ => {}
        }
        if s.expect.is_empty() && s.expect_tools.is_empty() && s.forbid_tools.is_empty() {
            return Err(fail("has no `expect` rules or tool checks".into()));
        }
        if s.has_tool_checks() {
            validate_tool_checks(&kind, s).map_err(|e| fail(e.to_string()))?;
        }
    }
    Ok(())
}

/// Tool checks need an agent whose tool calls EvalForge can see, and for
/// mock tools, every name must be declared (so a typo can't silently pass a
/// `forbid_tools` check).
fn validate_tool_checks(kind: &AgentKind, s: &Scenario) -> Result<()> {
    match kind {
        AgentKind::Model { tools, .. } => {
            let declared: HashSet<&str> = tools.iter().map(|t| t.name.as_str()).collect();
            let used = s
                .expect_tools
                .iter()
                .map(ToolExpectation::name)
                .chain(s.forbid_tools.iter().map(String::as_str))
                .chain(s.tool_results.keys().map(String::as_str));
            for name in used {
                if !declared.contains(name) {
                    bail!("tool '{name}' is not declared in agent.tools");
                }
            }
            Ok(())
        }
        AgentKind::Http(h) => {
            if !s.tool_results.is_empty() {
                bail!("`tool_results` only works with mock tools on a `model` agent");
            }
            if h.tool_calls_pointer.is_none() {
                bail!("tool checks on an http agent need agent.http.tool_calls_pointer");
            }
            Ok(())
        }
        AgentKind::Command(_) => {
            bail!(
                "tool checks need a `model` agent with `tools`, or an `http` agent with `tool_calls_pointer`"
            )
        }
    }
}

// RUST NOTE: tests live next to the code. `cargo test` compiles and runs them.
#[cfg(test)]
mod tests {
    use super::*;

    fn parse(yaml: &str) -> Result<Suite> {
        Suite::parse(yaml, Target::Local)
    }

    const SCENARIO: &str = "
judge: { model: m }
scenarios:
  - name: s
    input: hi
    expect: [x]
";

    const TOOLS: &str = "
agent:
  model: m
  tools:
    - name: lookup_order
      description: Look up an order
      parameters: { type: object, properties: { order_id: { type: string } } }
      returns: { status: delivered }
    - name: issue_refund
      description: Refund an order
      returns: ok
judge: { model: m }
";

    #[test]
    fn rejects_scenario_without_expectations() {
        let err = parse(&format!(
            "agent: {{ model: m }}{}",
            SCENARIO.replace("[x]", "[]")
        ))
        .unwrap_err()
        .to_string();
        assert!(err.contains("no `expect` rules"), "{err}");
    }

    #[test]
    fn rejects_typo_in_key() {
        let yaml = format!(
            "agent: {{ model: m }}{}",
            SCENARIO.replace("expect:", "expects:")
        );
        let err = parse(&yaml).unwrap_err().to_string();
        assert!(err.contains("expects"), "{err}");
    }

    #[test]
    fn accepts_each_agent_kind() {
        for agent in [
            "agent: { model: m, system: be nice }",
            "agent: { http: { url: 'http://localhost:8000/chat' } }",
            "agent: { command: [python3, bot.py] }",
        ] {
            let suite = parse(&format!("{agent}{SCENARIO}")).unwrap();
            suite.agent.kind().unwrap();
        }
    }

    #[test]
    fn http_defaults() {
        let suite = parse(&format!("agent: {{ http: {{ url: u }} }}{SCENARIO}")).unwrap();
        let AgentKind::Http(h) = suite.agent.kind().unwrap() else {
            panic!("expected http agent");
        };
        assert_eq!(
            (
                h.input_field.as_str(),
                h.output_pointer.as_str(),
                h.history_field.as_str()
            ),
            ("input", "/output", "history")
        );
        assert!(h.tool_calls_pointer.is_none());
    }

    #[test]
    fn rejects_zero_or_two_agent_kinds() {
        for agent in [
            "agent: {}",
            "agent: { model: m, command: [x] }",
            "agent: { command: [] }",
            "agent: { command: [x], system: s }",
            "agent: { http: { url: u, output_pointer: output } }",
            "agent: { http: { url: u, tool_calls_pointer: calls } }",
            "agent: { command: [x], tools: [{ name: t, description: d, returns: r }] }",
        ] {
            assert!(parse(&format!("{agent}{SCENARIO}")).is_err(), "{agent}");
        }
    }

    #[test]
    fn local_and_ci_pick_different_models() {
        let yaml = "
agent:
  system: be nice
  local: { model: small }
  ci:
    provider: openai
    model: big
    api_key: ${KEY}
judge:
  local: { model: small }
  ci: { http: { url: 'https://judge.example/grade' } }
scenarios:
  - name: s
    input: hi
    expect: [x]
";
        let local = Suite::parse(yaml, Target::Local).unwrap();
        assert!(local.targeted);
        assert_eq!(local.agent.kind().unwrap().label(), "small");
        let ci = Suite::parse(yaml, Target::Ci).unwrap();
        assert_eq!(ci.agent.kind().unwrap().label(), "openai/big");
        assert!(matches!(ci.judge.judge_kind().unwrap(), AgentKind::Http(_)));
        assert!(
            !parse(&format!("agent: {{ model: m }}{SCENARIO}"))
                .unwrap()
                .targeted
        );

        for (bad, want) in [
            // A typo anywhere fails at parse time, whichever target runs.
            (
                yaml.replace("provider: openai", "provider: opneai"),
                "opneai",
            ),
            // A mistake in the block not being run still fails locally.
            (
                yaml.replace("provider: openai", "provider: openai-compatible"),
                "in the `ci` settings: agent: provider openai-compatible needs base_url",
            ),
            (
                yaml.replace("  local: { model: small }\n  ci:", "  ci:"),
                "both a `local` and a `ci`",
            ),
            (
                yaml.replace("system: be nice", "model: x"),
                "both outside and inside",
            ),
        ] {
            let err = format!("{:#}", Suite::parse(&bad, Target::Local).unwrap_err());
            assert!(err.contains(want), "{want}: {err}");
        }
    }

    #[test]
    fn yaml_scalars_stay_text() {
        // `yes` and `no` are booleans in old YAML; rules and inputs must stay text.
        let yaml = format!(
            "agent: {{ model: m }}{}",
            SCENARIO
                .replace("input: hi", "input: yes")
                .replace("[x]", "[no]")
        );
        let suite = parse(&yaml).unwrap();
        assert_eq!(suite.scenarios[0].messages(), ["yes"]);
        assert_eq!(suite.scenarios[0].expect, ["no"]);
    }

    #[test]
    fn judge_can_be_any_kind_but_takes_no_prompt_or_tools() {
        for judge in [
            "judge: { provider: anthropic, model: claude }",
            "judge: { command: [python3, judge.py] }",
            "judge: { http: { url: u } }",
        ] {
            let yaml = format!(
                "agent: {{ model: m }}{}",
                SCENARIO.replace("judge: { model: m }", judge)
            );
            parse(&yaml).unwrap_or_else(|e| panic!("{judge}: {e:#}"));
        }
        let yaml = format!(
            "agent: {{ model: m }}{}",
            SCENARIO.replace(
                "judge: { model: m }",
                "judge: { model: m, system: be kind }"
            )
        );
        assert!(format!("{:#}", parse(&yaml).unwrap_err()).contains("judge takes no"));
    }

    #[test]
    fn second_judge_is_optional_and_must_differ() {
        let base = format!("agent: {{ model: m }}{SCENARIO}");
        assert!(parse(&base).unwrap().second_judge.is_none());
        let with = |second: &str| format!("{base}second_judge: {second}\n");
        let suite = parse(&with("{ provider: openai, model: gpt }")).unwrap();
        assert_eq!(
            suite.second_judge.unwrap().judge_kind().unwrap().label(),
            "openai/gpt"
        );
        let err = format!("{:#}", parse(&with("{ model: m }")).unwrap_err());
        assert!(err.contains("must differ"), "{err}");
        let split = parse(&with("{ local: { model: q }, ci: { model: r } }")).unwrap();
        assert!(split.targeted);
    }

    #[test]
    fn model_settings_only_with_model() {
        let yaml = format!("agent: {{ http: {{ url: u }}, provider: openai }}{SCENARIO}");
        assert!(
            format!("{:#}", parse(&yaml).unwrap_err())
                .contains("agent.provider only applies with `model`")
        );
    }

    #[test]
    fn rejects_duplicate_names() {
        let yaml = format!(
            "agent: {{ model: m }}{SCENARIO}  - name: s\n    input: again\n    expect: [y]\n"
        );
        let err = parse(&yaml).unwrap_err().to_string();
        assert!(err.contains("duplicate"), "{err}");
    }

    #[test]
    fn parses_conversations_and_tool_checks() {
        let yaml = format!(
            "{TOOLS}scenarios:
  - name: refund flow
    conversation: [I want a refund, order A1234]
    expect_tools:
      - lookup_order
      - {{ name: lookup_order, args: {{ order_id: A1234 }} }}
    forbid_tools: [issue_refund]
    tool_results:
      lookup_order: {{ status: delivered, days_since_delivery: 45 }}
"
        );
        let suite = parse(&yaml).unwrap();
        let s = &suite.scenarios[0];
        assert_eq!(s.messages(), ["I want a refund", "order A1234"]);
        assert_eq!(s.expect_tools[0].name(), "lookup_order");
        assert!(s.expect_tools[0].args().is_none());
        assert_eq!(s.expect_tools[1].args().unwrap()["order_id"], "A1234");
        // A YAML map becomes JSON text; a string stays as is.
        let AgentKind::Model { tools, .. } = suite.agent.kind().unwrap() else {
            panic!("expected model agent");
        };
        assert_eq!(result_text(&tools[0].returns), r#"{"status":"delivered"}"#);
        assert_eq!(result_text(&tools[1].returns), "ok");
        assert_eq!(tools[1].parameters["type"], "object");
    }

    #[test]
    fn rejects_bad_tool_checks() {
        let cases = [
            // typo in a tool name must not silently pass
            (format!("{TOOLS}scenarios:\n  - name: s\n    input: hi\n    forbid_tools: [issue_refnud]\n"), "not declared"),
            (format!("{TOOLS}scenarios:\n  - name: s\n    input: hi\n    conversation: [a]\n    expect: [x]\n"), "not both"),
            (format!("{TOOLS}scenarios:\n  - name: s\n    conversation: []\n    expect: [x]\n"), "empty"),
            (
                "agent: { command: [x] }\njudge: { model: m }\nscenarios:\n  - name: s\n    input: hi\n    expect_tools: [t]\n".into(),
                "tool checks need",
            ),
            (
                "agent: { http: { url: u } }\njudge: { model: m }\nscenarios:\n  - name: s\n    input: hi\n    expect_tools: [t]\n".into(),
                "tool_calls_pointer",
            ),
        ];
        for (yaml, want) in cases {
            let err = parse(&yaml).unwrap_err().to_string();
            assert!(err.contains(want), "{want}: {err}");
        }
    }
}
