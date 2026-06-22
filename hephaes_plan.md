# hephaes — Plan

> A CLI that deeply reads a code repository, builds a Karpathy‑style LLM wiki for it, keeps that wiki current, and answers questions against it.
>
> `hephaes init` · `hephaes update` · `hephaes ask <prompt>`

Status: **planning / not implemented — decisions finalized**. This document captures the agreed design so the build (driven via `/goal`) has a clear spec. The finalized choices are summarized in §16.

---

## 1. Vision & scope

The Karpathy "LLM wiki" pattern is about turning a pile of **raw sources** into a **persistent, compounding, interlinked markdown wiki** that an LLM builds and maintains, mediated by a **schema** file that tells the LLM how to behave.

`hephaes` applies that pattern to a **code repository**:

| Karpathy layer | hephaes instantiation |
| --- | --- |
| Raw sources (immutable) | The repository's source files, manifests, configs, docs, README, git history |
| The wiki (LLM‑owned) | `wiki/` — architecture overview, module pages, concept/abstraction pages, data‑flow, glossary, decisions, index, log |
| The schema (config) | `wiki/HEPHAES.md` — page conventions, link style, frontmatter, and the ingest/query/lint workflows |

The closest existing reference points are **DeepWiki** (auto‑generated wikis for repos) and **aider's repo‑map** (tree‑sitter signature extraction), but local‑first, CLI‑driven, provider‑agnostic, and incremental — autonomous by default, with human‑in‑the‑loop oversight on demand in the Karpathy spirit.

**v1 scope:** a single repository, ingesting **all local files that are part of it** — source code *and* its own non‑code prose/config/data (README, `docs/`, ADRs, doc comments, manifests). Markdown output. **Explicitly out of scope for v1:** external/remote sources (GitHub issues/PRs, Slack, the web), standalone document libraries unrelated to the repo (articles/PDFs), images, multi‑repo, web UI, Marp/slides. Clean seams are left for these; they're not v1.

Why the name: Hephaestus, the craftsman god — the tool does the patient forge‑work of building and maintaining the artifact.

---

## 2. The three operations (mapped to the pattern)

- **Ingest → `init` / `update`.** The "sources" are everything local in the repo — code plus its own docs/prose/config/data. `init` is a cold‑start full read; `update` is incremental re‑ingestion of what changed (git diff). Both touch many wiki pages in one pass.
- **Query → `ask`.** Read the index, find relevant pages, synthesize a cited answer. Good answers can be filed back as new wiki pages.
- **Lint → `lint`.** Health‑check the wiki: contradictions, stale claims, orphan pages, missing pages for important concepts, broken cross‑references, drift from the actual code.

---

## 3. CLI surface

```
hephaes init [path]            # cold-start: scan repo, plan structure, build wiki/
hephaes update [path]          # incremental: re-ingest changed files, update affected pages
hephaes ask "<prompt>"         # query the wiki; optional --save to file the answer back
hephaes lint                   # health-check the wiki (optional v1+)
hephaes status                 # what's been ingested, last run, drift summary, cost so far
hephaes config                 # view/set provider + model + auth
hephaes providers              # list configured/available providers and their auth status
```

Common flags:

- `--provider <claude|codex|anthropic|openai|openrouter|ollama>` and `--model <id>`
- `--wiki-dir <path>` (default `./wiki`)
- `--concurrency <n>` (parallel page builds)
- `--dry-run` (init: print the planned page list + files-to-read + rough scope, write nothing)
- `--yes` / `--interactive` (autonomy level — see §13)
- `--include`/`--exclude` globs, `--max-file-bytes`
- `--commit` (git‑commit the wiki after the operation)
- `ask`: `--save [path]`, `--format <md|table|json>`, `--cite`, `--from-source` (allow reading code if wiki is insufficient)

Exit codes are CI‑friendly (`lint` returns non‑zero on health failures).

---

## 4. Wiki layout (the artifact `hephaes` produces)

Everything is plain markdown, Obsidian‑friendly (`[[wikilinks]]`, YAML frontmatter), and safe to commit to git.

