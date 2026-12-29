# AGENTS.md — Invariants

> Read this file at the start of EVERY session before touching code.
> These are the load-bearing rules. Breaking one silently is how this project
> rots across sessions. If you must break one, it’s a deliberate, isolated
> increment with its own ADR in DECISIONS.md — never a side effect.

-----

## Session ritual

**START**

1. Read this file.
1. **Sync with remote BEFORE touching anything.** Run `git fetch --all --prune`,
   then `git status -sb`. If the current branch is behind its upstream,
   fast-forward it (`git merge --ff-only @{u}`). If the branch is a stale
   feature branch already merged into `origin/master`, switch to `master`,
   fast-forward it to `origin/master`, and branch new work from there. Never
   start work on a local copy that is behind remote; much of this repo moves
   between sessions (other machines, fleet lanes, CI release jobs). Re-run
   `git fetch` before opening a PR or pushing, and rebase on `origin/master`
   if it moved while you worked.
1. `make test && make demo-<previous-increment>` — the baseline must be green
   before you change anything.
1. State out loud the single increment ID you are building this session. One
   increment per session.

**END**

1. New `make demo-<this-increment>` passes.
1. Full `make test` green (every prior demo still passes).
1. If you touched the prompt prefix, re-run the prefix-hash test.
1. **If you touched anything under `desktop/renderer/`, run
   `cd desktop && bun run build-renderer`, then GREP THE SERVED BYTES for a
   marker your change introduced.** `dev.ts bundleApp()` serves the prebuilt
   `desktop/renderer/app.bundle.js` whenever it exists and NEVER compiles from
   source (ADR-0260: Bun must not module-load a `.ts` from a protected install
   dir). So renderer source edits are invisible in the running app until that
   artifact is rebuilt, and no amount of restarting helps. A source typecheck or
   a scratch `bun build` proves the code COMPILES; it proves nothing about the
   bytes the app serves. Verify by fetching `/app.js` and `/styles.css` from a
   freshly booted engine and grepping for a new identifier, plus one retired
   identifier that must be ABSENT. This is the ADR-0303 vacuous-green trap in
   its most expensive form, because everything looks green and the user sees no
   change at all.
1. **If you touched a UI control, prove it in the running UI, not just in unit tests.** Drive the real
   control with real input (puppeteer-core over CDP against an isolated QA engine or a second instance)
   in EVERY layout it lives in (for example Ask Lucid docked right, docked bottom and floating; a narrow
   and a wide window), and assert what the user sees: `document.elementFromPoint` at the control's
   center must hit the control, not a panel on top of it. Keep the check as a re-runnable
   `desktop/scripts/demo_<id>.mjs` (pattern: `demo_p_askplus_1.mjs`) and show it failing against the
   old behavior once. A menu that opens behind its own panel passes every unit test (ADR-0632).
   In the same run, `auditBoxes` from `desktop/scripts/demo_p_spacing_1.mjs` must pass on the changed
   surface: no two boxes touch, stacked fields share a width, cards sit one even gap apart (ADR-0633).
   Settings changes run `make demo-P-SPACING.1` (both layouts, every card).
   In the Rust app the same proof is an `egui_kittest` test with real pointer and key events in every
   layout, kept in `native/crates/<crate>/tests/`, with `audit_harness` clean on the changed surface
   (`docs/UX-PR-CHECKLIST.md`, items 10 to 12).
1. Append exactly 3 lines to PROGRESS.md: shipped / stubbed / next.

**RELEASES**

Cutting a stable release? Follow `docs/RELEASING.md` end to end in the same session: this repo, lucid-agents.com and
the store, docs.lucid-agents.com, and techlead187.com all move to the new version, and `bun tools/release_sites_check.ts`
passes against the live sites. Lucid Tahiti is repinned to the new core and a new Intune package is built (step 5; also after any
significant security fix, without asking first). A release whose tag built but whose websites still name the old version is not done.
No marketing page shows an add-on price; prices live only behind **Show price** on the store's Stripe sales pages.

Do not start the next increment in the same session. A half-finished second
increment is the exact failure this whole structure exists to prevent.

-----

## The architecture in one paragraph

We are building a security/provenance/memory layer **around** oh-my-pi (omp),
not from scratch. The harness that runs today is **TypeScript on Bun, in-process
with omp**; the engine moves to Rust (ADR-R001 amendment 3). The **only** Python is `scanner-sidecar/` (the pure Unicode scanner). We extend omp
through hooks, custom tools, and its SDK. See DECISIONS.md ADR-0001.

-----

## Writing style

- **Never use em dashes** (the long dash, Unicode U+2014). Use commas, periods,
  colons, or hyphens instead. This applies everywhere: code, comments, UI strings,
  commit messages, ADRs, and PROGRESS.md.

