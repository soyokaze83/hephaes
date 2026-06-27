# hephaes — Interfaces Plan: MCP server + local web (+ unchanged CLI)

> Add two new front-ends for Q&A over a read-only project repo — an **MCP server**
> (`hephaes mcp`) and a **local web app** (`hephaes serve`) — by extracting the
> existing engine into a shared core. The **terminal CLI is preserved 100%**.

Status: **planning / not implemented**. Companion to `hephaes_plan.md` (the original
build). This doc covers only the new interfaces and the refactor that enables them.

---

## 1. Goal & hard constraints

- **New:** an MCP server so any MCP client (Claude Desktop, Cursor, Claude Code, …)
  can query the wiki as native tools; and a local web UI for rich, browsable,
  citation-clickable Q&A.
- **Constraint #1 — the CLI is untouchable.** Every existing command, flag, and the
  exact console output (incl. the v0.2.x streaming progress) must remain identical.
  The CLI becomes a thin client over the extracted core but behaves byte-for-byte
  the same. This is the acceptance bar for the refactor.
- **Constraint #2 — one binary.** Keep `cargo install hephaes` giving everything.
  `serve` and `mcp` are **subcommands** of the same `hephaes` binary (optionally
  behind on-by-default cargo features `web`/`mcp` for slim builds).
- **Constraint #3 — read-only by default.** Both new surfaces default to read-only
  (ask/read/browse). Mutating ops (`init`/`update`) stay CLI-first; exposing
  them via web/MCP is opt-in and guarded.
- **Non-goals:** mobile app, desktop app, multi-tenant/hosted SaaS, auth beyond a
  localhost/LAN token. We don't rebuild Obsidian — the web viewer is a focused Q&A
  surface, not a full wiki editor.

---

## 2. Architecture: one engine, three thin clients

Convert the single crate into a small Cargo workspace:

```
crates/
  hephaes-core/        # lib: the engine + everything non-frontend
    config, secret, repo, wiki, state, agent, providers   (moved from src/)
    engine.rs          # high-level ops: ask/init/update/status/lint + list/read pages
    progress.rs        # Progress trait + Event enum (frontend-agnostic)
  hephaes/             # bin: the `hephaes` CLI + serve + mcp subcommands
    cli.rs, commands/  # EXISTING terminal interface (unchanged behavior)
    serve/             # axum web app (feature = "web")
    mcp/               # MCP server   (feature = "mcp")
    progress_term.rs   # the indicatif renderer (moved out of core)
```

Every front-end calls the **same `engine::ask(...)`**, so answers are identical
across CLI, MCP, and web. The only thing that differs per front-end is rendering
and how progress events are surfaced.

```
                 ┌───────────────────────── hephaes-core ─────────────────────┐
   CLI  ───┐     │  engine::{ask, list_pages, read_page, status, init, update}  │
   MCP  ───┼────▶│  providers (claude/codex/anthropic/openai/openrouter/ollama)│
   Web  ───┘     │  wiki · repo · state · config · secret                      │
                 │  trait Progress { fn event(&self, Event) }                  │
                 └────────────────────────────────────────────────────────────┘
```

---

## 3. The core extraction (the enabler)

### 3.1 Engine API (`hephaes-core/engine.rs`)

```rust
pub struct EngineCtx { pub repo_root: PathBuf, pub paths: Paths, pub cfg: Config }
impl EngineCtx {
    /// Resolve config from the repo (.hephaes/config.toml + env + overrides).
    /// Never runs the interactive wizard — that stays CLI-only.
    pub fn load(repo_root: &Path, ov: &Overrides) -> Result<EngineCtx>;
}

pub struct AskOptions { pub from_source: bool, pub save: bool, pub model: Option<String> }
pub struct Citation { pub kind: CitationKind, pub target: String, pub line: Option<u32> } // Page | Source
pub struct AskResult {
    pub answer: String,            // markdown
    pub citations: Vec<Citation>,  // parsed from the answer (best-effort in v1)
    pub cost_usd: Option<f64>,
    pub saved_page: Option<String>,
}

pub async fn ask(ctx: &EngineCtx, q: &str, opts: &AskOptions, p: &dyn Progress) -> Result<AskResult>;
pub fn   list_pages(ctx: &EngineCtx) -> Vec<PageInfo>;
pub fn   read_page (ctx: &EngineCtx, rel: &str) -> Result<String>;
pub fn   status    (ctx: &EngineCtx) -> StatusReport;
pub async fn init  (ctx: &EngineCtx, opts: &InitOptions,  p: &dyn Progress) -> Result<BuildReport>;
pub async fn update(ctx: &EngineCtx, opts: &UpdateOptions, p: &dyn Progress) -> Result<BuildReport>;
pub fn   lint      (ctx: &EngineCtx) -> LintReport;
```