```
wiki/
  HEPHAES.md          # the schema — conventions + workflows (see §5)
  index.md            # content catalog: every page, one-line summary, category
  log.md              # append-only chronological record of ingests/queries/lints
  overview.md         # "start here": what the project is, architecture at a glance
  architecture/
    <subsystem>.md
  modules/
    <module-or-package>.md    # one page per meaningful module/package
  concepts/
    <abstraction>.md          # key abstractions, domain concepts, patterns
  flows/
    <data-or-control-flow>.md # request lifecycle, build pipeline, etc.
  decisions/
    <adr>.md                  # design decisions (mined from code/docs/commits)
  glossary.md
```

Page frontmatter (drives Obsidian Dataview and our provenance index):

```yaml
---
title: Auth Service
type: module            # overview | architecture | module | concept | flow | decision | answer
sources:                # source files this page is derived from (provenance)
  - src/auth/**
  - src/middleware/session.ts
related: [[Session Handling]], [[User Model]]
updated: 2026-06-22
source_commit: a1b2c3d   # repo SHA this page was last reconciled against
---
```

`index.md` is the navigation backbone (read first on every query). `log.md` uses a grep‑able prefix: `## [2026-06-22] ingest | Auth Service` so `grep "^## \[" log.md | tail` works.

---

## 5. The schema file — `wiki/HEPHAES.md`

This is the heart of the Karpathy idea and the thing that makes hephaes a *disciplined maintainer* rather than a generic chatbot. Generated on `init`, then co‑evolved by you + the agent. It encodes:

- **Page taxonomy & when to create each type**, naming conventions, directory rules.
- **Link discipline:** `[[wikilinks]]`, every page must link to/from `index.md`, no orphans.
- **Frontmatter contract** (the YAML above) — especially `sources:` for provenance.
- **Workflows** the agent must follow for: *ingest a file*, *answer a query*, *lint*. (E.g. "on ingest: read file → identify affected pages via the manifest → update each → update index → append to log.")
- **Style:** concise, code‑aware, link `file_path:line` to source, flag contradictions explicitly instead of silently overwriting.

Because it lives in the wiki dir and is named like `CLAUDE.md`/`AGENTS.md`, agent backends that auto‑read those files get the conventions for free; for raw‑API backends we inject it into the system prompt.

---

## 6. How `init` works (the build pipeline)

The core challenge: a repo doesn't fit in a context window. So `init` is a **map → plan → build → link → synthesize** pipeline, with the expensive "build" step fanned out and resumable.

1. **Scan / map.** Walk the repo (respect `.gitignore` + `.hephaesignore`), classify files, skip binaries/lockfiles/vendored/build artifacts. Parse manifests (`package.json`, `pyproject.toml`, `go.mod`, `Cargo.toml`…), README, and the directory tree. Use **tree‑sitter** to extract a lightweight **repo map** (file → top‑level symbols/signatures) à la aider, so the planner sees structure cheaply without reading every line. Detect entry points, test layout, CI config.

2. **Plan.** The LLM, given the repo map + manifests + README, proposes the **wiki page list** (which modules/concepts/flows deserve pages) and writes a first‑draft `HEPHAES.md`. With `--dry-run` we stop here and print the plan + rough scope/cost estimate for approval.

3. **Build.** For each planned page, an agent task reads the relevant files (agentically via grep/glob/read tools) and writes the page. This is the parallelizable, resumable bulk of the work — checkpointed so a crash/interrupt resumes instead of restarting.

4. **Link & index.** Reconcile cross‑references, ensure no orphans, build `index.md`, build `glossary.md`.

5. **Synthesize.** Write `overview.md` last, tying the pages together into a coherent "start here." Append the run to `log.md`. Optionally `git commit`.

The build/link steps are a natural fit for a multi‑agent fan‑out (plan → page‑per‑agent → link/verify), which `/goal` can wire up; v1 can also run it as a single sequential agent if we prefer simplicity first.

---

## 7. How `update` works (incremental, provenance‑driven)

The reason a wiki compounds is that maintenance is cheap. We make `update` cheap with a **provenance manifest**.

- State lives in `.hephaes/manifest.json`: `lastCommit` (SHA), and a `sources` map of `path → {hash, pages: [...]}` — i.e. which wiki pages each source file feeds, and vice‑versa (reverse index).
- On `update`: compute the diff since `lastCommit` (or by content hash if not a git repo). For **changed/added/deleted** files, look up affected pages via the manifest, re‑read just those files, and update only those pages. Flag contradictions ("page X claimed Y; code now says Z") rather than silently rewriting. New significant files may spawn new pages; deleted ones may retire pages.
- Update `index.md`, append a dated `update` entry to `log.md`, bump `source_commit` on touched pages, optionally `git commit`.

