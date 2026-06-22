//! Codex native-agent backend: drives the installed `codex exec` non-interactive
//! runner (uses the user's ChatGPT subscription auth). The final agent message
//! is captured via `-o <file>`.

use super::{binary_on_path, compose_native_prompt, run_with_stdin, AuthStatus, Provider, ProviderKind};
use crate::agent::{AgentOutcome, AgentTask};
use crate::config::ProviderId;
use anyhow::{bail, Result};
use async_trait::async_trait;

pub struct CodexProvider {
    model: Option<String>,
}

impl CodexProvider {
    pub fn new(model: Option<String>) -> CodexProvider {
        CodexProvider { model }
    }
}

#[async_trait]
impl Provider for CodexProvider {
    fn id(&self) -> ProviderId {
        ProviderId::Codex
    }
    fn kind(&self) -> ProviderKind {
        ProviderKind::NativeAgent
    }

    async fn run_agent(&self, task: &AgentTask) -> Result<AgentOutcome> {
        let sandbox = if task.read_only {
            "read-only"
        } else {
            "workspace-write"
        };
        // Write the captured message into the repo's own .hephaes dir rather than
        // a predictable path in the shared system temp dir.
        let tmp_dir = task.repo_root.join(".hephaes");
        let _ = std::fs::create_dir_all(&tmp_dir);
        let last_msg = tmp_dir.join(format!("codex-last-{}.txt", std::process::id()));

        let mut args: Vec<String> = vec![
            "exec".into(),
            "--cd".into(),
            task.repo_root.display().to_string(),
            "-s".into(),
            sandbox.into(),
            "--skip-git-repo-check".into(),
            "--color".into(),
            "never".into(),
            "-o".into(),
            last_msg.display().to_string(),
        ];
        if let Some(m) = task.model.as_ref().or(self.model.as_ref()) {
            args.push("-m".into());
            args.push(m.clone());
        }

        // Codex has no system-prompt flag; prepend the role/conventions.
        let prompt = format!("{}\n\n{}", task.system, compose_native_prompt(task));
        let out = run_with_stdin("codex", &args, &task.repo_root, &prompt).await?;

        let final_text = std::fs::read_to_string(&last_msg)
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| String::from_utf8_lossy(&out.stdout).to_string());
        let _ = std::fs::remove_file(&last_msg);

        if !out.status.success() && final_text.trim().is_empty() {
            bail!(
                "codex exited with failure: {}",
                crate::util::truncate_chars(String::from_utf8_lossy(&out.stderr).trim(), 600)
            );
        }

        Ok(AgentOutcome {
            final_text: final_text.trim().to_string(),
            tool_calls: 0,
            cost_usd: None,
        })
    }

    async fn auth_status(&self) -> AuthStatus {
        if binary_on_path("codex") {
            AuthStatus::Ok
        } else {
            AuthStatus::NeedsLogin
        }
    }

    async fn list_models(&self) -> Result<Vec<String>> {
        // Codex resolves its own default; offer a small curated set.
        Ok(vec![
            "gpt-5".to_string(),
            "gpt-5-codex".to_string(),
            "o4-mini".to_string(),
        ])
    }
}