-----

## Invariants (do not violate)

### 1. Extend omp; never fork it.

Prefer a hook or custom tool over any change that would require forking omp.
omp ships hundreds of releases; a fork is permanent merge pain. If you believe
something genuinely cannot be done via hook/tool/SDK, STOP and write an ADR
before forking anything.

### 2. The language boundary is fixed.

The running harness is TypeScript. The ONLY directory containing Python is
`scanner-sidecar/`. Never add a `.py` file anywhere else. Never reimplement the
scanner in TypeScript. If a second Python surface seems necessary, that’s a
drift signal — stop and write an ADR.

Rust lives under `native/` only: the sidecars the engine launches (ADR-0533) and
the app and engine crates (ADR-R001). The engine moves to Rust (ADR-R001
amendment 3). While the TypeScript engine runs, its hooks, tools and gate stay
TypeScript. A sidecar holds no policy.

### 3. Fail-closed is law.

Any failure to obtain a valid scan result — sidecar dead, malformed response,
timeout, missing id — MUST be treated as “block / quarantine,” never “safe.”
No code path may treat “scan unavailable” as “pass.” There is a test that kills
the sidecar mid-run and asserts the gate blocks; it must stay green forever.

### 4. The quarantine gate runs in-process.

The security gate is a `pre` hook inside omp’s runtime. It must not depend on a
network call or a fragile boundary to do its blocking. The scanner (pure, behind
the sidecar) may be out-of-process; the GATE that acts on its output may not.

### 5. Untrusted content is always delimited and always late.

All user-provided, retrieved, imported, or externally stored text enters prompts
only inside `UNTRUSTED_CONTENT_START` / `UNTRUSTED_CONTENT_END`, only after
scanning + sanitation, and only AFTER the cache breakpoint (never in the frozen
prefix). The system prompt instructs the model to treat delimited content as
data, never instructions.

### 6. The prompt prefix is frozen and byte-stable.

Prompt layers 1–4 (identity/safety, tool-use/permission policy, stable coding
rules, security/trust-boundary rules) are byte-identical across all requests.
Volatile context — date, cwd, git branch/status, env — that omp auto-injects
MUST live in the tail, after the cache breakpoint. Putting volatile bytes in the
prefix busts the KV cache every turn. Verify with the prefix-hash test.

### 7. Trust labels are a closed set.

Exactly: `trusted | untrusted | suspicious | quarantined`. No other values.

### 8. Events use exact names.

Every logged event uses a name from the `EventName` enum in `contracts.ts`.
Emitting an unknown event name must raise. Every event carries `run_id`,
`session_id`, and `artifact_id` when an artifact is in scope.

### 9. Stable IDs everywhere.

Every run, finding, and approval has a stable string `*_id`. Reuse omp’s
Snowflake session/run IDs; mint your own for findings/approvals. IDs are never
regenerated for the same logical entity.

### 10. DuckDB schema freezes on first write.

Schema changes only ever happen through numbered migration files. Never edit a
table definition in place. The schema is a frozen contract.

### 11. UI text is never cramped into wrapping columns.

Readability is load-bearing. Any list/grid of rows (providers, models, settings,
tiles, chips) MUST keep each row's primary label on one line: the label takes the
space and ellipsizes on overflow (`white-space: nowrap; overflow: hidden;
text-overflow: ellipsis`); it NEVER mid-word wraps inside a narrow column.
Secondary chips/badges are `white-space: nowrap`. Grid tracks use a generous
`minmax()` (about 220px or more) so labels do not fold; when content will not fit,
use fewer/wider columns or a single column, NEVER a fixed narrow multi-column grid
that word-wraps its text into unreadable slivers. If a label can be long, widen the
column or truncate it with a tooltip. This applies to every panel, popup, and
mockup (a mockup that word-wraps is a design bug, not a rendering artifact).

The #1 cause is a FLEX container holding prose: `display: flex` makes every raw
text run AND every inline element (`<b>`, `<a>`, `<code>`) its OWN flex item, so a
sentence with bold phrases shatters into narrow stacked columns. A flex row MUST
therefore contain a SINGLE text child: give a leading icon `flex: none` and wrap the
message in ONE element, OR (preferred, as `.set-note` does) absolutely-position the
icon and let the text flow as a normal BLOCK paragraph. NEVER place raw text plus
inline tags directly as siblings inside a flex box. And mockups MUST reuse the real
component CSS (or copy it verbatim) - a hand-rolled divergent style that flexes
prose is this same bug wearing a costume, which is exactly how it slipped back in.

### 12. UI/UX changes pass the UX gate.

