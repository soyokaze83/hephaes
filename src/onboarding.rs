//! First-run selector (decision #7). Always asks — never detect-and-defaults.
//! Validates the choice (lists models / checks the CLI) and stores any pasted
//! key via the secret backend before persisting the non-secret selection.

use crate::config::{
    self, Config, Overrides, PartialConfig, Paths, ProviderId, DEFAULT_OLLAMA_URL,
};
use crate::providers::{
    binary_on_path, AnthropicProvider, ClaudeProvider, CodexProvider, Flavor, OpenAiCompat,
    Provider,
};
use crate::secret;
use anyhow::{anyhow, Result};
use inquire::{Password, PasswordDisplayMode, Select, Text};
use owo_colors::OwoColorize;

struct PChoice(ProviderId);
impl std::fmt::Display for PChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:<11} {}", self.0.as_str(), self.0.describe())
    }
}

/// Run the interactive selector and return a resolved config.
pub async fn run_wizard(
    paths: &Paths,
    ov: &Overrides,
    preselect: Option<ProviderId>,
) -> Result<Config> {
    println!("{}", "hephaes setup".bold());
    println!(
        "Choose a model provider. Subscription backends (claude/codex) use the installed CLI's \
         login; API backends need a key.\n"
    );

    let provider = match preselect {
        Some(p) => p,
        None => {
            let opts: Vec<PChoice> = ProviderId::all().into_iter().map(PChoice).collect();
            Select::new("Provider:", opts).prompt()?.0
        }
    };

    // Per-provider auth step.
    let mut ollama_url: Option<String> = None;
    match provider {
        ProviderId::Claude | ProviderId::Codex => {
            if !binary_on_path(provider.as_str()) {
                println!(
                    "{} `{}` is not on PATH. Install it and run `{} login` before using this backend.",
                    "warning:".yellow(),
                    provider.as_str(),
                    provider.as_str()
                );
            }
        }
        ProviderId::Ollama => {
            let url = Text::new("Ollama server URL:")
                .with_default(DEFAULT_OLLAMA_URL)
                .prompt()?;
            ollama_url = Some(url);
        }
        ProviderId::Anthropic | ProviderId::Openai | ProviderId::Openrouter => {
            if secret::get_key(paths, provider).is_none() {
                let key = Password::new(&format!("Paste your {} API key:", provider.as_str()))
                    .without_confirmation()
                    .with_display_mode(PasswordDisplayMode::Masked)
                    .prompt()?;
                secret::set_key(paths, provider, key.trim())?;
                println!("  key stored in {}.", secret::backend_name().dimmed());
            } else {
                println!("  using existing key for {}.", provider.as_str().dimmed());
            }
        }
    }

    // Model selection (also validates the key / URL where possible).
    let model = select_model(provider, paths, ollama_url.as_deref()).await?;

    // Persist non-secret selection.
    let partial = PartialConfig {
        provider: Some(provider),
        model: model.clone(),
        ollama_url: ollama_url.clone(),
        wiki_dir: ov.wiki_dir.clone(),
        ..Default::default()
    };
    config::save_partial(paths, &partial)?;

    println!(
        "\n{} provider={} model={}",
        "configured:".green().bold(),
        provider.as_str(),
        model.as_deref().unwrap_or("(default)")
    );

    config::resolve(paths, ov)?.ok_or_else(|| anyhow!("failed to load saved config"))
}

async fn select_model(
    provider: ProviderId,
    paths: &Paths,
    ollama_url: Option<&str>,
) -> Result<Option<String>> {
    let p: Box<dyn Provider> = match provider {
        ProviderId::Claude => Box::new(ClaudeProvider::new(None)),
        ProviderId::Codex => Box::new(CodexProvider::new(None)),
        ProviderId::Anthropic => {
            Box::new(AnthropicProvider::new(secret::get_key(paths, provider), None))
        }
        ProviderId::Openai => Box::new(OpenAiCompat::new(
            Flavor::OpenAi,
            "https://api.openai.com/v1".to_string(),
            secret::get_key(paths, provider),
            None,
        )),
        ProviderId::Openrouter => Box::new(OpenAiCompat::new(
            Flavor::OpenRouter,
            "https://openrouter.ai/api/v1".to_string(),
            secret::get_key(paths, provider),
            None,
        )),
        ProviderId::Ollama => {
            let base = format!(
                "{}/v1",
                ollama_url.unwrap_or(DEFAULT_OLLAMA_URL).trim_end_matches('/')
            );
            Box::new(OpenAiCompat::new(Flavor::Ollama, base, None, None))
        }
    };

    let ids = match p.list_models().await {
        Ok(v) => v,
        Err(e) => {
            println!(
                "{} could not list models ({e:#}); enter one manually.",
                "warning:".yellow()
            );
            Vec::new()
        }
    };

    pick_model(ids, provider.is_native_agent())
}

const DEFAULT_LABEL: &str = "(use provider/CLI default)";

fn pick_model(ids: Vec<String>, allow_default: bool) -> Result<Option<String>> {
    let mut opts: Vec<String> = Vec::new();
    if allow_default {
        opts.push(DEFAULT_LABEL.to_string());
    }
    opts.extend(ids);

    if opts.is_empty() {
        let m = Text::new("Model id:").prompt()?;
        let m = m.trim().to_string();
        return Ok(if m.is_empty() { None } else { Some(m) });
    }

    let choice = Select::new("Model:", opts).prompt()?;
    if choice == DEFAULT_LABEL {
        Ok(None)
    } else {
        Ok(Some(choice))
    }
}
