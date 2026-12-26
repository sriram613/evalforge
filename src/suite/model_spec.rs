//! Where a model runs: the provider, the model name, and how to reach it.
//! Used for both the agent under test and the judge.

use anyhow::{Result, bail};
use serde::Deserialize;

/// Inference providers EvalForge can call. `ollama` is the default, so a
/// suite that only says `model: x` keeps working.
// RUST NOTE: `rename_all = "kebab-case"` maps `OpenaiCompatible` to the YAML
// value `openai-compatible`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Provider {
    #[default]
    Ollama,
    Openai,
    /// Any server speaking OpenAI's Chat Completions API: vLLM, LM Studio,
    /// llama.cpp, LiteLLM, Together, Foundry serverless models, and so on.
    OpenaiCompatible,
    Anthropic,
    /// Azure OpenAI and Azure AI Foundry deployments of OpenAI models.
    Azure,
    Gemini,
    Bedrock,
    Groq,
    Mistral,
    Openrouter,
    Together,
    Deepseek,
}

impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Provider::Ollama => "ollama",
            Provider::Openai => "openai",
            Provider::OpenaiCompatible => "openai-compatible",
            Provider::Anthropic => "anthropic",
            Provider::Azure => "azure",
            Provider::Gemini => "gemini",
            Provider::Bedrock => "bedrock",
            Provider::Groq => "groq",
            Provider::Mistral => "mistral",
            Provider::Openrouter => "openrouter",
            Provider::Together => "together",
            Provider::Deepseek => "deepseek",
        }
    }

    /// The environment variable read for the API key when `api_key` is not
    /// set, and whether a key is required.
    pub fn key_env(self) -> Option<(&'static str, bool)> {
        Some(match self {
            Provider::Ollama => ("OLLAMA_API_KEY", false),
            Provider::Openai => ("OPENAI_API_KEY", true),
            Provider::Anthropic => ("ANTHROPIC_API_KEY", true),
            Provider::Azure => ("AZURE_API_KEY", true),
            Provider::Gemini => ("GEMINI_API_KEY", true),
            Provider::Groq => ("GROQ_API_KEY", true),
            Provider::Mistral => ("MISTRAL_API_KEY", true),
            Provider::Openrouter => ("OPENROUTER_API_KEY", true),
            Provider::Together => ("TOGETHER_API_KEY", true),
            Provider::Deepseek => ("DEEPSEEK_API_KEY", true),
            // Local OpenAI-compatible servers usually need no key; set
            // `api_key` when yours does. Bedrock uses AWS credentials.
            Provider::OpenaiCompatible | Provider::Bedrock => return None,
        })
    }
}

/// A validated model location. `api_key`, `base_url` and `region` may hold
/// `${NAME}` references, expanded when the model is built so a missing
/// variable only matters for the target actually run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelSpec {
    pub provider: Provider,
    pub name: String,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    pub region: Option<String>,
    pub api_version: Option<String>,
}

impl ModelSpec {
    /// Check the settings fit the provider. `role` is "agent" or "judge",
    /// for error messages.
    pub fn validate(&self, role: &str) -> Result<()> {
        let p = self.provider;
        let only = |field: &str, set: bool, allowed: &[Provider]| -> Result<()> {
            if set && !allowed.contains(&p) {
                let names: Vec<&str> = allowed.iter().map(|a| a.name()).collect();
                bail!(
                    "{role}.{field} only applies to provider {}, not {}",
                    names.join(" or "),
                    p.name()
                );
            }
            Ok(())
        };
        only("region", self.region.is_some(), &[Provider::Bedrock])?;
        only(
            "api_version",
            self.api_version.is_some(),
            &[Provider::Azure],
        )?;
        if p == Provider::Bedrock && (self.base_url.is_some() || self.api_key.is_some()) {
            bail!(
                "{role}: bedrock uses your AWS credentials and region; remove base_url and api_key"
            );
        }
        if matches!(p, Provider::OpenaiCompatible | Provider::Azure) && self.base_url.is_none() {
            bail!(
                "{role}: provider {} needs base_url (your endpoint)",
                p.name()
            );
        }
        if let Some(key) = &self.api_key
            && !key.contains("${")
        {
            // A key typed into the file ends up in git; refuse it.
            bail!(
                "{role}.api_key must name an environment variable, like ${{MY_API_KEY}}, so the key never sits in the suite file"
            );
        }
        Ok(())
    }

    /// Short label for output, reports and history: the model name for
    /// Ollama (unchanged from earlier versions), `provider/model` otherwise.
    pub fn label(&self) -> String {
        match self.provider {
            Provider::Ollama => self.name.clone(),
            p => format!("{}/{}", p.name(), self.name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(provider: Provider) -> ModelSpec {
        ModelSpec {
            provider,
            name: "m".into(),
            base_url: None,
            api_key: None,
            region: None,
            api_version: None,
        }
    }

    #[test]
    fn validates_provider_settings() {
        assert!(spec(Provider::Openai).validate("agent").is_ok());
        assert_eq!(spec(Provider::Ollama).label(), "m");
        assert_eq!(spec(Provider::Openai).label(), "openai/m");

        let cases = [
            (spec(Provider::OpenaiCompatible), "needs base_url"),
            (spec(Provider::Azure), "needs base_url"),
            (
                ModelSpec {
                    region: Some("us-east-1".into()),
                    ..spec(Provider::Openai)
                },
                "only applies to provider bedrock",
            ),
            (
                ModelSpec {
                    api_key: Some("${K}".into()),
                    ..spec(Provider::Bedrock)
                },
                "AWS credentials",
            ),
            (
                ModelSpec {
                    api_key: Some("sk-live-123".into()),
                    ..spec(Provider::Openai)
                },
                "environment variable",
            ),
        ];
        for (s, want) in cases {
            let err = s.validate("judge").unwrap_err().to_string();
            assert!(err.contains(want), "{want}: {err}");
        }
    }
}