This keeps `update` proportional to the change, not the repo size — the property that makes the wiki sustainable.

---

## 8. How `ask` works (query)

1. Read `index.md` to locate candidate pages (no embedding infra needed at moderate scale — the index *is* the retrieval layer, exactly as Karpathy notes).
2. Read those pages; if `--from-source`, allow falling back to reading the actual code when the wiki is thin.
3. Synthesize an answer with citations to wiki pages and `file_path:line`.
4. `--save` files the answer back as a `type: answer` page under e.g. `wiki/answers/` and links it into the index — so explorations compound just like ingests.

A `hephaes search` (BM25 over wiki pages, or shelling out to **qmd**) is the obvious upgrade once the wiki outgrows the index file; not needed for v1.

---

## 9. `lint` (optional v1+)

Ask the agent to health‑check: contradictions between pages, stale claims superseded by newer code, orphan pages, important concepts lacking a page, broken `[[links]]`, and **drift** (pages whose `source_commit` lags far behind, or whose `sources:` files changed without the page updating). Output a report and (with `--fix`) queue the repairs through the same update machinery.

---

## 10. Provider abstraction (the "connect to many providers" requirement)

This is the most important design axis. There are **two families** of backend, unified behind one `Provider` interface:

**A. Native‑agent backends** — delegate the agentic loop to an existing coding agent that brings its own file tools and (critically) **uses the user's existing subscription auth**. Because there is **no official Rust agent SDK**, hephaes drives these by **subprocess** against the already‑installed CLIs and parses their streaming JSON output:

- **Claude** via `claude -p --output-format=stream-json` headless (Claude Pro/Max subscription *or* `ANTHROPIC_API_KEY`). `claude` CLI is already installed here.
- **Codex** via `codex exec` (ChatGPT subscription *or* OpenAI API key). `codex` CLI is already installed here — and is itself written in Rust, so the pairing is natural.

hephaes feeds them the system prompt + task and **sandboxes file writes to `wiki/`** (and reads to the repo). Cheapest path to a working agent; best subscription story. Trade‑off vs an SDK: we parse the CLI's JSON event stream ourselves instead of getting typed events.

**B. Raw‑model backends** — hephaes runs **its own agent loop** (`agent::loop`) and supplies the tools:

- **Anthropic Messages API**, **OpenAI API**, **OpenRouter** (OpenAI‑compatible, hundreds of models), **Ollama** (local, OpenAI‑compatible endpoint; no key).
- One `async-openai` client (with `base_url` override) covers OpenAI + OpenRouter + Ollama; a thin `reqwest` client covers the Anthropic Messages API. Optionally `rig` to avoid hand‑rolling the multi‑provider loop.

The unifying interface (Rust trait, `async-trait`):

```rust
#[async_trait]
pub trait Provider {
    fn id(&self) -> ProviderId;        // Claude | Codex | Anthropic | OpenAI | OpenRouter | Ollama
    fn kind(&self) -> ProviderKind;    // NativeAgent | RawModel
    // init/update: run a tool-using agent loop to read repo + write wiki
    async fn run_agent(&self, task: AgentTask) -> Result<AgentRun>;   // streams AgentEvents
    // ask: lighter-weight synthesis (may be implemented via run_agent)
    async fn complete(&self, req: CompletionRequest) -> Result<String>;
    async fn auth_status(&self) -> AuthStatus;   // Ok | NeedsLogin | MissingKey
}
```

The hephaes **tool set** (defined in `agent::tools`, used by raw‑model backends, and as the sandbox boundary for native ones): `list_dir`, `glob`, `grep`, `read_file`, `read_repo_map`, `list_pages`, `read_page`, `write_page`, `append_log`, `update_index`, and optional `web_search`. All writes constrained to the wiki dir; all reads constrained to repo + wiki.

### Configuration & onboarding

**Selection vs. secrets are stored separately.** Non‑secret selection (provider, model, Ollama URL, concurrency, ignore globs) lives in `config.toml`; **API keys are never written to `config.toml`** (it would get committed and leaked).

**First‑run selector (no detect‑and‑default).** On the first `hephaes init` with no config, an explicit interactive wizard (`inquire`) runs — it never silently picks a provider, because choosing a backend is a billing/privacy decision the user should make:

