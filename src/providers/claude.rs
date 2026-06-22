//! Claude native-agent backend: drives the installed `claude` CLI in headless
//! print mode (uses the user's subscription auth). hephaes constrains it to
//! file tools and parses the JSON result.

use super::{binary_on_path, compose_native_prompt, run_with_stdin, AuthStatus, Provider, ProviderKind};
use crate::agent::{AgentOutcome, AgentTask};
use crate::config::ProviderId;
use anyhow::{bail, Result};
use async_trait::async_trait;
use serde_json::Value;

pub struct ClaudeProvider {
    model: Option<String>,
}

impl ClaudeProvider {
    pub fn new(model: Option<String>) -> ClaudeProvider {
        ClaudeProvider { model }
    }
}

#[async_trait]
impl Provider for ClaudeProvider {
    fn id(&self) -> ProviderId {
        ProviderId::Claude
    }
    fn kind(&self) -> ProviderKind {
        ProviderKind::NativeAgent
    }

    async fn run_agent(&self, task: &AgentTask) -> Result<AgentOutcome> {
        let tools = if task.read_only {
            "Read Glob Grep LS"
        } else {
            "Read Edit Write Glob Grep LS"
        };

        let mut args: Vec<String> = vec![
            "-p".into(),
            "--append-system-prompt".into(),
            task.system.clone(),
            "--output-format".into(),
            "json".into(),
            "--allowed-tools".into(),
            tools.into(),
            "--add-dir".into(),
            task.wiki_dir.display().to_string(),
        ];
        if !task.read_only {
            // Auto-accept file edits so the build never blocks on a prompt.
            args.push("--permission-mode".into());
            args.push("acceptEdits".into());
        }
        if let Some(m) = task.model.as_ref().or(self.model.as_ref()) {
            args.push("--model".into());
            args.push(m.clone());
        }

        let prompt = compose_native_prompt(task);
        let out = run_with_stdin("claude", &args, &task.repo_root, &prompt).await?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);

        if !out.status.success() && stdout.trim().is_empty() {
            bail!(
                "claude exited with failure: {}",
                crate::util::truncate_chars(stderr.trim(), 600)
            );
        }

        // `--output-format json` yields a single result object.
        if let Ok(v) = serde_json::from_str::<Value>(stdout.trim()) {
            if v.get("is_error").and_then(|b| b.as_bool()).unwrap_or(false) {
                bail!(
                    "claude reported an error: {}",
                    v.get("result").and_then(|r| r.as_str()).unwrap_or("")
                );
            }
            return Ok(AgentOutcome {
                final_text: v
                    .get("result")
                    .and_then(|r| r.as_str())
                    .unwrap_or("")
                    .to_string(),
                tool_calls: v.get("num_turns").and_then(|n| n.as_u64()).unwrap_or(0) as usize,
                cost_usd: v.get("total_cost_usd").and_then(|c| c.as_f64()),
            });
        }

        // Fallback: treat raw stdout as the result.
        Ok(AgentOutcome {
            final_text: stdout.trim().to_string(),
            tool_calls: 0,
            cost_usd: None,
        })
    }

    async fn auth_status(&self) -> AuthStatus {
        if binary_on_path("claude") {
            AuthStatus::Ok
        } else {
            AuthStatus::NeedsLogin
        }
    }

    async fn list_models(&self) -> Result<Vec<String>> {
        Ok(vec![
            "claude-opus-4-8".to_string(),
            "claude-sonnet-4-6".to_string(),
            "claude-haiku-4-5".to_string(),
        ])
    }
}