This is mostly a **lift** of today's `commands/ask.rs`, `init.rs`, etc. — the logic
moves into `engine`, and the command files become argument-parsing + rendering shells.

### 3.2 Progress becomes a trait (frontend-agnostic)

Today `agent::Reporter` is welded to `indicatif`. Split it:

```rust
// hephaes-core/progress.rs
pub enum Event { Tool { name: String, target: String }, Page { path: String }, Note(String) }
pub trait Progress: Send + Sync { fn event(&self, ev: Event); }
pub struct NoopProgress;          // for MCP / non-interactive
```

Providers and `runner::run_loop` call `progress.event(...)` instead of `reporter.*`.
Front-ends supply an impl:
- **CLI:** `TerminalProgress` (the current indicatif spinner + stderr milestones) —
  reproduces today's output *exactly* → CLI behavior preserved.
- **Web:** `SseProgress` → pushes events into a channel streamed to the browser.
- **MCP:** `NoopProgress` (or MCP progress notifications later).

### 3.3 Acceptance: prove the CLI is unchanged
Capture current CLI output (`--help` for every subcommand, an `init`/`ask`/`status`
run) as snapshots before the refactor; assert identical after. This is the gate.

---

## 4. MCP server (`hephaes mcp [path]`)

**Transport:** stdio (JSON-RPC 2.0) — what Claude Desktop / Cursor / Claude Code
spawn. SSE/HTTP transport is a later option for remote use.

**Implementation:** the official Rust SDK **`rmcp`** (decided). A hand-rolled
~200-line JSON-RPC-over-stdio loop (tokio stdin/stdout) is the fallback only if a
blocker emerges. *(Confirm `rmcp` API at build time.)*

**Tools exposed (read-only):**
| Tool | Args | Returns |
| --- | --- | --- |
| `ask` | `question`, `from_source?` | cited markdown answer (server-side synthesis) |
| `list_pages` | — | the wiki catalog (titles + summaries) |
| `read_page` | `path` | page markdown |
| `overview` | — | `overview.md` (the "start here" page) |
| `status` | — | provider/wiki/drift summary |

Retrieval is **LLM-driven, not keyword search**: the client's own model navigates via
`list_pages` → `read_page` (the same exploration `ask` does internally), or calls `ask`
for a turnkey synthesized answer. There is no lexical/BM25 index (see §6). Mutating tools
(`update`) are **off by default**, enabled only with `hephaes mcp --allow-write`.

**Resources (phase 2):** expose each wiki page as an MCP *resource*
(`hephaes://page/<rel>`) so clients can list/attach pages natively.

**Which repo?** The client launches the server; we take the repo path from
`hephaes mcp [path]` (default cwd) and `EngineCtx::load` from there.

**Client config snippet** (shipped in docs):
```json
{ "mcpServers": { "hephaes": { "command": "hephaes", "args": ["mcp", "/abs/path/to/repo"] } } }
```

---

## 5. Local web app (`hephaes serve [path]`)

**Server:** `axum` on `127.0.0.1:7878` by default (`--host`, `--port`). Reuses the
existing tokio runtime and provider clients.

**API:**
| Route | Purpose |
| --- | --- |
| `GET /` | the app shell (HTML + embedded assets) |
| `GET /api/pages` | sidebar catalog (HTML fragment) |
| `GET /api/page?path=` | rendered page (HTML via `pulldown-cmark`) |
| `GET /api/status` | status (HTML fragment) |
| `POST /api/ask` (SSE) | stream **Progress events**, then the rendered answer HTML |