1. **Provider** — all six shown explicitly. Clean mapping: **claude/codex = use the installed CLI's own auth** (subprocess, subscription); **anthropic/openai = raw API with a key**, so "I have a Claude subscription" and "I have an Anthropic API key" are distinct choices.
2. **Per‑provider step** — anthropic/openai/openrouter → masked "paste API key" prompt; ollama → "server URL" prompt pre‑filled with `http://localhost:11434`; claude/codex → nothing to paste.
3. **Model** — live list where the API allows (`/api/tags` for Ollama, `/models` for OpenRouter/OpenAI), curated current list otherwise.

**Validate‑on‑select (not detect‑to‑default).** After the user picks, the wizard checks it actually works — claude/codex logged in? Ollama URL answering? key valid (one cheap `/models` call)? — and fails immediately with a fix instead of letting `init` crash later.

**Key storage → OS keychain, with a gitignored fallback (decided).** Pasted keys go to the OS keychain via the `keyring` crate — **Windows Credential Manager**, macOS **Keychain**, Linux **Secret Service**. Where no native store exists (headless Linux), fall back to a gitignored `.hephaes/credentials.toml` at `chmod 600`. An env var (or `.env` via `dotenvy`) always **overrides** the stored key.

**Precedence (first wins) — keeps CI non‑interactive:**

```
--provider/--model flags  →  env / .env  →  keychain/credentials  →  .hephaes/config.toml  →  ~/.config/hephaes/config.toml
```

The selector triggers only when **unconfigured and on an interactive TTY**; with flags+env set (or in CI), it's bypassed entirely. `hephaes config` / `hephaes login` re‑run the wizard; `hephaes providers` reports each backend's `auth_status()`.

---

## 11. Tech stack — Rust (decided)

**Rust.** Chosen for efficiency, memory safety, and single static‑binary distribution (no runtime for users to install). The systems‑heavy core of hephaes — repo scanning, tree‑sitter mapping, diffing/hashing, the write sandbox, concurrency — is exactly where Rust is strongest. The one trade‑off, accepted: no official Rust agent SDK, so subscription backends are driven by subprocess (see §10) and the LLM‑glue layer is less ergonomic than TS/Python.

Proposed crate stack:

- **CLI:** `clap` (derive). Interactive prompts via `dialoguer`/`inquire`; output via `indicatif` (progress) + `owo-colors`.
- **Async/HTTP/JSON:** `tokio`, `reqwest` (SSE streaming), `serde`/`serde_json`, `serde_yaml` (frontmatter).
- **Providers:** `async-openai` (OpenAI + OpenRouter + Ollama via `base_url`) + thin `reqwest` Anthropic client; optionally `rig` to unify the agent loop. `tokio::process` to drive the installed `claude`/`codex` CLIs.
- **Repo intelligence:** `ignore` (gitignore‑respecting parallel walk, from ripgrep), `tree-sitter` + grammar crates (`tree-sitter-rust`, `-python`, `-typescript`, …) for the repo map, `git2` (libgit2) for `update` diffs, `blake3`/`sha2` for content hashes.
- **Config/state:** `toml` + `figment` (layered config), `directories` (XDG paths), `keyring` (OS keychain — Win Credential Manager / macOS Keychain / Linux Secret Service), `dotenvy` (`.env`).

*(LLM‑specific crate maturity to confirm at implementation; Anthropic path may stay on raw `reqwest` rather than a community crate.)*

Proposed layout (Cargo workspace or single crate):

```
src/
  main.rs                # entry
  cli.rs                 # clap definitions, command dispatch
  commands/{init,update,ask,lint,status,config}.rs
  providers/{mod,claude,codex,anthropic,openai,openrouter,ollama}.rs
  agent/{loop,tools,sandbox}.rs        # raw-model agent loop + tool impls + write sandbox
  repo/{scanner,repomap,diff}.rs       # ignore-walk, tree-sitter map, git2/hash diff
  wiki/{schema,index,log,frontmatter}.rs
  state/manifest.rs                    # .hephaes/manifest.json provenance
  config.rs
```

---

## 12. Repo scanning, ignore rules, scaling

- Respect `.gitignore`; add `.hephaesignore`. Default‑skip: binaries, lockfiles, `node_modules`/`vendor`/`dist`/`build`, generated code, files over `--max-file-bytes`.
- **Repo map first** (tree‑sitter signatures) so planning/cross‑referencing is cheap; full file reads happen only during page builds and only for that page's relevant files.
- Concurrency cap on parallel page builds; checkpointed + resumable so large repos and interruptions don't mean starting over.
- `--dry-run` surfaces scope before spending tokens.

