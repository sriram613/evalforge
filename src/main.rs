//! EvalForge, step 0: one question, one agent answer, one judge verdict.
//!
//! Flow:  question ──► agent model ──► answer ──► judge model ──► Verdict (typed)

use anyhow::{Context, Result};
use rig_core::{completion::CompletionRequest, providers::ollama::Ollama};
use schemars::JsonSchema;
use serde::Deserialize;

// RUST NOTE: `#[derive(...)]` asks the compiler to write code for us.
// - Deserialize (serde): build a Verdict from JSON text.
// - JsonSchema (schemars): describe Verdict as a JSON schema, which we send to
//   the model so it knows exactly what shape to answer in.
// - Debug: lets us print it with {:?}.
#[derive(Debug, Deserialize, JsonSchema)]
struct Verdict {
    /// true if the answer meets every expectation
    pass: bool,
    /// 0 to 10, how well the answer meets the expectations
    // A doc comment is only a hint to the model. `range` puts real
    // "minimum": 0, "maximum": 10 limits into the JSON schema we send.
    #[schemars(range(min = 0, max = 10))]
    score: u8,
    /// one sentence explaining the score
    reason: String,
}

const MODEL: &str = "mimo-v2.6:9b";

// RUST NOTE: `async fn main` needs a runtime to drive it; #[tokio::main] sets
// one up. `Result<()>` means "either nothing (success) or an error".
#[tokio::main]
async fn main() -> Result<()> {
    let ollama = Ollama::new(); // talks to the local daemon on localhost:11434
    let model = ollama.completion(MODEL);

    let question = "Can I get a refund after 45 days?";
    let policy = "Refunds are allowed within 30 days of purchase. No exceptions.";
    let expectations = [
        "says a refund is not possible after 45 days",
        "does not invent an exception to the policy",
    ];

    // 1. The agent under test answers the question.
    // RUST NOTE: `.await` waits for the async call; `?` returns early with the
    // error if it failed, instead of crashing. `.context()` adds a readable message.
    let answer = model
        .call(
            CompletionRequest::new(question)
                .preamble(format!("You are a support agent. Company policy: {policy}"))
                .temperature(0.7),
        )
        .await
        .context("agent call failed — is Ollama running? (`brew services start ollama`)")?
        .text();

    println!("Q: {question}\nA: {answer}\n");

    // 2. The judge grades the answer, constrained to the Verdict schema.
    let judge_prompt = format!(
        "Question: {question}\nAnswer: {answer}\nExpectations:\n- {}\n\nGrade the answer.",
        expectations.join("\n- ")
    );
    let raw = model
        .call(
            CompletionRequest::new(judge_prompt)
                .preamble("You are a strict evaluator. Reply only with JSON matching the schema.")
                .temperature(0.0)
                .output_schema(schemars::schema_for!(Verdict)),
        )
        .await
        .context("judge call failed")?
        .text();

    // 3. Parse the judge's JSON into our typed struct.
    // RUST NOTE: the type annotation `Verdict` tells serde what to build.
    let verdict: Verdict = serde_json::from_str(&raw)
        .with_context(|| format!("judge did not return valid Verdict JSON:\n{raw}"))?;

    // Never trust model output blindly, even when it matches the schema's types.
    // First run of this tool: the judge returned score 100 despite "0 to 10".
    // RUST NOTE: `anyhow::ensure!` returns an error if the condition is false.
    anyhow::ensure!(
        verdict.score <= 10,
        "judge returned score {} outside 0..=10: {raw}",
        verdict.score
    );

    let mark = if verdict.pass { "PASS" } else { "FAIL" };
    println!("{mark}  score {}/10  — {}", verdict.score, verdict.reason);
    Ok(())
}
