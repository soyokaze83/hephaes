# hephaes

A CLI that deeply reads a code repository, builds a **Karpathy-style LLM wiki**
for it, keeps that wiki current, and answers questions against it.

The wiki is a persistent, interlinked collection of markdown under `wiki/` — an
overview, module pages, concept/flow pages, a glossary, plus a content `index.md`
and a chronological `log.md`. An LLM agent writes and maintains it; you read it
(Obsidian works great), curate sources, and ask questions. See `hephaes_plan.md`
for the full design.

## Install

```sh
cargo build --release
# binary at target/release/hephaes
```

Built pure-Rust (rustls, no OpenSSL/cmake required). For OS-keychain secret
storage, build with the optional feature:

```sh
cargo build --release --features keychain
```

## Commands

```sh
hephaes init [path]        # cold-start: scan repo, build wiki/
hephaes update [path]      # incremental: re-ingest changed files, update pages
hephaes ask "<question>"   # query the wiki (add --save to file the answer back)
hephaes lint               # health-check (broken links, orphans, drift); --deep adds an LLM pass
hephaes status             # config, wiki, and drift overview
hephaes config [show|set <k> <v>|path]
hephaes providers          # list backends and auth status
hephaes login [provider]   # run the provider selector / store a key
```

`init` and `update` are **fully autonomous** by default — they run end to end and
print a summary. Use `init --dry-run` to preview scope, or `--interactive` to gate
the build. `--commit` commits the wiki afterward.

While building, hephaes streams live progress to stderr — page-write milestones
plus a status line by default, every tool call with `-v`/`--verbose`, or only the
final summary with `-q`/`--quiet`. (stdout stays clean, so `hephaes ask … > out.md`
captures just the answer.)

## Providers

Two families, one interface:

| Provider | Kind | Auth |
| --- | --- | --- |
| `claude` | native-agent (subprocess) | your Claude subscription via the `claude` CLI |
| `codex` | native-agent (subprocess) | your ChatGPT subscription via the `codex` CLI |
| `anthropic` | raw-model (HTTP) | `ANTHROPIC_API_KEY` |
| `openai` | raw-model (HTTP) | `OPENAI_API_KEY` |
| `openrouter` | raw-model (HTTP) | `OPENROUTER_API_KEY` |
| `ollama` | raw-model (HTTP, local) | none (server URL) |

On first use, hephaes runs an explicit selector (it never auto-picks). Pick a
provider, paste a key (masked) or enter the Ollama URL, choose a model.

## Configuration & secrets

Precedence (first wins):

```
flags  →  env / .env  →  .hephaes/config.toml (project)  →  global config.toml
```

Non-secret selection (provider, model, wiki dir) lives in
`.hephaes/config.toml`. **API keys are never stored there** — they come from env
/ `.env`, the OS keychain (with `--features keychain`), or a gitignored
`.hephaes/credentials.toml` (chmod 600) fallback.

Per-operation models are supported:

```toml
[models]
init   = "claude-opus-4-8"
update = "claude-haiku-4-5"
ask    = "claude-sonnet-4-6"
```

## How it works

`init` scans the repo (respecting `.gitignore`/`.hephaesignore`, code *and*
docs/config), builds a heuristic repo map, writes `wiki/HEPHAES.md` (the
conventions the agent follows), then runs the agent to build the pages. hephaes
then deterministically rebuilds `index.md`, appends to `log.md`, and writes a
provenance manifest (`.hephaes/manifest.json`) mapping each source file to its
content hash and the pages it feeds. `update` hashes the repo against that
manifest to find what changed and which pages are affected, then reconciles only
those. Source files are immutable — hephaes only ever writes inside `wiki/`.
