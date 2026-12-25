//! The agent under test. For now: a model plus an optional system prompt.
//! Later steps add HTTP endpoints and external commands as agent types.

use std::time::Duration;

use anyhow::{Context, Result};
use rig_core::{DynModel, completion::CompletionRequest, operation::Completion};

/// Send one user message to the agent and return its reply.
// RUST NOTE: `&DynModel<Completion>` borrows the model (no copy, no ownership
// transfer). `Option<&str>` is "maybe a borrowed string".
pub async fn ask(
    model: &DynModel<Completion>,
    system: Option<&str>,
    input: &str,
    timeout: Duration,
) -> Result<String> {
    let mut request = CompletionRequest::new(input)
        .temperature(0.7)
        .max_tokens(1024);
    // RUST NOTE: `if let Some(x) = ...` runs the block only when there is a value.
    if let Some(system) = system {
        request = request.preamble(system);
    }
    // RUST NOTE: `tokio::time::timeout` races the call against a timer. It
    // returns Err(Elapsed) if the timer wins, so we get two layers of Result:
    // the outer `?` handles the timeout, the inner `?` the call's own error.
    let response = tokio::time::timeout(timeout, model.call(request))
        .await
        .with_context(|| format!("agent did not answer within {}s", timeout.as_secs()))?
        .context("agent call failed — is Ollama running? (`brew services start ollama`)")?;
    Ok(response.text())
}
