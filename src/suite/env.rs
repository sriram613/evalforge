//! `${NAME}` expansion for header values, so secrets come from the
//! environment instead of the suite file.

use anyhow::{Result, bail};

/// Replace every `${NAME}` in `value` with the environment variable NAME.
/// `lookup` is a parameter (not `std::env::var` directly) so tests don't
/// have to mutate the real process environment.
pub fn expand_env(value: &str, lookup: &impl Fn(&str) -> Option<String>) -> Result<String> {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    // RUST NOTE: `while let` loops as long as the pattern matches.
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            bail!("unclosed `${{` in header value");
        };
        let name = &after[..end];
        match lookup(name) {
            Some(v) => out.push_str(&v),
            None => bail!("environment variable {name} is not set (used in agent.http.headers)"),
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_env_vars_in_headers() {
        let env = |name: &str| (name == "KEY").then(|| "s3cret".to_string());
        assert_eq!(expand_env("Bearer ${KEY}", &env).unwrap(), "Bearer s3cret");
        assert_eq!(expand_env("no vars", &env).unwrap(), "no vars");
        let err = expand_env("Bearer ${MISSING}", &env)
            .unwrap_err()
            .to_string();
        assert!(err.contains("MISSING") && !err.contains("s3cret"), "{err}");
        assert!(expand_env("Bearer ${KEY", &env).is_err());
    }
}
