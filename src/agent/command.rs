//! A command agent: run a program per user message, message on stdin,
//! answer on stdout, earlier turns in the EVALFORGE_HISTORY env var.

use std::process::Stdio;

use anyhow::{Context, Result, bail};
use tokio::io::AsyncWriteExt;

use super::{history_json, truncate};
use crate::domain::Turn;

/// Run the program once per user message. Earlier turns are passed in the
/// EVALFORGE_HISTORY environment variable as JSON (`[]` on the first turn).
pub(super) async fn ask(argv: &[String], history: &[Turn], input: &str) -> Result<String> {
    // RUST NOTE: slice patterns split a slice into its first item and the rest.
    let [program, args @ ..] = argv else {
        bail!("agent command is empty");
    };
    let mut child = tokio::process::Command::new(program)
        .args(args)
        .env("EVALFORGE_HISTORY", history_json(history).to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // If we time out and drop the future, don't leave the program running.
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("cannot start agent command `{}`", argv.join(" ")))?;

    // RUST NOTE: `take()` moves the stdin handle out of the child, so we own it
    // and can close it to signal end of input.
    let mut stdin = child.stdin.take().context("agent stdin unavailable")?;
    let write = async move {
        // RUST NOTE: an `async move` block is a future that owns `stdin`;
        // when it finishes, `stdin` is dropped, which closes the pipe.
        match stdin.write_all(input.as_bytes()).await {
            // A program may exit without reading its input. That's its
            // business: report its exit status below, not a "broken pipe".
            Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => Err(e),
            _ => Ok(()),
        }
    };
    // Write and read at the same time. Doing them one after the other can
    // deadlock on large messages: we block writing stdin while the program
    // blocks writing stdout that nobody is reading yet.
    // RUST NOTE: `tokio::join!` polls both futures concurrently and waits for both.
    let (written, output) = tokio::join!(write, child.wait_with_output());
    let output = output.context("agent command failed")?;
    written.context("cannot write to agent stdin")?;
    if !output.status.success() {
        bail!(
            "agent command exited with {}: {}",
            output.status,
            truncate(String::from_utf8_lossy(&output.stderr).trim(), 300)
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::time::Duration;

    use serde_json::{Value, json};

    use crate::agent::Agent;

    #[tokio::test]
    async fn command_agent_gets_history() {
        // Echoes the history it was given, so the second turn proves the first was passed.
        let agent = Agent::Command(vec![
            "sh".into(),
            "-c".into(),
            "cat >/dev/null; printf %s \"$EVALFORGE_HISTORY\"".into(),
        ]);
        let none = BTreeMap::new();
        let mut session = agent.session(&none);
        let first = session.send("hi", Duration::from_secs(5)).await.unwrap();
        assert_eq!(first.answer, "[]");
        let second = session.send("again", Duration::from_secs(5)).await.unwrap();
        let history: Value = serde_json::from_str(&second.answer).unwrap();
        assert_eq!(
            history,
            json!([{"role": "user", "content": "hi"}, {"role": "assistant", "content": "[]"}])
        );
    }

    #[tokio::test]
    async fn command_agent_round_trip() {
        // `tr` uppercases stdin: proves input goes in and output comes back.
        let agent = Agent::Command(vec!["tr".into(), "a-z".into(), "A-Z".into()]);
        let answer = agent.ask("hello", Duration::from_secs(5)).await.unwrap();
        assert_eq!(answer, "HELLO");
    }

    #[tokio::test]
    async fn command_agent_reports_failure_and_timeout() {
        let fails = Agent::Command(vec![
            "sh".into(),
            "-c".into(),
            "echo boom >&2; exit 3".into(),
        ]);
        let err = format!(
            "{:#}",
            fails.ask("x", Duration::from_secs(5)).await.unwrap_err()
        );
        assert!(err.contains("boom"), "{err}");

        // Exits without reading stdin; a large message makes the write hit the
        // closed pipe reliably. The exit status must win over "broken pipe".
        let big = "x".repeat(1 << 20);
        let ignores_input = Agent::Command(vec!["sh".into(), "-c".into(), "exit 4".into()]);
        let err = format!(
            "{:#}",
            ignores_input
                .ask(&big, Duration::from_secs(5))
                .await
                .unwrap_err()
        );
        assert!(
            err.contains("exited with") && !err.contains("pipe"),
            "{err}"
        );

        // A large message echoed back: would deadlock with write-then-read.
        let cat = Agent::Command(vec!["cat".into()]);
        assert_eq!(
            cat.ask(&big, Duration::from_secs(5)).await.unwrap().len(),
            big.len()
        );

        let slow = Agent::Command(vec!["sleep".into(), "5".into()]);
        let err = format!(
            "{:#}",
            slow.ask("x", Duration::from_millis(200)).await.unwrap_err()
        );
        assert!(err.contains("did not answer"), "{err}");
    }
}
