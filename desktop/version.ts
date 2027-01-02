// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/version.ts — the single source of truth for the LUCID Agent IDE app version.
//
// The About panel reads APP_VERSION (bundled into the renderer), so bumping the version here
// updates the UI everywhere with no hardcoded duplicate in the markup. desktop/package.json
// MIRRORS this string (electron's app.getVersion() / electron-builder read package.json);
// version.test.ts asserts the two stay equal, so a bump in one is forced into the other.
//
// Launch baseline: v1.8.7. v1.8.8 = role onboarding + tour + providers reorg.
// v1.8.10 = Perplexity→Providers, set-note readability, Gemini model cards, macOS .pkg/cask.
// v1.8.11 = in-app network diagnostics (OAuth callback watcher) + OAuth re-login self-heal.
// v1.8.12 = OAuth broker lifespan fix (stdin:pipe) + device-flow support + auto-refresh.
// v1.8.14 = agent-trust UX (honest tool-failure chip, local-file egress, AI-LOC discoverability) +
//           role user guides + in-app browser Preview (panel, auto-surface-on-write, hardened sandbox).
//           (v1.8.13 skipped.)
// v1.8.15 = full-tree workspace folder browser (open a folder anywhere, ADR-0103) + bun trustedDependencies
//           so a from-source `bun install` actually installs Electron's binary.
// v1.8.16 = preview remote egress-gating (P-PREVIEW.3b) + every gate denial auditable & attributed
//           (P-ENT.4). Also carries the defensive, functionally-unverified agent preview_open (P-PREVIEW.3a).
// v1.8.17 = preview actually RENDERS the agent's apps: per-frame served CSP (P-PREVIEW.4b) fixes games that
//           showed only their HUD (a srcdoc frame inherited script-src 'self' and blocked inline scripts) +
//           agent-driven preview_open finalized against the real omp API + PREVIEW_POLICY steers the agent
//           to the panel instead of browser/eval/bash (P-PREVIEW.3a, PREFIX_VERSION 6).
// v1.8.18 = the agent can SEE its own rendered UI: preview_screenshot returns a PNG of the live preview as
//           ImageContent (P-PREVIEW.3a-shot) — renderer caches the shot, the read-tier tool fetches it.
// v1.8.19 = MULTI-FILE apps preview: fold an app's own relative css/js/img/fonts inline before serving
//           (P-PREVIEW.4c) so index.html + style.css + game.js renders under the same egress-blocked CSP.
// v1.8.20 = inline expandable code preview for tool steps (P-CHAT.1) — writes syntax-highlighted (Monaco),
//           edits as red/green diffs, "Open in editor →" into the full Monaco panel; FIX file-edit failures
//           via edit.mode=replace + native folder Browse (P-EDIT.1); preview auto-shows (no toast) + renders
//           nested-iframe wrappers (P-PREVIEW.4c follow-up); bigger default zoom + memory→$ icon.
// v1.8.21 = network whitelist FOUNDATION (P-NETWL.1, ADR-0106): a curated allow-list — internal/external
//           domain patterns (TLD `*.com` + exact sub-level) and IP/CIDR ranges, per-entry trust scope
//           (always|project|loop) + call budget — auto-allows egress on top of the per-site gate, always
//           under the enterprise-managed ceiling (fail-closed). Adds an OS-encrypted credential vault
//           (Electron safeStorage/DPAPI) for JWT/OAuth/SAML/PEM/API-key/basic secrets — stored encrypted or
//           REFUSED (never plaintext); native file picker + vault IPC/bridge plumbing. UI lands in .2–.4.
// v1.8.22 = network whitelist Settings UI (P-NETWL.2, ADR-0106): a "Network Whitelist" section to add/list/
//           remove domain patterns (`*.com` + exact) and IP/CIDR ranges by internal/external zone + trust
//           scope + call budget, with an optional auth credential (paste or native file upload) stored in the
//           OS-encrypted vault (fail-closed: refused, never plaintext). CRUD via /api/whitelist; a match is
//           read by the live egress gate to auto-allow under the managed ceiling.
// v1.8.23 = finish the whitelist set: ENFORCE project/loop trust scopes + per-loop call budget (P-NETWL.3 -
//           egressDecisionDetailed threads project+loop context; the loop runner caps auto-allows per host);
//           credential last-4 masking (P-KEYS.1, ADR-0107 - the vault stores <=4 chars, the UI shows ••••XXXX);
//           and click-to-whitelist on the Network-diagnostics DNS pills (P-NETWL.4 - a quick-add popover with
//           zone/scope/budget). All still under the managed ceiling, fail-closed.
// v1.8.24 = credential rotation (P-KEYS.2, ADR-0107): rotation VISIBILITY on each whitelisted key
//           (rotated Nd ago / rotation due / expires in Nd / expired - all from non-secret metadata) + manual
//           ROTATE-in-place (paste or file, same vaultRef preserved, rotatedAt bumped, last-4 refreshed;
//           fail-closed - the old secret is left intact if the OS keystore is unavailable). Optional
//           "rotate every N days" reminder on the add form.
// v1.8.25 = egress posture (P-NETWL.5, ADR-0108): two PRE-CHECKED personal-mode toggles - "Allow web search"
//           and "Allow all websites + local LAN" - so agents reach the internet out of the box. The curated
//           whitelist ENFORCES only when "Allow all" is off; with it on, egress auto-allows EXCEPT it still
//           prompts for a public IP literal or a foreign-country-TLD site. An enterprise managed policy clamps
//           allow-all off (the Support-Desk path). Scanner gate unchanged (still fail-closed).
//           ALSO Fable 5 in the model picker (P-IDE.1e, ADR-0109): enabled when a Claude account is connected
//           (OAuth or ANTHROPIC_API_KEY), it routes through Anthropic; carries a U.S.-government privacy notice
//           (row marker + hover banner + a persistent notice when selected).
// v1.8.26 = FIX live-chat tool calls (P-EXEC.2, ADR-0110): omp 16.1 moved per-tool approval to a FORM
//           elicitation the client must advertise; without it EVERY bash/eval/edit/delete call silently
//           failed with "Tool call denied by user" and no prompt. LUCID now advertises `elicitation.form`
//           + answers the approval (accept the affirmative option), so the approve/deny prompt surfaces and
//           gated commands run once approved (our session/request_permission gate stays authoritative).
//           ALSO fixes 12 CodeQL findings (stack-trace exposure, insecure temp files, postMessage origin).
// v1.8.27 = loop AAR + brief podcast + persistence fixes: chat history now SURVIVES app upgrades (stable
//           default workspace, not the versioned install dir - ADR-0111/P-WS.1); BROWSE past After-Action
//           Reports from the goal modal (ADR-0112/P-GOAL.14); the Engineering Update podcast now SYNTHESIZES
//           real audio (WAV) with inline play + Download, via Kokoro (air-gap) or ChatGPT/OpenAI TTS
//           (ADR-0113/P-BRIEF.4); the brief accordion relabeled so it's not mistaken for the loop AAR.
// v1.8.28 = engagement policy (P-CHAT.2, ADR-0114, PREFIX v7): a bare "hi" / new session no longer makes
//           the agent scan or edit the cwd unprompted - it greets, waits, and offers opt-in numbered next
//           steps drawn from context + KG recall (with "review the working directory" as an explicit choice).
// v1.9.0  = a big feature batch (ADR-0115..0128):
//   • VOICE (ADR-0115): ElevenLabs read-aloud + speech-to-text mic in the composer, offline Whisper/Kokoro
//     for air-gap, per-report cost hints, and TTS-friendly narration (codes/symbols/markdown stripped).
//   • ENGINEERING REPORTS rail (ADR-0116/0117): role-tailored briefs (developer/security/manager/executive)
//     + every loop After-Action Report, with copy / download .md / PRINT-to-PDF (white paper + "Prepared for")
//     / two-stage archive-delete / push-to-KG, plus a Ctrl/⌘+Space read-aloud hotkey and a NotebookLM link.
//   • SECURITY COMPLIANCE (ADR-0122): the Security brief ends with a NIST 800-171/800-53 + DISA STIG CCI
//     crosswalk, and exports an eMASS-aligned POA&M CSV + a native STIG-Viewer .ckl (DRAFT, analyst-validate).
//   • REPORT ANNEXES (ADR-0124): a change-annotated dependency graph + data-schema map (styled SVG image AND
//     copyable Mermaid for draw.io), page-broken as print annexes; green/red by lines added/removed.
//   • UI REVAMP (ADR-0118/0120): live "game-HUD" scoreboard (neutral-until-changed + clockwise racing pulse),
//     beautiful color report charts with plasma-on-hover, custom premium SVG icons, print/PDF.
//   • EXEC TLDR (ADR-0119): a "TLDR" button explains an intimidating command in plain terms via a cheap model;
//     plus composer spell-check with correction suggestions.
//   • CHAT BACKGROUND (ADR-0125): a personal background image at 25% - ambient wash, or a flashlight that
//     reveals it only under the cursor like a dark room.
//   • PREVIEW MARKUP (ADR-0126): pen / rectangle / text markup over the preview (captured with the screenshot
//     to chat) + Browse-the-cwd; the token/s readout removed and the done-line contrast raised.
//   • CODE KNOWLEDGE GRAPH (ADR-0127/0128): ingest the workspace into a file-import OR TypeScript-AST symbol
//     graph in the KG canvas (click a node → open the file in the IDE), with a level-picker and an opt-in
//     read-only `codegraph_query` tool the AGENT can call to get blast-radius instead of reading many files.
// v1.9.1  = tag-only hotfix release (the #192 typescript-bundle fix so the packaged app starts); the in-repo
//           version strings were not bumped for it - reconciled here.
// v1.9.2  = battery-aware PERFORMANCE epic (ADR-0129..0132, #193): power/spec-aware render tiers (on battery
//           the KG goes calm/capped; LOW battery pauses the visualization - the agent's knowledge access is
//           never gated) + a #kgPerf mode chip; KG layout continuity (re-open = static paint, 0 sim frames)
//           + kinetic-energy early settle (~87% of the O(n²) budget skipped); incremental session index
//           (warm sidebar polls parse NOTHING) + tail-first transcript pages ("last N of M") + AC-only
//           idle prefetch; optimistic model switch + write-behind lastModel + memoized settings load/picker.
// v1.10.0 = big feature batch since 1.9.2: LOCAL/hybrid PROVIDERS (self-hosted / custom / VPN-routed
//           OpenAI-compatible LLMs, keys in the OS vault, ADR-0135); MULTIMODAL prompts (paste/drop
//           screenshots, ADR-0136); the agent REVIEWS + TESTS its work live in the preview (glow/pill +
//           read-DOM + click/type over a sandboxed postMessage bridge, ADR-0153); DESIGN.md invariants
//           honored per-turn + native FIGMA import & guided review via /figma (ADR-0154); Agent Builder
//           epic (allow-list chips, live canvas, portable share/import, n8n interop, /command authoring);
//           the Agent FIREWALL (fail-closed proxy to remote hermes/openclaw ACP agents) + in-process MCP
//           tool-result gate; and NEOVIM / terminal integration.
// v1.10.1 = the RUNTIME EXECUTION BOUNDARY epic (P-SANDBOX, ADR-0157): an approved subprocess is now
//           OS-isolated (Linux bwrap, macOS Seatbelt) and its egress is MEDIATED through a loopback proxy
//           decided by your curated egress policy - an import-time DNS exfil is refused + audited, and the
//           whole posture is visible in the Security panel (ADR-0159/0166/0167/0168/0169; Windows AppContainer
//           verified for deny-network, mediated egress disclosed as a managed/enterprise capability, ADR-0172/3).
//           Plus: model-picker FAVORITES (ADR-0165), multi-repo Engineering Reports + reach-out audit
//           (ADR-0162/0164), security review-ACKs + resumed-session history (ADR-0170/0171), a toolbox badge
//           for failed tool calls (ADR-0163), the LUCID TUI theme + bare `lucid` (ADR-0160/0161), and the
//           Plugin Marketplace popup (ADR-0158).
// v1.10.2 = the TRIVIA WIRE (P-TRIV.1-.3, ADR-0174/5/6): a role-aware word-game ticker in the status bar's
//           idle gap - 100-question developer/security/manager banks + 50 executive, streak scoring, idle
//           engagement, and the executive INTEL WIRE (curated defense/intel RSS, fetched first-party,
//           scan-gated FAIL-CLOSED, host-only egress audit) interleaving live headlines between questions;
//           status bar decluttered (model seg + gate-active pill removed, ticker text at chip white).
//           Plus the SKILLS GOVERNANCE suite + compiled KNOWLEDGE BASE (P-SKILL.4/.5, P-SKILLREG.1/.2,
//           P-KB.1/.2/.2b): the governed Skills directory + management menu, Skill Studio (draft skills
//           from recent work, gated), the enterprise registry reader/publish seams (Ed25519 + scan-gate),
//           and the compiled KB spine with graph migrations.
// v1.10.3 = HOTFIX (ADR-0177): v1.10.2's engine bricked at boot - packaging stripped node_modules *.md while
//           the engine newly imported @oh-my-pi/pi-coding-agent, which loads its prompt .md files at import.
//           Fix + robustness: .md no longer stripped; the omp import is lazy/fail-soft (a broken optional dep
//           degrades its feature, never the engine); engine output teed to <userData>/engine.log and the
//           failure dialog points at it; a packaged-boot CI guard emulates the filter so this class of brick
//           can never ship again.
// v1.10.4 = HOTFIX (ADR-0178): v1.10.3's skill discovery was broken-but-quiet in packaged installs - the
//           filter also stripped @opentelemetry, which omp's agent chain imports at load; discovered/codified
//           skills never appeared. Exclusion dropped; the packaging guard now materializes a REAL filtered
//           install (excluded packages absent, stripped file types deleted) and requires boot + every lazy
//           feature dep to load, so broken-but-quiet features fail CI too.
// v1.10.5 = the QUALITY batch (ADR-0179-0185): LIVE SUBAGENT ACTIVITY (the delegation card opens each
//           subagent's thinking/tool calls/output, tailed from omp's per-subtask transcripts, P-TASK.5);
//           graphs FORM IN PLACE (the KG/code-graph settle runs off-screen, opens snapped at the final
//           center, parked - no on-screen shake, P-KGVIZ.1); the SYSTEM RESOURCE GUARD (a weak CPU under
//           heavy load pauses the heavy graph builds behind a notice + top-processes panel + re-check,
//           FAIL-OPEN, P-SYSRES.1); the ELECTRON PREVIEW explained + runnable outside LUCID (user-clicked,
//           audited, P-PREVIEW.7); the KG header decluttered to "KG" + two labeled dropdowns (views + Data,
//           P-KGUI.1/.2); and the marketplace curated for fit (Mermaid/Gitleaks/Semgrep/Trivy/Pandoc in,
//           competitors out, P-MARKET.1b).
// v1.10.6 = the AGENT-TURN + MODEL-EVALUATION batch (ADR-0186-0191): the CHAT TURN REDESIGN - a settled
//           answer splits into collapsible sections on its own headings (P-CHAT.A), each tool call threads
//           back inline as an expandable chip with a +/- diffstat + code drilldown when it genuinely
//           interleaves - otherwise the rich activity window (tool steps + diffstats) and the expanded
//           subagent detail stay (P-CHAT.B/.B.1), and a settled file-writing turn offers a thin, subdued
//           "Generate engineering report" (P-CHAT.C/.C.1). The MODEL-EVALUATION suite: a pure metrics +
//           per-model API-latency core with direct/proxy/needs_signal honesty tiers (P-EVAL.1), the latency
//           capture hook + frozen api_latency/eval_metrics DuckDB tables (P-EVAL.2), per-run metrics
//           persistence + a cross-run rollup report kind in the Reports panel (P-EVAL.3). PATIENCE for
//           overloaded providers - a 10-min turn with an honest "still waiting" notice (P-STALL.1); and an
//           AI RE-SEED for the Trivia Wire (now default-OFF, an opt-in easter egg, P-TRIV.4).
// v1.11.0 = LIVE COLLABORATION (P-COLLAB, ADR-0192-0204): share a running LUCID session with another LUCID,
//           live + end-to-end encrypted. A host broadcasts its own ChatEvent stream over an E2E-sealed relay
//           (AES-256-GCM - the relay only ever sees ciphertext); a guest pastes an invite link and WATCHES
//           read-only, or - with a full/edit link - DRIVES the host's session (every guest prompt still runs
//           ON THE HOST through its own fail-closed scan gate + exec/egress approvals, so a guest bypasses
//           nothing). Self-hosted by default: "be the relay" on this device (loopback / LAN / VPN bind picker)
//           or run the standalone broker on a jumpbox; the public relay is opt-in. Enterprise/MDM governance
//           clamps who may host + which binds/relays are allowed (fail-closed). "Prefer direct connection
//           (WebRTC)" upgrades a share to a direct DTLS DataChannel - the relay only brokers the signaling
//           handshake, then peers go P2P, with automatic relay fallback - and a metadata-only audit trail
//           records share/join start/stop over both transports (never keys, links, or content).
//           Plus: a Copy button + right-click Copy for chat text & code blocks (P-COPY.1); the product website
//           in the About panel with its brand emblem inlined so it paints instantly; and the default zoom
//           pulled back a notch (what used to read 90% is the new 100%).
// v1.11.1 = HOTFIX: v1.11.0's packaged engine bricked at boot ("Cannot find module './collab/relay_server.ts'
//           ... could not start its local engine / blank window") - the extraResources `to:"repo"` filter
//           shipped `desktop/*.ts` (DEPTH-1 only) + `desktop/renderer/**`, so the brand-new `desktop/collab/`
//           dir (P-COLLAB, which dev.ts imports at boot) was excluded from the package. Fix: the filter now
//           ships `desktop/**/*.ts` (any depth), so a new desktop subdir can't be left out. Root cause of the
//           MISS: the packaged-boot guard (ADR-0177/0178) that exists to catch this NEVER RAN in CI (the job
//           ran `bun test harness` only) AND its own sim mirrored the depth-1 copy - both fixed: the guard
//           now copies desktop sources recursively, and CI runs it as a required step. This class (v1.9.0 /
//           1.10.3 / 1.10.4 / 1.11.0) is now gated, not shipped.
// v1.11.2 = ENTERPRISE PROVIDERS + IMAGES IN CHAT (ADR-0208/0210) on top of the KG-Packs / marketplace arc
//           (ADR-0205/0206/0207) landed since 1.11.1. Settings -> Providers now surfaces three omp-native
//           first-party providers it hid before: AZURE OPENAI (your Microsoft tenant's own deployments -
//           key + resource/base/version/deployment-map), GITHUB COPILOT via OAuth (the Business/Enterprise
//           "easy button" - a device-code sign-in that also handles a GitHub Enterprise domain), and GOOGLE
//           CLOUD - GEMINI ENTERPRISE (formerly Vertex AI: an API key, or gcloud ADC with project+location).
//           The existing Gemini OAuth card also gained a GCP project field, which is what makes Workspace /
//           Enterprise Google accounts sign in at all (without it omp aborts non-personal accounts). Under
//           the hood the provider descriptor grew multi-field config that rides the same key->env->omp seam,
//           so nothing new is stored. GENERATED / TOOL IMAGES now render INLINE in the chat reply (validated
//           fail-closed - SVG refused), each with a Download and a "Send to preview" that drops the image
//           under the markup canvas so you can annotate + Screenshot->chat to iterate (great for image gen).
//           Plus KG PACKS (named, swappable Knowledge Graphs + signed, sellable .lkgpack packs plus the
//           gated marketplace) and a headless `make kg-pack` builder. SECURITY: every dev-server error now
//           returns a generic client message (the full error stays server-side) - CWE-209 - and the CodeQL
//           SAST config excludes non-shipped mockups.
// v1.11.3 = BUG-FIX RELEASE (2026-07-13). Two defects autonomously diagnosed + fixed, and one usability
//           enhancement, by Claude Code. BUG (ADR-0211): AI-authored lines of code were recorded but never
//           appeared in the metrics UI ("AI-authored code" read "none yet"). Root cause: AI-LOC was written
//           only into agent_obs.duckdb, which the security gate holds open read-write for the whole session;
//           DuckDB is single-writer, so the desktop's read-only roll-up query lock-failed, the error was
//           swallowed to null, and the panel showed the empty state despite rows being in the DB. Fix: the
//           desktop now mirrors each edit into a lock-free GUI-owned ledger (~/.omp/lucid-ailoc.jsonl) it can
//           read live, exactly like the turns / security / latency logs; the DuckDB stays the audit record.
//           BUG (ADR-0210 follow-up): provider config fields (e.g. the Gemini "GCP project ID") rendered as a
//           tiny sliver squeezed between the label and the Save/Clear buttons; the label now sits on its own
//           line with a full-width input beneath it. ENHANCEMENT (ADR-0212): a written/edited file is one
//           click from the chat feed to your OS file manager, HIGHLIGHTED in its folder (a "Reveal" button).
// v1.11.4 = GOV HARDENING + RAG FOR EVERYONE + BETTER SESSION SHARING (2026-07-14, ADR-0214-0222).
//           ASKSAGE LOCKDOWN is now enforced SERVER-SIDE, fail-closed: every maker + checker + built-agent
//           turn is clamped to the accredited gov gateway (it was renderer-only, so it silently fell back to a
//           DIRECT model on a fresh launch or an omp respawn). CUI CONTROLS: a per-chat-session CUI vs Search
//           mode - a CUI session fail-closed BLOCKS all public web egress (no spillage), a Search session may
//           search while still gov-routed; a violet CUI banner, a DoD/STIG Notice & Consent banner (gov-gated,
//           per launch), and the AskSage Datasets picker restored to the titlebar. New GPT-5.6 gov models
//           (luna / sol / terra; the RAG route defaults to gpt-5.6-luna) verified live against the gateway.
//           CLONE: Settings -> "Clone a git repo" now clones PRIVATE repos headlessly (a host token, incl. a
//           vault-stored PAT) exactly like the agent does, instead of failing with a generic toast.
//           RAG FOR NON-ASKSAGE USERS: a `knowledge_search` tool lets ANY model (Claude / GPT / local) ground
//           on your OWN notes/docs - an Obsidian vault, folders, or imported chat history - LEXICAL today, and
//           SEMANTIC via bring-your-own embeddings (a local Ollama for air-gap, or your OpenAI/Azure key; no
//           bundled weights), with a "Semantic search" Settings card + a Test-endpoint probe + Re-index.
//           SHARED SESSIONS: a viewer now sees the host's THINKING + TOOL CALLS (not just the final answer),
//           and the watch window fills the app instead of a small centered modal.
// v1.11.5 = "LUCID AGENT" RENAME + AIR-GAP-CAPABLE INSTALLER (2026-07-14, ADR-0225). The app now shows as
//           "Lucid Agent" (shorter icon/shortcut label); the appId is UNCHANGED so auto-update + your chat
//           history carry over. INSTALLER FIX: first launch no longer phones home. The two runtimes that used
//           to be FETCHED on first run - the omp agent (`bun add -g`) and the scanner's Python (`uv venv`) -
//           are now BUNDLED and resolved offline (a relocatable CPython 3.12.13, SHA-pinned/fail-closed; omp
//           via the vendored package + bundled bun). An air-gapped host works cold, and a CI air-gap gate runs
//           the packaged omp + scanner from bundled resources on every build so a non-self-contained installer
//           can't ship. (v1.11.5 was PULLED before release - see v1.11.6.)
// v1.11.6 = fixes two regressions the v1.11.5 rename introduced (ADR-0225): (1) a spaced productName
//           ("Lucid Agent") gave the Linux rpm an `/opt/Lucid Agent` path that rpmbuild rejects (spaces break
//           the spec %files), and (2) more seriously, changing productName moved Electron's userData dir
//           (app.getName()-keyed), which would ORPHAN every existing user's settings/vault on upgrade. Fix:
//           productName stays "LucidAgentIDE" (so userData + the rpm path are unchanged) and the "Lucid Agent"
//           label is applied per-OS at the DISPLAY layer only - Windows shortcut name, macOS
//           CFBundleDisplayName, Linux .desktop Name - never touching app.getName()/userData.
//           (v1.11.6 built Win+mac but the Linux air-gap gate caught a bundling bug - see v1.11.7.)
// v1.11.7 = the air-gap installer, complete on all three OSes (ADR-0225). The bundled relocatable CPython
//           ships `bin/python3` as a SYMLINK to the real `bin/python3.12`; electron-builder dropped that
//           symlink when copying into the Linux package, so the packaged app had no interpreter (the CI
//           air-gap gate caught it on Linux; Windows/mac were unaffected). Fix: copy the Python tree with
//           symlinks DEREFERENCED (all real files, nothing for packaging to drop) and resolve `python3.12`
//           as a fallback. v1.11.5/.6 were pulled; this is the first fully-built, gate-green air-gap release.
// v1.11.8 = the consolidated fix release that supersedes the pulled v1.11.4/.5/.6/.7. Rolls up the whole
//           clean-machine fix batch onto one build: the CRITICAL air-gap fix (bundle a plain `bun[.exe]`
//           alias so omp's shim starts with no global bun - the real cause of "bun is not installed", no
//           AskSage models, and no OAuth on a cold box), reliable OAuth connect/disconnect (same-omp broker
//           + visible sign-in URL + authoritative logout), the overloaded-provider no-response fallback
//           (P-NORESP.1), the model-picker freeze safety-net, and the v1.11.7 Linux air-gap Python fix.
// v1.11.9 = PERFORMANCE (P-PERF.3): fixes "LUCID is slow / model replies crawl back". The live-dashboard poll
//           was hammering four observability endpoints continuously; each re-aggregated the ENTIRE history
//           (~1300+ sessions) and — worst of all — spawned an omp subprocess synchronously just to read static
//           compaction config, blocking the server's single event loop (and the model stream) for seconds every
//           few seconds. Fix: gate the poll (don't run it during a stream or when its panel is closed), memoize
//           the obs reads, and cache the underlying scans/DuckDB-opens/omp-spawn so repeat polls are ~0ms
//           (usageLedger 958ms→2ms, memorySnapshot ~4s→0ms warm). Idle server CPU dropped ~29%→~8% of a core.
// v1.11.10 = mobile-safe Share invites (P-SHARE.3: the https phone link is featured + QR'd; the wss
//            LUCID-to-LUCID link is demoted to a labeled "desktop only" row and never offered/QR'd to a
//            phone, closing the room-secret-in-the-path leak) + first-run Government/CUI onboarding
//            (P-GOVCUI.1: asks once, prefills the AskSage CIV gov endpoint with token steps; a key turns
//            lockdown ON, keyless never flips it) + the 11-SKU KG-pack storefront reconcile (SPM flagship
//            replaces capture) + the Remote PWA /r forwarder and comp-grant entitlement auto-recheck.
// v1.11.11 = Session Share + preview polish. Instant Start/Stop for Session Share (P-SHARE.4: a two-line
//            handshake progress readout under the button + optimistic teardown, so neither action hangs);
//            readable Thinking on the phone PWA (P-REMOTE.9b: the live reasoning block streams open with a
//            gist summary and stays open across repaints); reliable preview screenshots/inspection for
//            tool-conservative models like Fable 5 (P-PREVIEW.9: trigger-prescriptive tool descriptions +
//            self-correcting fallbacks to preview_inspect); and the Linux air-gap sandbox fix (functional
//            bwrap probe so Ubuntu 24.04's blocked user namespaces no longer kill the model picker, plus
//            shipping omp's native addon next to the compiled launcher).
// v1.11.12 = reliable OFFLINE VOICE + bundled Whisper installers. Fixes dictation showing "heard you, but
//            nothing transcribed": the mic recorded WebM/Opus but whisper.cpp's /inference decodes WAV/PCM
//            only, so every clip 400d; the composer now transcodes each utterance to 16 kHz mono 16-bit WAV
//            before upload. Also strips whisper's non-speech tokens ("[BLANK_AUDIO]", music notes) so a silent
//            tail merges nothing, and only falls back to the OpenAI /v1 shape on a real transport failure, so a
//            healthy whisper.cpp that heard silence is never mislabeled "no STT server answered". Ships the
//            zero-prereq BUNDLED offline Whisper installers on all 3 OSes (P-STT.2c/.2d), the mic waveform
//            (P-STT.4) + orphan whisper-server reaper (P-STT.5), the Provider Hub + one-click local-model
//            presets (P-PROV.2 / P-LOCAL.4), and the model-picker cold-start warm-poll.
// v1.12.0 = Voice mode. Hands-free conversation (Ctrl/Cmd+G: streaming read-aloud that starts after the
//            first sentence, auto-mic on finish, silence sends the turn), answers shaped for the ear,
//            the glowing pop-out equalizer, spoken thinking acknowledgments, and the truth-telling
//            per-engine voice picker (P-VOICE.2-.6, ADR-0246/0247).
// v1.12.1 = the LUCID Trainer + role-generic training packs + the LUCID Agent immersive role
//            (scenario-first expert interviews, fail-closed distillation, teach-back promotion,
//            drills from confirmed knowledge; P-TRAINER.1-.9, ADR-0252..0257).
// v1.12.2 = the Windows Program Files fix arc + no-cutoff turns: compiled engine (bin/lucid-engine),
//            the strict CI boot gate from a real write-denied Program Files tree, per-machine installs
//            re-enabled, event-driven transport-death rejection + pending-task visibility
//            (P-WINBOOT.2C/.3 + P-STALL.2, ADR-0259..0263).
// v1.13.0 = the Fleet Manager: async job handles through the Agent Firewall (dispatch/status/cancel
//            over one fail-closed path), local lanes streaming into the movable fleet-grid dock with
//            fail-closed approval glows, Fleet Profiles, spoken thinking snapshots, an ingest that
//            cannot hang, real OS folder dialogs from the browser build, and no turn clock
//            (P-FLEET.1/.L1/.P*, ADR-0264..0272).
// v1.13.1 = unlimited fleet lanes under the sustained-pressure guard (90% held 30s; the cap deleted),
//            lanes spawned straight from GitHub/GitLab/Azure DevOps remotes with per-host tokens in the
//            OS-encrypted vault, the real OS folder dialog in the lane form, and the truthful minimized
//            per-state pill (P-FLEET.L2, ADR-0273).
// v1.13.2 = the fleet fidelity arc: no lane turn clock + Retry/Respawn recovery spawns with memory
//            (session/load or transcript replay, approvals re-asked), diff chips + pasted-image
//            thumbnails + staged prompt queues in lane cards, the durable lane-session ledger, and the
//            reviewable Timeline dock across every workspace (P-FLEET.L3/.L4/.L5, ADR-0274..0277).
// v1.14.0 = the control + reach arc: fleet approval SCOPES (Allow / Allow-for-session / Deny) and a
//            full auto-mode behind an explicit risk acceptance; MID-TURN interjection (the security
//            gate's tool-result seam carries a typed note to the model at its next tool boundary),
//            stacked hold-or-push prompt queues, check-in cards, and a running-processes popover; an
//            agent-controlled VISIBLE browser window (open / screenshot / scroll / click / type / drag /
//            keys, egress-gated, breathing glow, close-X kill switch); per-lane Preview tabs plus auto
//            send-to-phone; workspace INIT offers that scaffold the .agents framework; the phone PWA
//            gains fleet control (name filter, prompt / stop / approve) and OPTIONAL device-native STT
//            that is refused unless the audio can be PROVEN to stay on the device; the Timeline hides
//            its own self-test throwaways and becomes a two-pane inspector; ACP child stderr persists
//            to ~/.omp/lucid-acp.log and a code-1 exit quotes its last line (the "no response from the
//            provider" support ticket); and on Windows every port-keyed instance now shares ONE
//            safeStorage os_crypt key, so a vault credential written by one instance is readable by the
//            next and the Local Provider stops vanishing from the picker; and the site + About link move
//            to the canonical lucid-agents.com (the PWA and sign-in origin stay on lucid-agent.web.app,
//            where the OAuth authDomain is registered) (P-FLEET.L6, P-WSSETUP,
//            P-INTERJECT.1, P-BROWSER.1..3, P-REMOTE.14, P-TL.2/.3, ADR-0278).
// v1.14.1 = the phone follow-through + the honest gate: the PWA composer collapses to ONE row (same-family
//            controls fold into menus, Queue and Send merge, the voice caution moves behind an amber-aware ?),
//            the fleet strip costs 33px collapsed (double-decker with the desktop pill's own count pips,
//            per-lane composers, desktop-matched lane colors), a lane's CONVERSATION reaches the phone
//            (subscribe-only watch frames unicast to peers that asked, bounded lane-sync replay, a distinct
//            lane-error chip), per-target seen counters draw a "new since you looked away" boundary that
//            Sync scrolls to, and no phone panel ever opens itself (P-REMOTE.15, P-PWA-FLEET.2,
//            P-PWA-FOCUS.1/.2, ADR-0298..0302). The Preview panel gains deterministic CAPTURE (a scene
//            defining lucidRenderAt is stepped on LUCID's clock, fingerprinted against a measured readback
//            noise floor, and compared to its baseline with the method named; ADR-0297). The test gate now
//            measures what it claims (scope by exclusion, ADR-0303). And the Creator flavor lands on trunk
//            behind build_flavor gates with its own creator-v* release channel that can never cross-install
//            with Agent (ADR-0279..0296, 0304).
// v1.14.2 = the trust-boundary pass, all four increments traced back to ONE field report ("v1.14.1 installed
//            a different product"): the window can no longer render a STRANGER - main mints a per-launch
//            nonce, the engine echoes it on /api/health, and a foreign process squatting the engine port
//            fails LOUDLY with a pasteable incident report naming the process, pid, start time and command
//            line, never a silent roll onto someone else's UI (P-PORTGUARD.1, ADR-0305); CI now reads each
//            artifact's EMBEDDED identity before upload (pkg bundle id + payload .app path, deb package
//            name, rpm lead, the updater feed's declared path) so a mis-flavored or mis-versioned build
//            fails the build instead of reaching a Release (P-RELEASE.4, ADR-0307); agents get real
//            Word/Excel/PowerPoint through a pinned, digest-verified OfficeCLI as a GATED skill with the
//            render-look-fix loop on the existing Preview tools, graded per subcommand by exec_policy
//            (P-OFFICE.1, ADR-0306); and the Preview panel obeys the agent again - preview_open reports
//            itself over its own channel instead of relying on an ACP call title that omp's intent tracing
//            rewrites to the model's prose, which had also left every preview activity pill dark
//            (P-PREVIEW.11/.11b, ADR-0308). Plus two stacked chat scroll helpers for long sessions (step a
//            page, or run to the end) and paste-safe Homebrew docs (stock zsh does not strip # comments).
// v2.0.0 = the major, and the reason it is a MAJOR rather than a 1.15: this batch changes defaults users
//            were relying on and REMOVES models from the catalog, which is what a major version exists to
//            announce. Eighteen increments (ADR-0309..0326), the largest batch in the project's history.
//            MODELS: the catalog moves to the current generation and stops going stale - Claude Opus 5 as
//            the house default (1M ctx), GPT-6 Astra (1M, the first OpenAI generation to match Claude's
//            window), the Gemini 3 / 3.1 Pro + 3.5 Flash family, Fable/Mythos 5.1, with the picker default
//            following the USER instead of a hardcoded id, capability tiers derived from one source of
//            truth (a hand-copied third regex had never learned GPT-6 and mis-ranked a flagship as a
//            workhorse), and a deprecation floor that DROPS superseded ids (GPT below 5.4) - the breaking
//            half of the model story (P-MODEL.2, ADR-0317).
//            LOOK: light mode arrives with SEVEN themes and a picker, after a dark-only lifetime; every
//            palette is token-complete by test, because a light theme that forgets one token inherits the
//            dark base and ships unreadable (P-THEME.1, ADR-0320). P-THEME.2 then makes the DEFAULT honest:
//            "never chosen" used to mean "follow the OS", so shipping light mode moved long-time users off
//            the dark UI they already had; unset now means Lucid Dark and following the OS is an explicit
//            choice (ADR-0326).
//            SESSIONS THAT FINISH: the harness watches its own sessions and recovers a wedged one in place
//            (ADR-0311), and now RESUMES the run that recovery interrupted, with a short operator note and
//            a plain notice that it is picking up where it left off - bounded per run, never after a user
//            Stop (P-HEALTH.2, ADR-0324). A dropped engine stream no longer freezes the composer in
//            silence while the turn keeps working.
//            THE FLEET GROWS UP: lane tool-call fidelity and the repaint that was eating transcripts
//            (ADR-0309), promote a lane into the main composer as an ATTACH rather than a handoff
//            (ADR-0310/0314), dismiss a lane (ADR-0313), a spend meter that refuses to invent numbers
//            (ADR-0312/0315), and cards you can actually size and drag: pixel widths tracking the pointer
//            1:1, headers that wrap instead of clipping, a real grab grip (P-FLEET.L12, ADR-0325).
//            THE AGENT WRITES TO MEMORY: it can finally write to the knowledge graph, and a locked vault
//            stops lying about what it holds (P-KG.3, ADR-0319).
//            PREVIEW BECOMES A SURFACE: twelve renderable kinds, rendered markdown, working PDFs, and an
//            auto-open trigger narrowed back to html/svg/pdf after it started hijacking the screen for
//            every .md and .json an agent writes (ADR-0321/0322/0323, P-PREVIEW.15..18).
//            Plus: tools that name themselves so evaluation can attribute them (P-EVAL.4, ADR-0318), a
//            login confirmed by the VAULT rather than an exit code (ADR-0316), one-gesture bulk dismissal
//            of a 100-row security queue, and the test suite no longer appending its fixture blocks into
//            the operator's real security ledger (P-SEC.4).
// v2.1.0 = the OAuth fix users actually needed, plus lane scroll affordances.
//            AUTH: "Connect via OAuth" failed on packaged Windows installs with Bun's own
//            `EPERM reading ...pi-coding-agent\dist\cli.js`. The resolver accepted LUCID_OMP_BIN because
//            the path EXISTED, so the broker spawned a file it could not read inside the ACL-protected
//            app directory. NOT a 2.0.0 regression: the offending resolver landed in c2d8cf9 (2026-07-15)
//            and shipped in every tag from v1.11.8 onward, so this had been broken for anyone whose
//            install directory denied the read. Existence was never the question; runnability is, so the
//            resolver now PROBES each candidate by running `--version` and falls through to one that
//            works, logging every path it tried when none do. Three files had grown private copies of
//            that resolver and had already drifted once (c2d8cf9 exists only because the broker picked a
//            different omp than the model list); they now share desktop/omp_bin.ts, so the class cannot
//            recur (11 tests).
//            FLEET: a lane transcript scrollbar you can actually grab (the global thumb is 5px of
//            pointer target once its 3px transparent border is accounted for, fine on a full-height chat
//            and unusable in a 300px card), plus the main composer's two catch-up buttons per lane (step
//            a page keeping a line of overlap, or run to the newest line). The arithmetic moved to
//            renderer/scroll_jump.ts and BOTH the chat and the lanes read it, so the chat can never get a
//            tuning pass the lanes miss (11 tests, aimed at the NaN scroll target that fails invisibly).
// v2.2.0 = the reported fixes, plus the two surfaces that had no way in.
//            FLEET: a lane could not run bash or eval AT ALL. There are TWO approval gates in front of a
//            tool call: ours (ACP `session/request_permission`, which lane auto-approve resolves with no
//            human) and omp's own per-tool gate, which it raises as an `elicitation/create` request. The
//            lane had a handler for that request and had never ADVERTISED the capability, so omp never
//            sent it and denied every bash and eval regardless of what the user had configured
//            (ADR-0337). Fixing the advertisement exposed the second half: the handler read the offered
//            options from the wrong path and answered in the wrong shape, so waking it up still resolved
//            to nothing (ADR-0338). Both halves now live in exec_policy.ts and BOTH interactive clients
//            import them, so a third client gets it right by construction. Confirmed on a live DGX lane.
//            PREVIEW: a FAILED preview was photographed and published to a phone guest, toast baked into
//            the shot and captioned with a file from an unrelated session, because /api/preview/serve
//            answers a failure with HTTP 200 and an HTML body that says so, so every guard read it as a
//            working page. The gate now PROBES the target, hides the toast for the capture, and claims
//            the rate-limit slot only once a send is authorized (ADR-0335). Separately, the panel no
//            longer follows the user into the next conversation: an unresolvable target was remembered
//            exactly like a success and outlived the session boundary (ADR-0339). A file the user opened
//            by hand is still left alone, broken or not.
//            KG + MARKET: the Role KG Packs storefront gets a button in the KG header (until now the only
//            way in was typing its name into the command palette), a purchase RESUMES the exact pack after
//            the sign-in detour under a 15-minute one-shot intent (the deep link is shared with LUCID
//            Remote and Drive, so it must not turn every future sign-in into a payment page), and the
//            Personalization card is rebuilt for a user with MANY named KGs: a hero row opening the
//            existing picker plus a two-row stat strip (ADR-0333, ADR-0336).
//            RELEASE: the rolling `latest` channel can publish at all. The identity gate compared deb and
//            rpm versions literally, so every prerelease failed it (`~` is the only legal separator in
//            those formats), and a publishing dispatch stamped itself as a test build (ADR-0332).
// v2.2.1 = the release that makes models work again on a slow machine, and restores the security gate.
//            OMP: on a cold first launch, models could simply never run. The capability probe that
//            decides which omp to spawn had a 6 SECOND budget, and the bundled omp is a shim over a
//            98 MB bun that loads a large cli.js, so on a laptop with a real-time virus scanner reading
//            both files for the first time it can take longer than that. The resolver counted the
//            timeout as a REJECTION and fell through to a bare `omp`, which a packaged install does not
//            have, and cached that verdict for the whole session. A reported log shows 10 of 21 boots
//            from ONE install deciding omp was unrunnable while the other 11 ran it fine. A timeout is
//            now its own verdict: the slow candidate is used anyway, the budget is 30 s, and a genuinely
//            missing omp gets one loud dialog naming every path tried instead of a stack trace per UI
//            poll (ADR-0357, ADR-0358).
//            SECURITY: the packaged engine loaded NO security gate. It built omp's `-e` extension paths
//            from `import.meta.dir`, which inside a compiled binary is Bun's virtual root, so it handed
//            omp `B:\~BUN\harness\omp\security_extension.ts`: a path in no filesystem. omp logged
//            "Cannot find module" to its own log and ran ungated while every surface reported healthy.
//            One probed resolver now answers for every cross-process path, and a gate that cannot be
//            found REFUSES the spawn rather than proceeding without it (ADR-0356).
// v2.2.2 = v2.2.1's payload, in a build that can actually be built.
//            BUILD: v2.2.1 was tagged on 5249 green tests, two clean typechecks and a green
//            prompt-prefix keystone, and all three release legs died in seconds on
//            `bun build --compile dev.ts`: omp 16.5.2 added a legacy-pi-compat plugin whose dynamic
//            `import("omp-legacy-pi-modules")` is meant to be resolved by omp's OWN Bun build plugin,
//            and the plain CLI chases the literal. It is now `--external`, exactly like `*.node`. The
//            real fix is structural: CI now COMPILES the shipped binaries on every push, because
//            nothing in the suite or either typecheck had ever built the thing being released
//            (ADR-0359). Everything v2.2.1 promised is in here unchanged.
// v2.3.0-beta.1 = Jev end to end, the Jev browser policy, named accounts, the Agent Mode pass. A
//            PRERELEASE: tagged with a dash, so it lands as a GitHub prerelease that is never marked
//            latest, the Homebrew cask job skips it, and the rolling `latest` channel is untouched;
//            stable installs are not offered it and a beta install updates itself to the next beta.
//            JEV: the Judgment card (TypeSafe key + auto|typesafe|llm, pinned to llm under AskSage
//            lockdown, ADR-0374), the per-turn judgment trace under every reply (ADR-0377), the frozen
//            judge() steer so "use Jev" is understood (ADR-0378), and browser_run, a TypeScript port of
//            browser-use/jev-ultrafast where one typed judgment picks each operation and target from an
//            isolated-world element table and every typed string is a caller-supplied named value
//            (ADR-0379). ACCOUNTS: several OAuth identities or named keys per provider (ADR-0375).
//            AGENT MODE: the Regular/Max tier select (and the drag region that ate its clicks), the
//            preview-link whiteout fixed by one navigation policy (ADR-0376), the game cabinet, omp
//            18.2.6 (ADR-0373).
// v2.3.0-beta.6 = beta.1 plus omp 18.2.7: the harness bump lands via the #357 rebase-merge, and the
//            browser_run judge seam is adapted to 18.2.7's judgment API so the Jev browser policy keeps
//            answering typed judgments instead of falling back to the chat model. Also in the window:
//            the engine_launch test fixtures build their paths with the host path module (green on
//            Windows), and the README banner picks up Gemini 3.8 Flash with the Jev / TypeSafe call-out.
//            Still a PRERELEASE on the beta channel: dash-tagged, never marked latest, cask untouched.
// v2.3.0-beta.3 = beta.2 plus the Windows AppContainer runtime sandbox (P-SANDBOX.7): the engine runs
//            inside an AppContainer with filesystem ACLs granted to its SID (ADR-0173), the backend is
//            wired end-to-end with the packaged lucid-appcontainer helper, a functional probe, and a
//            compile-appcontainer step in dist:win, and network-on isolation is gated on the loopback
//            exemption so a fresh install never cuts chat traffic between the UI and the engine.
//            Still a PRERELEASE on the beta channel: dash-tagged, never marked latest, cask untouched.
// v2.3.0-beta.4 = beta.3 plus user-approved standing directory grants for the AppContainer sandbox
//            (P-SANDBOX.8): the agent can request access to a directory outside the granted set via
//            sandbox_grant_dir, nothing mutates the host without an explicit user yes in the grant
//            dialog, approvals ride a one-shot pending slot so the endpoint honors only a fresh
//            matching approval, ACLs are applied/revoked through the bundled helper's --apply-acl /
//            --revoke-acl, and every grant is listed and revocable in the Security panel.
//            Still a PRERELEASE on the beta channel: dash-tagged, never marked latest, cask untouched.
// v2.3.0-beta.5 = beta.4 plus Claude Opus 5.5 (claude-opus-5-5, 2026-09-22) as the curated default:
//            top of DEFAULT_MODEL_PREFERENCE above Opus 5, $4/$20 per Mtok pricing (cache read $0.20 /
//            write $5), 1M context and 128K max output wired through MODEL_CTX / session_metrics,
//            intelligence card and README flagship banner updated; the id arrives dynamically via the
//            signed-in Anthropic plan until omp catalogs it. Ships the AppContainer sandbox package
//            unchanged (helper binary + sandbox_grant_extension).
//            Still a PRERELEASE on the beta channel: dash-tagged, never marked latest, cask untouched.
// v2.3.0-beta.6 = beta.5 plus the session-load fix. omp 18 prepends a fixed-width title slot as line one of
//            every session file; the transcript reader trusted line one for the session id, so the sidebar
//            listed every session and the chat could load none of them (P-SESS.3, ADR-0380).
//            Still a PRERELEASE on the beta channel: dash-tagged, never marked latest, cask untouched.
// v2.3.0-beta.7 = beta.6 plus the orphan reaper and GPT-6 Sol / Luna. PORT: PR #367 (P-PORTGUARD.2,
//            ADR-0381) keeps the engine from outliving the app from now on; beta.7 reaps the orphan that
//            upgraders ALREADY have, after a warning that names it, and only when the owner probe says it is
//            a LUCID engine (P-PORTGUARD.3, ADR-0382). MODELS: omp pinned 18.2.7 -> 18.2.10, whose catalog
//            carries gpt-6-sol and gpt-6-luna natively; LUCID adds the cost cards, the 1M windows, the
//            Astra > Sol > Luna default order and the Regular/Max walk (P-MODEL.4, ADR-0383).
//            Still a PRERELEASE on the beta channel: dash-tagged, never marked latest, cask untouched.
// v2.3.0-beta.8 = beta.7 plus a Windows AppContainer sandbox that chat actually works inside. The contained
//            omp owns its stdio, reads its runtime and writes its state, proxies inference via PI_PROXY, and
//            the pill lights only after the real runtime boots through the same wrap (bundled bun 1.3.14 ->
//            1.4.2) (P-SANDBOX.9/.10/.11, ADR-0386/0387/0389). The Security panel gains the sandbox switch,
//            Add folder with the native picker (a helper dialog under Smart App Control) and the full list of
//            what the sandbox can reach (P-SANDBOX.12/.13/.13b, ADR-0390/0391/0393), plus enterprise policy
//            for the switch and folders (P-SANDBOX.14, ADR-0394). Agent errors reach the chat as words
//            (P-NORESP.2, ADR-0388); Grok 4.7 and an xAI Grok picker family (P-MODEL.5, ADR-0392).
//            Still a PRERELEASE on the beta channel: dash-tagged, never marked latest, cask untouched.
// v2.3.0-beta.9 = beta.8 plus nine merged branches. Every tool step says what it is doing, how far along
//            and whether the worker is alive, with folds for quick or empty calls and an ETA for every
//            worker (P-PROGRESS.1/.2, ADR-0409/0408); one omp session has one owner and the sidebar shows
//            where it runs (P-SWITCH.1/.2, ADR-0403/0404); a shared checkout knows its writers and refuses a
//            sweeping commit (P-OWN.1, ADR-0407); every session names its repo and spokes start from a repo
//            picker (P-REPO.1, ADR-0406); the chat follows until you scroll up (P-SCROLL.1, ADR-0405); the
//            Preview panel gets a two-row header, a Browser pop-out and three offline games (P-PREVIEW.20/.21,
//            P-GAME.1/.2/.3); the launcher defaults to Opus 5.5.
//            Still a PRERELEASE on the beta channel: dash-tagged, never marked latest, cask untouched.
// v2.3.0-beta.10 = beta.9, quieter. No ETAs or estimates anywhere (tool rows, subagents, HUD, lane cards,
//            orbit); the only liveness shown is a dead agent process with its Restart line; step marks and
//            folds go back to the subdued Beta 8 palette; the Jev scale tips instead of spinning
//            (P-PROGRESS.1/.2 amendments, ADR-0409/0408). New lane / New spoke lead with a Folder field and
//            Browse, and the local and GitHub CLI repo searches run only when checked and asked for
//            (P-REPO.1 amendment, ADR-0406).
//            Still a PRERELEASE on the beta channel: dash-tagged, never marked latest, cask untouched.
// v2.3.0-beta.11 = beta.10 plus the operator's follow-ups. Stop stops: a deliberate Stop no longer starts
//            the staged next prompt (a P-FLEET.L8 regression) and ends a running /goal loop; a held prompt
//            offers Send now. The Fleet button opens the grid unless the orbit is pinned. The branch pill
//            appears only for a repo that pushes to a hosted remote, with the premium tooltip, and never as
//            an amber "no git" warning (P-REPO.1 amendment, ADR-0406). The status-bar Processes pill is
//            gone. LucidAgentIDE.bat G opens the installed app and names installed vs current versions.
//            Still a PRERELEASE on the beta channel: dash-tagged, never marked latest, cask untouched.
// v2.3.0-beta.12 = beta.11 plus six reviewed branches and two operator fixes. Quiet one-line status by
//            default with detail, a time estimate and a green ring as opt-ins (P-PROGRESS.3/.4, ADR-0412/0413,
//            incl. the git_broker UNC fail-open fix); a push reaches the agent or says why and the text is
//            never lost (P-INTERJECT.5, ADR-0414); the orbit closes the grid; a new session is a new hub and
//            a reply finished while on a spoke shows on return (P-SWITCH.3, ADR-0410/0411); an attached
//            spoke's running turn always shows and pasted images stay with their spoke (P-FLEET.L8).
//            Session titles no longer show the checkout-peers briefing; Bedrock and Vertex models appear
//            only behind a key saved in LUCID, and each picker family lists what you run first.
//            Still a PRERELEASE on the beta channel: dash-tagged, never marked latest, cask untouched.
// v2.3.0-beta.13 = beta.12 plus the surgery train and the judge fixes. The agent's visible browser is shown
//            (the engine owns a hidden console so omp's Chrome is not born SW_HIDE, P-BROWSER.4, ADR-0415);
//            judgments are off by default, LUCID writes omp's judge role itself, a local judge that fails
//            twice or a model the account cannot call is not asked again (P-JEV.5/.6, ADR-0416/0421);
//            workers wait for each other only on the same file, never the whole folder (P-WAIT.1,
//            ADR-0417); an open tool call is judged on evidence, marked "likely stuck", stopped only by you,
//            and background jobs survive a resume (P-LIVENESS.1/P-ASYNCJOBS.1, ADR-0418); `lucid hub`, the
//            terminal pane multiplexer over the running engine (P-TUI.0/.1, ADR-0419/0420); no reconnect
//            button during the first minute after launch (P-RECOVER.2); lane pickers offer the composer's
//            curated model list; the test harness works from a UNC checkout, injection-safe.
//            Still a PRERELEASE on the beta channel: dash-tagged, never marked latest, cask untouched.
// v2.3.0-beta.14 = beta.13 plus Sonnet 5.5 and the recovery evidence fixes. MODELS: omp pinned
//            18.2.10 -> 18.4.4, whose catalog carries Claude Sonnet 5.5 (claude-sonnet-5-5, $2/$10 per Mtok,
//            1M context); LUCID adds its price row, 1M window, card and a default rank above Sonnet 5 and
//            below every flagship. StepFun (new `stepfun` provider) sits behind the China-origin ACKNOWLEDGE
//            gate and never resolves in lockdown; omp's on-device `apple` provider lists on macOS only
//            (P-MODEL.6, ADR-0422). Incident reports quote the real omp stderr (test runs no longer write
//            the operator's lucid-acp.log) and the engine finds MinGit without git on PATH, so the
//            code-activity poll stops filling engine.log (P-RECOVER.3). Fleet lanes can run in their own
//            git worktree (P-FLEET.WT1); `lucid hub` opens from Fleet, the launcher and any terminal
//            (P-TUI.2); a long tool-call write is not a stall (P-HEALTH.3). A status-bar network indicator
//            with provider latency, and a stand-by card instead of blaming the model for a network or
//            startup failure (P-NETSTAT.1, ADR-0423); the AppContainer helper skips a grant already on disk,
//            so the contained agent answers initialize in time (P-SANDBOX.18, ADR-0424); under Judgment:
//            None the effort pick reads as the chat model's own (P-JEV.7); ACPClient no longer imports the
//            bun:ffi console host, so the VS Code extension builds again; arcade: Brick Brigade, Deck Guard,
//            Signal Garden: Heartbloom, Orbit Loom retired (P-GAME.4-6b).
//            Still a PRERELEASE on the beta channel: dash-tagged, never marked latest, cask untouched.
// v2.3.0-beta.15 = beta.14 plus #441, cut so Linux installs get the bubblewrap fix. LINUX: the sandbox
//            binds the packaged install root, so a .deb/.rpm under /opt/LucidAgentIDE no longer dies at
//            `bwrap: execvp .../omp: No such file or directory` when a provider connects (Linux Mint report).
//            MODELS: fleet menus and the main picker name a model offered twice by its login (`X sign-in:
//            Grok 4.7`, `API key: Grok 4.7`) instead of a raw provider prefix, and a new spoke follows Main's
//            provider rather than an auth twin with a rejected key. FLEET: the New lane card stays 360 px and
//            shows the end of a long folder path.
//            Still a PRERELEASE on the beta channel: dash-tagged, never marked latest, cask untouched.
// v2.3.0 = beta.15 promoted to STABLE, no code change on top of it. The whole beta train (beta.1-15:
//            the Windows AppContainer sandbox, Jev and browser_run, omp 18.4.4 with Opus 5.5 / Sonnet 5.5 /
//            GPT-6 / Grok 4.7, several accounts per provider, the network indicator, fleet worktrees,
//            lucid hub, the Linux bubblewrap fix) ships to everyone: a plain v2.3.0 tag, marked Latest,
//            so the download buttons and the electron-updater feed follow it (cask pinned by PR #445).
// v2.3.1 = v2.3.0 plus four arcade games (P-GAME.7-10, #442): Chroma Cadence, Gravity Gambit, Silent
//            Fathom and Skyhook in Preview > Games, sound off by default in the action games, Silent Fathom's
//            stored best never written through innerHTML (CodeQL js/xss-through-dom). A plain stable tag.
// v2.4.0-beta.1 = 2.3.1 plus the first 2.4.0 train. MODELS: omp 18.4.4 -> 18.8.6 (ADR-0442), Claude Haiku
//            5.5 ($0.10/$0.50, 1M, the recommended checker once listed), the compat probe fixed (#491), R-07
//            re-pinned at 85 providers with helmcode's bare `glm5.3` behind the China-origin acknowledgment.
//            AUTH: OpenAI "Connect with a device code" through omp's `openai-codex-device`, read with the #490
//            guards (ADR-0444). SANDBOX: Microsoft eXecution Container tried before the AppContainer helper,
//            one-prompt "Prepare host (administrator)" in Security > Runtime sandbox (P-MXC.1, ADR-0441).
//            FLEET: catch-up buttons pinned to the viewport, right-click Paste lands in the lane, readable
//            thinking, the scrollbar clear of the resize handle, new lanes tile the panel.
//            PRERELEASE on the beta channel: dash-tagged, never marked latest, cask stays on 2.3.1.
// v2.4.0-beta.2 = beta.1 plus six reviewed PRs. SETTINGS: atomic save with a last-good backup; a corrupt
//            file is restored from it, and a file that exists but cannot be read is reported instead of
//            served as an empty profile (#494, P-SETTINGS.1, ADR-0439, with its review fixes). EGRESS:
//            plain-HTTP model servers (ollama, llama.cpp, vLLM on the LAN) get the same allow/deny as
//            HTTPS instead of a flat 405 (#471, P-SANDBOX.19, ADR-0445). UI: Role KG Pack and Marketplace
//            titles on one readable line (#493, P-MARKET.1c, ADR-0446). ALSO: the symbol graph skips a
//            TypeScript 7 stub (#486), Windows delete verbs are named destructive (#455), and the
//            Defender / Agent 365 runbook is corrected (#461, ADR-0437). PRERELEASE: cask stays on 2.3.1.
// v2.4.0 = beta.1 and beta.2 promoted to STABLE, plus everything merged since beta.2. SIGNED WINDOWS
//            RELEASE (the headline): every Windows artifact (NSIS Setup, portable, MSI, AppX, the app exe and
//            each bundled exe) is Authenticode-signed through Azure Artifact Signing with the certificate
//            `CN=TECHLEAD 187 LLC` and RFC 3161 timestamped; the UAC prompt, Explorer's Details tab, Programs
//            and Features, the AppX listing and the About dialog all name TECHLEAD 187 LLC (one string); the
//            in-app updater refuses an update not signed by that publisher; a release run that cannot sign
//            FAILS instead of shipping unsigned (P-RELEASE.6/.7, ADR-0447/0450). SmartScreen's "Windows
//            protected your PC" is reputation-based and fades as signed downloads accumulate. macOS is still
//            unsigned (no Apple certificate yet), so mac auto-update stays on Homebrew. MODELS: Gemini 4 Argon
//            is the Gemini flagship (1M context), Gemini 3.8 Flash the Gemini default; on a Gemini session
//            omp's heavy roles (thinking/plan/subagents) run on Argon (P-MODEL.8, ADR-0448). CONTROLLER: a
//            paired external controller gets its own token scope (argon2id-hashed pairing store) and
//            `/api/controller/*` on loopback only, supervised lanes only, every prompt through the
//            fail-closed scanner first (P-CTRL.2, ADR-0438). A plain v2.4.0 tag, marked Latest, so the
//            download buttons, the electron-updater feed and the Homebrew cask all follow it.
// v2.4.1 = 2.4.0 plus bug fixes (#514, #516); no new product surface beyond a launcher convenience.
//            SESSION SWITCHING (#460, cases 1-5): "Stop it and switch" stops a running /goal loop and waits
//            for it to unwind before the session changes (#507); the "an automation is running" blocker only
//            fires for goal-kind automations that own Main's session, agent-kind ones run in their own child
//            pipeline and no longer refuse a switch (#509); the engine's answer to a load/new is the authority
//            for what the thread shows: a busy 409 between turns reloads the holder's transcript, a held 409
//            attaches to the holding spoke per the ADR-0404 registry, and no answer is never a completed
//            switch (#510); clicking session A then B quickly can no longer let A's late preflight win,
//            openSession takes a generation number before any await and discards superseded plans (#511).
//            AI-LOC: xd:// device calls and other internal URIs (local://, agent://, skill://) are never
//            counted as AI-authored code or shown as an inline diff/preview (#489, #483); the ledger counts
//            only successfully COMPLETED edits and writes from the tool's actual result diff (per-file results
//            when present), blocked, failed and duplicate completions add nothing, and chat + fleet edit
//            previews share one canonical extractor (#492, P-LOC.5, ADR-0451). HOMEBREW: the cask is an app
//            cask over the release .zip (no pkg, no deprecated allow_untrusted), pinned per release, with the
//            .pkg assets still shipped for MDM and a `make demo-P-BREW.1` naming check (#453); Homebrew
//            installs put `lucid` on PATH and add a `lucid-hub` wrapper (#468). CI: explicit budgets for the
//            four tests the Windows gate killed under load (#513). A plain v2.4.1 tag, marked Latest, so the
//            download buttons, the electron-updater feed and the Homebrew cask all follow it.
// v2.5.0-beta.1 = 2.4.1 plus the `lucid hub` terminal train (#515). P-TUI.3 (ADR-0436): the hub CONTROL
//            PLANE: `lucid hub` holds named spaces with stable ids (s1, s1:p2); one verb parser serves the
//            CLI, the `:` prompt and a loopback, ephemeral-port, token + nonce gated control server (0600
//            discovery file, removed on exit, reachable only while a hub runs); `lucid hub <cmd>` drives a
//            running hub from any terminal or agent (status, space/pane/agent verbs and the tmux verbs
//            split-window, select-pane, kill-pane, swap-pane, resize-pane, new-window, kill-window,
//            rename-window, select-window, list-panes, list-windows, send-keys). P-TUI.4: Agents (key 9)
//            and Spaces (key 0) DECKS join the hub ring, every fleet lane a row with status, model, elapsed.
//            P-TUI.5 (ADR-0433): spaces hold TABS (s1:t1), tmux window = tab and session = space (the v1
//            window = space alias is gone), a persistent left RAIL (toggle `b`) with SGR mouse clicks.
//            P-TUI.5 E2 (ADR-0434): the rail's AGENTS panel, one clickable row per lane, a user-set display
//            PRIORITY 1-9 per lane name (digit key on the rail or `lucid hub agent priority <name|id> <1-9>`),
//            blocked-on-a-human lanes first in each band. P-TUI.6 (ADR-0435): a one-line DECK STRIP above
//            the status bar with live counts and digit shortcuts, and a fuzzy PALETTE (ctrl+k, `:palette`)
//            over the hub's verbs. The `lucid-hub` agent skill (contract v2). Hub demos proven on macOS; on
//            Windows the hub runs but its demos do not yet. PRERELEASE: a GitHub prerelease, never marked
//            Latest; the Homebrew cask and stable installs stay on 2.4.1, a beta install updates to the next
//            beta. Scoped gate 522 files / 7060 tests.
// v2.5.0-beta.2 = 2.5.0-beta.1 plus #521. P-AOS.1 (ADR-0452): one standing FLEET GOAL (AOS-1, MIT,
//            github.com/tomtomsatnav/agent-orchestration-standard) with success criteria and a mandatory
//            spend + time budget, a 10 s engine HEARTBEAT any observer reads as alive / late / dead, stalled
//            spokes reaped; on the orbit a Goal button, a hub progress ring whose pings follow liveness, and
//            a goal panel. P-AOS.2 (ADR-0453): TASKS under the goal, each with an output contract and
//            acceptance checks, dispatched one per idle spoke in dependency order, command checks verified
//            in a separate fail-closed turn, human review in the orbit, retries with the reason up to the
//            limit. P-TL.4: the Timeline dock no longer opens blank on a large corpus (the session scan is
//            async and single-flight), and the first turn no longer reads "Reconnected". P-STEPTEXT.1: a
//            turn's tool steps read as separate paragraphs again; a subagent whose model loops is named,
//            not quoted. The Preview zoom moves in whole 10% steps. Session files are read through one
//            handle (CodeQL js/file-system-race). PRERELEASE: never marked Latest; the Homebrew cask and
//            stable installs stay on 2.4.1, a beta install updates to the next beta. Gate 527 files / 7128 tests.
// v2.5.0-beta.3 = 2.5.0-beta.2 plus #523 and #526. P-BROWSER.5 (ADR-0456): the agent's headed browser no
//            longer comes up as a white, frameless box: omp 18.8 spawns its daemon broker console-less, so
//            the shared headed Chromium was born hidden again; the engine now shows that window on Windows.
//            Creator jobs (probes, avatar, CAD and vision renders) are recorded in the Creator ledger again
//            (a shadowed createJob import sent them to the scheduled-jobs factory). The Jobs sheet shows
//            each target's repo. Subagent rows show the agent's intent. The `lucid hub` demos run on
//            Windows (the registry probe's stderr line no longer precedes the CLI's JSON). Stale
//            engine-discovery files of killed engines are pruned. PRERELEASE: never marked Latest; the
//            Homebrew cask and stable installs stay on 2.4.1. Gate 528 files / 7135 tests.
// v2.5.0-beta.4 = 2.5.0-beta.3 plus P-PLUGINS (ADR-0461 to ADR-0466, #537 to #540): the Plugins drawer in
//            the Preview panel (Premium and Free, Civilian and Government), signed .lplugin install with
//            manifest, hash, signature and scanner gates, $29.99 Stripe checkout through the LUCID account,
//            the Government access gate, and the owner Marketplace Dashboard. The Linux x64 release leg is
//            pinned to ubuntu-24.04 (ADR-0459). PRERELEASE: never marked Latest; the Homebrew cask and stable
//            installs stay on 2.4.1, a beta install updates to the next beta.
// v2.5.0 = 2.5.0-beta.1 through beta.4 promoted to stable, plus CREATOR-CURRICULUM (ADR-0467: three
//            Creator-only curriculum built-ins beside the ADR-0460 explainer skills, absent from the Agent
//            build) and P-RELEASE.9 (ADR-0468): the air-gap gate compares Authenticode image digests
//            (desktop/build/pe_image.ts), so `bun-win32-x64.exe` and its `bun.exe` alias, signed by two
//            separate calls whose timestamped signatures differ by a few bytes, still pass as one image;
//            proven by signed test run 41381896437 (all four legs green). A plain v2.5.0 tag, marked Latest,
//            so the download buttons, the electron-updater feed and the Homebrew cask all follow it.
// v2.5.1-beta.1 = 2.5.0 plus the engine OS vault: provider keys, account keys, MCP tokens and the TURN
//            credential move from lucid-gui.json into a DPAPI / Keychain / Secret Service sealed vault on
//            the first engine start, no re-entry (ADR-0472), FIPS 140 at-rest crypto through the OS module
//            (ADR-0473), one v2 vault with the safeStorage credentials drained in (ADR-0474), the vault list
//            and encrypted backup in Settings (ADR-0475), request_secret through a LUCID dialog (ADR-0476),
//            .env import and workspace secrets (ADR-0477), enterprise vault destinations (ADR-0478), the
//            NIST SP 800-171 Rev 3 evidence package (ADR-0479), and the main-window renderer watchdog
//            (ADR-0481). Upgrade review fixes: the macOS master key is created at all (security -i had no
//            quit command), .env re-blank empties only LUCID's values, credDelete fails unless the engine
//            answered, whoami/icacls run from System32. Downgrading to 2.5.0 shows saved keys as unset.
//            PRERELEASE: never marked Latest; the Homebrew cask and stable installs stay on 2.5.0.
// v2.5.1 = 2.5.1-beta.1 promoted to stable (owner-tested 2026-11-05) plus the #555 upgrade review fixes
//            (restrictToUser strips explicit non-user ACEs as well as inherited ones, a refused private dir
//            names the trustees holding access, the vault's Meeting Hub bearer replaces main's older
//            injection, a .env file step failing after the vault write reports fileProblem), staged prompts
//            that own their pasted images (P-QUEUE-IMG.1, ADR-0469), the Knowledge canvas Orbit view and
//            ranked node search (P-KG-ORBIT.1, ADR-0470), a readable flat graph on big graphs (P-KG-FLAT.1,
//            ADR-0471) and one-line code side panel paths (P-KG-POLISH.1). A plain v2.5.1 tag, marked
//            Latest, so the download buttons, the electron-updater feed and the Homebrew cask follow it.
// v2.5.2 = 2.5.1 plus bug fixes: a fresh install defaults to a cloud model only, local models are opt-in
//            and embedding models never chat or check (P-MODEL.9, ADR-0498), omp's `ask` tool is off in
//            every ACP session including `lucid acp`, so a declined question no longer ends a turn with no
//            reply (P-ASK.1, ADR-0523), the needs-approval pulse runs on the compositor (P-GLOW.1, ADR-0524)
//            and the Fleet Orbit's inner ring is drawn through its spokes (#575). Docs: the P-HERD design
//            ADRs (ADR-0489 to ADR-0497). A plain v2.5.2 tag, marked Latest.
// v2.5.3-beta.1 = 2.5.2 plus special themes for U.S. holidays and event months (P-SEASON.1, ADR-0525):
//            21 seasons over 16 new palettes, an opt-in calendar switch and a swatch dropdown in Settings >
//            Theme, 16 animated backdrops on the LUCID Agent stage or behind every chat, seasonal mascot
//            costumes and acts in the prompt-bar runner and the splash, a flush eye band, a 16-beat walk,
//            and a hover hop and click leap. PRERELEASE: never marked Latest; the Homebrew cask and stable
//            installs stay on 2.5.2.
// v2.5.3-beta.2 = 2.5.3-beta.1 plus omp 18.18.6 on bundled Bun 1.4.4 with Claude Fable 5.2 and Mythos 5.2
//            (P-MODEL.10, ADR-0526), a Windows boot that no longer blocks the workspace bar or the
//            connection check behind heavy startup requests (P-BOOTPERF.1, ADR-0527), fleet lanes that autofit the dock
//            at equal sizes and still resize (P-FLEET.FIT1, ADR-0528), and a staged-prompt copy menu with
//            Push now running the prompt in a parallel worktree lane (P-PUSH.PAR1, ADR-0529). PRERELEASE:
//            never marked Latest; the Homebrew cask and stable installs stay on 2.5.2.
// v2.5.3-beta.3 = 2.5.3-beta.2 plus the DGX Loader's new name, the Private AI Platform, in every current
//            UI string, toast, route error, probe note, CUI refusal reason, skill and guide; provider ids,
//            the mailbox contract and the enclave attestation tag are unchanged (P-PRIVAI.1, ADR-0530).
//            PRERELEASE: never marked Latest; the Homebrew cask and stable installs stay on 2.5.2.
// v2.5.3-beta.4 = 2.5.3-beta.3 plus three holiday games in the arcade: Deck Guard: Deck the Halls (P-GAME.11,
//            11b), Chimney Rush and Gobble Getaway (P-GAME.12), each with a between-runs shop, missions and a
//            seeded daily run, sound off in the Preview and a memory fallback for storage; and promoting a fleet
//            lane to the main space keeps the whole answer instead of an 8K [truncated] cut (#597).
//            PRERELEASE: never marked Latest; the Homebrew cask and stable installs stay on 2.5.2.
// v2.5.3 = 2.5.3-beta.4 promoted to stable unchanged: the four 2.5.3 betas on top of 2.5.2 (special themes
//            P-SEASON.1; omp 18.18.6 on Bun 1.4.4 with Fable/Mythos 5.2, the Windows boot, fleet autofit and
//            parallel Push now, ADR-0526 to ADR-0529; the Private AI Platform name, ADR-0530; the holiday
//            arcade P-GAME.11, 11b, 12 and whole lane answers on promote, #597). A plain v2.5.3 tag, marked
//            Latest, so the download buttons, the electron-updater feed and the Homebrew cask follow it.
// v2.5.4-beta.1 = 2.5.3 plus the eleven pull requests reviewed and fixed on 2026-11-11 and 12: remote spokes
//            core with controller lanes, verified remote approvals and presence, and the session search,
//            hub picker and archive it carries (#573, P-CTRL-REMOTE.1, ADR-0531 and ADR-0532), where a remote
//            lane's command is now held to the workspace boundary on its arguments; the Fleet Orbit on one
//            canvas (#571, ADR-0522); Windows Hello and Touch ID unlock of the knowledge graph and a passphrase
//            change (#524, #525, ADR-0454, ADR-0455), with the protector file's crypto in the FIPS provider;
//            memory.fact journaling behind LUCID_KSYNC_JOURNAL (#457); controller_read in the event contract
//            (#512, ADR-0560); img2threejs for Creator (#584, ADR-0562); repo metrics history (#579, ADR-0561);
//            the Bun pin guard (#599, ADR-0547); desktop KaTeX 0.18.10 and Monaco 0.56.0 (#351); ADR-0550 docs
//            (#605). PRERELEASE: never marked Latest; the Homebrew cask and stable installs stay on 2.5.3.
// v2.5.4-beta.2 = 2.5.4-beta.1 plus the lane-holder stack, each pull request with the 2026-11-12 review fixes:
//            lanes under lucid-holder (Rust) so a turn outlives its engine, OSC 7501 fleet status, the controller
//            OpenAPI document and PORT=0 (#583, ADR-0533 to ADR-0538); the holder security closure, a per-request
//            channel MAC and handshake v2 (#595, ADR-0544, ADR-0565, ADR-0566); the Rust relay (#585, ADR-0540);
//            American English across the IDE (#590); a release removes development modules (#594, ADR-0542);
//            Herd as an optional add-on that answers no ask (#591, ADR-0541, ADR-0545, ADR-0563); the Remote
//            spokes view (#592, ADR-0539); the spoke admin panel in its own window (#593, ADR-0543); plugins the
//            user was running start again, only from release intents and verified files (#596, ADR-0546,
//            ADR-0564); remote spoke tasks as Fleet lanes (#609, ADR-0551); Fleet auto mode and session grants
//            never answer a catastrophic command (#612, ADR-0567); one fenceUntrusted for every untrusted
//            envelope, so an embedded delimiter can no longer close it early (ADR-0568). The Herd package is offered only by
//            a build that signs it; otherwise its card says Not in this build. PRERELEASE: never marked Latest;
//            the Homebrew cask and stable installs stay on 2.5.3.
// v2.5.4-beta.3 = 2.5.4-beta.2 plus the macOS x64 app with x64 binaries: the one mac job stages lucid,
//            lucid-engine, lucid-holder and the natives per arch, and a Mach-O gate fails a build whose app carries
//            another CPU's binary (#614, #615, ADR-0569). PRERELEASE: never marked Latest; the Homebrew cask and
//            stable installs stay on 2.5.3.
// v2.5.4-beta.4 = 2.5.4-beta.3 plus the exec floor reading paths, launchers and the Windows forms: `/bin/rm -rf`,
//            `bash -c`, `cmd /c`, `powershell -Command`/`-EncodedCommand`, `del`/`rd /s`, `Remove-Item -Recurse` and
//            drive formats always reach a human, the lane floor sees the request-level tool name, and a patch in an
//            edit's input is not read as a command (#616, ADR-0570). PRERELEASE: never marked Latest; the Homebrew
//            cask and stable installs stay on 2.5.3.
// v2.5.4-beta.5 = 2.5.4-beta.4 plus: a dead or hung scanner sidecar is respawned and a scan-unavailable block is
//            labeled honestly (#623, ADR-0571); mini Lucid, Ask Lucid copy and images, files on the prompt bars,
//            premium tooltips and Ask Lucid image edits (#625, ADR-0596..0600), image edits now also under the
//            org's model policy; a packaged boot's data root (#619); lucid-relay parity wave C (#626);
//            subagent per-call model choice as a LUCID setting (#628, ADR-0602); the titlebar fits a narrow
//            window (#629, ADR-0603). PRERELEASE: never marked Latest; the Homebrew cask and stable installs
//            stay on 2.5.3.
// v2.5.4-beta.6 = 2.5.4-beta.5 plus: lucid-relay parity wave D (#627); the GLM preset advertises reasoning
//            effort (#635, ADR-0607); omp 18.21.0 (#638, ADR-0608); held lanes share one scanner per omp process
//            and no longer leak sidecars (#639, ADR-0605); a stale LUCID_SCANNER_DIR no longer wins over the probed
//            sidecar (#636, ADR-0604); a Fleet lane prompt stages once and never hangs under load (#640,
//            ADR-0609); Fleet full auto-mode passes data pipes and answers every ask except the managed denylist
//            (#641, #642, ADR-0610, ADR-0611); remote spokes approve without retyping, held lanes run off the
//            install folder (#621, ADR-0571..0575). PRERELEASE: never marked Latest; the Homebrew cask and stable
//            installs stay on 2.5.3.
// v2.5.4-beta.7 = 2.5.4-beta.6 plus: Fleet boards live in the engine, with board tabs and layout presets
//            (#622, ADR-0576, ADR-0601); the Fleet header keeps the essentials and the rest moves into More
//            (#643, ADR-0612); "agent" is the one word for a fleet worker (#643, ADR-0614); Share session gets its
//            own animated glyph and Relay setup offers the LUCID relay (#644, ADR-0613). PRERELEASE: never marked
//            Latest; the Homebrew cask and stable installs stay on 2.5.3.
// v2.5.4-beta.8 = 2.5.4-beta.7 plus (#647): the Settings window with categories and official MCP Quick connect,
//            email and calendar connectors, and the UX review gate (ADR-0615..0619, ADR-0638); the titlebar
//            magnifier (ADR-0620); the preview curtain (ADR-0621); Visualize with the anime and office casts, the
//            session ledger, things to throw and Storm (ADR-0622..0631, ADR-0635..0637); the Ask Lucid "+" menu in
//            every dock mode (ADR-0632); one Settings spacing standard (ADR-0633); the Fleet header keeps Minimize
//            only (ADR-0634); full auto means full auto, only managed policy stops it (ADR-0639). PRERELEASE: never
//            marked Latest; the Homebrew cask and stable installs stay on 2.5.3.
// v2.6.0 = 2.5.4-beta.8 plus (#650-#654, #656-#660): Lucid Agent Worlds, purchasable world packs for
//            Visualize with balanced casting, the character kit, GPU quality tiers, plasma streams, build sites and
//            sandboxed sample mini games (ADR-0648..0654); tool-call approvals inside Visualize (ADR-0655); pop-out
//            readability (ADR-0656); the scripted QA fleet (ADR-0657); the Windows sandbox names its blocker and host
//            prep survives reboots (ADR-0658); the Fleet button always brings the fleet back and cards show turns
//            they did not start (ADR-0659); lost sign-in notice (ADR-0640); P-VIZ.7 sponsors and the stapler
//            (ADR-0641); Preview fit (ADR-0642); Visualize header clicks (ADR-0643); Fleet drain, Preview over Fleet,
//            readable Fleet tables and card header clicks (ADR-0644..0647). STABLE: marked Latest; moves the cask.
// v2.6.1 = 2.6.0 plus documentation: the README and lucid-agents.com showcase Lucid Agent Worlds and name 2.6.1 as
//            current; ADR-0660 plans docs.lucid-agents.com (screenshots, captioned videos, search, in-app Help links)
//            for developers and non-developers alike. No app behavior change. STABLE: marked Latest; moves the cask.
// v2.7.1 = 2.6.1 plus (#671): the right rail's Agents view, mini Lucids in glass bricks with Activate into Main, a Fleet
//            lane or an Agent World, a two-step + Add agent (ADR-0665, ADR-0666); Schedule this Agent, once or on a repeat
//            with instructions (ADR-0677); floating Agent buddies with ideas from a smaller model and a red x to hide them
//            for the session (ADR-0667, ADR-0669, ADR-0676); a walking mini Lucid while an agent starts (ADR-0668); one
//            preview chip and lane snapshots (ADR-0664); World Packs lead the store and purchases self-heal, Visualize
//            never flashes (ADR-0661..0663); Ask Lucid's live waiting line, newest small model and right-rail fly-out
//            (ADR-0670, ADR-0671); no git at open and an idle LUCID near 1% CPU (ADR-0672); the loopback connection cap
//            lifted so many agents keep the window answering, and a live rail (ADR-0674, ADR-0675); malformed plugin
//            installs file no Live block, owners hold every store item (ADR-0673). 2.7.0 skipped. STABLE: marked Latest;
//            moves the cask.
// v2.7.2-beta.1 = 2.7.1 plus (#676..#691): eleven new Lucid Agent Worlds on the store (P-WORLDS.2, ADR-0679) and
//            Visualize drawing every running fleet lane (ADR-0680); docs.lucid-agents.com from About, onboarding and the
//            palette (ADR-0681); session history export/import as a CDS-friendly lucid-history/1 file (ADR-0682); the
//            Agent Worlds panel as a Fleet lane, resizable, with image chips and staged prompts (ADR-0683); Patron
//            sign-in and world entitlements kept engine-side and renewed silently (ADR-0684); world Update buttons and
//            notices (ADR-0685); a one-time What's new popup, replayable from About (ADR-0686); no 3D black flash (HDR
//            sanitize pass, ADR-0687); World Forge planned (ADR-0689, Proposed); Anime and Professional options with
//            backgrounds (ADR-0688); four tray reactions (ADR-0690); richer built-in mini games and Agent runner
//            (ADR-0691); a preview chip's red x (P-PREVIEW.CHIPX1). PRERELEASE: never marked Latest; the Homebrew
//            cask and stable installs stay on 2.7.1.
// v2.7.2-beta.2 = 2.7.2-beta.1 plus (#699..#708): toasts above every modal, a lane's Agent above its approval bar and
//            no other overlaps (ADR-0693); an Agent Worlds node's chips leave the stage with it (ADR-0694); a clean root
//            typecheck (ADR-0695); Visualize Motion: Follow system or Always animate (ADR-0696); Visualize prefs and the
//            first-run toasts kept by the engine across a port-rolled launch (ADR-0697, ADR-0698); Plugins lands on
//            Premium with the worlds folded to two rows, Meeting Hub $9.99/mo per license with Request a quote and the
//            Trainer $9.99/mo (ADR-0699); the big LUCID relay button and its TechLead 187 LLC relay label (ADR-0700);
//            Engineering Reports about the repos you pick over 7/14/30 days, in a panel that fills the window
//            (ADR-0701). PRERELEASE: never marked Latest; the Homebrew cask and stable installs stay on 2.7.1.
// v2.7.2-beta.3 = 2.7.2-beta.2 plus (#711..#727): Comparison Shopping as built-in skills and ten more state worlds
//            previewed (ADR-0702..0704); CodeQL fixes (#719); the Knowledge World, the knowledge graph as a grove to
//            walk (ADR-0705..0721: labels and leaf review, the workshop wing with crafting drafts, chat-history import
//            and grooming with review, approval asks in the world, avatars from installed worlds that walk and run,
//            the campfire and harmonica, fishing, the spit roast, bow hunting); talking with an Agent World figure
//            (ADR-0708) and the world host finish (ADR-0707); the main composer's Stop for an attached spoke's turn
//            (#724); a DGX box's own scheduler work on its spoke (ADR-0722); Meet relay 0.99.7.1 server work (#720);
//            ADR-0692 P-HOLDER.MAIN1 proposed. PRERELEASE: never marked Latest; the Homebrew cask and stable installs
//            stay on 2.7.1.
// v2.7.2-beta.4 = 2.7.2-beta.3 plus (#731): omp 19.4.1 (ADR-0723) with Gemini 4 Neon, Carbon and Hydrogen priced,
//            carded and Neon as the Google default, an Amazon Ergo 1.0 Local Provider preset, spills read back at
//            local://<n>.log under the same provenance fences, tool commands and auto-QA off, the Gemini card
//            key-only; the per-user Chrome relay host shipped gated (ADR-0724), with a Settings card and Intune
//            guidance. PRERELEASE: never marked Latest; the Homebrew cask and stable installs stay on 2.7.1.
// v2.7.2-beta.5 = 2.7.2-beta.4 plus (#733): personal Google AI Pro / Ultra sign-in through the official Antigravity
//            CLI after an explicit risk acceptance, with lucid-nc for its tool bridge on Windows (#722, ADR-0728);
//            LUCID Sketch hand-drawn diagrams and the lucid-sketch skill (ADR-0727); stacked toasts that fade in
//            place (ADR-0726, #675); the model picker always shows Mode and Thinking (ADR-0725); smaller installers
//            (ADR-0729). PRERELEASE: never marked Latest; the Homebrew cask and stable installs stay on 2.7.1.
// v2.7.2-beta.6 = 2.7.2-beta.5 plus (#737): code-scanning fixes (the Antigravity sign-in URL pattern escapes every
//            regex metacharacter of its host; LUCID Sketch escape tests use a tag tokenizer; QA scripts upload only
//            to a loopback engine) and the README for beta.5 (#736). Quiet in What's new. PRERELEASE: never marked
//            Latest; the Homebrew cask and stable installs stay on 2.7.1.
// v2.7.2-beta.7 = 2.7.2-beta.6 plus (#740, #739): the thirty state worlds on sale (ADR-0738), the Knowledge World's
//            day mode, background roasting, the Sasquatch and picture tour (ADR-0732 to ADR-0735), the Knowledge
//            World avatar check (ADR-0736), the floating Agent x turns them off (ADR-0731), the game card's Play
//            back in reach (ADR-0737) and python-build-standalone 20261201 with OpenSSL 3.5.10 (ADR-0730).
//            PRERELEASE: never marked Latest; the Homebrew cask and stable installs stay on 2.7.1.
// v2.8.1 = 2.7.2-beta.7 promoted to stable (2.7.2 and 2.8.0 skipped) plus (#742, #745): the Meetings panel finds
//            this user's Hub through its endpoint file and sends a bearer or pairing code only after the Hub proves
//            its per-launch key (ADR-0739); signed Windows builds copy Microsoft's MXC executors outside the
//            signing pass, so the mxc_runtime.ts pins hold and MXC isolation is on again (#735). Quiet in What's
//            new: a 2.7.1 install sees every 2.7.2 beta's highlights. Marked Latest; the Homebrew cask moves.
// v2.8.2-beta.1 = 2.8.1 plus master through #861 and #860: omp 19.4.10 and the Google AI Ultra plan card, gated and
//            personal-only, for Gemini 4 Neon, Carbon, Hydrogen and 3.5 Flash-Lite (ADR-0808); Ask Lucid docked
//            right no longer hides the right end of Knowledge or the Fleet Orbit header (ADR-0807). Quiet in
//            What's new. PRERELEASE: never marked Latest; the Homebrew cask and stable installs stay on 2.8.1.
// v2.8.2-beta.2 = 2.8.2-beta.1 plus master through #867: a second subscription account without signing out and a
//            one-click switch after a usage limit, never automatic (ADR-0831); Fleet promote lands on the composer
//            with every tool call as a chip (ADR-0830); the Orca parity local-only split (ADR-0829); a contained
//            agent can no longer approve its own folder grant (ADR-0824); the title bar search pill and / key;
//            update checks every 4 hours with an in-app card; local crash dumps; floating Ask Lucid opens clear
//            of the rail and composer; Knowledge Envelope 1.1; patched relay and holder locks. Quiet in What's
//            new. PRERELEASE: never marked Latest; the Homebrew cask and stable installs stay on 2.8.1.
// v2.8.2-beta.3 = 2.8.2-beta.2 plus a Windows build fix (the runtime fetch extracts zips with System32 tar.exe;
//            beta.2 shipped without a Windows installer because the runner had no `unzip`), omp 19.6.0 and GPT-6.3
//            Astra (ADR-0828), host spawns never run an exe from the child's working folder (ADR-0833), host git
//            never enters a submodule and the registry and goal diff go through hostGit (ADR-0804), and the On
//            agent banner stays inside the chat column and docks into the Orbit, Visualize and Knowledge World
//            headers (ADR-0823), and shipped Bun binaries never load .env or bunfig.toml from their working folder
//            (ADR-0834). Quiet in What's new. PRERELEASE: never marked Latest; stable stays on 2.8.1.
// v2.8.2-beta.4 = 2.8.2-beta.3 plus: picking a theme turns off a pinned or live holiday theme painting over it
//            (ADR-0835); a file dropped anywhere on the chat attaches, and document text is cleaned of zero-width
//            and text-direction marks before the scan instead of being blocked, with blocks named in words
//            (ADR-0836); the agent starts inside the MXC container again with Herd 0.2.2 (ADR-0825); fleet lanes
//            run in the main session's sandbox (ADR-0826); approved folders verified on MXC launches (ADR-0827);
//            an Agent can point at, copy or move to another folder (ADR-0806); armed scheduled jobs run while
//            LUCID is closed through OS wake tasks; model endpoint files land in Local Providers (ADR-0832); Meet
//            relay continuity and release checks. Quiet in What's new. PRERELEASE: never marked Latest; stable
//            stays on 2.8.1.
// v2.8.2-beta.5 = 2.8.2-beta.4 plus: a scheduled Agent runs on the model the user picks, keeps its last 50 runs in view
//            and can write an HTML report (ADR-0860); Fleet Side by Side comes back from Minimize as it was, the lane
//            mic sits in the prompt box, plugin apps show at desktop width in Preview or open in the browser, and the
//            Preview can be muted (ADR-0861); an answer to a Fleet request names the request (ADR-0862); a git token
//            stays with the host it was typed or saved for (ADR-0846); the administrator's policy comes first and one
//            that cannot be read is the strictest (ADR-0844); hosting a share follows the approved relay list
//            (ADR-0847); loop files stay plain files in the workspace (ADR-0845); every git LUCID starts goes through
//            host git (ADR-0851); omp starts with the workspace's bunfig and dotenv unread (ADR-0838); multi-line
//            commands and host lists follow the policy in every posture (ADR-0840); the scanner's Python runs with
//            its own environment. Quiet in What's new. PRERELEASE: never marked Latest; stable stays on 2.8.1.
// v2.8.2-beta.6 = 2.8.2-beta.5 plus: Claude Opus 5.6 and Sonnet 5.6 on omp 19.8.7 (ADR-0867); a signed Windows build
//            signs every .dll/.node/.pyd that came unsigned and keeps vendor signatures, so Smart App Control no
//            longer blocks the agent (ADR-0870); Agent can run in full auto, covering sub-agents (ADR-0865); every row
//            of the /goal dial holds (ADR-0866); every approval omp asks for goes through LUCID's rules (ADR-0863);
//            a web address given as a path goes through the website rules (ADR-0864); network access from one
//            reading of the host and the saved lists (ADR-0843); a command is rated by the words the shell passes
//            (ADR-0841); the GUI settings file moves out of ~/.omp and the CUI lockdown holds in an editor and a
//            terminal too (ADR-0837); a link to a workspace file in an answer opens it (ADR-0869); a docked Ask
//            Lucid no longer covers a dialog's buttons; staged prompts stay with their agent; a locked vault no
//            longer blocks Disarm (ADR-0483); lucid job wake stops the engine it started. Quiet in What's new.
//            PRERELEASE: never marked Latest; stable stays on 2.8.1.
// v2.8.2 = all six 2.8.2 betas plus #1372: play local media from chat, asking once for an export
//            outside the workspace, and keep Fleet cards in their columns at fractional zoom.
// v2.8.3 = a compact main composer for split-screen work, with narrower gutters and on-demand rails.
// v2.8.4 = working browser approvals and a Main window that fits a 400px laptop split.
// v2.8.5 = full auto asks about no browser call (ADR-0872), and an account switch keeps the key in a provider's field.
// v2.8.6 = one-line approval requests and collapsed thinking (ADR-0874), and agent sessions that survive long shell
//            loops and very large messages (#1423, #1437).
// v2.8.7 = the Agents panel and the agents' message board (ADR-0876), a model per subagent from how the models did here
//            (ADR-0875), and cost figures that count each turn once and include subagents (ADR-0877).
export const APP_VERSION = "2.8.7";