The **SSE stream reuses the same Progress events** the CLI shows — so the browser
gets the same live "reading X · wrote Y" feedback during a long answer.

**Frontend (no build step, embedded): server-driven `htmx` over axum.**
- Two panes: a **chat** panel (ask box, streamed answer, cost) and a **wiki browser**
  (sidebar of pages + rendered page view).
- A **client-side filter** narrows the sidebar by title/summary as you type — a browsing
  convenience, not a ranked search, so it can never mislead an answer (see §6).
- **Rendering is server-side** with `pulldown-cmark`: routes return ready-to-swap
  **HTML fragments** and htmx swaps them into the DOM. Keeps rendering logic in Rust
  (one language) and minimizes vendored JS.
- Vendored client libs only for what's best done in-browser: **`highlight.js`** (code)
  and **`mermaid`** (diagrams), applied to swapped-in content. htmx itself is one
  ~14KB file. Everything embedded — no CDN, no Node at install time.
- **Live answers:** the htmx **SSE extension** consumes `/api/ask` — progress events
  stream in, then the final server-rendered answer HTML.
- **Clickable citations:** `[[wikilinks]]` → load the page fragment in-app; `file:line`
  → `vscode://file/<abs>:<line>` deep links (with a "copy path" fallback).
- "Save answer to wiki" button → `ask` with `save=true`.

**Embedding assets:** `rust-embed` bakes the vendored static files (htmx + SSE
extension, highlight.js, mermaid, CSS) into the binary. Assets are **committed, not
built** — no `web/dist`, no Node toolchain, no runtime file dependency.

**Security:** localhost-only by default. `--host 0.0.0.0` for LAN sharing requires
`--token <t>` (sent as a header/query) — refuse non-loopback binds without a token.
The server can spend model budget, so this guard matters.

---

## 6. Retrieval — LLM-driven (no keyword search in v1)

Retrieval stays unified on the existing **`ask` logic**: read `index.md`, let the model
choose which pages to open, then `read_page`. We deliberately **do not** add a separate
BM25/lexical search in v1 — it would be a parallel retrieval path that can disagree with
the model and surface the wrong pages (keyword overlap ≠ relevance), adding risk for
little gain over a model that can actually reason about relevance.

- **MCP:** the client's own model explores via `list_pages` → `read_page` (the same flow
  `ask` uses internally), or calls `ask` for a turnkey answer. No `search` tool.
- **Web:** the chat routes through the same server-side `ask`; the page sidebar uses a
  trivial **client-side title/summary filter** for browsing — not a ranked search, so it
  cannot mislead an answer.

**Future option (not v1):** if scale ever makes the `index.md`-driven approach costly, add
*semantic* retrieval (e.g. `qmd`'s hybrid keyword+vector + rerank) behind an
`engine::search()` signature — but only if measurements justify it, and semantic rather
than raw BM25.

---

## 7. Dependencies (all pure-Rust, rustls — consistent with `hephaes_plan.md`)

- Web: `axum`, `tower`, `tower-http` (cors/trace), `rust-embed`, `mime_guess`,
  `pulldown-cmark` (server-side markdown → HTML).
- MCP: `rmcp` (official Rust MCP SDK; manual JSON-RPC fallback only if blocked).
- Search: **none** — retrieval is LLM-driven (see §6).
- Frontend: **no build step** — htmx (+ SSE extension), highlight.js, and mermaid are
  committed as static files under `web/` and embedded; markdown renders server-side
  via `pulldown-cmark`. No Node toolchain at `cargo install`.

Workspace keeps the existing deps; web/mcp deps are gated by features so a
`--no-default-features` build is CLI-only and lean.

---

## 8. Distribution

- One binary `hephaes`; new subcommands `hephaes serve` and `hephaes mcp`.
- Cargo features: `default = ["web", "mcp"]`; `cargo install hephaes` ships all three
  interfaces; `cargo install hephaes --no-default-features` gives the bare CLI.
- `cargo install hephaes` continues to work unchanged for existing users.

---

## 9. Milestones

Each milestone's **Definition of Done** is in §11 (zero-warning build · `clippy`/`fmt`
clean · tests green · CLI snapshot gate · adversarial review). A milestone isn't
complete until its tests ship with it.

