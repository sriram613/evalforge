//! Turn a `ModelSpec` into a callable model. The only module that knows
//! about individual providers; everything else sees a provider-agnostic
//! `DynModel`.

use anyhow::{Context, Result, anyhow, bail};
use rig_core::{
    DynModel,
    operation::Completion,
    providers::{
        anthropic::wire::AnthropicConfig,
        gemini::GeminiConfig,
        ollama::OllamaConfig,
        openai::{
            OpenAIConfig,
            wire::{AZURE, DEEPSEEK, Dialect, GROQ, MISTRAL, OPENAI, OPENROUTER, TOGETHER},
        },
    },
};

use crate::suite::{ModelSpec, Provider, expand_env};

/// Build the model `spec` describes. `env` looks up environment variables
/// (a parameter so tests don't touch the real environment). Fails early,
/// before any scenario runs, when a required key or variable is missing.
pub fn build(
    spec: &ModelSpec,
    env: &impl Fn(&str) -> Option<String>,
) -> Result<DynModel<Completion>> {
    let expand = |field: &str, value: &Option<String>| -> Result<Option<String>> {
        value
            .as_deref()
            .map(|v| expand_env(v, env).with_context(|| format!("in {field}")))
            .transpose()
    };
    let base_url = expand("base_url", &spec.base_url)?;
    let region = expand("region", &spec.region)?;
    let key = api_key(spec, env)?;
    let name = spec.name.as_str();

    // RUST NOTE: every arm builds a different concrete model type; `.into()`
    // erases each one into the same `DynModel`, so the arms agree on a type.
    Ok(match spec.provider {
        Provider::Ollama => {
            // Without base_url, rig reads OLLAMA_API_BASE_URL, else localhost.
            let mut config = match base_url {
                Some(url) => OllamaConfig::new().with_base_url(url),
                None => OllamaConfig::from_env().context("reading OLLAMA_API_BASE_URL")?,
            };
            if let Some(key) = key {
                config = config.with_api_key(key);
            }
            config.client().completion(name).into()
        }
        Provider::Anthropic => {
            let mut config = AnthropicConfig::new(required(key)?);
            if let Some(url) = base_url {
                config = config.with_base_url(url);
            }
            config.client().completion(name).into()
        }
        Provider::Gemini => {
            let mut config = GeminiConfig::new(required(key)?);
            if let Some(url) = base_url {
                config = config.with_base_url(url);
            }
            config.client().completion(name).into()
        }
        Provider::Bedrock => bedrock(name, region)?,
        Provider::Openai => openai_shaped(&OPENAI, key, base_url)
            .completion(name)
            .into(),
        // Chat Completions is the one route every compatible server and
        // every Azure deployment serves.
        Provider::OpenaiCompatible => openai_shaped(&OPENAI, key, base_url).chat(name).into(),
        Provider::Azure => {
            let mut config = OpenAIConfig::with_key(&AZURE, required(key)?);
            if let Some(url) = base_url {
                config = config.with_base_url(url);
            }
            if let Some(version) = &spec.api_version {
                config = config.with_api_version(version);
            }
            config.client().chat(name).into()
        }
        Provider::Groq => openai_shaped(&GROQ, key, base_url).completion(name).into(),
        Provider::Mistral => openai_shaped(&MISTRAL, key, base_url)
            .completion(name)
            .into(),
        Provider::Openrouter => openai_shaped(&OPENROUTER, key, base_url)
            .completion(name)
            .into(),
        Provider::Together => openai_shaped(&TOGETHER, key, base_url)
            .completion(name)
            .into(),
        Provider::Deepseek => openai_shaped(&DEEPSEEK, key, base_url)
            .completion(name)
            .into(),
    })
}

/// What to add to a failed call's error so the fix is obvious.
pub fn failure_hint(spec: &ModelSpec) -> String {
    match spec.provider {
        Provider::Ollama => match &spec.base_url {
            Some(_) => " (is the Ollama server at base_url reachable?)".into(),
            None => " (is Ollama running? `ollama serve`, and `ollama pull` the model)".into(),
        },
        Provider::Bedrock => {
            " (check AWS credentials, region, and that the model is enabled in Bedrock)".into()
        }
        p => format!(" (check the {} key, model name and base_url)", p.name()),
    }
}

