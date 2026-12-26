//! Shared vocabulary: what an exchange with an agent looks like (`Turn`,
//! `ToolCallRecord`) and how one rule was decided (`Check`).
//!
//! Produced by `agent` and `grading`, stored by `history`, shown by `report`
//! and `runner`. Depends on no other module in this crate, so every module
//! can use it without creating a cycle.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The judge's decision on one expectation.
// Field order matters: the model writes `evidence` before `met`, so it commits
// to what the answer actually says before deciding.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Check {
    /// The expectation being checked, copied exactly.
    pub expectation: String,
    /// A short quote or paraphrase from the answer that decides this check.
    pub evidence: String,
    /// true if the answer meets this expectation.
    pub met: bool,
}

/// One user message, the tools the agent called while handling it, and its reply.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Turn {
    pub user: String,
    #[serde(default)]
    pub tool_calls: Vec<ToolCallRecord>,
    pub answer: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallRecord {
    pub name: String,
    pub arguments: serde_json::Value,
    /// What the tool returned, when known (always for mock tools).
    pub result: Option<String>,
}

impl ToolCallRecord {
    /// `lookup_order({"order_id":"A1234"})`
    pub fn signature(&self) -> String {
        format!("{}({})", self.name, self.arguments)
    }
}
