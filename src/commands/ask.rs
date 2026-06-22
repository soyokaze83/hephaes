//! `hephaes ask` — query the wiki (plan §8). Read-only; `--save` files the
//! answer back as a new wiki page.

use super::{base_overrides, ensure_config, repo_root, verbosity, wiki_abs};
use crate::agent::{prompts, AgentTask, Reporter};
use crate::cli::{AskArgs, GlobalArgs};
use crate::config::{Op, Paths};
use crate::wiki::frontmatter::Frontmatter;
use crate::wiki::{frontmatter, index, log};
use crate::{providers, util};
use anyhow::{bail, Result};
use owo_colors::OwoColorize;

pub async fn run(global: &GlobalArgs, args: AskArgs) -> Result<()> {
    let root = repo_root(None)?;
    let paths = Paths::new(&root);
    let ov = base_overrides(global);
    let cfg = ensure_config(&paths, &ov, true).await?;
    let wiki = wiki_abs(&root, &cfg);

    if !wiki.exists() {
        bail!("no wiki found at {} — run `hephaes init` first", cfg.wiki_dir);
    }

    let question = args.prompt.join(" ");
    let question = question.trim();
    if question.is_empty() {
        bail!("empty question");
    }

    let index_path = wiki.join("index.md");
    let index_content = std::fs::read_to_string(&index_path).unwrap_or_else(|_| {
        index::list_pages(&wiki)
            .iter()
            .map(|p| format!("- {} — {}", p.rel, p.title))
            .collect::<Vec<_>>()
            .join("\n")
    });

    let project = root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("project")
        .to_string();
    let provider = providers::build(&cfg, &paths, cfg.model_for(Op::Ask))?;

    let task = AgentTask {
        system: prompts::system_prompt(&project),
        instruction: prompts::ask_instruction(question, args.from_source),
        context: format!("# index.md\n\n{index_content}"),
        repo_map: String::new(),
        repo_root: root.clone(),
        wiki_dir: wiki.clone(),
        model: cfg.model_for(Op::Ask),
        read_only: true,
        max_iters: 40,
    };

    let reporter = Reporter::new(verbosity(global), util::is_interactive());
    let outcome = provider.run_agent(&task, &reporter).await?;
    reporter.finish();
    let answer = outcome.final_text.trim().to_string();

    println!("\n{}\n", answer);

    if args.save && !answer.is_empty() {
        let slug = util::slugify(question);
        let rel = format!("answers/{slug}.md");
        let fm = Frontmatter {
            title: Some(util::truncate_chars(question, 80)),
            kind: Some("answer".to_string()),
            summary: Some(util::truncate_chars(question, 120)),
            updated: Some(util::today()),
            ..Default::default()
        };
        let body = format!("# {}\n\n{}\n", util::truncate_chars(question, 80), answer);
        let page = frontmatter::render(&fm, &body);
        util::write_text(&wiki.join(&rel), &page)?;
        index::rebuild(&wiki)?;
        log::append(&wiki, "query", question, &format!("Filed answer → {rel}"))?;
        println!("{} saved to {}", "✓".green(), rel.dimmed());
    }
    Ok(())
}
