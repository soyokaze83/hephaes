//! hephaes — deeply reads a repository, builds and maintains a Karpathy-style
//! LLM wiki for it, and answers questions against it.
//!
//! See `hephaes_plan.md` for the design. Module layout mirrors plan §11.

mod agent;
mod cli;
mod commands;
mod config;
mod onboarding;
mod providers;
mod repo;
mod secret;
mod state;
mod util;
mod wiki;

use clap::Parser;
use owo_colors::OwoColorize;

#[tokio::main]
async fn main() {
    // Load `.env` if present so API keys can be sourced from it (decision #7).
    // Non-fatal: a missing .env is the common case.
    let _ = dotenvy::dotenv();

    let cli = cli::Cli::parse();
    if let Err(err) = commands::run(cli).await {
        eprintln!("{} {:#}", "error:".red().bold(), err);
        std::process::exit(1);
    }
}
