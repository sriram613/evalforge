//! Local vs CI targets: one suite file, different models or endpoints per
//! place it runs. `agent` and `judge` may each hold a `local:` and a `ci:`
//! block; the chosen block's settings are merged with the ones around it
//! (see `AgentConfig::for_target`).
//!
//! ```yaml
//! judge:
//!   local: { model: mimo-v2.6:9b }
//!   ci:    { provider: openai, model: gpt-4.1 }
//! ```

use std::fmt;

/// Where this run happens, which picks the `local` or `ci` block.
// RUST NOTE: `clap::ValueEnum` lets clap parse `--target local|ci` straight
// into this enum and list the choices in --help.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Target {
    Local,
    Ci,
}

impl Target {
    /// `--target` wins; otherwise the `CI` environment variable, which GitHub
    /// Actions, GitLab, CircleCI, Azure Pipelines and most others set.
    /// Returns the target and a short reason for the run header.
    pub fn detect(
        flag: Option<Target>,
        env: &impl Fn(&str) -> Option<String>,
    ) -> (Target, &'static str) {
        if let Some(t) = flag {
            return (t, "--target");
        }
        match env("CI") {
            Some(v) if is_truthy(&v) => (Target::Ci, "CI is set"),
            _ => (Target::Local, "CI not set"),
        }
    }

    pub fn other(self) -> Target {
        match self {
            Target::Local => Target::Ci,
            Target::Ci => Target::Local,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Target::Local => "local",
            Target::Ci => "ci",
        }
    }
}

// RUST NOTE: implementing `Display` lets a type be used in `format!("{t}")`.
impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.key())
    }
}

/// `CI=false` or `CI=0` (some people set these to opt out) count as unset.
fn is_truthy(v: &str) -> bool {
    !matches!(
        v.trim().to_ascii_lowercase().as_str(),
        "" | "0" | "false" | "no"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_target() {
        let none = |_: &str| None;
        let ci = |n: &str| (n == "CI").then(|| "true".to_string());
        let ci_false = |n: &str| (n == "CI").then(|| "false".to_string());
        assert_eq!(Target::detect(None, &none).0, Target::Local);
        assert_eq!(Target::detect(None, &ci).0, Target::Ci);
        assert_eq!(Target::detect(None, &ci_false).0, Target::Local);
        assert_eq!(
            Target::detect(Some(Target::Local), &ci),
            (Target::Local, "--target")
        );
    }
}
