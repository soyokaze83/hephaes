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
hephaes mcp [path]         # MCP server over stdio (expose the wiki to MCP clients)
hephaes serve [path]       # local web app for browsing + asking
```

`init` and `update` are **fully autonomous** by default — they run end to end and
print a summary. Use `init --dry-run` to preview scope, or `--interactive` to gate
the build. `--commit` commits the wiki afterward.

While building, hephaes streams live progress to stderr — page-write milestones
plus a status line by default, every tool call with `-v`/`--verbose`, or only the
final summary with `-q`/`--quiet`. (stdout stays clean, so `hephaes ask … > out.md`
captures just the answer.)

## Interfaces beyond the terminal

The CLI, the MCP server, and the web app are thin front-ends over one shared
engine (`hephaes-core`), so answers are consistent across all three. The terminal
CLI is unchanged; `serve`/`mcp` are additive (default-on; build the bare CLI with
`--no-default-features`).

**MCP server** — `hephaes mcp [path]` speaks MCP (JSON-RPC) over stdio and exposes
read-only tools: `ask`, `list_pages`, `read_page`, `overview`, `status`. The
client's own model navigates via `list_pages`/`read_page` (or calls `ask`). Point an
MCP client at it:

```jsonc
// e.g. Claude Desktop / Cursor MCP config
{ "mcpServers": { "hephaes": { "command": "hephaes", "args": ["mcp", "/abs/path/to/repo"] } } }
```

**Local web app** — `hephaes serve [path]` runs a localhost web UI (default
`127.0.0.1:7878`) to browse the wiki and ask questions. Answers stream live (SSE);
markdown renders server-side; `[[wikilinks]]` are clickable. Binding a non-loopback
host requires `--token`.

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

Model lists are fetched **live** wherever the provider exposes them (Anthropic,
OpenAI, OpenRouter, Ollama — and `claude` too when an `ANTHROPIC_API_KEY` is
present), so new releases show up without a hephaes update. Where no listing
endpoint exists (subscription-only auth), a curated current-generation fallback
is shown — and the selector always offers **manual model-id entry**, so you can
pick any model the day it ships.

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
init   = "claude-fable-5"    # strongest model for the deep cold-start read
update = "claude-haiku-4-5"  # cheap/fast for incremental reconciliation
ask    = "claude-sonnet-5"   # balanced for Q&A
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