- **M0 — Core extraction (no behavior change).** Workspace; move modules into
  `hephaes-core`; lift `engine::{ask,list_pages,read_page,status,init,update,lint}`;
  introduce the `Progress` trait and move indicatif rendering to the CLI. **Gate:
  CLI output snapshots identical; existing tests pass.**
- **M1 — MCP server** (`hephaes mcp`): stdio JSON-RPC via `rmcp`, tools
  ask/list_pages/read_page/overview/status, client-config docs. Read-only.
- **M2 — Web app** (`hephaes serve`): axum + htmx, server-side `pulldown-cmark`
  rendering, SSE ask (live progress), embedded UI (chat + wiki browser with a
  client-side filter, highlight.js + mermaid, clickable citations), localhost bind.
- **M3 — Polish:** save-to-wiki from web, conversation **sessions**, structured citation
  parsing + `vscode://` links, LAN token mode, MCP resources, `--allow-write`.

---

## 10. Decisions (finalized)

1. **MCP SDK → official `rmcp`** (stdio). Hand-rolled JSON-RPC is a fallback only if a
   blocker emerges. See §4.
2. **Web rendering → server-side `htmx` + `pulldown-cmark`** (no build step). Markdown
   renders in Rust to HTML fragments; htmx swaps them; highlight.js + mermaid run on the
   result. Minimal vendored JS, single-binary preserved. See §5.
3. **Distribution → web + mcp on by default.** `cargo install hephaes` ships all three
   interfaces; `--no-default-features` gives the bare CLI. See §8.
4. **Conversation memory → sessions in M4.** `ask` stays stateless one-shot for M2/M3;
   a session/thread model for web + MCP follow-ups lands in M4. See §9.
5. **Search → none in v1 (LLM-driven retrieval).** No separate BM25/keyword index — MCP's
   client model explores via `list_pages`/`read_page` (or `ask`), and the web sidebar uses
   a client-side filter. Semantic search (`qmd`) is a future option only if scale demands.
   See §6.

No open decisions remain. Overarching constraint throughout: **the CLI is frozen and
snapshot-gated** — `serve`/`mcp` are purely additive.

---

## 11. Testing & quality (this is a `/goal` build — test rigorously)

This plan is executed autonomously via `/goal`. Tests are part of every milestone's
**Definition of Done**, not an afterthought.

**Definition of Done (every milestone):** compiles with **zero warnings** (`cargo build`
+ `cargo clippy -D warnings`), `cargo fmt --check` clean, all tests green, the **CLI
snapshot gate holds** (§3.3), and an **adversarial review pass** has run over the new
code (correctness · the CLI-frozen invariant · the relevant protocol).

**Mock provider — the key enabler.** Add a `MockProvider` implementing the `Provider`
trait that returns scripted tool calls / answers. It lets us test `engine`, MCP, and web
**without network, API keys, or cost**, and makes CI deterministic. Real-provider runs
are reserved for opt-in e2e (below).

**Test layers:**
- *Unit* — frontmatter parse/round-trip, manifest hash-diff & provenance, sandbox path
  containment, config precedence, citation parsing, engine helpers.
- *Engine integration* — `ask`/`init`/`update`/`status` against a small **fixture repo**
  with `MockProvider`: assert pages written, index/log/manifest, citations, sandbox.
- *CLI snapshot (the gate)* — capture `--help` for every subcommand + representative
  `init`/`ask`/`status`/`lint` runs (with `MockProvider`) **before** the refactor; assert
  byte-identical after. Tooling: `insta`/`trycmd` or a small hand-rolled harness.
- *MCP protocol* — drive the server over stdio JSON-RPC: `initialize`, `tools/list`,
  `tools/call` for each tool (with `MockProvider`); assert schemas + results; verify
  writes are refused unless `--allow-write`.
- *Web API* — test the axum router via `tower::ServiceExt::oneshot` (no real socket):
  routes return the expected HTML fragments / status; SSE `/api/ask` emits progress then
  the answer; non-loopback binds without `--token` are rejected.