fn openai_shaped(
    dialect: &Dialect,
    key: Option<String>,
    base_url: Option<String>,
) -> rig_core::providers::openai::OpenAI {
    // Validation guarantees a key for providers that need one; compatible
    // servers without auth get an empty key, which sends no credential.
    let mut config = OpenAIConfig::with_key(dialect, key.unwrap_or_default());
    if let Some(url) = base_url {
        config = config.with_base_url(url);
    }
    config.client()
}

// RUST NOTE: `#[cfg(feature = "...")]` compiles an item only when that Cargo
// feature is on, so a build without Bedrock has no AWS SDK in it at all.
#[cfg(feature = "bedrock")]
fn bedrock(name: &str, region: Option<String>) -> Result<DynModel<Completion>> {
    let mut builder = rig_bedrock::client::BedrockRuntime::builder();
    if let Some(region) = region {
        builder = builder.region(region);
    }
    Ok(builder.build().completion(name).into())
}

#[cfg(not(feature = "bedrock"))]
fn bedrock(_name: &str, _region: Option<String>) -> Result<DynModel<Completion>> {
    bail!("this evalforge was built without Bedrock support (the `bedrock` feature)")
}

/// The API key: from `api_key` if set, else the provider's usual variable.
fn api_key(spec: &ModelSpec, env: &impl Fn(&str) -> Option<String>) -> Result<Option<String>> {
    if let Some(raw) = &spec.api_key {
        // The error names the variable, never its value.
        return expand_env(raw, env).map(Some).context("in api_key");
    }
    match spec.provider.key_env() {
        Some((var, needed)) => match env(var).filter(|v| !v.is_empty()) {
            Some(key) => Ok(Some(key)),
            None if needed => bail!(
                "provider {} needs an API key: set {var}, or point api_key at another variable",
                spec.provider.name()
            ),
            None => Ok(None),
        },
        None => Ok(None),
    }
}

fn required(key: Option<String>) -> Result<String> {
    key.ok_or_else(|| anyhow!("missing API key"))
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
    fn our_key_variables_match_rigs() {
        for (provider, dialect) in [
            (Provider::Openai, &OPENAI),
            (Provider::Azure, &AZURE),
            (Provider::Groq, &GROQ),
            (Provider::Mistral, &MISTRAL),
            (Provider::Openrouter, &OPENROUTER),
            (Provider::Together, &TOGETHER),
            (Provider::Deepseek, &DEEPSEEK),
        ] {
            assert_eq!(
                provider.key_env().unwrap().0,
                dialect.api_key_env,
                "{provider:?}"
            );
        }
    }

    #[test]
    fn missing_key_fails_before_any_call() {
        let none = |_: &str| None;
        let err = build(&spec(Provider::Openai), &none)
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains("OPENAI_API_KEY"), "{err}");

        let custom = ModelSpec {
            api_key: Some("${TEAM_KEY}".into()),
            ..spec(Provider::Anthropic)
        };
        let err = format!("{:#}", build(&custom, &none).err().unwrap());
        assert!(err.contains("TEAM_KEY") && err.contains("api_key"), "{err}");
    }

    #[test]
    fn builds_every_provider_without_network() {
        let env = |name: &str| Some(format!("value-of-{name}"));
        for provider in [
            Provider::Ollama,
            Provider::Openai,
            Provider::Anthropic,
            Provider::Gemini,
            #[cfg(feature = "bedrock")]
            Provider::Bedrock,
            Provider::Groq,
            Provider::Mistral,
            Provider::Openrouter,
            Provider::Together,
            Provider::Deepseek,
        ] {
            build(&spec(provider), &env).unwrap_or_else(|e| panic!("{provider:?}: {e:#}"));
        }
        for provider in [Provider::OpenaiCompatible, Provider::Azure] {
            let s = ModelSpec {
                base_url: Some("http://localhost:1234/v1".into()),
                ..spec(provider)
            };
            build(&s, &env).unwrap_or_else(|e| panic!("{provider:?}: {e:#}"));
        }
    }
}
