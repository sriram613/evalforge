//! One scenario: the user message(s) to send and the rules a good reply meets.

use std::collections::BTreeMap;

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub name: String,
    /// One user message. Use either this or `conversation`.
    #[serde(default)]
    pub input: Option<String>,
    /// Several user messages, sent one after another; the agent answers each.
    #[serde(default)]
    pub conversation: Option<Vec<String>>,
    /// Plain-English rules, checked by the judge against the whole exchange.
    #[serde(default)]
    pub expect: Vec<String>,
    /// Tools the agent must call, checked in code (no judge involved).
    #[serde(default)]
    pub expect_tools: Vec<ToolExpectation>,
    /// Tools the agent must never call, checked in code.
    #[serde(default)]
    pub forbid_tools: Vec<String>,
    /// Per-scenario tool results, overriding a mock tool's `returns`.
    #[serde(default)]
    pub tool_results: BTreeMap<String, serde_json::Value>,
}

/// `- lookup_order` or `- { name: lookup_order, args: { order_id: A1234 } }`.
// RUST NOTE: `untagged` tries each variant in order and keeps the first that
// fits, so YAML can use either the short or the long form.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum ToolExpectation {
    Name(String),
    Detailed {
        name: String,
        /// Arguments that must match exactly. Unlisted arguments are ignored.
        #[serde(default)]
        args: serde_json::Map<String, serde_json::Value>,
    },
}

impl ToolExpectation {
    pub fn name(&self) -> &str {
        match self {
            ToolExpectation::Name(n) | ToolExpectation::Detailed { name: n, .. } => n,
        }
    }

    pub fn args(&self) -> Option<&serde_json::Map<String, serde_json::Value>> {
        match self {
            ToolExpectation::Name(_) => None,
            ToolExpectation::Detailed { args, .. } => Some(args),
        }
    }
}

impl Scenario {
    /// The user messages to send, in order.
    pub fn messages(&self) -> Vec<&str> {
        match (&self.input, &self.conversation) {
            (Some(i), _) => vec![i.as_str()],
            (None, Some(c)) => c.iter().map(String::as_str).collect(),
            (None, None) => Vec::new(),
        }
    }

    pub(super) fn has_tool_checks(&self) -> bool {
        !self.expect_tools.is_empty()
            || !self.forbid_tools.is_empty()
            || !self.tool_results.is_empty()
    }
}