---

## 13. Autonomy / human‑in‑the‑loop

**Default: fully autonomous.** Both `init` and `update` run start‑to‑finish with no approval gate, then print a summary + a `log.md` diff. This is the default precisely because the wiki is a reviewable git artifact — you inspect the *result* (the diff, in Obsidian or a PR) rather than gating mid‑run.

Opt‑in oversight for those who want Karpathy's tighter loop:

- `--dry-run` (init): print the planned page list + `HEPHAES.md` draft + rough scope/cost, write nothing.
- `--interactive`: pause at the plan stage and after page builds for approval/edits.

Since this should be browsable in Obsidian live, the wiki dir is plain markdown with `[[wikilinks]]` and frontmatter throughout.

---

## 14. Cost & safety

- Token cost of deep‑reading is the main risk → repo map + `--dry-run` estimate + concurrency limits + resumable checkpoints + incremental `update`.
- **Source files are immutable**: hephaes never writes outside `wiki/` and `.hephaes/`. The write sandbox enforces this for every backend.
- Optional `--commit` gives version history of the wiki for free; pairs well with reviewing wiki diffs in PRs.

---

## 15. Milestones (suggested build order for `/goal`)

Both provider families are v1 deliverables; M0 bootstraps with a single backend (a walking skeleton) and M2 completes the matrix.

- **M0 — Skeleton:** Cargo project, `clap` CLI scaffold, layered config, `Provider` trait, repo scanner (`ignore`) + tree‑sitter repo map (code + non‑code files), write sandbox. One backend wired end‑to‑end to prove the trait: Claude native‑agent by **subprocess** (`claude -p`, parsing stream‑json), since `claude` is installed.
- **M1 — `init`:** map → plan → build (sequential) → link → synthesize; `--dry-run`; `index.md`/`log.md`; provenance manifest written.
- **M2 — Providers (full matrix):** complete both families — Codex (subprocess) and the raw‑model backends (Anthropic via `reqwest`; OpenAI/OpenRouter/Ollama via `async-openai`) including hephaes's own agent loop in `agent::loop`. `hephaes providers`/`config` + `auth_status()`.
- **M3 — `update`:** git/hash diff → affected‑page resolution → targeted updates → contradiction flags.
- **M4 — `ask`:** index‑driven retrieval → cited synthesis → `--save` back into wiki.
- **M5 — Polish:** bounded‑concurrency parallel build, `lint`, `hephaes search`/qmd, `status` + cost reporting, `--commit`.

---

## 16. Decisions (finalized)

1. **Runtime → Rust.** Efficiency, memory safety, single‑binary distribution. See §11.
2. **Provider strategy → both families in v1.** Wire subscription backends (Claude/Codex via subprocess) *and* raw‑model backends (Anthropic via `reqwest`; OpenAI/OpenRouter/Ollama via `async-openai`) together, including hephaes's own agent loop for the raw ones. See §10.
3. **Autonomy → fully autonomous.** Both `init` and `update` run start‑to‑finish with no approval gate, then print a summary + log diff. `--dry-run` (init) and `--interactive` remain available as opt‑ins. See §13.
4. **Wiki location → in‑repo `./wiki/`** (commits with the project; `--wiki-dir` overrides).
5. **Build model → sequential first, parallelize later.** M1 builds pages one at a time; bounded concurrency added once the pipeline is proven. (Independent of provider count — "both families" is about *which* backends exist, not how many pages build at once.) See §6.
6. **Ingestion scope → all local repo files, code + non‑code; no remote.** Source code *and* the repo's own prose/config/data — README, `docs/`, ADRs, comments, manifests — are first‑class sources. External/remote sources (issues, PRs, Slack, web) are explicitly out of scope for v1, with clean seams left for later. See §2.
7. **Onboarding → explicit first‑run selector; keys in OS keychain.** No detect‑and‑default; the wizard always asks. Validate‑on‑select. Pasted keys → OS keychain (Windows Credential Manager / macOS Keychain / Linux Secret Service) with a gitignored `chmod 600` fallback for headless Linux; env/`.env` overrides; keys never in `config.toml`. See §10 → *Configuration & onboarding*.

No open decisions remain — the plan is ready for `/goal`.
