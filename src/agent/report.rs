//! Progress reporting for agent runs (init/update/ask).
//!
//! A `Reporter` is a Send+Sync sink that renders a live spinner plus milestone
//! scrollback while the agent works, honoring verbosity and whether we're on a
//! TTY. Providers feed it events (tool calls, page writes, notes); the command
//! layer reads the counters for the final summary.

use indicatif::{ProgressBar, ProgressStyle};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verbosity {
    Quiet,
    Normal,
    Verbose,
}

impl Verbosity {
    pub fn from_flags(quiet: bool, verbose: bool) -> Verbosity {
        if quiet {
            Verbosity::Quiet
        } else if verbose {
            Verbosity::Verbose
        } else {
            Verbosity::Normal
        }
    }
}

pub struct Reporter {
    pb: Option<ProgressBar>,
    verbosity: Verbosity,
    pages: AtomicUsize,
    reads: AtomicUsize,
}

impl Reporter {
    pub fn new(verbosity: Verbosity, tty: bool) -> Reporter {
        let pb = if tty && verbosity != Verbosity::Quiet {
            let pb = ProgressBar::new_spinner();
            pb.set_style(
                ProgressStyle::with_template("{spinner:.cyan} {msg}")
                    .unwrap_or_else(|_| ProgressStyle::default_spinner()),
            );
            pb.enable_steady_tick(Duration::from_millis(120));
            Some(pb)
        } else {
            None
        };
        Reporter {
            pb,
            verbosity,
            pages: AtomicUsize::new(0),
            reads: AtomicUsize::new(0),
        }
    }

    /// Print a scrollback line above the spinner (or plainly without one).
    ///
    /// Progress goes to stderr: it's unbuffered (so it streams live and survives
    /// interruption even when piped/redirected), and it keeps stdout clean for
    /// results like `ask` answers. indicatif also draws the spinner on stderr.
    fn line(&self, s: String) {
        match &self.pb {
            Some(pb) => pb.println(s),
            None => eprintln!("{s}"),
        }
    }

    fn status(&self, current: &str) {
        if let Some(pb) = &self.pb {
            pb.set_message(format!(
                "{current} · {} reads · {} pages",
                self.reads.load(Ordering::Relaxed),
                self.pages.load(Ordering::Relaxed)
            ));
        }
    }

    /// A tool/command invocation (read-like tools also bump the read counter).
    pub fn tool(&self, name: &str, target: &str) {
        if is_read_tool(name) {
            self.reads.fetch_add(1, Ordering::Relaxed);
        }
        if self.verbosity == Verbosity::Verbose {
            if target.is_empty() {
                self.line(format!("  → {name}"));
            } else {
                self.line(format!("  → {name} {target}"));
            }
        }
        let current = if target.is_empty() {
            name.to_string()
        } else {
            format!("{name} {target}")
        };
        self.status(&current);
    }

    /// A wiki page was created/updated. Writes to hephaes-managed files
    /// (HEPHAES.md/index.md/log.md) are not content pages and are ignored here.
    pub fn page(&self, path: &str) {
        if is_special_page(path) {
            return;
        }
        self.pages.fetch_add(1, Ordering::Relaxed);
        if self.verbosity != Verbosity::Quiet {
            self.line(format!("  ✓ {path}"));
        }
        self.status(&format!("writing {path}"));
    }

    /// Assistant prose — shown only in verbose mode.
    pub fn note(&self, text: &str) {
        if self.verbosity == Verbosity::Verbose {
            let t = text.trim();
            if !t.is_empty() {
                self.line(format!("  · {}", crate::util::truncate_chars(t, 200)));
            }
        }
    }

    pub fn finish(&self) {
        if let Some(pb) = &self.pb {
            pb.finish_and_clear();
        }
    }
}

fn is_read_tool(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "read" | "read_file" | "grep" | "glob" | "ls" | "list_dir" | "read_page" | "read_repo_map"
    )
}

fn is_special_page(path: &str) -> bool {
    matches!(
        path.rsplit('/').next().unwrap_or(path),
        "HEPHAES.md" | "index.md" | "log.md"
    )
}