- *End-to-end (opt-in, cost-gated)* — real provider on a tiny fixture, behind an env flag
  (e.g. `HEPHAES_E2E=1`) with a cheap model (haiku); never in default CI.

---

## 12. Long-term development (sustainability)

Built to keep evolving — invariants to hold and upgrades to add as the project warrants.

**Invariants (don't break):**
- `hephaes-core` has **no frontend dependencies**; front-ends are thin clients over it.
- The **`Provider`** and **`Progress`** traits are the stable seams — adding a provider or
  a new front-end (IDE, Slack, …) must not touch core logic.
- **CLI compatibility contract:** existing commands/flags/output never change silently
  (snapshot-gated). Behavior change ⇒ at least a minor version; breaking ⇒ major.

**As-needed (turn on when warranted):**
- **CI** (recommended early): GitHub Actions on push/PR — `fmt --check`, `clippy -D
  warnings`, `test` (MockProvider), and build **both** `default` and
  `--no-default-features` (prove the bare-CLI build still works). The GitHub remote exists.
- **Releases:** keep crates.io + GitHub in sync; tag `vX.Y.Z`; maintain `CHANGELOG.md`;
  workspace crate versions move together.
- **Docs:** per-interface README sections (`serve`, `mcp` + client-config snippets).
- **Extensibility seams kept open:** `engine::search()` (future semantic retrieval), MCP
  *resources*, more providers, more front-ends.

**Known follow-ups to track (not v1 blockers):**
- Native-agent `--allowed-tools` is an *auto-approve* list, not a hard sandbox (claude can
  still use Bash). Harden later (`--disallowed-tools`, or a stricter sandbox).
- Conversation sessions (M3), semantic search (only if scale demands), web auth beyond a
  LAN token.

---

## 13. Build execution notes (for the `/goal` run)

- **Snapshot the CLI baseline first** — before touching anything, capture the current CLI
  output; it's the gate for M0 and every milestone after.
- **Sandbox build gotcha:** cargo's incremental fingerprint occasionally misses source
  changes in this environment (a build prints "Finished" without recompiling). Before any
  *behavioral* test of a rebuilt binary, force a fresh build (`cargo clean -p hephaes` or
  equivalent) — never trust an un-recompiled binary for verification.
- **Cost discipline:** use `MockProvider` for all automated tests; reserve real-provider
  runs for opt-in e2e with a cheap model. Never burn the user's subscription in CI/tests.
- **Verify, then review:** after each milestone, run the tests, confirm the CLI gate, then
  an adversarial review pass before moving on.
- **Keep the CLI sacred:** if a change would alter CLI behavior, stop — that's a
  regression, not a feature.

---

## 14. As-built notes (v0.3.0)

What shipped vs. the plan, and the intentional deviations (all functional goals met;
CLI byte-identical, snapshot-gated by an automated test):

- **MCP SDK → hand-rolled JSON-RPC** instead of `rmcp`. The published `rmcp` API
  could not be verified in the headless build (the only fetchable example targeted a
  different major); per the plan's sanctioned fallback we implemented the small MCP
  wire protocol directly. Tools call the same engine, so migrating to `rmcp` later is
  contained. (Documented in `commands/mcp.rs`.)
- **Web client → minimal vanilla JS** (not htmx) with **server-side `pulldown-cmark`**
  rendering (the decision-#2 server-side choice holds). This avoids vendoring/downloading
  client libs and keeps the binary lean/no-build. htmx + highlight.js + mermaid remain a
  documented enhancement. (Documented in `commands/serve.rs`.)
- **Engine surface is read-only** (`ask` + `list_pages`/`read_page`/`status`). MCP/web
  are read-only by design, so `init`/`update`/`lint` stay CLI-first; lifting them into
  the engine (to enable `--allow-write`) is a tracked follow-up.
- **Deferred follow-ups** (all in §12): conversation sessions, MCP resources,
  `--allow-write` mutating tools, full client libs, semantic search.

Security hardening from the adversarial review: raw HTML in rendered markdown is
neutralized (no XSS in the web UI), the `--token` is enforced on API requests (not just
at bind), and `read_page` has a symlink-containment check matching the write sandbox.