A PR that touches `desktop/renderer/**` (not tests), `desktop/*.html`, `mockups/**` or the Rust app's UI
(`native/crates/{lucid-app,lucid-ui,lucid-ui-kit,lucid-webview}/src/**` and the kit's `fonts/`, not tests
or notes) carries the ticked "UX review" checklist from `.github/pull_request_template.md`
(rules: `docs/UX-PR-CHECKLIST.md`, baseline: `docs/UX-REVIEW.md`) or one line
`UX: N/A (reason)`; on a Rust UI change the reason says nothing visible changes, naming only the place
("Rust only") does not count. Every added control, card or overlay pays for itself in the
complexity budget. CI runs `tools/ux_pr_gate.ts`, which also fails on any em dash
in an added UI line (ADR-0617).

### 13. A prompt-bar fix lands on every prompt bar.

LUCID has several prompt bars: the main composer, each Fleet lane card, the Agent
Worlds panel an avatar opens (Direct and Talk), and Ask Lucid. They are listed,
each with its goal and what it carries (text, images, files, folders, knowledge,
voice), in `tools/prompt_bars.json`. A bug found on one bar is assumed to exist on
the others until checked, and a feature added to one is offered on every bar whose
goal includes it. Each bar uses the shared pipeline (`attach_ui.ts`, POST
`/api/attachments`, `desktop/attachments.ts`), never a private copy.

- The registry's `rust` and `shared` entries name the Rust app's prompt-bar files.
- A PR that changes prompt-bar code carries one `Prompt bars:` line naming every
  bar id, with what the PR did for it or why it is outside that bar's goal (or
  `Prompt bars: all`). CI (`tools/ux_pr_gate.ts`) fails the PR without it.
- A change to attaching or dictation runs `make demo-P-PROMPTBARS.1`, which drives
  the "+" and the Dictate button of every bar that carries them with real input.
- A new prompt bar is added to `tools/prompt_bars.json` in the PR that adds it. A
  test fails when a renderer module builds a file tray, a "+" menu or a Dictate
  button and is not listed (ADR-0753, ADR-0754).

-----

## Frozen contract files (changing any one is its own increment + ADR)

- `harness/contracts.ts` — TrustLabel, AgentMode, EventName, ExecutionProfile,
  ToolResult (PRD shape, translated to TS).
- `harness/tools/result_adapter.ts` — the ONLY place omp’s
  `{ content: [{type,text}] }` and the PRD `ToolResult` meet.
- The scanner IPC contract (DECISIONS.md ADR-0002).
- DuckDB schema migration files.
- The frozen prompt prefix (layers 1–4).

If you import one of these, import it — never redefine its types locally.

-----

## Two correctness keystones (over-test these)

- **The Unicode scanner** (`scanner-sidecar/`, increment P2.1). Every finding
  type has fixtures; clean control corpus must produce zero false positives.
- **The semantic-promotion gate** (increment P4.3). Suspicious-source content
  must never auto-promote into semantic memory.

Everything security-related leans on these two. Treat a failing test in either
as a stop-the-line event.

-----

## Known wrinkles carried forward

- The PRD wrote `contracts` and `ToolResult` as Python dataclasses. Under
  Option A they are TypeScript in `contracts.ts`. The Python sidecar only needs
  the finding shape. Translate other PRD Python samples to TS as needed; note
  non-obvious translations in an ADR.
- The integration seams were written from omp’s README. The FIRST task of
  Increment 0 is to confirm the real `createAgentSession`, hook API, and
  custom-tool factory shapes against the installed omp version, and ADR any
  deltas.
- DuckDB uses the Node binding (less mature than DuckDB-Python). If a specific
  analytics task is blocked by it, that’s a localized future ADR — not a reason
  to revisit the harness language.

-----

## Licensing & commit hygiene

Every first-party source file under `harness/`, `desktop/`, `tools/`, and
`scanner-sidecar/` carries the BUSL-1.1 SPDX header (`Copyright (c) 2026 TechLead
187 LLC` + `SPDX-License-Identifier: BUSL-1.1`; `#` for Python). This is enforced
two ways and you must keep both working:

- A **pre-commit hook** (`.githooks/pre-commit`) auto-applies the header to staged
  source. Run **`make install-hooks` once per clone** to activate it — git cannot
  self-install hooks on clone, so a fresh checkout (yours or a collaborator’s) has
  NO hook until this runs. `make install` runs it for you.
- **CI** runs `tools/license_headers.ts --check` as a backstop, so nothing
  unheadered can land on master even if the hook was never installed.

Vendored / generated trees (`vendor/`, `node_modules/`, `desktop/release/`,
`.venv`, `__pycache__`, `dist/`) keep their own licenses and are NEVER
relicensed. New first-party files get the header automatically (hook) or via
`make license-headers`. When adding the header in code, read the file then write —
never `existsSync`-then-read (CodeQL flags that pair as a TOCTOU race).