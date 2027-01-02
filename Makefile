# Makefile — agentic IDE harness (omp-based, Option A)
#
# Conventions:
#   make test            -> all tests (Bun harness + sidecar smoke)
#   make demo-00         -> increment 0 demo (proves fail-closed on day one)
#   make demo-<id>       -> per-increment runnable proof
#
# The harness is TypeScript on Bun. The only Python is scanner-sidecar/,
# managed by uv. See CLAUDE.md and DECISIONS.md.

SHELL := /bin/bash
.DEFAULT_GOAL := help

BUN        := bun
UV         := uv
SIDECAR_DIR := scanner-sidecar
PY         := $(UV) run --project $(SIDECAR_DIR) python

# ---------------------------------------------------------------------------
# Setup
# ---------------------------------------------------------------------------

.PHONY: install
install: install-harness install-desktop install-sidecar install-hooks ## Install harness + desktop + sidecar deps + git hooks

.PHONY: install-hooks
install-hooks: ## Point git at .githooks/ so the pre-commit license-header hook runs
	git config core.hooksPath .githooks
	@echo "✓ core.hooksPath -> .githooks (pre-commit applies BUSL-1.1 headers to staged source)"

.PHONY: install-harness
install-harness: ## Install Bun/TypeScript harness deps
	$(BUN) install

.PHONY: install-desktop
install-desktop: ## Install desktop deps. Load-bearing for the symbol graph: desktop pins typescript 6 (the runtime compiler API), while the root pin is the TS 7 Go CLI whose package root exports only version fields. Without this install, loadTs() finds no usable compiler and P-KG-SYM.1 builds empty graphs (CI installs desktop deps; make install must match).
	cd desktop && $(BUN) install

.PHONY: install-sidecar
install-sidecar: ## Create/sync the pinned Python sidecar venv
	cd $(SIDECAR_DIR) && $(UV) sync

# ---------------------------------------------------------------------------
# Tests
# ---------------------------------------------------------------------------

.PHONY: test
test: test-harness test-sidecar ## Run all tests

# The gate's scope is defined by EXCLUSION, never by positional patterns. `bun test desktop harness`
# reads like a directory scope and is not one: bun treats positional args as SUBSTRING matches against
# the whole path, so adding `tools` also selects every vendor/oh-my-pi/**/tools/** file. Measured on this
# repo: exclusion-only 357 files / 11 fail, versus `bun test desktop harness tools` 486 files / 125 fail.
# Each exclusion is a tree whose tests are not this gate's to run:
#   desktop/release/**   GENERATED. A packaged copy of this repo, so it double-counts every test in it.
#   vendor/**            NOT OURS: oh-my-pi's own suite. Gitignored (.gitignore:13), but bun walks it
#                        regardless. Including it reports 1659 files / 942 fail, which is why the
#                        documented gate had never once reproduced the numbers PROGRESS.md quotes.
#   lucidaddon_audit/**  OURS, but 11 independently-installed packages with their own package.json that
#                        `make install` does not prepare, so its 51 files fail on missing deps (ajv and
#                        friends) rather than on anything real. Use `make test-audit` after installing
#                        them. Excluded LOUDLY here rather than silently omitted by a hand-typed scope.
# See ADR-0303.
TEST_IGNORES := --path-ignore-patterns='desktop/release/**' --path-ignore-patterns='vendor/**' --path-ignore-patterns='lucidaddon_audit/**'

.PHONY: test-harness
test-harness: ## Bun test suite over first-party code (357 files). TEST_IGNORES above is load-bearing.
	$(BUN) test $(TEST_IGNORES)

.PHONY: test-audit
test-audit: ## lucidaddon_audit/ (51 files, 11 packages). NOT part of `make test`: needs its own installs first.
	cd lucidaddon_audit && $(BUN) test

.PHONY: test-sidecar
test-sidecar: ## Sidecar smoke test: one request in, well-formed response out
	$(PY) -m pytest -q $(SIDECAR_DIR)/tests || \
		(echo "sidecar tests failed" && exit 1)

# ---------------------------------------------------------------------------
# Increment 0 demo
#   1. headless omp round-trip via the echo provider (no network/keys)
#   2. scanner sidecar: clean string + zero-width-injected string
#   3. FAIL-CLOSED PROOF: kill the sidecar mid-call, assert the gate blocks
# ---------------------------------------------------------------------------

.PHONY: demo-00
demo-00: ## Increment 0: omp echo round-trip + scanner + fail-closed proof
	@echo "== [1/3] omp echo-provider round-trip =="
	$(BUN) run harness/scripts/demo00_omp_echo.ts
	@echo "== [2/3] scanner clean vs poisoned =="
	$(BUN) run harness/scripts/demo00_scanner.ts
	@echo "== [3/3] FAIL-CLOSED: kill sidecar mid-call, expect BLOCK =="
	$(BUN) run harness/scripts/demo00_failclosed.ts
	@echo "== demo-00 OK =="

# The fail-closed proof is ALSO a permanent test, not just a demo.
# It lives in the harness suite so it can never silently regress.
.PHONY: test-failclosed
test-failclosed: ## Standalone run of the fail-closed regression test
	$(BUN) test harness/security/gate.failclosed.test.ts

# ---------------------------------------------------------------------------
# Placeholders for later increments (fill in as you build)
# ---------------------------------------------------------------------------

.PHONY: demo-01
demo-01: ## Boundary contracts: emit events + ToolResult round-trip
	$(BUN) run harness/scripts/demo01_contracts.ts

.PHONY: demo-02
demo-02: ## Cache-optimized prompt assembly: prefix bytes identical across tasks
	$(BUN) run harness/scripts/demo02_prefix_hash.ts

.PHONY: demo-P2.1
demo-P2.1: ## P2.1: scan adversarial fixtures; each finding fires, clean corpus is FP-free
	$(PY) $(SIDECAR_DIR)/demo_p2_1.py

.PHONY: demo-P2.3
demo-P2.3: ## P2.3: ingest a poisoned artifact -> artifact/scan/findings/sanitized rows
	$(BUN) run harness/scripts/demo03_ingest.ts

.PHONY: demo-P2.4
demo-P2.4: ## P2.4: poisoned tool call blocked by the omp pre-hook + approval workflow
	$(BUN) run harness/scripts/demo04_quarantine_hook.ts

.PHONY: demo-P3.1
demo-P3.1: ## P3.1: verification engine; security scan is a fail-closed completion precondition
	$(BUN) run harness/scripts/demo05_verification.ts

.PHONY: demo-P3.2
demo-P3.2: ## P3.2: ingest telemetry JSONL into DuckDB (idempotent) + sample security queries
	$(BUN) run harness/scripts/demo06_telemetry_ingest.ts

.PHONY: demo-P4.1
demo-P4.1: ## P4.1: memory layers (working/archive/semantic) + state artifacts
	$(BUN) run harness/scripts/demo07_memory.ts

.PHONY: demo-P4.2
demo-P4.2: ## P4.2: security-aware compaction (summaries from sanitized; raw preserved)
	$(BUN) run harness/scripts/demo08_compaction.ts

.PHONY: demo-P4.3
demo-P4.3: ## P4.3: semantic-promotion gate blocks suspicious-source promotions (keystone #2)
	$(BUN) run harness/scripts/demo09_promotion_gate.ts

.PHONY: demo-P5.1
demo-P5.1: ## P5.1: parent/child run lineage + subagent dispatch with per-run scan lineage
	$(BUN) run harness/scripts/demo10_lineage.ts

.PHONY: demo-P5.2
demo-P5.2: ## P5.2: sandbox profiles auto-downgrade + read-only security-review subagent
	$(BUN) run harness/scripts/demo11_sandbox.ts

.PHONY: demo-P6.1
demo-P6.1: ## P6.1: remote-runner gate scans payload before dispatch; routes suspicious to review
	$(BUN) run harness/scripts/demo12_remote_gate.ts

.PHONY: demo-P6.2
demo-P6.2: ## P6.2: safe export (MD/CSV/JSON); raw never rendered by default; export audited
	$(BUN) run harness/scripts/demo13_safe_export.ts

.PHONY: demo-P7.1
demo-P7.1: ## P7.1: materialize the six security dashboard views to safe CSVs
	$(BUN) run harness/scripts/demo14_dashboards.ts

.PHONY: demo-P7.2
demo-P7.2: ## P7.2: replay run tree/timeline + benchmark cache-hit per prompt-prefix version
	$(BUN) run harness/scripts/demo15_replay_bench.ts

.PHONY: demo-P-LOC.1
demo-P-LOC.1: ## P-LOC.1: AI-LOC attribution — count AI-authored lines per model/repo/identity
	$(BUN) run harness/scripts/demo16_ai_loc.ts

.PHONY: demo-ADR9A
demo-ADR9A: ## ADR-0009 Phase A: recall prior-session facts into a new session (suspicious never recalled)
	$(BUN) run harness/scripts/demo17_recall.ts

.PHONY: demo-P-CODE.1
demo-P-CODE.1: ## P-CODE.1 (ADR-0030): git workspace diffstat this month + fail-closed omit of non-git dirs
	$(BUN) run harness/scripts/demo_pcode1.ts

.PHONY: demo-P-TPS.1
demo-P-TPS.1: ## P-TPS.1 (ADR-0044): streaming output-token readout — output-only, prompt-excluded, provider-reconciled
	$(BUN) run harness/scripts/demo_ptps1.ts

.PHONY: demo-P-SKILL.1
demo-P-SKILL.1: ## P-SKILL.1 (ADR-0045): gated skill import — clean .md writes to .omp/skills/, poisoned blocks at the gate
	$(BUN) run harness/scripts/demo_pskill1.ts

.PHONY: demo-P-SKILL.4
demo-P-SKILL.4: ## P-SKILL.4 (ADR-0097): the Agent Skill directory - classify roots/trust, fail-closed re-scan locks a flagged skill, remove confined to project/user (immutable .agents refused)
	$(BUN) run harness/scripts/demo_pskill4.ts

.PHONY: demo-P-SKILLREG.1
demo-P-SKILLREG.1: ## P-SKILLREG.1 (ADR-0098): the enterprise skills registry READER - Ed25519 verify + fail-closed scan-gate on install; unsigned/untrusted-key/poisoned blocked, clean installs as an untrusted registry row
	$(BUN) run harness/scripts/demo_pskillreg1.ts

.PHONY: demo-P-SKILL.5
demo-P-SKILL.5: ## P-SKILL.5 (ADR-0101): Skill Studio - analyze recent work into candidate skills, codify each through the fail-closed gate (clean writes, poisoned blocks); analyze writes nothing
	$(BUN) run harness/scripts/demo_pskill5.ts

.PHONY: demo-P-SKILLREG.2
demo-P-SKILLREG.2: ## P-SKILLREG.2 (ADR-0102): the skill publish seam - sign + publish a codified skill to the Local Skills Registry (remote target no-ops fail-safe), then round-trip it back through the reader into a registry row
	$(BUN) run harness/scripts/demo_pskillreg2.ts

.PHONY: demo-P-KB.1
demo-P-KB.1: ## P-KB.1 (ADR-0099): the compiled KB - a clean doc compiles into a page graph, a poisoned source is quarantined (never compiled), a poisoned derived page is re-scanned + quarantined (never stored)
	$(BUN) run harness/scripts/demo_pkb1.ts

.PHONY: demo-P-KB.2
demo-P-KB.2: ## P-KB.2 (ADR-0100): the hybrid retrieval router (vector | compiled | both, delimited + cited) + the kept-in-sync generator (idempotent re-ingest, contradiction-flagged, prior page retained)
	$(BUN) run harness/scripts/demo_pkb2.ts

.PHONY: demo-P-KB.2b
demo-P-KB.2b: ## P-KB.2b (ADR-0099/0100 desktop): the desktop compiled-KB surface - ingest compiles into the process store, retrieve returns cited delimited hits, graph exposes pages+links, poisoned source quarantined
	$(BUN) run desktop/scripts/demo_p_kb_1.ts

.PHONY: demo-P-GOAL.9
demo-P-GOAL.9: ## P-GOAL.9 (ADR-0054): /goal After-Action Report — tool calls/LOC/errors/websites graphs + stall guard
	$(BUN) run harness/scripts/demo_pgoal9.ts

.PHONY: demo-P-GOAL.10
demo-P-GOAL.10: ## P-GOAL.10 (ADR-0055): /goal cross-run evaluation ledger — success rate, avg iters, failure breakdown
	$(BUN) run harness/scripts/demo_pgoal10.ts

.PHONY: demo-P-GOAL.11
demo-P-GOAL.11: ## P-GOAL.11 (ADR-0056): /goal live spend meter + budget kill switch — halts an unattended run at a $ cap
	$(BUN) run harness/scripts/demo_pgoal11.ts

.PHONY: demo-P-GOAL.12
demo-P-GOAL.12: ## P-GOAL.12 (ADR-0057): Pre-Flight Audit — readiness L0→L3, history awareness, interview, Loop Design report
	$(BUN) run harness/scripts/demo_pgoal12.ts

.PHONY: demo-P-RAG.1
demo-P-RAG.1: ## P-RAG.1 (ADR-0058): local knowledge spine — scan-gated ingest, fail-closed block, offline cosine retrieval, delimited injection
	$(BUN) run harness/scripts/demo_prag1.ts

.PHONY: demo-P-RAG.1b
demo-P-RAG.1b: ## P-RAG.1b (ADR-0063): real bge-small embedder — SEMANTIC retrieval (zero shared words), still scan-gated + delimited
	$(BUN) run harness/scripts/demo_prag1b.ts

.PHONY: demo-P-RAG.1c
demo-P-RAG.1c: ## P-RAG.1c (ADR-0064): PDF -> text through the SAME scan gate — semantic retrieval from a PDF, corrupt PDF fails closed
	$(BUN) run harness/scripts/demo_prag1c.ts

.PHONY: demo-P-BRIEF.1
demo-P-BRIEF.1: ## P-BRIEF.1 (ADR-0070): Executive Engineering Update from the repo's DECISIONS/PROGRESS — written brief + two-host podcast script, air-gap clean
	$(BUN) run harness/scripts/demo_pbrief1.ts

.PHONY: demo-P-BRIEF.2
demo-P-BRIEF.2: ## P-BRIEF.2 (ADR-0071): the exec-update script → one WAV via the OpenAI-compatible (Kokoro) TTS backend; mock transport offline, LUCID_TTS_BASE_URL for live
	$(BUN) run harness/scripts/demo_pbrief2.ts

.PHONY: demo-P-STT.1
demo-P-STT.1: ## P-STT.1 (ADR-0073): mic audio → text via the OpenAI-compatible (local Whisper) STT backend; mock transport offline, LUCID_STT_BASE_URL for live
	$(BUN) run harness/scripts/demo_pstt1.ts

.PHONY: demo-P-ASKSAGE.1
demo-P-ASKSAGE.1: ## P-ASKSAGE.1 (ADR-0059): AskSage tool-loop diagnostics + tolerant extraction — wrapped replies recovered, empty turns flagged
	$(BUN) run harness/scripts/demo_paskage1.ts

.PHONY: demo-B-KG.1
demo-B-KG.1: ## B-KG.1 (#112/#113/#114): KG interaction polish — large graph fits on open, idle CPU halts, forget is instant + snapshot-safe
	$(BUN) run desktop/scripts/demo_b_kg_1.ts

.PHONY: demo-P-KG-REL.1
demo-P-KG-REL.1: ## P-KG-REL.1 (#109/ADR-0075): manual relate — authored edge lands in the store + persists; drag/multi-select interaction logic
	$(BUN) run desktop/scripts/demo_p_kg_rel_1.ts

.PHONY: demo-B-KG.2
demo-B-KG.2: ## B-KG.2 (#115): export location is recoverable — persistent toast + Open folder / Copy path
	$(BUN) run desktop/scripts/demo_b_kg_2.ts

.PHONY: demo-P-ENT.1
demo-P-ENT.1: ## P-ENT.1 (ADR-0068): enterprise managed-policy override — set + lock exec/egress/model knobs via GPO/MDM, only ever tightening, fail-safe to unmanaged
	$(BUN) run harness/scripts/demo_pent1.ts

.PHONY: demo-P-KG-INGEST.1
demo-P-KG-INGEST.1: ## P-KG-INGEST.1 (#110/ADR-0076): non-blocking background ingest — progress countdown, fail-safe cancel, single-flight job
	$(BUN) run desktop/scripts/demo_p_kg_ingest_1.ts

.PHONY: demo-P-KG-INGEST.1b
demo-P-KG-INGEST.1b: ## P-KG-INGEST.1b (#110/ADR-0076): group the throwaway "Extract DURABLE facts…" ingest sessions out of the chat list
	$(BUN) run desktop/scripts/demo_p_kg_ingest_1b.ts

.PHONY: demo-P-VAULT-HINT.1
demo-P-VAULT-HINT.1: ## P-VAULT-HINT.1 (#111/ADR-0077): locked vault → content-free existence hint (agent offers to unlock; never decrypts)
	$(BUN) run desktop/scripts/demo_p_vault_hint_1.ts

.PHONY: demo-P-KG-REL.2
demo-P-KG-REL.2: ## P-KG-REL.2 (#122/ADR-0078): custom relation labels — typed label round-trips through the store; blank defaults to "related"
	$(BUN) run desktop/scripts/demo_p_kg_rel_2.ts

.PHONY: demo-P-KG-INGEST.2
demo-P-KG-INGEST.2: ## P-KG-INGEST.2 (#123/ADR-0079): bulk-clear ingest sessions — workspace-scoped, real chats survive, idempotent
	$(BUN) run desktop/scripts/demo_p_kg_ingest_2.ts

.PHONY: demo-P-VAULT-HINT.2
demo-P-VAULT-HINT.2: ## P-VAULT-HINT.2 (#124/ADR-0080): fact count in the locked-vault hint — in-memory at lock, never on disk, never content
	$(BUN) run desktop/scripts/demo_p_vault_hint_2.ts

.PHONY: demo-P-KG-INGEST.3
demo-P-KG-INGEST.3: ## P-KG-INGEST.3 (#125/ADR-0081): chat preempts a back-to-back ingest loop via the ChatGate (yields, then resumes)
	$(BUN) run desktop/scripts/demo_p_kg_ingest_3.ts

.PHONY: demo-P-KG-REL.3
demo-P-KG-REL.3: ## P-KG-REL.3 (#130/ADR-0082): remove a relationship — optimistic edge removal + store.removeLink persists (only the targeted edge)
	$(BUN) run desktop/scripts/demo_p_kg_rel_3.ts

.PHONY: demo-P-KG-SEARCH.1
demo-P-KG-SEARCH.1: ## P-KG-SEARCH.1 (#132/ADR-0083): find a node — case-insensitive substring matcher feeding highlight + center
	$(BUN) run desktop/scripts/demo_p_kg_search_1.ts

.PHONY: demo-P-PERF.1
demo-P-PERF.1: ## P-PERF.1 (#134/ADR-0084): instant cached session list + transcripts (SWR) — paint cache, refresh, re-render only if changed; LRU-capped
	$(BUN) run desktop/scripts/demo_p_perf_1.ts

.PHONY: demo-P-KG-INGEST.4
demo-P-KG-INGEST.4: ## P-KG-INGEST.4 (#136/ADR-0085): true ingest concurrency — dedicated util omp connection; fail-safe fallback; routing contract
	$(BUN) run desktop/scripts/demo_p_kg_ingest_4.ts

.PHONY: demo-P-ABOUT.1
demo-P-ABOUT.1: ## P-ABOUT.1 (ADR-0087): About panel — single-sourced app version (v1.8.7), LUCID + TechLead 187 + BUSL-1.1 licensing, animated rail glyph
	$(BUN) run desktop/scripts/demo_p_about_1.ts

.PHONY: demo-P-EXEC.1
demo-P-EXEC.1: ## P-EXEC.1 (ADR-0066): per-action exec approval — classifier (safe/risky/catastrophic), prompt interactive + block unattended, standing allows, managed denylist
	$(BUN) run desktop/scripts/demo_p_exec_1.ts

.PHONY: demo-P-POLICY.2
demo-P-POLICY.2: ## P-POLICY.2 (ADR-0841): commands are rated by the words a shell would pass; runs the shared case files, the ask handler against the fake agent, and the remote lanes' rules
	$(BUN) test desktop/policy_cases.test.ts desktop/policy_cases_more.test.ts desktop/quoted_line_breaks.test.ts desktop/exec_policy.test.ts desktop/acp_backend_exec_ask.test.ts desktop/controller/remote_approval.test.ts

.PHONY: demo-P-GOAL.13
demo-P-GOAL.13: ## P-GOAL.13 (ADR-0067): unattended loop Speed↔Risk dial — graded tiers T0-T4, loopVerdict (T4 always blocks, unset=safest), managed ceiling, AAR Blocks section
	$(BUN) run desktop/scripts/demo_p_goal_13.ts

.PHONY: demo-P-ENT.2
demo-P-ENT.2: ## P-ENT.2 (ADR-0069): OCSF security audit export — each source → valid OCSF Detection Finding, fail-safe dispatcher (dead sink never blocks a turn)
	$(BUN) run desktop/scripts/demo_p_ent_2.ts

.PHONY: demo-P-ROLE.1
demo-P-ROLE.1: ## P-ROLE.1 (ADR-0088): role-based onboarding — closed role set, fail-safe normalize (unknown->developer), calm per-role default landing surface, cosmetic-only (gate untouched)
	$(BUN) run desktop/scripts/demo_p_role_1.ts

.PHONY: demo-P-ROLE.1b
demo-P-ROLE.1b: ## P-ROLE.1b (ADR-0089): first-run guided walkthrough — tailored per-role coachmark tour (opens on composer, closes on closer, no dangling targets), Back/Next/Skip card, replay-guard
	$(BUN) run desktop/scripts/demo_p_role_1b.ts

.PHONY: demo-P-AVATAR.1
demo-P-AVATAR.1: ## P-AVATAR.1 (ADR-0251): the LUCID Agent role + immersive stage - closed role set grows by one behavioral role, bespoke no-rail tour, animated glyph, and the stylesheet hides both rails + inspector under .immersive
	$(BUN) run desktop/scripts/demo_p_avatar_1.ts

.PHONY: demo-P-MASCOT.1
demo-P-MASCOT.1: ## P-MASCOT.1 (ADR-0251 pivot): LUCID the ninja mascot - frame-grid integrity (dims + palette), state machine priorities (victory on landed work), working-activity rotation, and beat-timeline frame picks
	$(BUN) run desktop/scripts/demo_p_mascot_1.ts

.PHONY: demo-P-MASCOT.2
demo-P-MASCOT.2: ## P-MASCOT.2, P-MINI.3 (ADR-0596): the prompt-bar ninja - home in the bar's right corner at both sizes, calm home activities, a traverse about every five minutes and never during a turn, the double-click dash and the right-click turn-off
	$(BUN) run desktop/scripts/demo_p_mascot_2.ts

.PHONY: demo-P-MASCOT.4
demo-P-MASCOT.4: demo-P-MASCOT.1 demo-P-MASCOT.2 ## Themed palettes, expressive eyes, new activities, Regular/Max tiers, the run-only arcade, and shared LUCID points
	$(BUN) test ./desktop/renderer/mascot.test.ts ./desktop/renderer/mascot_game.test.ts ./desktop/renderer/agent_flow.test.ts ./desktop/renderer/trivia.test.ts
	$(BUN) run desktop/scripts/demo_p_avatar_4.ts

.PHONY: demo-P-MASCOT.5
demo-P-MASCOT.5: demo-P-MASCOT.4 ## Arcade-parity prompt-bar runner (2x sprite, no-slip stride) + the game cabinet (Shuriken range, Kata memory, Rooftop stack) + titlebar/panel mis-click guards
	$(BUN) test ./desktop/renderer/mascot_runner.test.ts ./desktop/renderer/mascot_minigames.test.ts
	$(BUN) run desktop/scripts/demo_p_mascot_5.ts

.PHONY: demo-P-SEASON.1
demo-P-SEASON.1: ## P-SEASON.1 (ADR-0525): U.S. holiday + event-month special themes - the calendar (nth weekdays, Easter, year-spanning windows, peak-day precedence), 16 special palettes held to the token contract, 16 animated backdrops valid at any t/size/season, 21 mascot acts + costumes, flush eye band, 16-beat no-slip gait, hover hop + click leap
	$(BUN) test ./desktop/renderer/seasons.test.ts ./desktop/renderer/theme.test.ts ./desktop/renderer/scenes/scenes_paint.test.ts ./desktop/renderer/mascot_season.test.ts ./desktop/renderer/mascot.test.ts ./desktop/renderer/mascot_runner.test.ts ./desktop/renderer/boot_cinematic.test.ts

.PHONY: demo-P-MODEL.10
demo-P-MODEL.10: ## P-MODEL.10 (ADR-0526): omp 18.18.6 with Claude Fable 5.2 / Mythos 5.2 - six packages pinned together, NativeJudge migration, R-07 at 92 ids, 8/40 USD per Mtok version-anchored price row, 1M windows, picker cards, frozen prefix still byte-stable
	$(BUN) test $(TEST_IGNORES) harness/prompt/prefix_compaction.test.ts harness/omp/provider_catalog.test.ts harness/omp/judgment_extension.test.ts desktop/model_pricing.test.ts desktop/renderer/model_families.test.ts desktop/packaged_boot.test.ts
	$(BUN) run harness/scripts/demo02_prefix_hash.ts

.PHONY: demo-P-MODEL.12
demo-P-MODEL.12: ## P-MODEL.12 (ADR-0828): omp 19.6.0 with GPT-6.3 Astra - every omp package pinned together, R-07 at 104 ids, the MCP and artifact gates take omp's audio and video blocks and pass neither, 8/40 USD per Mtok row for GPT-6.2 and 6.3 Astra, a picker card, 6.3 Astra the GPT default when listed, its 922K Codex window opened for that model only, frozen prefix still byte-stable
	$(BUN) test $(TEST_IGNORES) harness/prompt/prefix_compaction.test.ts harness/omp/provider_catalog.test.ts harness/omp/mcp_result_gate.test.ts desktop/model_pricing.test.ts desktop/renderer/model_families.test.ts desktop/renderer/agent_flow.test.ts
	$(BUN) run desktop/scripts/demo_p_model_12_window.ts
	$(BUN) run harness/scripts/demo02_prefix_hash.ts

.PHONY: demo-P-MODEL.13
demo-P-MODEL.13: ## P-MODEL.13 (ADR-0867): omp 19.8.7 with Claude Opus 5.6 and Sonnet 5.6 - every omp package pinned together, R-07 at 106 ids, one Claude release table for prices, windows and cards that a newer release inherits by line, the default ladder names Claude lines so the next Opus lands with no edit, frozen prefix still byte-stable
	$(BUN) test $(TEST_IGNORES) desktop/claude_releases.test.ts desktop/model_pricing.test.ts desktop/renderer/model_families.test.ts desktop/startup_model.test.ts harness/prompt/prefix_compaction.test.ts harness/omp/provider_catalog.test.ts
	$(BUN) run harness/scripts/demo02_prefix_hash.ts

.PHONY: demo-P-OMP.1821
demo-P-OMP.1821: ## P-OMP.1821 (ADR-0608, issue #634): omp 18.18.6 to 18.21.0 - six packages pinned together, the prompt-audit counts skills from omp's own prompt source claims (estimateSkillsTokens is gone), R-07 at 97 ids after the sovereignty review, frozen prefix still byte-stable
	$(BUN) test $(TEST_IGNORES) harness/prompt/prefix_compaction.test.ts harness/omp/provider_catalog.test.ts harness/prompt/prompt_audit.test.ts
	$(BUN) run harness/scripts/demo02_prefix_hash.ts

.PHONY: demo-P-BOOTPERF.1
demo-P-BOOTPERF.1: ## P-BOOTPERF.1 (ADR-0527): the renderer's boot burst never blocks the engine's event loop - async sessions/usage/code-activity/compaction-policy/omp probe, cached workspace bar, self-healing Reconnect button (a dead engine keeps it)
	$(BUN) test $(TEST_IGNORES) desktop/omp_bin.test.ts desktop/renderer/turn_restore.test.ts desktop/sessions_index.test.ts desktop/sessions_ingest.test.ts harness/usage_ledger.test.ts harness/code_activity.test.ts
	$(BUN) run desktop/scripts/demo_p_perf_4.ts
	$(BUN) run harness/scripts/demo_pcode1.ts

.PHONY: demo-P-FLEET.FIT1
demo-P-FLEET.FIT1: ## P-FLEET.FIT1 (ADR-0528): fleet lanes autofit the dock in both directions at equal sizes (on by default, header toggle), refit on resize/spawn/close, a card-edge drag shares the rest equally, double-click resets
	$(BUN) test $(TEST_IGNORES) desktop/renderer/lane_layout.test.ts

.PHONY: demo-P-PUSH.PAR1
demo-P-PUSH.PAR1: ## P-PUSH.PAR1 (ADR-0529): staged-chip copy menu (right-click / long-press) + Push now runs the prompt in a parallel lane on its own git worktree (main-checkout mapping, unique <source>-push-<n> names, preamble, dequeue only on acceptance, text-guarded remove, no-repo steer fallback)
	$(BUN) test $(TEST_IGNORES) desktop/renderer/queue_model.test.ts desktop/renderer/ctxmenu.test.ts desktop/lane_worktree.test.ts desktop/fleet_lanes.test.ts

.PHONY: demo-P-PRIVAI.1
demo-P-PRIVAI.1: ## P-PRIVAI.1 (ADR-0530): the DGX Loader is now the Private AI Platform - the renderer bundle carries "Import from the Private AI Platform" and no "DGX Loader", while the /^dgx-loader\b/i enclave attestation regex and the dgx-avatar/dgx-cad/dgx-vision provider ids stay
	$(BUN) run desktop/scripts/demo_p_privai_1.ts
	$(BUN) test $(TEST_IGNORES) desktop/creator_probe.test.ts desktop/creator_mailbox.test.ts desktop/creator_registry.test.ts desktop/cui_policy.test.ts

.PHONY: demo-P-RUNTIME-PY.1
demo-P-RUNTIME-PY.1: ## P-RUNTIME-PY.1 (ADR-0548): the bundled CPython moves to python-build-standalone 20261026 (3.12.16, OpenSSL 3.5.9); fetch-runtimes runs it and refuses a tree that is not PY_VERSION or whose OpenSSL is below PY_OPENSSL_MIN
	$(BUN) test $(TEST_IGNORES) native/packaging/scripts/python_floor.test.ts
	cd desktop && $(BUN) run ../native/packaging/scripts/fetch-runtimes.ts

.PHONY: demo-P-RUNTIME-PY.2
demo-P-RUNTIME-PY.2: ## P-RUNTIME-PY.2 (ADR-0730): python-build-standalone 20261201 (3.12.16, OpenSSL 3.5.10); a 20261026 tree is refused by PY_OPENSSL_MIN 3.5.10
	$(BUN) test $(TEST_IGNORES) native/packaging/scripts/python_floor.test.ts
	cd desktop && $(BUN) run ../native/packaging/scripts/fetch-runtimes.ts

.PHONY: demo-P-AVATAR.4
demo-P-AVATAR.4: ## P-AVATAR.4 (ADR-0251): the LUCID Agent enter flow - fast-model preference order (Terra > Sonnet 5 > Flash, no pointless switch), one-gap-at-a-time readiness (provider > tts > stt), the one-time KG offer, exit model restoration
	$(BUN) run desktop/scripts/demo_p_avatar_4.ts

.PHONY: demo-P-AVATAR.5
demo-P-AVATAR.5: ## P-AVATAR.5 (ADR-0251): voice tool approval - keyword-strict grammar (sentences never match), danger class demands the literal word after a spoken repeat-back, widening grants unreachable by voice, deny always easy
	$(BUN) run desktop/scripts/demo_p_avatar_5.ts

.PHONY: demo-P-AVATAR.6
demo-P-AVATAR.6: ## P-AVATAR.6 (ADR-0251): the boot cinematic - real-signal stage lines, min-beat + hard-cap done gate (config-gated; voice/models never hold boot), ninja sprint choreography
	$(BUN) run desktop/scripts/demo_p_avatar_6.ts

.PHONY: demo-P-REMOTE.12
demo-P-REMOTE.12: ## P-REMOTE.12 (ADR-0251): PWA push-to-talk - fail-closed PromptAudio validator (shape/mime/size/base64, both ends), audio-only guest prompts, additive frame compatibility
	$(BUN) run desktop/scripts/demo_p_remote_12.ts

.PHONY: demo-P-REMOTE.13
demo-P-REMOTE.13: ## P-REMOTE.13 (ADR-0251): the invisible hourly reconnect - grace-window presentation (young flap = Live, real outage surfaces, terminal never masked); the 60-min cap + hourly re-verify stay
	$(BUN) run desktop/scripts/demo_p_remote_13.ts

.PHONY: demo-P-REMOTE.16
demo-P-REMOTE.16: ## P-REMOTE.16 (ADR-0431): the phone resumes with exactly what it missed - REAL gated relay + host + socket + guest + viewer + history. Fresh join gets rich seq turns (thinking, edit with code, ok/elapsed, +/-); the diff drilldown renders with hostile code escaped; on-device history round-trips, rejects another room, stores nothing under CUI; an unlock with since=2 receives only seq 3 + the in-flight seq 4 and merges without duplicates; a planned pre-cap rotation re-hellos, replays nothing, keeps the guest live; a short-absence probe is answered by the relay pong
	$(BUN) run harness/scripts/demo_premote16.ts
	$(BUN) test $(TEST_IGNORES) desktop/collab/turn_journal.test.ts desktop/collab/host.test.ts desktop/collab/guest.test.ts desktop/collab/pwa_view.test.ts desktop/collab/pwa_history.test.ts desktop/collab/relay_client.test.ts desktop/collab/relay_server.test.ts

.PHONY: demo-P-GOVCUI.1
demo-P-GOVCUI.1: ## P-GOVCUI.1: first-run Government/CUI step - asks once if the user is a Government/GovCon user handling CUI; a "yes" walks a novice into the CUI-safe posture (AskSage gov gateway in LOCKDOWN) with the CIV routing endpoint PREFILLED + step-by-step token instructions. Pure core: decideGovOnboarding (ask/skip/auto-enable, exactly once; org-forced routing auto-enables) + planGovSetup (with a key -> CIV persisted + lockdown ON; no key -> endpoint prefilled but lockdown NEVER flipped, since a keyless lockdown leaves no gov model and the backend fail-closes)
	$(BUN) run harness/scripts/demo_pgovcui1.ts

demo-P-NETDIAG.1: ## P-NETDIAG.1 (ADR-0090): in-app OAuth localhost-callback watcher - netstat/lsof parse, keeps loopback + all-interface listeners, flags a new callback-port listener as the bind-or-not evidence, read-only diagnostics (no gate verdict)
	$(BUN) run desktop/scripts/demo_p_netdiag_1.ts

demo-P-TOOLFAIL.1: ## P-TOOLFAIL.1 (ADR-0093): honest failed/rejected tool-call chip - distinguishes ran-and-errored (failed) from did-not-run (rejected/unavailable), surfaces omp's own message, never implies a security denial
	$(BUN) run desktop/scripts/demo_p_toolfail_1.ts

demo-P-EGRESS.2: ## P-EGRESS.2 (ADR-0094): a local-file browser open is labeled a local-file open (open-once/block, no host pin) not a website visit, http(s) egress unchanged, and the no-listener block is audited (folds in P-ENT.3)
	$(BUN) run desktop/scripts/demo_p_egress_2.ts

demo-P-LOC.3: ## P-LOC.3 (ADR-0095): the AI-authored code ledger is discoverable (command-palette entry) and never silently vanishes (always rendered when a session is active, with an explicit empty state)
	$(BUN) run desktop/scripts/demo_p_loc_3.ts

.PHONY: demo-P-LOC.4
demo-P-LOC.4: ## P-LOC.4 (ADR-0211): AI-authored lines reach the UI again - the gate holds agent_obs.duckdb read-write for the whole session, so the desktop's READ_ONLY aiLocSummary() lock-failed -> null -> "none yet" despite rows in the DB. Fix (mirrors turns/security/latency logs): the desktop appends every edit to a GUI-owned JSONL it can read live (same linediff count as the chat chip); the dashboard aggregates that lock-free. Proves count (write/edit/patch) + record (no-op on 0 lines) + read/aggregate roll-up + empty-null
	$(BUN) run desktop/scripts/demo_p_loc_4.ts

.PHONY: demo-P-LOC.5
demo-P-LOC.5: ## P-LOC.5 (ADR-0451): completion-only AI-LOC from real gated omp tools, canonical edit previews, actual diff counts
	$(BUN) run desktop/scripts/demo_p_loc_5.ts

demo-P-PREVIEW.1: ## P-PREVIEW.1 (ADR-0096): in-app browser preview - resolver renders local files the agent builds, gates remote (egress, P-PREVIEW.3), blocks the ambiguous; panel + screenshot-to-chat seam
	$(BUN) run desktop/scripts/demo_p_preview_1.ts

demo-P-PREVIEW.2: ## P-PREVIEW.2 (ADR-0096): auto-surface the agent's freshly-written app - a write/edit of a previewable file (.html/.svg) lights up the Preview panel; reads + non-page writes never do
	$(BUN) run desktop/scripts/demo_p_preview_2.ts

demo-P-PREVIEW.3: ## P-PREVIEW.3 (ADR-0096): hardened preview sandbox - opaque-origin <iframe> (scripts on, same-origin off), no escape tokens, all powerful features denied
	$(BUN) run desktop/scripts/demo_p_preview_3.ts

demo-P-PREVIEW.3b: ## P-PREVIEW.3b (ADR-0096): a remote URL previews only through the egress gate - loads iff egress-approved AND https, opaque-origin; else stays gated (agent requests via egress flow)
	$(BUN) run desktop/scripts/demo_p_preview_3b.ts

demo-P-PREVIEW.3a: ## P-PREVIEW.3a (ADR-0096): agent-invoked preview_open tool (read-tier, real TSchema) - registration never breaks omp, execute gates local .html/.svg, acp_backend drives the panel off the call title (live omp+Electron verifies invocation)
	$(BUN) run desktop/scripts/demo_p_preview_3a.ts

demo-P-ENT.4: ## P-ENT.4 (ADR-0069): every per-action gate denial is auditable + attributed - explicit "denied by you" vs "fail-closed (turn ended / no response)"; closes the silent fail-closed-timeout gap
	$(BUN) run desktop/scripts/demo_p_ent_4.ts

demo-P-GATE-DIAG.1: ## P-GATE-DIAG.1 (ADR-0066/0062): dev-mode diagnostics recording the interactive-check inputs + decision for every exec/egress permission request (Logs → Exec / egress gate decisions) — reveals WHY a tool was auto-denied with no prompt
	$(BUN) run desktop/scripts/demo_p_gate_diag_1.ts

demo-P-PREVIEW.4: ## P-PREVIEW.4 (ADR-0096): RENDER local files in Preview via served-content + iframe srcdoc (Chromium blocks file:// from an http origin, so iframe.src=file:// never rendered)
	$(BUN) run desktop/scripts/demo_p_preview_4.ts

demo-P-PREVIEW.4b: ## P-PREVIEW.4b (ADR-0096): serve the preview with its OWN per-frame CSP (iframe.src, not srcdoc) so the app's inline scripts RUN - a srcdoc frame inherits script-src 'self' and blocked them; connect-src 'none' still blocks egress
	$(BUN) run desktop/scripts/demo_p_preview_4b.ts

demo-P-PREVIEW.3a-shot: ## P-PREVIEW.3a-shot (ADR-0096): the agent SEES its own UI - renderer caches a preview PNG, the preview_screenshot tool fetches it as ImageContent (read-tier); every failure path degrades to text
	$(BUN) run desktop/scripts/demo_p_preview_3a_shot.ts

demo-P-PREVIEW.4c: ## P-PREVIEW.4c (ADR-0096): MULTI-FILE apps render by inlining their own relative css/js/img/fonts (link→style, script src→inline, img/url→data:) under the SAME frame CSP; remote/traversal refs refused
	$(BUN) run desktop/scripts/demo_p_preview_4c.ts

.PHONY: demo-P-CHAT.1
demo-P-CHAT.1: ## P-CHAT.1 (ADR-0104): inline expandable code preview for tool steps - writes syntax-highlighted (Monaco), edits as green/red line diffs; proves the pure diff logic
	$(BUN) run desktop/scripts/demo_p_chat_1.ts

.PHONY: demo-P-FS.1
demo-P-FS.1: ## P-FS.1 (ADR-0103): full-tree workspace folder browser - browse above home to the FS root / drives, with an optional managed workspaceRoots confinement
	$(BUN) run desktop/scripts/demo_p_fs_1.ts

.PHONY: demo-P-FS.2
demo-P-FS.2: ## P-FS.2 (ADR-0253/0254): the browser build opens the REAL OS folder dialog through the local backend (modern Explorer picker, marker-anchored parse, escaped/argv-passed titles, cancel never re-prompts) + the frozen data-integration steer (prefix v10) routes prompt-stuffed datasets to MCP / RAG / secure vendor connections
	$(BUN) test desktop/native_dialog.test.ts harness/prompt/assembler.test.ts

.PHONY: demo-P-NETWL.1
demo-P-NETWL.1: ## P-NETWL.1 (ADR-0106): curated network whitelist (domain wildcards + IP CIDR, internal/external, trust scopes) auto-allows egress under the managed ceiling; OS-encrypted credential vault fail-closes with no plaintext
	$(BUN) run desktop/scripts/demo_p_netwl_1.ts

.PHONY: demo-P-NETWL.3
demo-P-NETWL.3: ## P-NETWL.3 (ADR-0106): enforce project/loop trust scopes + per-loop call budget (first N auto-allow, then block), all under the managed ceiling
	$(BUN) run desktop/scripts/demo_p_netwl_3.ts

.PHONY: demo-P-KEYS.2
demo-P-KEYS.2: ## P-KEYS.2 (ADR-0107): credential rotation visibility (age/due/expiry, non-secret) + manual rotate-in-place (same ref, fail-closed)
	$(BUN) run desktop/scripts/demo_p_keys_2.ts

.PHONY: demo-P-PERF.2
demo-P-PERF.2: ## P-PERF.2 (ADR-0129): power/spec-aware perf tiers — battery→calm capped graph, low battery→viz paused (agent access untouched), poll backoff, user override
	$(BUN) run desktop/scripts/demo_p_perf_2.ts

.PHONY: demo-P-PERF.3
demo-P-PERF.3: ## P-PERF.3 (ADR-0130): KG layout continuity — re-open is a static paint (0 sim frames), refresh nestles newcomers, cold open exits on energy, positions never touch disk
	$(BUN) run desktop/scripts/demo_p_perf_3.ts

.PHONY: demo-P-SESS-ARCHIVE.1
demo-P-SESS-ARCHIVE.1: ## P-SESS-ARCHIVE.1 (ADR-0517): the session index survives restarts; archive / restore / auto-archive, never a live session
	$(BUN) run desktop/scripts/demo_p_sess_archive_1.ts

.PHONY: demo-P-HUB-PICK.1
demo-P-HUB-PICK.1: ## P-HUB-PICK.1 (ADR-0516): hub picker, a codebase name + color on every spoke, By repo grid, "spoke" in every agent note
	$(BUN) run desktop/scripts/demo_p_hub_pick_1.ts

.PHONY: demo-P-SESS-SEARCH.1
demo-P-SESS-SEARCH.1: ## P-SESS-SEARCH.1 (ADR-0515): sidebar session search by title + what was said, spokes hidden by default, carried notes never title a session
	$(BUN) run desktop/scripts/demo_p_sess_search_1.ts

.PHONY: demo-P-PERF.4
demo-P-PERF.4: ## P-PERF.4 (ADR-0131): incremental session index (warm polls parse nothing) + tail-first transcript pages + AC-only prefetch gate
	$(BUN) run desktop/scripts/demo_p_perf_4.ts

.PHONY: demo-P-SETTINGS.1
demo-P-SETTINGS.1: ## P-SETTINGS.1 (ADR-0439): settings are never silently wiped - atomic temp+fsync+rename save with a last-good .bak; a corrupt file is kept aside and restored from the backup, never read as an empty profile. Real processes: 25 hard kills of a saving writer, a concurrent reader never sees a torn file, the 2026-10-05 0-byte file keeps the Windows sandbox opt-out
	$(BUN) run desktop/scripts/demo_p_settings_1.ts
	$(BUN) test $(TEST_IGNORES) desktop/settings_store_atomic.test.ts

.PHONY: demo-P-PERF.5
demo-P-PERF.5: ## P-PERF.5 (ADR-0132): switch hygiene - optimistic model switch, debounced lastModel write-behind (read-your-writes), memoized settings load, memoized picker
	$(BUN) run desktop/scripts/demo_p_perf_5.ts

.PHONY: demo-P-NETWL.5
demo-P-NETWL.5: ## P-NETWL.5 (ADR-0108): egress posture — allow-all + web-search toggles; whitelist enforces only when allow-all is off; still prompts for public IPs / foreign TLDs; managed clamp
	$(BUN) run desktop/scripts/demo_p_netwl_5.ts

.PHONY: demo-P-POLICY.4
demo-P-POLICY.4: ## P-POLICY.4 (ADR-0843): one reading of network targets, host lists and store files; the proxy forwards only what was decided. Real-UI proof of the unreadable-list line in Settings (boots its own QA engine and headless Chromium, build the renderer first): node desktop/scripts/demo_p_policy_4.mjs
	$(BUN) test desktop/network_cases.test.ts desktop/network_store.test.ts harness/runs/egress_proxy_requests.test.ts
	node --check desktop/scripts/demo_p_policy_4.mjs

.PHONY: demo-P-AGENT.1
demo-P-AGENT.1: ## P-AGENT.1 (ADR-0133): Agent Spec — a valid v1 DAG round-trips through DuckDB (migration 0010); a cyclic/invalid spec is refused fail-closed and never persisted
	$(BUN) run harness/scripts/demo_p_agent_1.ts

.PHONY: demo-P-AGENT.3
demo-P-AGENT.3: ## P-AGENT.3 (ADR-0133): the compiler buildAgent(spec) -> AgentBundle (system prompt + generated omp allow-list extension + manifest); the emitted extension enforces the allow-list; invalid spec refused
	$(BUN) run harness/scripts/demo_p_agent_3.ts

.PHONY: demo-P-AGENT.5
demo-P-AGENT.5: ## P-AGENT.5 (ADR-0133): untrusted-spec quarantine gate vs the real scanner — imported/poisoned specs are quarantined + blocked from auto-running; only a clean local spec is trusted + runnable
	$(BUN) run harness/scripts/demo_p_agent_5.ts

.PHONY: demo-P-AGENT.6
demo-P-AGENT.6: ## P-AGENT.6 (ADR-0133): enterprise export — package a compiled agent portably for electron/web/cloud with a tamper-evident content digest; verifyExport catches modification
	$(BUN) run harness/scripts/demo_p_agent_6.ts

.PHONY: demo-P-AGENT.4-live
demo-P-AGENT.4-live: ## P-AGENT.4-live (ADR-0133): run a BUILT agent on a REAL Claude model (Haiku). NEEDS a model + network — NOT part of `make test`. Proves the agent runs + follows its compiled spec, AND its allow-list extension hard-blocks disallowed tools.
	$(BUN) run harness/scripts/demo_p_agent_4_live.ts
	$(BUN) run harness/scripts/demo_p_agent_4_live_enforce.ts

.PHONY: demo-P-AGENT.8.1
demo-P-AGENT.8.1: ## P-AGENT.8.1 (ADR-0134): secret guardrail — agents DECLARE credential names (SecretRef); a secret VALUE embedded in a spec is refused at compile + save (secrets belong in the vault)
	$(BUN) run harness/scripts/demo_p_agent_8_1.ts

.PHONY: demo-P-AGENTFW.1
demo-P-AGENTFW.1: ## P-AGENTFW.1 (ADR-0147): agent-firewall MCP \u2014 scans both directions vs a remote ACP agent (hermes/openclaw); quarantines poisoned replies, neutralizes delimiter breakout, blocks outbound hidden vectors, fails closed when the scanner dies
	$(BUN) run harness/scripts/demo_pagentfw1.ts

.PHONY: demo-P-FLEET.1
demo-P-FLEET.1: ## P-FLEET.1 (ADR-0268): async job handles through the agent-firewall - dispatch/job_status/cancel + bounded-wait prompt over ONE gated path; fan-out across connections, serialization within one, fail-closed per job, deadline cleanup, idempotent retries
	$(BUN) run harness/scripts/demo_pfleet1.ts

.PHONY: demo-P-FLEET.L1
demo-P-FLEET.L1: ## P-FLEET.L1 (guard evolved by P-FLEET.L2): local lanes - concurrent gated headless LUCID agents under the sustained-pressure guard (a burst is free, a held line is not), fail-closed approvals (needs-approval glow), cancel/stop hygiene, metadata-only fleet status for the master agent
	$(BUN) run harness/scripts/demo_pfleetl1.ts

.PHONY: creator-backend-plan
creator-backend-plan: ## Print the exact commands the Creator-backend setup would run against a remote GPU host, executing NOTHING (pass your host: make creator-backend-plan HOST=gpu-box USER=me). Then drop --dry-run to do it for real.
	$(BUN) run tools/creator-backend/setup-backend.ts --host $(or $(HOST),gpu-box) $(if $(USER_AT),--user $(USER_AT),) --dry-run

.PHONY: verify-creator-comfy
verify-creator-comfy: ## CREATOR-1/IMG verification: drives the REAL product code (probe -> capability attestation -> upload -> substitute -> submit -> poll -> read back -> store) against a ComfyUI-shaped fixture, so the whole path is provable with no ComfyUI, no GPU and no network. Point it at your own server with: bun run harness/scripts/verify_creator_comfy.ts --url http://host:8188 --workflow ./graph.json
	$(BUN) run harness/scripts/verify_creator_comfy.ts

.PHONY: demo-CREATOR-5
demo-CREATOR-5: ## CREATOR-5 (ADR-0289): the mixer - N takes played AT ONCE and summed to one file, where two layers are the EXACT arithmetic sum at every frame, the same graph renders byte-identical audio twice, and a track silenced by mute, by another track's solo, or by a muted bus contributes exactly nothing (byte-identical to the same graph with that track REMOVED, with the reason named). Clip x track x bus x master levels multiply to a predicted sample, fades and envelopes are half their level at their midpoints, equal-power pan holds total power at 1, and a hot mix REPORTS its true peak and every clipped sample instead of quietly normalizing: headroom is applied only when the caller asks and the exact gain comes back. A missing source and a rate mismatch are refused by name, an edited CREATOR-2 timeline lifts onto a mix track, and a saved mix is a NEW remix naming every input while its inputs keep every byte. A library holding nothing decodable claims NO format at all, which the pane's shape gate accepts as honest while refusing half a format, and the render answer is pinned key for key: every measurement present (clipped 0 included), the headroom factor only when it was asked for, and a refusal carrying its reason and nothing it never measured
	$(BUN) run harness/scripts/demo_creator5.ts

.PHONY: demo-CREATOR-3
demo-CREATOR-3: ## CREATOR-3 (ADR-0287): the video and 3D pipelines, end to end. A capability no LIVE probe attested is refused before one byte leaves the machine (and an expired probe attests nothing, so staleness refuses through the same gate); a governor refusal is a written-down `refused` job quoting the percent and the duration it held; a workflow with an unfilled placeholder is never submitted. An artifact's type comes from its own MAGIC BYTES, so a server claiming video/mp4 while sending PNG has its output refused by name and stores nothing. THE SCAN GATE IS FAIL-CLOSED: a dead scanner, a quarantining finding, or a malformed verdict each BLOCK the artifact before it touches the disk, and the job says which. Video and 3D outputs are read by output key and extension (an animated webp is a video, not a still), the /ws stream is telemetry that cannot hang, revive, or corrupt a render (a foreign prompt id, a truncated binary frame and a silent socket are all proven harmless), frame capture is reproducible or reports which of the two ways it lied, Blender runs as a fixed argv with no shell and quotes its own failing line, and a model manifest stays a claim until the probe agrees. Four sections run the REAL product code against a REAL server process over real HTTP and a real websocket
	$(BUN) run harness/scripts/demo_creator3.ts

.PHONY: demo-CREATOR-2
demo-CREATOR-2: ## CREATOR-2 (ADR-0286): the follow-along audio editor - alignment DERIVED from the take's own energy is labeled derived and capped below vendor confidence with the reason shown verbatim, a deleted word closes the timeline by exactly its span (and the render's byte length follows), a dragged span re-orders audio without creating or destroying a sample, and a re-rendered span changes ONLY the bytes inside it (the audio before and after comes back byte for byte), with undo re-rendering to the original file, a deterministic render, and a missing source refused BY NAME instead of substituted with silence
	$(BUN) run harness/scripts/demo_creator2.ts

.PHONY: demo-CREATOR-1
demo-CREATOR-1: ## CREATOR-1 (ADR-0292): capability PROBES (ComfyUI from its installed nodes, ElevenLabs from its documented model flags, a user-run service proves reachability and admits nothing more, a desktop app proves it is on disk) that turn registry `configured` into a truthful `ready` and EXPIRE, plus the durable job ledger - legal transitions only, the governor's measurement recorded per job, a refusal written down with its reason, and a cancel that is a request until the runner confirms
	$(BUN) run harness/scripts/demo_creator1.ts

.PHONY: demo-CREATOR-IMG
demo-CREATOR-IMG: ## CREATOR-IMG (ADR-0291): sprite sheets, animated GIFs, and memes encoded INSIDE LUCID (valid PNG chunks, an LZW stream that decodes back to its own indices, text that always fits), a model dropdown that is a live probe of the user's own ComfyUI install, a workflow with an unfilled placeholder REFUSED rather than guessed, and artifacts that carry the prompt/model/sha256 that produced them
	$(BUN) run harness/scripts/demo_creator_img.ts

.PHONY: demo-CREATOR-0
demo-CREATOR-0: ## CREATOR-0 (ADR-0279..0284, ADR-0304): the Creator flavor - a second LUCID on its own identity/port/data root, Creator Mode gated to that build with AGENT security semantics, an honest integration registry (Suno generation is bring-your-own-endpoint, ElevenLabs Studio editing is vendor-app-only), evidence-based CPU/GPU admission where unknown is never idle, a local track library (listen/review/remix/re-prompt) that needs no provider API, and a release channel that cannot be crossed with Agent's in either direction (Creator updates from its own fixed-URL feed, and no Creator release can move the repo pointer Agent's installed base resolves through)
	$(BUN) run harness/scripts/demo_creator0.ts

.PHONY: demo-P-FLEET.L2
demo-P-FLEET.L2: ## P-FLEET.L2 (ADR-0273): UNLIMITED lanes gated only by SUSTAINED pressure (90% held 30s - a burst never refuses, a blind sample never counts as load, no evidence fails open), lanes spawned from real GitHub/GitLab/Azure DevOps remotes via the OS folder dialog, per-HOST credentials in the OS-encrypted vault (scoped ref -> env round-trip, never offered cross-host, rides an Authorization header not the URL, redacted from errors), and the minimized status-bar snapshot (one colored dot + count per lane state, needs-approval first)
	$(BUN) run harness/scripts/demo_pfleetl2.ts

.PHONY: demo-P-FLEET.L3
demo-P-FLEET.L3: ## P-FLEET.L3 (ADR-0274): lane FIDELITY - a write/edit tool call's authored code crosses the lane wire as a structured payload (P-CHAT.1 rawInput contract, path resolved against the LANE's cwd) so cards render real diff chips; pasted images ride as ACP image blocks exactly like the master chat (replay memory keeps the COUNT, never the base64); and staged prompts wait in a capped manager-owned FIFO per lane (reorder/remove, drained in order when idle, refused loudly at 8, never crossed into a busy lane)
	$(BUN) run harness/scripts/demo_pfleetl3.ts

.PHONY: demo-P-FLEET.STAGE1
demo-P-FLEET.STAGE1: ## P-FLEET.STAGE1 (ADR-0609): a lane prompt stages ONCE under load - a stage id the engine dedups (a retry or a second press stages nothing new, even after the item drained), a prompt that meets a busy lane is staged instead of refused, and re-pressing the same draft reuses its id while any change mints a new one
	$(BUN) test $(TEST_IGNORES) desktop/fleet_lanes.test.ts desktop/renderer/queue_model.test.ts

.PHONY: demo-P-FLEET.AUTO1
demo-P-FLEET.AUTO1: ## P-FLEET.AUTO1 (ADR-0610): Fleet full auto-mode no longer stops for a pipe into an interpreter that has its own program (`| python -c`, `-m`, `-e`, a script file); a bare interpreter, `-`, `-s`, an option value read as a script, and code that evals its input or is built at run time stay catastrophic
	$(BUN) test $(TEST_IGNORES) desktop/exec_policy.test.ts

.PHONY: demo-P-FLEET.AUTO2
demo-P-FLEET.AUTO2: ## P-FLEET.AUTO2 (ADR-0611): Fleet full auto-mode answers every ask, catastrophic commands included, except a program the org's managed policy denies; a session grant still stops at the #612 floor, and turning auto on answers an open catastrophic ask
	$(BUN) test $(TEST_IGNORES) desktop/exec_policy.test.ts desktop/fleet_lanes.test.ts

.PHONY: demo-P-FLEET.L4
demo-P-FLEET.L4: ## P-FLEET.L4 (ADR-0274): lanes that SURVIVE - no lane turn clock (a mid-turn child crash lands error in milliseconds, event-driven, never a 600s deadline), error is a recoverable state (Retry re-sends the last prompt, Respawn revives IN PLACE on the same lane id with the transcript carried - capability-gated session/load when the agent offers it, delimited-transcript preamble otherwise), fail-closed survives recovery (an ask open at death dies as a DENY and the revived lane RE-ASKS a human), and a user-stopped lane is refused by prompt but revived by explicit respawn with memory intact
	$(BUN) run harness/scripts/demo_pfleetl4.ts

.PHONY: demo-P-FLEET.L5
demo-P-FLEET.L5: ## P-FLEET.L5 (ADR-0274): histories + the reviewable TIMELINE - every lane spawn/recovery NAMES its omp session in a durable JSONL ledger (~/.omp/lucid-fleet-lanes.jsonl), so the .jsonl histories omp already persists become attributable; one timeline surface merges master chats + lane sessions + kg-ingest throwaways across EVERY workspace, newest first, lanes labeled with their names (latest ledger record wins); a stopped lane's transcript still opens (review is an index over existing files, never a second recording); torn ledger lines skip and a missing ledger degrades labels, never the surface
	$(BUN) run harness/scripts/demo_pfleetl5.ts

.PHONY: demo-P-AOS.1
demo-P-AOS.1: ## P-AOS.1 (ADR-0452): one standing fleet goal (AOS-1) with a mandatory budget, a heartbeat any observer reads as alive / late / dead, stalled spokes reaped, spend since the start blocking at the cap, human-verified criteria achieving the goal, durable across restarts.
	$(BUN) run harness/scripts/demo_paos1.ts
	$(BUN) test $(TEST_IGNORES) desktop/aos.test.ts desktop/fleet_goal.test.ts

.PHONY: demo-P-AOS.2
demo-P-AOS.2: ## P-AOS.2 (ADR-0453): tasks under the fleet goal - a deliverable and a check required, the heartbeat dispatches one task per spoke in dependency order, command checks verified in a separate fail-closed turn, retries with the reason up to the limit, human review completes a task, restart never strands one mid-turn.
	$(BUN) run harness/scripts/demo_paos2.ts
	$(BUN) test $(TEST_IGNORES) desktop/aos.test.ts desktop/fleet_goal.test.ts

.PHONY: demo-P-KGBIO.1
demo-P-KGBIO.1: ## P-KGBIO.1 (ADR-0454): unlock the knowledge graph with Windows Hello (face, fingerprint, PIN) or Touch ID / Apple Watch as Lucid Vault Protector Spec v1 entries (the Hub's protectors.json format, pinned by a Hub-written fixture) - an existing store migrates with zero re-encryption, the passphrase is needed to turn it on and still opens the store, one OS check releases the key to the engine, an unknown protector-file version fails closed. LUCID_DEMO_REAL_HELLO=1 on Windows uses the real Hello prompt; LUCID_DEMO_REAL_SEP=1 on a Mac (after `cd desktop && bun run compile-sep`) uses real Touch ID.
	$(BUN) run desktop/scripts/demo_p_kgbio_1.ts
	$(BUN) test $(TEST_IGNORES) harness/personal/protectors.test.ts desktop/kg_device_unlock.test.ts

.PHONY: demo-P-KGPASS.1
demo-P-KGPASS.1: ## P-KGPASS.1 (ADR-0455): change the knowledge graph passphrase (main and CUI) - a re-wrap of the same data key under a fresh salt, refused while locked or with a wrong current passphrase, the old passphrase revoked, the graph intact, Windows Hello / Touch ID unlock carried over, CUI keeps its own passphrase.
	$(BUN) run desktop/scripts/demo_p_kgpass_1.ts
	$(BUN) test $(TEST_IGNORES) harness/personal/personal.test.ts desktop/kg_device_unlock.test.ts

.PHONY: demo-P-STEPTEXT.1
demo-P-STEPTEXT.1: ## P-STEPTEXT.1: narration resumed after a tool call starts a new paragraph (master + lanes, stream and saved answer), the answer's tool chips interleave between the steps again, and a subagent row names a looping model ("model output degenerated") instead of painting "!!!!", with a scout's structured yield shown as its final step.
	$(BUN) run harness/scripts/demo_psteptext1.ts

.PHONY: demo-P-FLEET.L7
demo-P-FLEET.L7: ## P-FLEET.L7: lane tool-call FIDELITY + a transcript that survives its own stream - a code-less call (bash/read/search) now carries the bounded, code-stripped rawInput so "the command used" is drillable (before L7 the chevron had literally nothing to open), an edit still carries `code` and never a duplicate `input`, hasBody and laneChipBody agree BY CONSTRUCTION so a dead chevron is impossible, a lane chip DELEGATES kind/detail/diffstat to the same answer_chips.toolChip the master composer uses (the two surfaces cannot disagree), ids are monotone and never reused (the precondition for patching DOM instead of the innerHTML-per-token rebuild that destroyed mid-stream text selection and slammed every open tool call shut), an oversized command or diff is clipped AND SAYS SO, and the lane forwards omp's MEASURED context/window/cost while inventing no output figure
	$(BUN) run harness/scripts/demo_pfleetl7.ts

.PHONY: demo-P-FLEET.L8
demo-P-FLEET.L8: ## P-FLEET.L8: promote a fleet lane into the MAIN composer and pull it back - promotion is an ATTACH, not a handoff (the lane's omp child, ACP session id, cwd, and model are byte-identical before and after), which is the only design that works MID-TURN and makes demote instant; a `working` lane promotes with NO refusal because switching on the fly is the ask, while stopped/error refuse naming respawn and an UNKNOWN status refuses fail-closed; exactly one lane may hold the composer (a second promote releases the first); promote and demote each write a durable ledger line naming the lane, folder, MODEL AT THAT MOMENT, and turns carried, so a stretch driven from the main chat is never indistinguishable from lane work; and the composer is seeded from the lane's transcript with tool bookkeeping folded to one note and the prose byte-preserved
	$(BUN) run harness/scripts/demo_pfleetl8.ts

.PHONY: demo-P-FLEET.L10
demo-P-FLEET.L10: demo-P-FLEET.L8 ## P-FLEET.L10 (runs with P-FLEET.L8): DISMISS a lane so its card leaves the grid. `stop` only PARKED a lane (transcript readable, respawnable in place) and nothing removed it from the map, so a finished lane held a grid column until the whole app restarted. The close button is now a two-step gesture: stop, then dismiss, because one click must never be able to destroy work in flight - a mid-turn dismissal is REFUSED with the fix named. Dismissing a PROMOTED lane releases the composer first, or the main composer strands on a lane id that no longer resolves and every later prompt fails with "unknown lane". Dismissal is idempotent, drops the in-memory transcript, and the lane's durable ledger line SURVIVES, so a dismissed lane is still labeled and openable on the timeline (P-FLEET.L5: review is an index over files omp already persists, never a second recording)

.PHONY: demo-P-HEALTH.1
demo-P-HEALTH.1: ## P-HEALTH.1: the harness watches its OWN sessions so a stalled long run never needs the whole app restarted - the ok/quiet/probe/recover ladder with inclusive thresholds, an idle session always ok, and the LOAD-BEARING refusal: an OPEN TOOL CALL caps the verdict at `quiet` at 3min, 7min, 30min, and 10 HOURS (ADR-0263 deleted the wall-clock cutoff because it killed exactly the turns worth running, and nothing here reintroduces one), with only a DEAD child overriding because that is evidence rather than a guess; bounded attempts mean no nag loop and no respawn loop (past the budget it SAYS it stopped trying), any real activity restores the budget, an unreadable clock authorizes nothing (NaN/Infinity/negative all yield ok even with a dead child), the probe is an operator note that asks for status AND says to continue so it can never read as a stop order, and LIVE a real lane keeps its id/turns/transcript while a lane the USER stopped is never auto-revived
	$(BUN) run harness/scripts/demo_phealth1.ts

.PHONY: demo-P-HEALTH.2
demo-P-HEALTH.2: demo-P-HEALTH.1 ## P-HEALTH.2 (runs with P-HEALTH.1): a recovered session now RESUMES THE RUN the recovery interrupted. P-HEALTH.1's `recover` reloads the same session id so the conversation survives, but dropping the omp child rejects the in-flight session/prompt, so the turn printed "[agent unavailable]" and settled: the session was healthy again and the WORK was gone, with nothing telling the user which, so they still had to notice the stall and re-ask. The run is now re-sent on the recovered session with a short operator note (do NOT start over, re-read and verify any file you were part-way through writing) and the user is told plainly that the stalled session is restarting and picking up where it left off. The refusals are the design: a user STOP is never resumed (Stop means stop), one mark authorizes exactly ONE resume so a repeat failure cannot reuse it, a session that failed to reload is never resumed rather than talking to a phantom, and the budget is per RUN and NOT refilled by activity - so wedge/resume/wedge/resume/wedge STOPS and says the work so far is saved, even though that same activity deliberately refills the health episode's own probe/recover budget.
	$(BUN) run harness/scripts/demo_phealth2.ts

.PHONY: demo-P-HEALTH.3
demo-P-HEALTH.3: demo-P-HEALTH.2 ## P-HEALTH.3: a model writing a large tool call is not a stall. omp's ACP mapper drops toolcall_start/toolcall_delta, so a long write reached the desktop as minutes of silence with no tool call open and the watchdog probed ("Status?") and then canceled and respawned a healthy session (incident 20260930T022224Z-mlnj). harness/omp/stream_beat_extension.ts posts a throttled beat carrying the omp session id while arguments stream; the engine credits it only to the master turn or busy lane with that id (no id, no beat). A successful self-heal no longer leaves chat chips; only a run that did not continue on its own (needsUser) does.
	$(BUN) test $(TEST_IGNORES) harness/omp/stream_beat_extension.test.ts desktop/health_watch.test.ts

.PHONY: demo-P-TOKENS.1
demo-P-TOKENS.1: ## P-TOKENS.1 / P-FLEET.L9: the token-spend accounting behind the fleet card's context-fill chip (the composer popover it was first built for was removed at the user's request, ADR-0315; the module stays because each lane card folds its own usage and reads meterBadge for the value and the escalation thresholds) - the central assertion is NEGATIVE: omp reports only context fill, window, and cost, so a metric that never arrived reads "not reported", never a plausible $0.00 or 0 tokens a user would budget against. A REPORTED zero renders $0.00 and stays measured because a reported zero is a fact while an unreported one is an invention; every output row is unmeasured with a hint containing "estimate"; per-call context delta is ATTRIBUTION that says so when unbracketed rather than showing 0; 70 calls keep the newest 60 and no reducer mutates its input. Plus the geometry: dragging a card's BOTTOM edge DOWN grows it (the grip follows the cursor, cards top-anchored so the row holds still), the dock's north edge keeps its BOTTOM edge pinned even once height pins at the minimum, 7 corrupt saved layouts degrade to empty without throwing, and resizeShape composes with share_dock's viewport clamp
	$(BUN) run harness/scripts/demo_ptokens1.ts

.PHONY: demo-P-MCP-GATE.1
demo-P-MCP-GATE.1: ## P-MCP-GATE.1 (ADR-0148): in-process MCP tool_result gate — poisoned MCP result withheld, clean result delimited+labeled untrusted, LOCAL tool results untouched (source-scoped), fail-closed
	$(BUN) run harness/scripts/demo_pmcpgate1.ts

.PHONY: demo-P-CTX.2a
demo-P-CTX.2a: ## P-CTX.2a (ADR-0578): a tool result omp spilled to an artifact - real omp sessions and the real scanner: a 2 MB MCP result with a payload in the elided middle is withheld and its artifact purged; a clean one is shown as omp's bounded view in the untrusted envelope, recorded in the provenance ledger with hash and trust label, and fenced when a page is read back; omp's 4 KB spill threshold bounds it under 4.5 KB; a local spill is untouched; a dead scanner withholds (fail-closed)
	$(BUN) run harness/scripts/demo_pctx2a.ts

.PHONY: demo-P-CTX.2b
demo-P-CTX.2b: ## P-CTX.2b (ADR-0579): omp's tool-result window sized to the chat model - the spawn overlay is written, loaded through omp's own config loader with acp_config.yml, and real omp sessions show an 8K local model under 2 KB and a 32K model under 8 KB of a 2 MB result, large and cloud models keep omp's 50 KB default, the user's override wins, the desktop's stored and shown report matches the real result, and the ADR-0578 gate still withholds a poisoned MCP result under a 2 KB window
	$(BUN) run desktop/scripts/demo_p_ctx_2b.ts

.PHONY: demo-P-MODEL.11
demo-P-MODEL.11: ## P-MODEL.11 (ADR-0602): subagent per-call model choice as a LUCID setting - the spawn overlay is written and loaded through omp's own config loader with acp_config.yml; omp's real perCallModelEnabled refuses without it (a project config.yml saying on does not count), accepts On and Only in eval agents, and stays off under AskSage lockdown and every managed model restriction even when the global config.yml says on
	$(BUN) run desktop/scripts/demo_p_model_11.ts

.PHONY: demo-P-CAP.1a
demo-P-CAP.1a: ## P-CAP.1a (ADR-0589): find, lookup, count and slice over a stored tool result - real omp sessions with the real scanner, gate and tool extension: a 512,000 character MCP result whose bounded view holds none of eight keyed values, all eight returned by one artifact_lookup call with their line numbers in under 2,000 characters inside the untrusted envelope; count, find and slice on the same artifact; a record with a hidden payload refused; a local tool's artifact answered unfenced; an unknown handle an error
	$(BUN) run harness/scripts/demo_pcap1a.ts

.PHONY: demo-P-CAP.1b
demo-P-CAP.1b: ## P-CAP.1b (ADR-0590): state tracking, and a derived fact never trusted more than its sources - real omp sessions with the real scanner, gate and tools, and a real DuckDB: artifact_track returning the final state of three variables from 6,000 ordered events in one fenced call; a clean session's memory write reaching the engine labeled untrusted; a session shown a suspicious tool result refused a memory write before any request, both when it read the content and when it derived an answer through the artifact tools; and the promotion gate blocking a fact with one suspicious, quarantined or unknown source among several, with review per source
	$(BUN) run harness/scripts/demo_pcap1b.ts

.PHONY: demo-P-SCANLIVE.3
demo-P-UPDATE.2: ## P-UPDATE.2 (ADR-0742, issue #753): nothing the app writes lives in the install folder - packaged gate DB resolves under LUCID_DATA_ROOT, legacy DB moved by rename (target wins, failed move fails closed), simulated packaged install folder hashed byte-identical after one gated tool call, fail-closed gate test still green
	$(BUN) test ./harness/memory/obs_path.test.ts ./harness/memory/obs_path_fix.test.ts ./harness/omp/install_folder_untouched.test.ts ./harness/security/gate.failclosed.test.ts

demo-P-SCANLIVE.3: ## P-SCANLIVE.3 (ADR-0605, issue #632): one scanner sidecar per omp process - a stand-in sidecar records every spawn: the MCP gate's factory run 8 times starts one; 3 session imports and 3 subagent rebinds of both extensions through omp's own loader start one; a re-evaluated module graph finds the same client and its scan errors still match instanceof; with the shared sidecar dead every binding withholds its MCP result (fail-closed), the exit reaches stderr and one respawn serves them all
	$(BUN) test ./harness/omp/shared_scanner.test.ts

.PHONY: demo-P-BENCH.2a
demo-P-BENCH.2a: ## P-BENCH.2a (ADR-0591): the long-context dev set - 24 generated tasks (needle, count, track, rank at 8,000, 64,000 and 512,000 characters) matching a checked-in manifest, scored through real omp sessions with the real scanner: a reader that answers only from what it is shown is right at 8,000 characters and wrong beyond, a user of the artifact tools is right at every length, the same run works behind an OpenAI-compatible endpoint (a loopback stand-in), and a model with an 8K window needs the tools even at 8,000 characters
	$(BUN) run harness/scripts/demo_pbench2a.ts

.PHONY: bench-devset
bench-devset: ## P-BENCH.2a (ADR-0591): score a local model on the long-context dev set. Usage: make bench-devset ARGS="--base-url http://localhost:11434/v1 --model <id> --context <tokens> [--label <name>] [--lengths 8000,64000] [--mode both] [--out results.json]"
	$(BUN) run desktop/scripts/bench_devset.ts $(ARGS)

.PHONY: demo-P-PARITY.BENCH1
demo-P-PARITY.BENCH1: ## P-PARITY.BENCH1: one-iteration smoke of the parity bench against the real Electron release build (PARITY_APP_CMD overrides desktop/release/linux-unpacked/lucidagentide-desktop; ports 7958/9358): exits 0 and the result JSON has every required metric, host fields, a verified 1440x900 window, and nothing left running. Not part of make test.
	$(BUN) run desktop/scripts/demo_parity_bench_1.mjs

.PHONY: bench-parity
bench-parity: ## Parity bench (Electron now, Rust later, same command). Usage: make bench-parity ARGS="--app-cmd <binary> --driver electron|none --label <name> --install-dir <dir> [--runs 10] [--out result.json]"
	$(BUN) run desktop/scripts/bench_parity.mjs $(ARGS)

.PHONY: demo-P-MINI.1
demo-P-MINI.1: ## P-MINI.1 (ADR-0580): mini Lucid visits and sits down to type - the seated typing scene (hands alternating, lit keys), his seat on the prompt bar top and never over the prompt, the Developer's first new session of a launch always visited, another role visited at most three times a day and never within thirty minutes, and the Off / Sometimes / Always preference with the LUCID Agent role keeping him
	$(BUN) run desktop/scripts/demo_p_mini_1.ts

.PHONY: demo-P-ASKLUCID.1
demo-P-ASKLUCID.1: ## P-ASKLUCID.1 (ADR-0581): the Ask Lucid fly-out, read-only - the real service with the real scanner and a stand-in model that records its prompt: the fleet lanes, the Fleet Orbit and the knowledge graph each arrive inside the untrusted envelope with the question outside it; a lane name with a hidden payload gets the fleet view quarantined and kept from the model; a name that tries to close the envelope stays inside it; a dead scanner withholds every view (fail-closed); CUI lockdown with no allowed model is refused and audited; a provider error line is an error, not an answer; and the dock's placement, snapping and zoom-corrected reserve
	$(BUN) run desktop/scripts/demo_p_asklucid_1.ts

.PHONY: demo-P-ASKLUCID.EDGE2
demo-P-ASKLUCID.EDGE2: ## P-ASKLUCID.EDGE2 (#891): a dialog opens beside a docked Ask Lucid, so he covers none of its buttons. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7845): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7845/ node desktop/scripts/demo_p_asklucid_edge_2.mjs
	node --check desktop/scripts/demo_p_asklucid_edge_2.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_asklucid_edge_2.mjs; else echo "demo-P-ASKLUCID.EDGE2: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-ASKLUCID.EDGE1
demo-P-ASKLUCID.EDGE1: ## P-ASKLUCID.EDGE1 (ADR-0807): Ask Lucid docked right flies out beside the right rail only while the rail is really there; with Knowledge open (it hides the rail) or the Fleet Orbit, Visualize or the Knowledge World over it, he takes the window's edge and the view shrinks beside him, so no header control (Flat / Orbit, the views menu, Grid, Close) sits under him. The Fleet Orbit header wraps. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_asklucid_edge_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/ask_lucid.test.ts tools/ux_pr_gate.test.ts
	node --check desktop/scripts/demo_p_asklucid_edge_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_asklucid_edge_1.mjs; else echo "demo-P-ASKLUCID.EDGE1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-FLEET.BANNER1
demo-P-FLEET.BANNER1: ## P-FLEET.BANNER1 (ADR-0823): the On agent banner (the composer drives a fleet agent) floats in the chat column (bounded to it, long name ellipsized, below a wrapped CUI notice), so a side panel beside the chat (Knowledge) is never under it, and docks into the Fleet Orbit, Visualize and Knowledge World headers, which wrap around it, so no header button sits under it; its Switch menu and repo card close when it moves. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811, then seed_fleet.mjs --lanes 3 --no-main): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_spoke_banner_dock_1.mjs
	node --check desktop/scripts/demo_p_spoke_banner_dock_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_spoke_banner_dock_1.mjs; else echo "demo-P-FLEET.BANNER1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-ASKLUCID.2
demo-P-ASKLUCID.2: ## P-ASKLUCID.2 (ADR-0582): Lucid proposes, the user confirms - the real service with the real scanner: a valid proposal becomes an action with a risk label and the block leaves the reply; the card's rows are exactly what Confirm sends; an unknown kind, a lane Lucid was not shown and unnamed fields are dropped; a proposed prompt with a hidden payload is dropped by the scanner; a model talked into forty lanes yields three cards; a dead scanner offers none (fail-closed); and the route, service and validator hold no call that runs an action
	$(BUN) run desktop/scripts/demo_p_asklucid_2.ts

.PHONY: demo-P-MINI.2
demo-P-MINI.2: ## P-MINI.2 (ADR-0583): Lucid may suggest things - a live holiday theme offered once per occasion with Wear it / Not now / Don't ask again, the pinned theme coming off the day after the holiday ends unless the user picked another by hand, what is new shown newest first and once per feature, at most one suggestion per launch and none during a turn, over a modal or before the first-run tour, and one setting that silences both
	$(BUN) run desktop/scripts/demo_p_mini_2.ts

.PHONY: demo-P-MINI.3
demo-P-MINI.3: ## P-MINI.3 (ADR-0596): a smaller, calmer Lucid who wears the theme - off on the prompt bar until turned on (the LUCID Agent role keeps him), a right-click turn-off that beats every role with a way back, Small (mini Lucid's size) by default and Large (classic) kept, the Settings card's rows, and a color theme recoloring him while the Lucid themes keep the brand green
	$(BUN) run desktop/scripts/demo_p_mini_3.ts

.PHONY: demo-P-ATTACH.1
demo-P-ATTACH.1: ## P-ATTACH.1 (ADR-0598): files on the prompt bars - the real scanner and a throwaway root: Markdown, CSV, code, an unknown text type and a Word file copied and read; a program, an archive, binary data and hidden Unicode kept out (the blocked copy deleted); a dead scanner blocks (fail-closed); each file fenced as untrusted in the prompt block with its managed copy named; forged ids resolve to nothing; copies swept after seven days
	$(BUN) run desktop/scripts/demo_p_attach_1.ts

.PHONY: demo-P-ASKLUCID.3
demo-P-ASKLUCID.3: ## P-ASKLUCID.3 (ADR-0584): Ask Lucid sees the screen and opens above every popup - the real service with the real scanner: the screen as the first view with the top surface marked and fenced, the Preview panel's page included, a key on screen redacted in the renderer and again on the engine, a screen with a hidden payload withheld while the other views arrive, a dead scanner withholding it (fail-closed), a collector that reads no field value, and the dock above modals, the Fleet grid and the Orbit map
	$(BUN) run desktop/scripts/demo_p_asklucid_3.ts

.PHONY: demo-P-ASKLUCID.4
demo-P-ASKLUCID.4: ## P-ASKLUCID.4 (ADR-0585): a briefing across lane conversations, sessions and the orbit - the real service with the real scanner: Brief me shows what each lane was last asked and last answered (most urgent lane first, tools counted and not listed) and the recent sessions with their last exchange, each as its own fenced view; an ordinary question gets the short size; a lane conversation with a hidden payload is withheld alone; one that forges the delimiter stays inside the envelope; a dead scanner withholds both (fail-closed); and the route only reads
	$(BUN) run desktop/scripts/demo_p_asklucid_4.ts

.PHONY: demo-P-ASKLUCID.5
demo-P-ASKLUCID.5: ## P-ASKLUCID.5 (ADR-0586): suggestions that follow the work - seeded from what is going on with what needs the user first; a miss sets the passed-over set aside and makes Lucid follow the screen (every open surface, the one visited most); three misses in a row bring up a feature; use and taste move the weights inside their bounds; a typed question is not a miss; and follow-up questions from a reply are validated, capped at three and scanned by the real scanner
	$(BUN) run desktop/scripts/demo_p_asklucid_5.ts

.PHONY: demo-P-ASKLUCID.6
demo-P-ASKLUCID.6: ## P-ASKLUCID.6 (ADR-0587): features not yet used, and settings Lucid may propose changing - the real service with the real scanner: which features count as used from what exists and which panels have been open; an empty suggestion row filled with features; the unused features and current settings shown to Lucid from closed lists; a set_setting proposal as a card with the setting, the value and its risk; approvals, the sandbox, lockdown, provider keys and MCP servers refused; five proposed changes cut to three and a poisoned one dropped; and a confirm handler that checks theme ids and names nothing on the security path
	$(BUN) run desktop/scripts/demo_p_asklucid_6.ts

.PHONY: demo-P-ASKLUCID.7
demo-P-ASKLUCID.7: ## P-ASKLUCID.7 (ADR-0588): a picture of the screen for models that can read one - the real service with the real scanner: the picture beside the scanned screen text with a harness note outside any envelope; no picture when the screen text is withheld, when the scanner is dead, or when the screen shows a key; a model that cannot read pictures asked again with text alone and remembered; a failing provider not mistaken for one; only a real JPEG or PNG of a sane size accepted; masks that always cover their field; and a renderer that paints over typed fields and the panel from two measurements
	$(BUN) run desktop/scripts/demo_p_asklucid_7.ts

.PHONY: demo-P-LOCAL.1
demo-P-LOCAL.1: ## P-LOCAL.1 (ADR-0135): Local Providers — declare a self-hosted / custom OpenAI-compatible LLM (Ollama, llama.cpp, vLLM, DGX-over-VPN); validate fail-closed, emit the omp --config overlay (secret from the vault, skipped if absent), persist WITHOUT the secret
	$(BUN) run desktop/scripts/demo_p_local_1.ts

.PHONY: demo-P-VISION.1
demo-P-VISION.1: ## P-VISION.1 (ADR-0136): paste/drop a screenshot into the prompt bar — validate fail-closed (image-only, size/count caps), emit an omp image content block (base64, prefix stripped), and render a thumbnail strip that never interpolates the data URL (XSS-safe)
	$(BUN) run desktop/scripts/demo_p_vision_1.ts

.PHONY: demo-P-PROV.1
demo-P-PROV.1: ## P-PROV.1 (ADR-0210): first-party enterprise providers - exposes omp-native Azure OpenAI (key + AZURE_OPENAI_* config), GitHub Copilot OAuth (device-flow broker; the Business/Enterprise "easy button" + a GHE-domain prompt), and Google Vertex AI = Gemini Enterprise (GOOGLE_CLOUD_API_KEY or ADC: project+location+credentials), and adds GOOGLE_CLOUD_PROJECT to the Gemini card - the missing env without which omp aborts Workspace/Enterprise Gemini OAuth. Extra fields ride the same setKey->env->omp seam as the primary key (no new storage); proves the descriptors + secret-masked/non-secret-echoed field reporting
	$(BUN) run desktop/scripts/demo_p_prov_1.ts

.PHONY: demo-P-IMG.1
demo-P-IMG.1: ## P-IMG.1 (ADR-0208): generated/tool images inside the chat reply - lifts image content blocks OUT of an (UNTRUSTED) tool result through the strict image-data-URL gate (ACP-wrapped AND bare omp blocks; SVG/non-base64/oversized dropped fail-closed, count capped), renders them inline via the safe img.src-property idiom with a Download (safe filename, no traversal) and a "Send to preview" that builds a self-contained, CSP-safe wrapper (data: URI, no <script>) so the markup canvas + Screenshot->chat let the user iterate. Pure core verified here; the app.ts render + preview route are typechecked
	$(BUN) run desktop/scripts/demo_p_img_1.ts

.PHONY: demo-P-NVIM.1
demo-P-NVIM.1: ## P-NVIM.1 (ADR-0150): Neovim + terminal integration — `lucid tui` is the gated command minus `acp` (gate first, policy, passthru last), fail-closes (dead scanner ⇒ no spawn), and the Neovim plugin's pure helpers pass headless nvim
	$(BUN) run harness/scripts/demo_pnvim1.ts

.PHONY: demo-P-NVIM.6
demo-P-NVIM.6: ## P-NVIM.6: the `lucid kb` knowledge-graph viewer behind :LucidKb — seeds a temp KG, then proves kbList/kbPages/kbShow/kbSearch + runKb (list|pages|show|search, --json vs text, exit codes) read the shared ~/.omp registry; the neovim pure helpers ride the headless spec (demo-P-NVIM.1)
	$(BUN) run harness/scripts/demo_pnvim6.ts

.PHONY: demo-P-THEME.1
demo-P-THEME.1: ## P-THEME.1 (ADR-0160): the LUCID skin for gated terminals — themes/lucid.json resolves, session_start provisions (idempotent) + setTheme("lucid"), fail-OPEN cosmetics never weaken fail-CLOSED, and the theme -e rides behind the gate -e
	$(BUN) run harness/scripts/demo_ptheme1.ts

.PHONY: pwa-build
pwa-build: ## P-REMOTE.3 (ADR-0226/0227): bundle the phone guest PWA (tools/remote-pwa) into a static site under dist/
	$(BUN) run tools/remote-pwa/build.ts

.PHONY: demo-P-BRAND.1
demo-P-BRAND.1: ## P-BRAND.1 (issue #314): the LUCID TUI welcome — lucid_cli.config.yml suppresses omp's welcome (startup.quiet), renderWelcomeLines names LUCID never omp, LUCID_WELCOME=off restores omp's box, fail-OPEN cosmetics never weaken fail-CLOSED, and the welcome -e rides behind the gate + theme -e with the --config overlay
	$(BUN) run harness/scripts/demo_pbrand1.ts


.PHONY: nvim-plugin-split
nvim-plugin-split: ## Split extensions/neovim -> the standalone `lucid.nvim` branch (add PUSH=1 to force-push to origin)
	@sha=$$(git subtree split --prefix=extensions/neovim HEAD); \
	echo "lucid.nvim split -> $$sha"; \
	if [ "$(PUSH)" = "1" ]; then git push -f origin "$$sha:refs/heads/lucid.nvim"; else echo "(dry run — add PUSH=1 to publish; CI does this on every master push)"; fi

.PHONY: demo-P-PREVIEW.6a
demo-P-PREVIEW.6a: ## P-PREVIEW.6a (ADR-0153): the agent reviews its work live in the preview — a preview tool-call (screenshot/open/inspect/action) maps to a user-facing label that glows the panel + shows a "reviewing/testing" pill; non-preview tools never trigger it
	$(BUN) run desktop/scripts/demo_p_preview_6a.ts

.PHONY: demo-P-PREVIEW.6b
demo-P-PREVIEW.6b: ## P-PREVIEW.6b (ADR-0153): the agent READS the live preview DOM — a held tool→server→renderer→iframe relay + a READ-ONLY postMessage bridge injected into the sandboxed preview (no eval/mutation), fail-closed on timeout
	$(BUN) run desktop/scripts/demo_p_preview_6b.ts

.PHONY: demo-P-PREVIEW.6c
demo-P-PREVIEW.6c: ## P-PREVIEW.6c (ADR-0153): the agent CLICKS/TYPES in the live preview by CSS selector — structured actions through the same relay + bridge (fixed allowlist click/type/focus/scroll; still no eval/innerHTML)
	$(BUN) run desktop/scripts/demo_p_preview_6c.ts

.PHONY: demo-P-DESIGN.1
demo-P-DESIGN.1: ## P-DESIGN.1 (ADR-0154): the agent honors a workspace DESIGN.md — read + wrapped as a <design-invariants> block and re-delivered in the user-turn preamble EVERY turn (never the frozen prefix); no DESIGN.md → no block
	$(BUN) run desktop/scripts/demo_p_design_1.ts

.PHONY: demo-P-MARKET.1c
demo-P-MARKET.1c: ## P-MARKET.1c (ADR-0446): live Role KG Pack title layout at desktop and narrow widths (the plugin modal it also covered was retired by ADR-0461); set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL for an isolated QA browser and engine
	$(BUN) run desktop/scripts/demo_p_market_1c.mjs

.PHONY: demo-P-PLUGINS.7
demo-P-PLUGINS.7: ## P-PLUGINS.7 (ADR-0505): private plugin install from a file on a RUNNING engine (ENGINE=http://127.0.0.1:<port> TOKEN=<ui token>): tampered refused, unsigned needs acceptance, listed private+unsigned, opens, uninstalls; set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to also drive the drawer's Installed tab
	$(BUN) run desktop/scripts/demo_p_plugins_7.mjs --engine $(ENGINE) --token $(TOKEN)

.PHONY: demo-P-FIGMA.1
demo-P-FIGMA.1: ## P-FIGMA.1 (ADR-0154): /figma — parse a Figma file URL → key, walk the doc → top frames (capped), build a design-board HTML with frames inlined as PNG data URLs (names escaped, only data:image src) for the sandboxed preview
	$(BUN) run desktop/scripts/demo_p_figma_1.ts

.PHONY: demo-P-FIGMA.2
demo-P-FIGMA.2: ## P-FIGMA.2 (ADR-0154): after /figma import, a guided step — review the design / open-or-build DESIGN.md; an agent write to DESIGN.md is detected (no false positives) → `design-available` pops it out in the IDE, then it's honored as standing guidance
	$(BUN) run desktop/scripts/demo_p_figma_2.ts

.PHONY: demo-P-SANDBOX.1
demo-P-SANDBOX.1: ## P-SANDBOX.1 (ADR-0157): the runtime execution boundary — sandbox seam (bwrap/noop), canNetwork/canExec caps ENFORCED at the omp spawn (suspicious-chain downgrade = real --unshare-net), managed require-isolation fail-closes, disclosed passthrough elsewhere
	$(BUN) run harness/scripts/demo_p_sandbox_1.ts

.PHONY: demo-P-SANDBOX.2
demo-P-SANDBOX.2: ## P-SANDBOX.2 (ADR-0166, ADR-0445): mediated subprocess egress: a loopback DNS + HTTP proxy (CONNECT tunnels and absolute-form plain-HTTP forwards) decided by the agent's own egressDecisionDetailed brain (only allow passes; prompt/foreign-ccTLD/IP-literal/unparseable/thrown all DENY). Live: denied gethostbyname → REFUSED, upstream never contacted; allowed → forwarded; a denied plain-HTTP request → 403, target never dialed; allowed → streamed. Proxy dead ⇒ egress denied but local exec still runs; wired at the omp spawn (HTTP(S)_PROXY + resolv.conf steer)
	$(BUN) run harness/scripts/demo_p_sandbox_2.ts

.PHONY: demo-P-SANDBOX.3
demo-P-SANDBOX.3: ## P-SANDBOX.3 (ADR-0167): the mediated-egress audit trail — a BLOCKED subprocess reach-out becomes one canonical `egress` SecurityEvent (block/high) on the audit/OCSF pipeline (P-REPORT.10 precedent; no new EventName, no approvable live-block); deduped by host so a looping exfil can't flood the SIEM; allowed reach-outs emit nothing; auditing never weakens the fail-closed guarantee (throwing sink swallowed, dead proxy still denies)
	$(BUN) run harness/scripts/demo_p_sandbox_3.ts

.PHONY: demo-P-SANDBOX.4
demo-P-SANDBOX.4: ## P-SANDBOX.4 (ADR-0168): the macOS Seatbelt backend — real runtime containment on macOS via `sandbox-exec`. Declared caps enforced (network-off denies ALL network + cuts DNS via mDNSResponder); mediated egress CONFINED TO LOOPBACK so a raw-IP socket ignoring HTTP_PROXY is kernel-denied (bwrap only drops it); require-isolation fail-closed on macOS-without-sandbox-exec + Windows. Windows AppContainer (native) + Linux slirp raw-socket forwarding are named follow-ups
	$(BUN) run harness/scripts/demo_p_sandbox_4.ts

.PHONY: demo-P-SANDBOX.5
demo-P-SANDBOX.5: ## P-SANDBOX.5 (ADR-0169): the runtime-execution boundary made VISIBLE in the Security panel — a GUI-owned store of the live posture (bwrap/Seatbelt/disclosed/fail-closed-blocked) + a bounded newest-first ring of refused subprocess reach-outs; a PURE panel builder rendering green/amber/red posture (auto-opens when NOT isolated), escaping hostile host/reason text; the egress audit sink feeds one deduped panel row per refused host
	$(BUN) run desktop/scripts/demo_p_sandbox_5.ts

.PHONY: demo-P-SANDBOX.6
demo-P-SANDBOX.6: ## P-SANDBOX.6 (ADR-0172): the Windows AppContainer backend SEAM — a first-party `lucid-appcontainer <flags> -- <argv>` helper that fits the wrap→{cmd,args,env} contract (no OS argv-wrapper exists for AppContainer). Flag contract mirrors bwrap/Seatbelt's 3 network states (network-off → --deny-network; mediated → --loopback-only + HTTP(S)_PROXY, raw-IP sockets WFP-denied; no-proxy → fail-closed --deny-network); resolveBackend selects it when the helper is on PATH, else discloses; require-isolation fail-closed without it. The native helper itself ships in P-SANDBOX.7
	$(BUN) run harness/scripts/demo_p_sandbox_6.ts

.PHONY: demo-P-SANDBOX.7
demo-P-SANDBOX.7: ## P-SANDBOX.7 (ADR-0173): the native Windows AppContainer helper (bun-compiled TS+FFI). Parser fail-closes on malformed flags; main() refuses (non-zero) wherever it cannot contain (never a passthrough); LIVE on Windows a benign child runs but a networked child is BLOCKED (a no-capability AppContainer has no network); off-Windows it correctly refuses
	$(BUN) run harness/scripts/demo_p_sandbox_7.ts

.PHONY: demo-P-SANDBOX.7b
demo-P-SANDBOX.7b: ## P-SANDBOX.7b (ADR-0174): mediated --loopback-only for the AppContainer helper - the empty-caps container has NO direct internet (verified live: curl → http_code=000) and a one-time ADMIN loopback exemption (--register-loopback via CheckNetIsolation) lets it reach ONLY the loopback proxy; the no-internet guarantee holds with or without the exemption; off-Windows every mode fail-closes
	$(BUN) run harness/scripts/demo_p_sandbox_7b.ts

.PHONY: demo-P-SANDBOX.9
demo-P-SANDBOX.9: ## P-SANDBOX.9 (ADR-0386): a green AppContainer pill means a working chat - the helper hands its std handles to the contained omp (ACP rides stdio), the container is granted the repo + bun runtime (rx) and ~/.omp (rw, TEMP inside), PI_PROXY steers omp inference at the mediating proxy, --register-loopback creates the profile first, and the probe is a stdio round trip
	$(BUN) run harness/scripts/demo_p_sandbox_9.ts

.PHONY: demo-P-SANDBOX.10
demo-P-SANDBOX.10: ## P-SANDBOX.10 (ADR-0387): the AppContainer pill needs the REAL runtime to boot - bundled bun 1.3.14 -> 1.4.2 (1.3.14 cannot start a script in the container, no ACL fixes it), the engine probes the contained omp --version through the same wrap before committing (passthrough with the reason otherwise), and a Windows CI smoke runs the real contained omp on the bundled bun
	$(BUN) run harness/scripts/demo_p_sandbox_10.ts

.PHONY: demo-P-SANDBOX.12
demo-P-SANDBOX.12: ## P-SANDBOX.12 (ADR-0390): the Security panel's Windows sandbox switch - Off is a per-user LUCID setting (no admin, honored at the next spawn), On registers the loopback exemption behind UAC only when missing, Remove from Windows unregisters it, managed require-isolation locks the switch (note, no button)
	$(BUN) run harness/scripts/demo_p_sandbox_12.ts

.PHONY: demo-P-SANDBOX.13
demo-P-SANDBOX.13: ## P-SANDBOX.13 (ADR-0391): Add folder (read-only / read-write) from the Security panel - the ENGINE opens the native Explorer picker and grants only the pick (no caller can name a path), too-broad picks refused, audited, and the panel lists user folders (revocable) plus LUCID's always-allowed runtime folders
	$(BUN) run harness/scripts/demo_p_sandbox_13.ts

.PHONY: demo-P-SANDBOX.14
demo-P-SANDBOX.14: ## P-SANDBOX.14 (ADR-0394): enterprise policy for the Windows sandbox - SandboxAllowUserOff=0 keeps the switch on, SandboxReadFolders / SandboxReadWriteFolders apply admin folders at every contained spawn (bounded like a user pick, %VAR% expanded), SandboxLockFolders stops user and agent folder adds (revoke still works)
	$(BUN) run harness/scripts/demo_p_sandbox_14.ts

.PHONY: demo-P-SANDBOX.15
demo-P-SANDBOX.15: ## P-SANDBOX.15 (ADR-0396): the omp child gets its own AGENT token (accepted only on the routes it calls, never on approve / the sandbox switch / Add folder), no longer inherits LUCID_MAIN_TOKEN, and under Electron the served HTML carries no token (the window gets it from main over IPC)
	$(BUN) run harness/scripts/demo_p_sandbox_15.ts

.PHONY: demo-P-SANDBOX.16
demo-P-SANDBOX.16: ## P-SANDBOX.16 (ADR-0397): the agent finds git wherever it was installed (host PATH first, then Git for Windows, MinGit, scoop, Chocolatey, winget, GitHub Desktop) - the root is granted rx to the AppContainer, its cmd dir goes first on the agent's PATH, and the Security panel lists it
	$(BUN) run harness/scripts/demo_p_sandbox_16.ts

.PHONY: demo-P-SANDBOX.17
demo-P-SANDBOX.17: ## P-SANDBOX.17 (ADR-0399): the contained agent's git runs on the host through a broker - subcommand/option allowlist, workspace-confined paths, allowlisted repo config held open (share modes) from check to use, forced no-hooks/https-only overrides, network via the egress proxy; git.cmd shim round trip
	$(BUN) run harness/scripts/demo_p_sandbox_17.ts

.PHONY: build-appcontainer
build-appcontainer: ## P-SANDBOX.7: cross-compile the native lucid-appcontainer.exe helper (bun build --compile, Windows x64) into bin/ (ships via the `repo` extraResources; resolveBackend probes <repo>/bin first, PATH second)
	$(BUN) build tools/appcontainer/lucid_appcontainer.ts --compile --no-compile-autoload-dotenv --no-compile-autoload-bunfig --target=bun-windows-x64 --outfile bin/lucid-appcontainer.exe

.PHONY: demo-P-REPORT.9
demo-P-REPORT.9: ## P-REPORT.9 (ADR-0162): multi-repo remote fetch + PR aggregation for the Engineering Report — remote-URL parse (GitHub vs not), commits aggregated across branches (deduped) + line totals, the Cross-repo activity annex, fail-soft on a failed fetch (local refs still shown), PRs skipped with a reason on non-GitHub/unauthed remotes, and untrusted commit/PR text neutralized (no HTML/fence breakout)
	$(BUN) run desktop/scripts/demo_p_report_9.ts

.PHONY: demo-P-TOOLFAIL.2
demo-P-TOOLFAIL.2: ## P-TOOLFAIL.2 (ADR-0163): failed tool calls collapse into a red toolbox badge, click expands the Tool Call Actions list (command attempted + full error); never a security surface
	$(BUN) run desktop/scripts/demo_p_toolfail_2.ts

.PHONY: demo-P-REPORT.10
demo-P-REPORT.10: ## P-REPORT.10 (ADR-0164): a formal SecurityEvent per fetch/PR reach-out — the report collector's first-party git fetch / gh PR list (which bypass the agent gate) each emit a canonical egress/allow SecurityEvent (OCSF/SIEM), metadata-only (host, no credential), skipped PR lists emit nothing, proven live+offline via a local bare-origin fetch through the real dispatcher
	$(BUN) run desktop/scripts/demo_p_report_10.ts

.PHONY: demo-P-FAV.1
demo-P-FAV.1: ## P-FAV.1 (ADR-0165): model-picker favorite stars - star a model to pin it into a Favorites section at the top of the picker; catalog order preserved, corrupted storage degrades safely, stale stars survive provider reconnects
	$(BUN) run desktop/scripts/demo_p_fav_1.ts

.PHONY: demo-P-PROV.2
demo-P-PROV.2: ## P-PROV.2: the Provider Hub - a dedicated popup listing every provider omp offers (names only); new open-weight providers (Qwen OAuth+key, GLM/MiniMax key) join Kimi behind the typed ACKNOWLEDGE gate, which emits NO non-U.S. provider until acknowledged
	$(BUN) run desktop/scripts/demo_p_prov_2.ts

.PHONY: demo-P-LOCAL.4
demo-P-LOCAL.4: ## P-LOCAL.4: one-click local-model presets (Laguna 2.1 Poolside, Gemma 4, Qwen 3.8, +) that build ONE Local Provider fronting many models behind a single secured NGINX endpoint, through the existing P-LOCAL.3 add/validate/vault path
	$(BUN) run desktop/scripts/demo_p_local_4.ts

.PHONY: demo-P-LOCAL.5
demo-P-LOCAL.5: ## P-LOCAL.5: GLM-5.3-Flash on a self-hosted vLLM box - a preset chip now carries its curated metadata (context window, reasoning, vision) all the way into the omp model entry instead of silently falling back to 8192/no-reasoning, plus a closed, sanitized per-model `compat` so a LAN reasoning model gets the chat-template wire shape omp cannot infer from its hostname; matched on the id the box ACTUALLY serves (`zai-org/GLM-5.3-Flash-FP8`), and asserted through the store + runtime overlay that really writes models.yml, not just the in-memory draft
	$(BUN) run desktop/scripts/demo_p_local_5.ts

.PHONY: demo-P-LOCAL.6
demo-P-LOCAL.6: ## P-LOCAL.6: endpoint model discovery - ask `GET <baseUrl>/models` (the list omp's own discovery reads) so a model's real id and real context window come from the server instead of the catalog's editorial guess, against a REAL vLLM-shaped fixture incl. its 401; the catalog keeps only what /models cannot report (reasoning/vision/compat), an unauthenticated probe reports authRequired rather than ever putting a key on the engine's HTTP surface, and an empty answer never wipes a saved provider
	$(BUN) run desktop/scripts/demo_p_local_6.ts

.PHONY: demo-P-LOCAL.8
demo-P-LOCAL.8: ## P-LOCAL.8: the Private AI Platform's model endpoint files (~/.omp/model_endpoints, lucid-model-endpoint v1, untrusted and fail-closed: no secrets, vault NAME only, bounded scan) land in Settings > Local Providers with Add (the engine builds the provider and asks for a confirm naming the host and vault entry before any keyed endpoint, a public host, a rebind, or an already-held vault name), and the add form gains a Context window field Discover fills from max_model_len. Real-UI proof (self-contained, boots its own QA engine on 7831 and a browser on CDP 9341, build the renderer first): node desktop/scripts/demo_p_local_8.mjs. Env: LUCID_DEMO_EXTRA=1 (also P-SPACING.1 and P-ASKLUCID.EDGE1), LUCID_DEMO_PORT, LUCID_DEMO_CDP_PORT, LUCID_DEMO_BROWSER, LUCID_DEMO_REPO, LUCID_DEMO_OUT; attach mode LUCID_DEMO_URL + LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) + LUCID_DEMO_HOME
	$(BUN) test desktop/model_endpoints.test.ts desktop/renderer/local_providers_ui.test.ts desktop/local_providers_runtime.test.ts desktop/local_providers.test.ts desktop/result_window.test.ts desktop/cred_migration.test.ts
	node --check desktop/scripts/demo_p_local_8.mjs

.PHONY: demo-P-STT.2
demo-P-STT.2: ## P-STT.2: guided on-device Whisper - hardware-capability gate (run only where it fits), model catalog + install/serve plan, whisper.cpp binary resolution, and the download-with-integrity flow (all pure/injected; no network, no binary)
	$(BUN) run desktop/scripts/demo_p_stt_2.ts

.PHONY: demo-P-STT.6
demo-P-STT.6: ## P-STT.6 (ADR-0255): Whisper model housekeeping - the picker offers tiny/base/small only (medium/large proved slow + buggy through the local server), grays out tiers the hardware can't run (reason shown, never hidden), lists every downloaded model with its real on-disk size + a Remove button (legacy medium/large installs reclaim disk; the running tier is refused until stopped), and the recommendation/summary clamp to the offered set
	$(BUN) test desktop/whisper_install.test.ts desktop/whisper_runtime.test.ts

.PHONY: demo-P-SECACK.1
demo-P-SECACK.1: ## P-SECACK.1 (ADR-0170): reviewed security rows leave the active view - GUI-owned ack ledger (releases NOTHING, audit kept), findings-seen watermark counts only new findings, and the right-click Cut/Copy/Paste menu for the prompt bar (no Cut/Copy on password fields)
	$(BUN) run desktop/scripts/demo_p_secack_1.ts

.PHONY: demo-P-RESUME.1
demo-P-RESUME.1: ## P-RESUME.1 (ADR-0171): a resumed session keeps its thinking + tool-call + tool-failure history - per-session lucid-steps sidecar (omp's transcript untouched), turn anchors only move forward, quarantines not duplicated, hostile text escaped, corrupt sidecar degrades safely
	$(BUN) run desktop/scripts/demo_p_resume_1.ts

.PHONY: demo-P-CTX.1
demo-P-CTX.1: ## P-CTX.1 (ADR-0350): the prompt-audit - a REAL per-block token breakdown of the assembled request, offline (echo model, in-memory sessions, MCP off), with omp's OWN counters as the parity anchor; sections sum exactly (residuals are differences), extension tools attributed by set difference, absences declared never fabricated
	$(BUN) run harness/scripts/demo_pctx1.ts

.PHONY: prompt-audit
prompt-audit: ## Measure the assembled request's non-message baseline on THIS repo (same script as demo-P-CTX.1; flags: --json --window N --target N --detail N --no-extensions --live-discovery)
	$(BUN) run harness/scripts/demo_pctx1.ts --detail 12

.PHONY: demo-P-TEST.W1
demo-P-TEST.W1: ## P-TEST.W1 (ADR-0351): the gate is honestly green on Windows - the 8 environmental fails fixed at their true source: auth_status isolated from the machine's persisted settings (LUCID_GUI_SETTINGS_FILE seam), fs_browse real-FS tests inject the HOST platform (posix semantics stay via fully-synthetic deps), lucid_acp asset assertions separator-agnostic
	$(BUN) test $(TEST_IGNORES) desktop/auth_status.test.ts desktop/fs_browse.test.ts harness/launcher/lucid_acp.test.ts

.PHONY: dashboards
dashboards: ## Materialize dashboard CSVs from a DuckDB into observable/docs/data (DB=path)
	$(BUN) run harness/scripts/materialize_dashboards.ts $(DB) observable/docs/data

# ---------------------------------------------------------------------------
# KG Packs (ADR-0207): headless pack builder
# ---------------------------------------------------------------------------

.PHONY: kg-pack
kg-pack: ## Build one KG pack headlessly, e.g. `make kg-pack ROLE=bd` (see `bun tools/build_kg_pack.ts --help` for keys/flags). Extra flags via FLAGS=, e.g. FLAGS="--limit 5"
	$(BUN) run tools/build_kg_pack.ts $(ROLE) $(FLAGS)

.PHONY: kg-pack-all
kg-pack-all: ## Build every KG pack in the catalog, sequentially (long — one model call per conversation)
	$(BUN) run tools/build_kg_pack.ts --all $(FLAGS)

# ---------------------------------------------------------------------------
# Hygiene
# ---------------------------------------------------------------------------

.PHONY: typecheck
typecheck: ## TS typecheck (no emit); tools/typecheck.ts also works from a checkout on a network share
	$(BUN) tools/typecheck.ts

.PHONY: license-headers
license-headers: ## Apply the BUSL-1.1 SPDX header to first-party source (idempotent)
	$(BUN) run tools/license_headers.ts

.PHONY: license-check
license-check: ## Fail if any first-party source file is missing the BUSL-1.1 header (CI guard)
	$(BUN) run tools/license_headers.ts --check

EVIDENCE_OUT ?= compliance-evidence
.PHONY: compliance-evidence
compliance-evidence: ## P-COMPLY.1 (ADR-0479): NIST SP 800-171 r3 host evidence -> $(EVIDENCE_OUT)/evidence.json + evidence.md (read-only)
	$(BUN) run tools/compliance/evidence.ts --out $(EVIDENCE_OUT)

.PHONY: compliance-matrix
compliance-matrix: ## P-COMPLY.1: re-render docs/compliance/control-matrix-r3.md from the CSV
	$(BUN) run tools/compliance/matrix.ts

.PHONY: clean
clean: ## Remove build/test artifacts (keeps committed source + DBs)
	rm -rf node_modules/.cache .bun 2>/dev/null || true
	find . -name "__pycache__" -type d -prune -exec rm -rf {} + 2>/dev/null || true

.PHONY: help
help: ## Show this help
	@grep -E '^[a-zA-Z_-]+:.*?## .*$$' $(MAKEFILE_LIST) \
		| awk 'BEGIN {FS = ":.*?## "}; {printf "  \033[36m%-18s\033[0m %s\n", $$1, $$2}'

.PHONY: demo-P-TRIV.1
demo-P-TRIV.1: ## P-TRIV.1 (ADR-0174): the Trivia Wire - a word-game ticker in the status bar's idle gap; seed bank valid + varied, no repeats until the bank empties, streak scoring capped at x3, corrupt/throwing storage degrades safely, streaming-only visibility, hostile question text renders as text (never markup)
	$(BUN) run harness/scripts/demo_ptriv1.ts

.PHONY: demo-P-TRIV.2
demo-P-TRIV.2: ## P-TRIV.2 (ADR-0175): role-aware Trivia Wire - executive→GovCon (M&A/opportunities/federal priorities), manager→CMMI-DEV L3 + PM, security→CMMC + RMF, developer/none→general; banks valid + domain-confined + duplicate-free; idle engagement wakes the ticker on an empty composer only when past sessions or an unlocked KG exist
	$(BUN) run harness/scripts/demo_ptriv2.ts

.PHONY: demo-P-TRIV.3
demo-P-TRIV.3: ## P-TRIV.3 (ADR-0176): 100-question dev/security/manager banks + 50 executive - and the executive INTEL WIRE: curated defense/intel RSS fetched first-party (host-only egress audit), scan-gated FAIL-CLOSED (findings or a dead scanner drop the batch), fail-quiet offline, rendered as escaped text between questions
	$(BUN) run harness/scripts/demo_ptriv3.ts

.PHONY: demo-P-PREVIEW.7
demo-P-PREVIEW.7: ## P-PREVIEW.7 (ADR-0179): the silent-white preview explained + runnable - the injected bridge posts a one-shot health report (empty body + bounded errors); Electron apps detect evidence-based (fail-false for plain pages); launch plan prefers the app's own electron, falls back to PATH, null otherwise; non-Electron paths never plan a launch
	$(BUN) run harness/scripts/demo_ppreview7.ts

.PHONY: demo-P-TASK.5
demo-P-TASK.5: ## P-TASK.5 (ADR-0180): live subagent activity - the delegation card opens each subtask (generated name, live now-line, thinking/tool/text steps tailed from omp's per-subtask transcripts); read-only + path-confined + corrupt-tolerant + bounded; never-delegated sessions fail-quiet
	$(BUN) run harness/scripts/demo_ptask5.ts

.PHONY: demo-P-TASK.6
demo-P-TASK.6: ## P-TASK.6 (ADR-0398): the delegation card for omp 18's task tool (per-item agent, task/name) - detected again, scoped to its runs by name, live until its BACKGROUND runs finish, with a green-neon clipboard whose lines write in and out
	$(BUN) run harness/scripts/demo_p_task_6.ts

.PHONY: demo-P-VOICE.8
demo-P-VOICE.8: ## P-VOICE.8 (ADR-0400): the read-aloud checkboxes mean what the user clicked - one rule shared by the engine store and every control (auto-speak off clears conversation for good), clicks apply before the engine answers, older answers never overwrite newer clicks, and the LUCID Agent stage respects a user's own setting
	$(BUN) run harness/scripts/demo_p_voice_8.ts

.PHONY: demo-P-FLEET.L20
demo-P-FLEET.L20: ## P-FLEET.L20 (ADR-0402): close a spoke from where it is shown - an X on the orbit node (beside click-to-open) and on the takeover banner (beside Switch), the grid's two-step (a live spoke stops, a stopped one dismisses), one pure function deciding the step, label and tip
	$(BUN) run desktop/scripts/demo_p_fleet_l20.ts

.PHONY: demo-P-PROGRESS.1
demo-P-PROGRESS.1: ## P-PROGRESS.1 (ADR-0409, amended): workers say what they are doing (every tool step opens on its doing line, arguments and outcome) and a dead agent process shows one line with an in-place restart; turns on one folder take turns in order, and a waiter is told whom it waits for and its place in line (no estimates, no ETAs by default; P-PROGRESS.3 makes them opt-in)
	$(BUN) run harness/scripts/demo_p_progress_1.ts
.PHONY: demo-P-SCROLL.1
demo-P-SCROLL.1: ## P-SCROLL.1 (ADR-0405): the chat follows new output until the reader scrolls up (a fast burst no longer releases it); a spoke switch lands on the newest message or, by preference, where the reader left off; the attached spoke's live turn renders in arrival order; a new spoke opens on the last spoke's model
	$(BUN) run harness/scripts/demo_p_scroll_1.ts
.PHONY: demo-P-REPO.1
demo-P-REPO.1: ## P-REPO.1 (ADR-0406): every session names the repo it works on and where its commits go (git's own push rules, no token in the view), taken from the files the session edits when its folder holds several repos; a spoke is started by picking a repo (local checkouts or the user's GitHub repos) instead of typing a URL
	$(BUN) run desktop/scripts/demo_p_repo_1.ts

.PHONY: demo-P-PROGRESS.2
demo-P-PROGRESS.2: ## P-PROGRESS.2 (ADR-0408, amended): the activity window folds calls under 5 s into one summary line and failed, repeated or empty calls into "processing", so only long calls keep a row (with elapsed time); no ETA or estimate on any worker, subagent run or the prompt by default (P-PROGRESS.3 makes them opt-in)
	$(BUN) run harness/scripts/demo_p_progress_2.ts

.PHONY: demo-P-PROGRESS.3
demo-P-PROGRESS.3: ## P-PROGRESS.3 (ADR-0412): the beta.10 quiet footer stays the default; the progress detail (per turn with Details, or always with Settings > Working status > Full detail) and the experimental time estimate are opt-ins; estimate off means no number on any surface, and on never shows the "ETA estimating" placeholder; a green progress ring (on by default) sits beside the one line, empty without history, red only when the process is gone
	$(BUN) run harness/scripts/demo_p_progress_3.ts

.PHONY: demo-P-PROGRESS.4
demo-P-PROGRESS.4: ## P-PROGRESS.4 (ADR-0413): the turn ETA replayed against finished turns (a synthetic corpus and, read-only, this machine's latency ledger); prints the P-PROGRESS.1 baseline and the current estimator (time left given the time already run) side by side, median error and share within +/-30%, and fails unless the current one wins on the synthetic corpus
	$(BUN) run harness/scripts/eta_backtest.ts --check

.PHONY: demo-P-LIVENESS.1
demo-P-LIVENESS.1: ## P-LIVENESS.1 (ADR-0418): an open tool call is judged on evidence (its processes' CPU and disk counters, process churn, subagent transcript writes), marked "likely stuck" after 5 min of none (12 min with a live subagent), and stopped only by the user's Stop command, which ends just the processes that call started
	$(BUN) run harness/scripts/demo_p_liveness_1.ts

.PHONY: demo-P-NETSTAT.1
demo-P-NETSTAT.1: ## P-NETSTAT.1 (ADR-0423): a status-bar network indicator with provider latency; a turn that died on the network or on omp's startup handshake gets a stand-by card that resends once the link is stable, instead of blaming the model; outage toasts are held in the indicator's popover, security notices never are
	$(BUN) run harness/scripts/demo_p_netstat_1.ts
.PHONY: demo-P-SANDBOX.18
demo-P-SANDBOX.18: ## P-SANDBOX.18 (ADR-0424): the AppContainer helper skips a grant already on disk instead of re-walking every file under it (23 s per spawn on this repo), so the contained agent answers initialize in time and respawns work; a contained handshake failure names the sandbox and never offers a model switch
	$(BUN) run harness/scripts/demo_p_sandbox_18.ts
.PHONY: demo-P-SANDBOX.20
demo-P-SANDBOX.20: ## P-SANDBOX.20 (ADR-0825): the agent starts inside the MXC container: the engine's PATH (git broker first) rides in the request so omp's bin shim finds bun, and Win32k stays on (clipboard and input injection off) so omp's native addon loads; Herd's package is 0.2.2 and imports only the classic pi-tui alias
	$(BUN) test $(TEST_IGNORES) harness/runs/sandbox_mxc.test.ts plugins/herd/test/stage.test.ts harness/adr_numbering.test.ts
	$(BUN) run harness/scripts/demo_p_mxc_1.ts
.PHONY: demo-P-SANDBOX.21
demo-P-SANDBOX.21: ## P-SANDBOX.21 (ADR-0826): fleet lanes run in the main session's sandbox: a held lane is contained after its spawn is mapped onto the runtime copy (which carries the container runtimes and the ALL APPLICATION PACKAGES read entry), a lane without a holder through startContained; managed require-isolation refuses a lane it cannot contain; the egress proxy keeps its port across engine runs. Amendment 2: the MXC request (tokens, vault credentials) is a staged --config file, never argv; a lane's brokered git is confined to its own folder; a lane that cannot start contained is refused by name; the runtime copy's executor is checked against the pin; egress proxy starts are serialized. Amendment 3: no lane keeps the engine's agent token and a lane without a holder calls back on its own channel; a lane's worktree gitfile is accepted only as the engine recorded it; ASKSAGE_* reaches the container; lanes follow the main session's posture
	$(BUN) test $(TEST_IGNORES) desktop/fleet_lanes.test.ts desktop/lane_holder.test.ts desktop/lane_runtime.test.ts desktop/mxc_runtime.test.ts desktop/git_broker.test.ts desktop/lane_channel.test.ts harness/runs/sandbox_mxc.test.ts harness/runs/sandbox_exec.test.ts harness/runs/egress_proxy.test.ts harness/adr_numbering.test.ts
.PHONY: demo-P-SANDBOX.22
demo-P-SANDBOX.22: ## P-SANDBOX.22 (ADR-0827): approved folders on Windows MXC launches - the grant list lives in the engine data root (never the agent-writable ~/.omp); rows in the old file are imported as unconfirmed (listed and revocable, never launched until the folder is added again, even when it carries the sandbox ACE) and the file is deleted; at most 16 checks per launch; a parent of home and the data root are refused; a failed probe for a start with folders is not cached
	$(BUN) test $(TEST_IGNORES) desktop/sandbox_grants.test.ts desktop/sandbox_control.test.ts desktop/sandbox_status.test.ts desktop/incident_report.test.ts desktop/renderer/sandbox_panel.test.ts tools/appcontainer/lucid_appcontainer.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_sandbox_22.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_sandbox_22.mjs; else echo "demo-P-SANDBOX.22: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof (seed first: see desktop/scripts/demo_p_sandbox_22.mjs)"; fi
.PHONY: demo-P-GAME.1
demo-P-GAME.1: ## P-GAME.1: original offline games pass the Preview gate and exercise win/loss/replay from their inline scripts
	$(BUN) test desktop/arcade_games.test.ts
	$(BUN) run desktop/scripts/demo_p_game_1.mjs

.PHONY: demo-P-GAME.7
demo-P-GAME.7: ## P-GAME.7: Chroma Cadence joins the arcade. Proves the Preview gate, then plays whole seeded songs headless: a player 40 ms late reads as ~40 ms late, the results offer that sync, and the retry with it applied is all PERFECT; pause freezes the track, the count-in holds it, the drained meter fails the song
	$(BUN) test desktop/arcade_games.test.ts
	$(BUN) run desktop/scripts/demo_p_game_1.mjs

.PHONY: demo-P-GAME.8
demo-P-GAME.8: ## P-GAME.8: Gravity Gambit joins the arcade. Proves the Preview gate, then drives it headless: a landscape panel stays landscape, a 400x720 panel turns the course (scale 0.38 vs 0.25) and a pull-down sling on the turned screen aims at the wormhole; recall, crash, pause; then every sector is solved with the flight's own integrator and flown into the wormhole (sector 5 was unwinnable before this), debrief, replay
	$(BUN) test desktop/arcade_games.test.ts
	$(BUN) run desktop/scripts/demo_p_game_1.mjs

.PHONY: demo-P-GAME.9
demo-P-GAME.9: ## P-GAME.9: Silent Fathom joins the arcade. Proves the Preview gate, then drives it headless at 400x720: the view zooms out (0.65) so the sub sees as far as it is heard, the cave is black until a ping lights its walls, the ping cooldown holds, thrust is loud and silence settles, pause freezes the abyss; the autopilot (BFS path, hull-wide line of sight) surfaces through all 5 zones while leviathans hear it; with the hull unlocked it dies with the cause on the card; dive again restarts at zone 1
	$(BUN) test desktop/arcade_games.test.ts
	$(BUN) run desktop/scripts/demo_p_game_1.mjs

.PHONY: demo-P-GAME.10
demo-P-GAME.10: ## P-GAME.10: Skyhook joins the arcade. Proves the Preview gate, then drives it headless at 400x720: the view zooms out (0.5) so anchors in rope reach are on screen, holding Space latches and letting go flings forward into a FLOW chain, pause freezes the run, restart from pause; every anchor hangs within rope reach of its floor and a player idle on the floor can still latch (both were lost runs before the playability fix); the autopilot carries a seeded run past 2000 m; an idle player is then caught by the Cascade; the best distance carries to the menu
	$(BUN) test desktop/arcade_games.test.ts
	$(BUN) run desktop/scripts/demo_p_game_1.mjs

.PHONY: demo-P-GAME.11
demo-P-GAME.11: ## P-GAME.11: Deck Guard: Deck the Halls joins the arcade next to Deck Guard. Proves the Preview gate, then drives it headless at 400x720: the attract demo flies behind the title, the autoplay bot pops swarms, unwraps presents and takes workshop gifts between waves, pause, restart resets the ladder; an idle player (any cleared wave's workshop gift taken by key) lets the undefended workshop fall (WORKSHOP CRIPPLED or OUT OF JETS); scramble again starts a fresh run
	$(BUN) test desktop/arcade_games.test.ts
	$(BUN) run desktop/scripts/demo_p_game_1.mjs

.PHONY: demo-P-GAME.12
demo-P-GAME.12: ## P-GAME.12: Chimney Rush and Gobble Getaway join the arcade. Proves the Preview gate, then drives both headless at 400x720: Chimney Rush autoplay reaches town 3+ with perfect chimneys, pause/resume, an idle sleigh is caught by the sunrise and still banks cookies, ride again; Gobble Getaway autoplay hops past row 40, pause/resume, restart, an idle turkey is caught and the game over names who did it, hop again
	$(BUN) test desktop/arcade_games.test.ts
	$(BUN) run desktop/scripts/demo_p_game_1.mjs

.PHONY: demo-P-SYSRES.1
demo-P-SYSRES.1: ## P-SYSRES.1 (ADR-0182): the system resource guard - a weak CPU under heavy load / RAM pressure pauses the KG + Code Graph builds behind a notice (why + machine line + top-processes panel + re-check, no escape hatch); FAIL-OPEN (no evidence never blocks); read-only fixed-argv process listing
	$(BUN) run desktop/scripts/demo_p_sysres_1.ts

.PHONY: demo-P-KGVIZ.1
demo-P-KGVIZ.1: ## P-KGVIZ.1 (ADR-0183): form in place - the KG/code-graph settle runs OFF-SCREEN (time-boxed presettle) so hundreds of nodes open already formed at the final center, parked; live merges settle silently; resizes re-fit without reheating; drag is the only visible sim
	$(BUN) run desktop/scripts/demo_p_kgviz_1.ts

.PHONY: demo-P-KGPACK.1
demo-P-KGPACK.1: ## P-KGPACK.1 (ADR-0205): named, swappable KGs (file-per-KG + JSON registry) - the pre-existing combined kb_graph.duckdb is ADOPTED as the default "My Knowledge" KG (zero data loss), new role KGs are ISOLATED files (a page in one is invisible from another), rename touches only the label, and switching the active KG re-points a no-arg store lookup
	$(BUN) run desktop/scripts/demo_p_kgpack_1.ts

.PHONY: demo-P-KGMARKET.1
demo-P-KGMARKET.1: ## P-KGMARKET.1 (ADR-0206): the fail-closed entitlement gate - the pure decision core (not signed in → signin; only an active, unexpired entitlement → pull; a lapsed/missing one → checkout) + the provider seam that defaults to a fail-closed null provider so an unconfigured public build can never pull a pack without entitlement
	$(BUN) run desktop/scripts/demo_p_kgmarket_1.ts

.PHONY: demo-P-KGMARKET.4
demo-P-KGMARKET.4: ## P-KGMARKET.4 (ADR-0206): the download → unzip → gated-install path - a KG exports to a single .lkgpack.zip (first-party zip writer); installPackFromUrl fetches a signed URL, unzips, and runs the SAME P-KGPACK.4 gate (verify + re-scan fail-closed, read-only). A clean pack installs; a Trojan-Source pack is blocked at re-scan (a purchase grants access, not trust)
	$(BUN) run desktop/scripts/demo_p_kgmarket_4.ts

.PHONY: demo-P-KGMARKET.4b
demo-P-KGMARKET.4b: ## P-KGMARKET.4 part 2 (ADR-0206): the marketplace SIGN-IN flow, against stubs - the boot orchestration picks the provider (firebase / dev stub / off); STUB mode drives signin → checkout(instant grant) → pull → the SAME gated install offline; FIREBASE mode opens the hosted page then the lucid://auth deep link signs in; OFF leaves the fail-closed nullProvider. No token ⇒ signed out ⇒ never a pull
	$(BUN) run desktop/scripts/demo_p_kgmarket_4b.ts

.PHONY: demo-P-KGPACK.6
demo-P-KGPACK.6: ## P-KGPACK.6 (ADR-0205): the background KG-seed job - lift the 50-doc cap so a full dataset (here 120 conversations, past the old cap) compiles as a tracked background job with live counts + cancel; all 120 compile, 0 skipped
	$(BUN) run desktop/scripts/demo_p_kgpack_6.ts

.PHONY: demo-P-KGPACK.8
demo-P-KGPACK.8: ## P-KGPACK.8 (ADR-0341): real gated pack import preserves full knowledge while the metadata-only graph snapshot bounds nodes and links
	$(BUN) run desktop/scripts/demo_p_kgpack_8.ts

.PHONY: demo-P-KGPACK.7
demo-P-KGPACK.7: ## P-KGPACK.7 (ADR-0340): a BOUGHT pack imports in the SHIPPED app - every DuckDB store computed its migrations dir as join(import.meta.dir,"migrations"), a real path from source and a VIRTUAL bunfs path inside the compiled engine, so opening a pack db threw ENOENT on 'B:\~BUN\root\migrations' and the import was refused at the scan stage; the resolver now PROBES (own dir, then LUCID_RESOURCES, then execPath) and this demo COMPILES a probe with the same --compile flag the engine uses to prove a real store opens where the bug lived; plus the picker accepts the downloaded .lkgpack.zip (it was folder-only, so the delivered artifact was unselectable) or the manifest.json inside an unzipped pack
	$(BUN) run desktop/scripts/demo_p_kgpack_7.ts

.PHONY: demo-P-KGPACK.5
demo-P-KGPACK.5: ## P-KGPACK.5 (ADR-0205): the Role KG Packs storefront - a curated, filter-as-you-type catalog of role-specific KG Packs (public SKU surface; rows link to the product page, packs live in the private add-on repo) with a gated "Import a pack you own" action routing through the P-KGPACK.4 verify + re-scan
	$(BUN) run desktop/scripts/demo_p_kgpack_5.ts

.PHONY: demo-P-KGPACK.4
demo-P-KGPACK.4: ## P-KGPACK.4 (ADR-0205): the .lkgpack KG Pack - author (export a KG as db + signed/unsigned manifest) + gated import (integrity + Ed25519 origin verified, EVERY page re-scanned fail-closed, installed READ-ONLY + untrusted); a tampered db is refused at integrity, a Trojan-Source page blocks the whole import, an untrusted-key signature is refused
	$(BUN) run desktop/scripts/demo_p_kgpack_4.ts

.PHONY: demo-P-KGPACK.3
demo-P-KGPACK.3: ## P-KGPACK.3 (ADR-0205): seed a named KG from a folder - an Obsidian markdown vault or a ChatGPT/Claude/Gemini export becomes one document per note/conversation, batch-compiled into a NAMED KG through the SAME fail-closed gate (a Trojan-Source note is quarantined, never compiled); KGs stay isolated files and the default is untouched
	$(BUN) run desktop/scripts/demo_p_kgpack_3.ts

.PHONY: demo-P-KGPACK.2
demo-P-KGPACK.2: ## P-KGPACK.2 (ADR-0205): the named-KG picker - the combined "Compiled KB" becomes a filter-as-you-type dropdown of named KGs (active one checked, rename inline, "New KG"); the views button reads the active KG's name; user KG names are escaped
	$(BUN) run desktop/scripts/demo_p_kgpack_2.ts

.PHONY: demo-P-KGUI.1
demo-P-KGUI.1: ## P-KGUI.1 (ADR-0184): the KG header decluttered - title "KG" (hover: Knowledge Graph, icon dropped) and the Relate/Code-graph/Compiled-KB stack consolidated into ONE labeled dropdown (hover tip lists the options; the menu explains each inline; active view checked)
	$(BUN) run desktop/scripts/demo_p_kgui_1.ts

.PHONY: demo-P-KGUI.2
demo-P-KGUI.2: ## P-KGUI.2 (ADR-0185): the Data dropdown - Import history / AI-extraction toggle / Export vault / CUI archive folded from three buttons + a checkbox into one self-describing menu; the AI toggle is remembered state (never closes the menu); CUI keeps its danger look + confirm toast
	$(BUN) run desktop/scripts/demo_p_kgui_2.ts

.PHONY: demo-P-TRIV.4
demo-P-TRIV.4: ## P-TRIV.4 (ADR-0191): the Settings toggle + an AI re-seed ("recycle") for the Trivia Wire - regenerate a per-role pack on the user's SELECTED model from opt-in context (sessions/KG/code graph); context is scanned FAIL-CLOSED (a finding or a dead scanner drops the whole re-seed, model never called), delimited + late, generated questions clear the SAME isTriviaQuestion gate as the seed floor, fail-quiet to the seed bank
	$(BUN) run harness/scripts/demo_ptriv4.ts
.PHONY: demo-P-EVAL.1
demo-P-EVAL.1: ## P-EVAL.1 (ADR-0187): the PURE Model-Evaluation metrics + per-model API-latency rollup core - metric formulas with direct/proxy/needs_signal honesty tiers (a missing signal is null, never zero), DST-correct business-hours (08:00-17:00 ET) bucketing + nearest-rank p50/p95, per-model-by-hour weekly/monthly rollup with WoW/MoM deltas, and ASCII-only mermaid xychart markdown the existing report viewer bar-ifies
	$(BUN) run harness/scripts/demo_peval1.ts
.PHONY: demo-P-CHAT.A
demo-P-CHAT.A: ## P-CHAT.A (ADR-0188): sectioned agent turn - PURE fence-aware heading/rule splitter (sectionizeAnswer) that turns a settled answer into collapsible sections (streaming unchanged; a trivial answer is never accordioned) + subagent card collapsed by default. Pure keystone verified here; the app.ts settle-transform + collapse are typechecked and QA-gated in-app
	$(BUN) run harness/scripts/demo_pchata.ts
.PHONY: demo-P-CHAT.B
demo-P-CHAT.B: ## P-CHAT.B (ADR-0189): inline tool-event chips - PURE fence-aware / block-boundary interleave (interleaveChips) that threads each tool call back into the settled answer as an expandable chip anchored where it fired (prose parts still sectionize via P-CHAT.A; a no-tool answer is unchanged) + a +/- diffstat per edit/write + a lazy drilldown. Pure keystone verified here; the app.ts settle interleave + chip drilldowns + thoughts-window drop are typechecked and QA-gated in-app
	$(BUN) run harness/scripts/demo_pchatb.ts
.PHONY: demo-P-CHAT.C
demo-P-CHAT.C: ## P-CHAT.C (ADR-0190): settled-turn "Generate engineering report" - PURE observed-turn->RunRecord adapter (buildRunRecord/renderTurnEvalReport) that maps a turn's tool calls + diffstats + tokens into evals.ts's RunRecord (reads/searches/bash are not files, repeated edits merge, the surplus is a re-edit, no AC/test signal stays needs_signal not faked) and renders the reused Model-Evaluation markdown. Pure keystone verified here; the run-footer CTA + /api/eval/report route are typechecked and QA-gated in-app
	$(BUN) run harness/scripts/demo_pchatc.ts
.PHONY: demo-P-STALL.1
demo-P-STALL.1: ## P-STALL.1 (ADR-0186, evolved by ADR-0263): visible provider silence - a slow event at each quiet 2-min mark keeps the wait legible (HUD phase counts the silence honestly); the 10-min cap itself was removed by P-STALL.2
	$(BUN) run desktop/scripts/demo_p_stall_1.ts
.PHONY: demo-P-STALL.2
demo-P-STALL.2: ## P-STALL.2 (ADR-0263): no turn cutoff, visible pending work - the 10-min silence kill is GONE (long subagent fan-outs outlive any fixed clock; a turn runs until the work ends or Stop), a dead omp child now rejects in-flight requests EVENT-DRIVEN (proven with a real child process), and every slow notice names the open tool calls / spawned subagent tasks with their elapsed time (turn_pending.ts -> { type:'slow', pending } -> HUD phase + toast)
	$(BUN) run desktop/scripts/demo_p_stall_2.ts
.PHONY: demo-P-WINBOOT.1
demo-P-WINBOOT.1: ## P-WINBOOT.1 (ADR-0259): Windows installed-app startup hardening - a Program Files install (Bun EPERMs loading dev.ts from the protected tree) is diagnosed FAST + ACTIONABLY (reinstall per-user / run portable) instead of a 30s blank box; waitForServer bails on the engine's early exit; a failed write probe / EPERM signal / protected path all classify, while a dev run never blames the install location; and the installer posture (ADR-0262): assisted installer, per-user DEFAULT, per-machine (Program Files) allowed again - pinned as legal ONLY while build-desktop.yml carries the strict ADR-0261 boot gate (removing the gate turns this demo red)
	$(BUN) run desktop/scripts/demo_p_winboot_1.ts
.PHONY: demo-P-WINBOOT.2
demo-P-WINBOOT.2: ## P-WINBOOT.2 (ADR-0260): the permanent fix - the engine ships as a `bun build --compile` binary (bin/lucid-engine) that EMBEDS dev.ts (Bun never module-loads a .ts from a protected install dir) with native addons the only --external (loaded via the OS loader, fine from Program Files) and the renderer PREBUILT (no runtime Bun.build of .ts); dev.ts derives its base dir from execPath when compiled, main.ts spawns the binary in packaged mode (fallback to `bun run dev.ts`), and the demo BUILDS + BOOTS the real binary proving /api/health + prebuilt /app.js serve with nothing .ts loaded off disk
	$(BUN) run desktop/scripts/demo_p_winboot_2.ts
.PHONY: demo-P-WINBOOT.2C
demo-P-WINBOOT.2C: ## P-WINBOOT.2C (ADR-0261): the Program Files boot GATE - stages the packaged repo (or a source-built skeleton) into a Program Files-ACL location, denies the current user the specific write/delete rights (never generic W - that denies SYNCHRONIZE and EPERMs CreateProcess itself), PROVES the denial took, then requires the compiled bin/lucid-engine to answer /api/health and serve the prebuilt renderer bundle from the protected tree; wired STRICT into build-desktop.yml's Windows runner so the v1.12.0 brick class fails the build, never a user
	$(BUN) run desktop/scripts/demo_p_winboot_2c.ts
.PHONY: demo-portguard
demo-portguard: ## P-PORTGUARD.1 (ADR-0305): the engine port handshake - main only renders a health answer carrying its per-launch nonce, so a foreign process squatting the engine port fails LOUDLY with a copy/paste incident report (process name, pid, start date/time, command line), never a silent roll onto a stranger's UI
	$(BUN) run desktop/scripts/demo_portguard.ts
.PHONY: demo-portguard-2
demo-portguard-2: ## P-PORTGUARD.2 (ADR-0381): the engine cannot outlive its window - main hands it LUCID_MAIN_PID, it polls that pid and exits when the Electron main dies any way the quit handler cannot see (crash, Task Manager, app.exit, an updater), so an orphan can never keep port 5319 from the next launch; and a lost bind is a DIAGNOSIS (exit 48 + one plain line + the process holding the port) instead of an uncaught "Failed to start server" stack, ranked above the protected-location heuristic so a busy port is never blamed on the install folder. Proven LIVE: a real bind race and a real orphaning
	$(BUN) run desktop/scripts/demo_p_portguard_2.ts
.PHONY: demo-preview-open
demo-preview-open: ## P-PREVIEW.11 (ADR-0308): the agent's `preview_open` opens the panel again - omp's intent tracing rewrites a custom tool's ACP call title to the model's intent prose (and the update carries no tool-name field at all), so the old title match silently swallowed every preview; the tool now REPORTS ITSELF over its own token'd channel like preview_screenshot/inspect/act, best-effort so an unreachable or older desktop degrades instead of failing, and fail-closed so a refused target is never reported
	$(BUN) run desktop/scripts/demo_preview_open.ts
.PHONY: demo-release-identity
demo-release-identity: ## P-RELEASE.4 (ADR-0307): the release-identity gate - CI reads each artifact's EMBEDDED identity before upload (pkg bundle id + payload .app path + version out of the xar Distribution/PackageInfo, deb package name out of the gunzipped ar control member, rpm name out of the 96-byte lead, the updater feed's declared path because both flavors emit a file named latest.yml, filename stem for the rest) and FAILS the build on a mismatch; the demo proves the swap case - correct Agent filenames wrapping Creator bytes, invisible to every name check - plus fail-closed on an empty/missing dir and an unaccounted-for file
	$(BUN) run desktop/scripts/demo_release_identity.ts
.PHONY: demo-P-RELEASE.6
demo-P-RELEASE.6: ## P-RELEASE.6 (ADR-0447): Windows Authenticode through Azure Artifact Signing - runs both workflows' real Configure step on every secret combination (Azure wins, the .pfx is the fallback, secretless and non-Windows never switch it on) and resolves both Windows configs through electron-builder's own getConfig (signing off: no azureSignOptions; on: exact account/profile/timestamp + updater publisherName, Creator keeps Creator identity), and pins the appx publisher to the certificate subject; LUCID_DEMO_AZ=1 also checks the live profile's certificate
	$(BUN) run desktop/scripts/demo_p_release_6.ts
.PHONY: demo-P-RELEASE.7
demo-P-RELEASE.7: ## P-RELEASE.7 (ADR-0450): every RELEASED Windows build is signed by TECHLEAD 187 LLC, fail-closed - runs both workflows' real Configure step (a tag/publish_latest/beta_release run on Windows with no signer secret exits non-zero, Azure or the .pfx fallback satisfies it, a test dispatch may stay unsigned, macOS is only marked), proves win-signing.cjs throws on an unsigned release run directly and through electron-builder's own getConfig for both Windows configs, and pins one publisher identity (the certificate CN) on package.json author/appx/linux, the About source and the served renderer bundle
	$(BUN) run desktop/scripts/demo_p_release_7.ts
.PHONY: demo-P-RELEASE.10
demo-P-RELEASE.10: ## P-RELEASE.10 (ADR-0870): a signed Windows build leaves no unsigned .dll/.node/.pyd and keeps vendor signatures - Smart App Control blocked the unsigned pi_natives.win32-x64.node and the agent could not start; both Windows configs (electron-builder's own getConfig) carry the signUnsignedImages afterSign hook exactly when a signer is configured; the hook over a staged app of real files signs only the unsigned images, leaves Microsoft's and the PSF's files byte for byte and never touches resources/mxc (#735); no PE image in the packed trees has another extension; CI's verify-win-signatures.ps1 fails on an unsigned addon and on an MXC file not signed by Microsoft
	$(BUN) run desktop/scripts/demo_p_release_10.ts
.PHONY: demo-P-RELEASE.11
demo-P-RELEASE.11: demo-P-CHATFLEET.1 ## Stable release metadata, chat links and Fleet layouts
	$(BUN) test $(TEST_IGNORES) desktop/about.test.ts desktop/build/release_identity.test.ts desktop/renderer/release_notes.test.ts desktop/renderer/whats_new.test.ts tools/readme_images.test.ts
.PHONY: demo-office
demo-office: ## P-OFFICE.1 (ADR-0306): Word/Excel/PowerPoint through the pinned OfficeCLI binary as a GATED skill - the skill is version-pinned and forbids the piped `curl | bash` installer (which exec_policy independently classifies T4 always-prompt), exec_policy grades officecli by subcommand (view/get safe T0, create/add/set/remove/close T1, install/watch T2, an unknown verb fail-closed T3), and the live create -> add -> view outline -> view html -> close round-trip runs wherever the pinned binary is installed and prints a VISIBLE skip where it is not
	$(BUN) run desktop/scripts/demo_office.ts
.PHONY: demo-P-KG-INGEST.5
demo-P-KG-INGEST.5: ## P-KG-INGEST.5 (ADR-0264): the chat-history ingest can no longer hang and Stop always stops - ACP requests are bounded (timeout + signal) and drained when the omp child exits (an unanswered `initialize` used to freeze the import at 0/500 forever), cancel is checked per MESSAGE and reaches the extractor so an in-flight model call is interrupted rather than awaited, a wedged job is force-canceled after a grace period so single-flight releases and the user can retry without restarting, and the pill reports a silent run as STALLED instead of rendering a healthy-looking bar
	$(BUN) run desktop/scripts/demo_p_kg_ingest_5.ts
.PHONY: demo-P-EVAL.2
demo-P-EVAL.2: ## P-EVAL.2 (ADR-0187): the API-latency CAPTURE + PERSISTENCE pipeline - the GUI-side sink turns t_sent/t_first_token/t_end into a LatencySample appended to an append-only JSONL (the GUI opens the observer DB read-only), the frozen migration 0011 creates api_latency + eval_metrics + the latency_rollup view, the single-writer ingest loads the JSONL idempotently, and readLatencyCalls round-trips the rows back into evals.ts's ApiLatencyCall (ok-only) so rollupLatency + render stay the P-EVAL.1 source of truth
	$(BUN) run harness/scripts/demo_peval2.ts
.PHONY: demo-P-EVAL.3
demo-P-EVAL.3: ## P-EVAL.3 Part A (ADR-0187): the per-run eval-metrics PERSISTENCE pipeline - evalMetricsForTurn maps an observed turn to EvalMetrics (reuses P-CHAT.C + P-EVAL.1), the GUI-side sink flattens it to a sample + appends to an append-only JSONL keeping the honesty rule (a no-signal metric is null not 0, tier preserved), the single-writer ingest loads eval_metrics idempotently on run_id, and readEvalMetricsRows round-trips the rows back (NULLs + tiers intact) for the cross-run rollup
	$(BUN) run harness/scripts/demo_peval3.ts
.PHONY: demo-P-EVAL.3b
demo-P-EVAL.3b: ## P-EVAL.3 Part B (ADR-0187): the cross-run Model-Evaluation ROLLUP report (the /api/eval/rollup path) - the eval-metrics + latency JSONL ledgers ingest into a throwaway GUI-owned DuckDB, aggregateEvalMetrics rolls per model (means over runs-with-signal; a no-signal metric stays "no signal", never a fake 0), rollupLatency adds the per-model p50/p95, and the combined ASCII markdown (xychart-beta the viewer bar-ifies) saves as an `evals` brief; an empty ledger yields a friendly report, never an error
	$(BUN) run harness/scripts/demo_peval3b.ts
.PHONY: demo-P-REMOTE.1
demo-P-REMOTE.1: ## P-REMOTE.1 (ADR-0226/0227): the relay identity gate, offline - first-frame Firebase auth (never a URL param) against a local JWKS: premium/allowlisted admitted + E2E bytes stay opaque, expired/forged -> 4401, verified-but-unentitled -> 4403, silent socket reaped, anonymous self-host mode byte-identical
	$(BUN) run harness/scripts/demo_premote1.ts
.PHONY: demo-P-REMOTE.2
demo-P-REMOTE.2: ## P-REMOTE.2 (ADR-0226/0227): hosted-rendezvous transport - a real CollabSocket host presents a fresh token per connect (first frame) + opens on auth-ok, a host drop is HELD in grace so the guest stays up, the same account re-claims within grace (roster resent, delivery resumes, guest never reconnects), and a null token is terminal (no unauthenticated retry loop)
	$(BUN) run harness/scripts/demo_premote2.ts
.PHONY: demo-P-REMOTE.2b
demo-P-REMOTE.2b: ## P-REMOTE.2b (ADR-0226/0227): desktop wiring for the hosted rendezvous - MarketAuth renews a near-expiry Firebase ID token via the securetoken refresh exchange (fail-closed when signed out), and a CollabManager with a pwaBase relay mints PHONE-openable browser invites (PWA URL, secret in the fragment, write token when editing); no pwaBase keeps the legacy relay-host link
	$(BUN) run harness/scripts/demo_premote2b.ts
.PHONY: demo-P-REMOTE.2c
demo-P-REMOTE.2c: ## P-REMOTE.2c (ADR-0226/0227): backend token delivery - the renderer-pushed Firebase token lands in a RelayTokenCache the host CollabSocket reads via authToken; a live token authenticates + opens the room over a REAL gated relay, an empty cache / refused token FAILS CLOSED (never a silent unauthenticated connect), and a plain socket (un-gated default) still connects anonymously (unchanged)
	$(BUN) run harness/scripts/demo_premote2c.ts
.PHONY: demo-P-REMOTE.3
demo-P-REMOTE.3: ## P-REMOTE.3 (ADR-0226/0227): the phone guest PWA data path - a real CollabSocket+CollabGuest 'phone' (the exact modules the PWA bundles) authenticates to a REAL gated relay, goes live against a real CollabHost, and the pure pwa_view reducer/renderer folds the host's thinking + tool chips + streamed answer (hostile content escaped); host stop -> ended
	$(BUN) run harness/scripts/demo_premote3.ts
.PHONY: demo-P-REMOTE.4a
demo-P-REMOTE.4a: ## P-REMOTE.4a (ADR-0226/0227): the invite-link QR - a dependency-free byte-mode encoder renders a real invite link as a scannable QR (printed to the terminal + a self-contained SVG); asserts finder/timing/dark structure + a safe-to-inline SVG. The room key rides IN the link fragment, so scanning carries the E2E secret exactly like copying it
	$(BUN) run harness/scripts/demo_premote4a.ts
.PHONY: demo-P-REMOTE.6
demo-P-REMOTE.6: ## P-REMOTE.6 (ADR-0227): the paid Remote Access tier - over a REAL gated relay, a premium phone goes live (never shown Subscribe) while a verified-but-unentitled token is refused 4403 and the pure detector routes it to Subscribe; createRemoteCheckout opens a Stripe session fail-closed (null on error / no token); and a post-webhook refreshed token gains the `premium` claim so the phone recognizes entitlement + reconnects
	$(BUN) run harness/scripts/demo_premote6.ts
.PHONY: demo-P-REMOTE.8
demo-P-REMOTE.8: ## P-REMOTE.8 (ADR-0229): PWA composer image attachments + reconnect-status recovery - over a REAL relay an EDIT guest attaches validated image data URLs to a prompt; they arrive E2E-sealed at the host's onGuestPrompt (staged into the host composer -> model vision input, host-gated), image-only messages work, and a VIEW guest's image prompt is refused. Then a transient drop shows a reconnect note and the next live host frame CLEARS it - no more stale "connection lost" banner while streaming
	$(BUN) run harness/scripts/demo_premote8.ts
.PHONY: demo-P-REMOTE.9
demo-P-REMOTE.9: ## P-REMOTE.9 (ADR-0230): phone transcript - own-message echo + per-edit +/- diffstats + end-of-run engineering report, over a REAL relay. The host broadcasts a `tool` event carrying the edit's authored code; it arrives E2E and the guest folds it into a tool item with a +/- diffstat (same convention as the desktop chips); on `done` it builds a per-turn report (files + line counts + tool counts + model + context) rendered as mobile cards + copyable Markdown; the guest's own sent message is echoed locally
	$(BUN) run harness/scripts/demo_premote9.ts
.PHONY: demo-P-REMOTE.10
demo-P-REMOTE.10: ## P-REMOTE.10 (ADR-0233): out-of-band reconnect via a Google Drive relay-codes file - REAL WebCrypto over a mock Drive. A host writes the current EDIT reconnect link, PIN-encrypted, to the single `lucid_relay_codes` file (drive.file scope); at rest the file is CIPHERTEXT (the link is absent); a disconnected reader reads + decrypts with the PIN to recover the freshest link; a wrong PIN fails closed; a later reconnect appends a fresh code (newest wins); and the single file is shared with a teammate via a per-file writer permission (never the rest of the Drive). The drive.file OAuth consent is the only live-only step
	$(BUN) run harness/scripts/demo_premote10.ts
.PHONY: demo-P-REMOTE.10c
demo-P-REMOTE.10c: ## P-REMOTE.10c (ADR-0235): the phone PWA "get a reconnect code" READER - REAL WebCrypto over a mock Drive. A disconnected phone (drive.file token) reads the host's shared `lucid_relay_codes` file and resolves it via the `resolveReconnect` state machine: the right PIN recovers the freshest EDIT link, which normalizes LOSSLESSLY to a room fragment the PWA re-parses (room + key + write token) before reloading; locked (no PIN), wrong-PIN, expired, and empty all fail closed (never a link)
	$(BUN) run harness/scripts/demo_premote10c.ts
.PHONY: demo-P-PREVIEW-PWA.1
demo-P-PREVIEW-PWA.1: ## P-PREVIEW-PWA.1 (ADR-0237): send the desktop Preview panel to a phone guest (item C, slice 1). Proves the PURE path headlessly: the bandwidth-light downscale sizing (longest edge capped, aspect kept, never upscaled), and that a host `preview-snapshot` event folds into a tappable phone thumbnail whose image data URL is NEVER inlined into the transcript HTML (hydrated as an <img> property) and whose label is HTML-escaped; distinct snapshots keep stable ids across re-renders. Live capture (Electron capturePage) + broadcast + on-device display are Electron/deploy-gated
	$(BUN) run harness/scripts/demo_preview_pwa1.ts
.PHONY: demo-P-PREVIEW-PWA.2
demo-P-PREVIEW-PWA.2: ## P-PREVIEW-PWA.2 (ADR-0239): phone MARKUP on a preview snapshot + send-back (item C, slice 2). Proves the pure path: strokes are NORMALIZED to image space (clamped at the edges, resize/rotation-proof) and scale losslessly onto the natural-size composite; the on-screen pen and the composite pen share ONE width formula (ink parity); and the sent-back composite rides the SAME fail-closed P-REMOTE.8 attachment validation as a pasted image (PNG accepted, script-capable SVG refused). The finger ink + canvas composite are on-device
	$(BUN) run harness/scripts/demo_preview_pwa2.ts
.PHONY: demo-P-PREVIEW-PWA.3
demo-P-PREVIEW-PWA.3: ## P-PREVIEW-PWA.3 (ADR-0240): agent PWA-awareness / autodetect (item C, slice 3). While guests watch a Session Share the agent's prompt carries a TRUSTED preamble (counts only) so it can suggest broadcasting the Preview; proven: autodetect (no guests -> no block, rebuilt per turn), counts-only construction (a hostile guest NAME can never ride into the prompt - invariant #5), the composition rule (the MODEL sees preamble+prompt while the P-COLLAB.15 mirror + transcript keep the CLEAN prompt), and clamping of garbage counts
	$(BUN) run harness/scripts/demo_preview_pwa3.ts
.PHONY: demo-P-PWA-FOCUS.1
demo-P-PWA-FOCUS.1: ## P-PWA-FOCUS.1: tap a Process/lane on the phone and THAT lane becomes the live transcript. Real CollabHost + real CollabGuest over an in-memory wire (no relay, no sockets, no phone), with the lane traffic flowing through the real `laneEventToChatEvent`. Proves the bandwidth guarantee first: a guest that never sent `watch` receives ZERO lane frames on the wire, so N idle lanes never stream tokens at a phone on cellular. Then a lane `watch` is answered with that lane's replay (unicast `lane-sync`, so a lane that has worked for ten minutes does not open empty); lane events arrive through onLaneEvent tagged with their lane id and never touch the master transcript / context gauge / onEvent (not even a lane `done` carrying text); watch("master") unsubscribes so the lane goes silent again; two guests on two lanes get no crosstalk (the subscription is per peer); permission / auto-approved / status are dropped so a lane's approval ask never double-reports as conversation; and a `watch` from a peer that never sent `hello` is ignored fail-closed (no `lane-sync` replay, no subscription)
	$(BUN) run harness/scripts/demo_pwa_focus1.ts
.PHONY: demo-P-SHARE.2
demo-P-SHARE.2: ## P-SHARE.2 (ADR-0234): Session Share dock UI polish - the "Reachable at" bind list now defaults to a GUEST-ROUTABLE address (LAN IPv4, then IPv6) and sinks loopback (unreachable by a guest) to the bottom; IPv4 precedes IPv6 within each group; ordering is pure + non-mutating. And the cold-boot dock paints a SECRET-FREE cached snapshot INSTANTLY (never a blank Loading) then revalidates - the cache carries only the non-secret relay descriptor + serve status + a redacted P2P config, NEVER an invite link / room id / TURN credential and never a stale Live state
	$(BUN) run harness/scripts/demo_pshare2.ts
.PHONY: demo-P-SHARE.3
demo-P-SHARE.3: ## P-SHARE.3: mobile-safe invite links - the Share dock FEATURES the https phone/browser link (accent "Copy phone link" + QR), keeps the wss LUCID-to-LUCID link in a demoted "desktop only" row (muted field + "Copy desktop link"), and NEVER offers or QR-codes a wss (LAN) link to a phone - texting that both fails to join AND leaks roomId.secret into whatever HTTP server answers the host. classifyInviteLink (pure) is the single source of truth: pick the https link, discard a non-http(s) value, and flag an https link on a private/LAN/loopback host as same-network-only
	$(BUN) run harness/scripts/demo_pshare3.ts
.PHONY: demo-P-COLLAB.1
demo-P-COLLAB.1: ## P-COLLAB.1 (ADR-0192): the live-collaboration transport KEYSTONE - a host mints a room (id + 32B key + 16B write token) + a full/view invite link (roomId.base64url(secret), reusing omp's @oh-my-pi/pi-wire constants), SEALS a LUCID ChatEvent frame (AES-256-GCM, [12B IV][ct+tag]) + envelopes it with its peer id, and a guest holding the link unpacks + opens it end-to-end; the relay only ever sees opaque bytes (a wrong key can't open, a tampered byte fails the tag), and a view link is read-only. The relay client, host/guest, and Share UI are P-COLLAB.2-.4
	$(BUN) run harness/scripts/demo_pcollab1.ts
.PHONY: demo-P-COLLAB.2
demo-P-COLLAB.2: ## P-COLLAB.2 (ADR-0192): the relay CLIENT + the view-only broadcast HOST, proven end-to-end offline - an in-memory relay routes opaque envelopes between a REAL host CollabSocket (driven by a REAL CollabHost) and REAL guest sockets: a guest joins with a view link + hello, the host answers with a unicast E2E welcome (header + replayed transcript + roster), broadcasts live ChatEvents the guests open, a 2nd guest joins mid-stream and its state shows the folded context fill, and view-only is enforced host-side even for a full-token guest (Phase 1); the relay never sees plaintext. Fail-closed: a bad-key frame terminates the socket (no reconnect). The Share panel UI + guest join/render + guest-write are P-COLLAB.3
	$(BUN) run harness/scripts/demo_pcollab2.ts
.PHONY: demo-P-COLLAB.3
demo-P-COLLAB.3: ## P-COLLAB.3 (ADR-0192): the backend host LIFECYCLE (CollabManager) dev.ts wires to /api/collab/* + the /api/chat ChatEvent tap - a REAL CollabManager mints a room over an in-memory relay (self-hosted-default resolveRelay), a REAL guest socket joins with the view link + gets an E2E welcome, the manager taps live ChatEvents through to the guest (the passthrough), status reflects the roster, stop tears it down + sends bye, and start REFUSES when no relay is authorized (fail-closed - no self-hosted URL + public opt-in off). The Share panel UI + guest join/render + guest-write are the next slice
	$(BUN) run harness/scripts/demo_pcollab3.ts
.PHONY: demo-P-COLLAB.4
demo-P-COLLAB.4: ## P-COLLAB.4/.5 (ADR-0192): the read-only GUEST + the OPTIONAL embedded relay, end-to-end over REAL localhost WebSockets - LUCID starts its OWN relay (127.0.0.1, no third party), a real host (CollabSocket+CollabHost) + real guest (CollabSocket+CollabGuest) connect through it: the guest pastes the view link + gets an E2E welcome, the host's live ChatEvents stream host->relay->guest read-only, the roster tracks a 2nd guest join/leave, a guest to a nonexistent room is refused (fail-closed, relay saw only ciphertext), and stop tells the guest. The Join panel UI + the 'be the relay' toggle are the UI slice
	$(BUN) run harness/scripts/demo_pcollab4.ts
.PHONY: demo-P-COLLAB.12
demo-P-COLLAB.12: ## P-COLLAB.12 (ADR-0198): guest-WRITE over a real relay - a guest with EDIT access (full link + valid write token) drives the host: its prompt reaches onGuestPrompt (which in the app runs it in the host's omp session, where the fail-closed scan gate + exec/egress approvals still apply - the guest bypasses nothing) + onGuestAbort. A VIEW-only guest is refused BOTH client-side (sendPrompt returns false, never hits the wire) AND host-side (a hand-crafted raw prompt frame is refused with a read-only error, never runs). Token-gated + fail-closed
	$(BUN) run harness/scripts/demo_pcollab12.ts
.PHONY: demo-P-COLLAB.14
demo-P-COLLAB.14: ## P-COLLAB.14 (ADR-0228): edit-guest MODEL + already-used-FOLDER selection over a real relay - the host OFFERS its model + recent-folder allowlists to an EDIT guest only (a view guest is offered nothing); the guest picks either and it reaches onGuestSetModel / onGuestSetWorkspace (the app applies it through the host's OWN picker path - its UI + omp reconcile, and a folder switch restarts the agent in the new cwd). Fail-closed: a value/id NOT in the offered allowlist is guarded client-side AND refused host-side (never applied), and a folder is picked by an OPAQUE id the host resolves to a path locally - no arbitrary model id or filesystem path ever crosses the wire. host.setOptions rebroadcasts the live selection to edit guests
	$(BUN) run harness/scripts/demo_pcollab14.ts
.PHONY: demo-P-COLLAB.15
demo-P-COLLAB.15: ## P-COLLAB.15 (ADR-0231): LIVE user-turn mirroring over a real relay - the host broadcasts every user turn (its own + each guest's, attributed by `from`) so ALL participants see who typed what, in order. Two guests: the host's turn + a guest-attributed turn both reach BOTH guests live (view-only guests included), and a late joiner sees prior turns in the welcome replay
	$(BUN) run harness/scripts/demo_pcollab15.ts
.PHONY: demo-P-COLLAB.20
demo-P-COLLAB.20: ## P-COLLAB.20 (ADR-0242): the Join panel becomes a floating, NON-BLOCKING dock - watch (or drive, with an edit link) another LUCID while fully using your own. Proven headless on the pure chassis: the join dock persists geometry under its OWN key (independent of the Share dock), first-open lands beside the rails (never stacked on the share dock), stored shapes re-clamp to the live viewport, minimize round-trips, and it snaps with the exact P-SHARE.1 rules (one chassis). Multi-join orchestration = P-COLLAB.21
	$(BUN) run harness/scripts/demo_pcollab20.ts
.PHONY: demo-P-COLLAB.19
demo-P-COLLAB.19: ## P-COLLAB.19 (ADR-0241): dual invite links - ONE room, TWO capabilities. An edit share mints the EDIT link (+ phone twin, write token: can drive) AND the VIEW-ONLY link (+ phone twin, key only: watch, never write) so different guests get different access to the same live session; all four forms open the same room + E2E key; a view-only share and the legacy (no-PWA) browser form never mint an edit-capable link. Host-side refusal of a view guest's write: demo-P-COLLAB.12
	$(BUN) run harness/scripts/demo_pcollab19.ts
.PHONY: demo-P-COLLAB.11
demo-P-COLLAB.11: ## P-COLLAB.11 (ADR-0197): WebRTC signaling over the relay - the SDP offer/answer + trickled ICE route host<->guest as `signal` frames through the relay's peer routing (signal to peer 0 -> host; to the guest's peer id -> guest), a `signal` frame is recognized by the demux (session handlers ignore it), and close is terminal. This SignalingChannel is what WebRtcTransport consumes before the peers go DIRECT P2P (RTCPeerConnection is renderer-only, so the DataChannel itself is preview-verified)
	$(BUN) run harness/scripts/demo_pcollab11.ts
.PHONY: demo-P-COLLAB.22
demo-P-COLLAB.22: ## P-COLLAB.22 (ADR-0847): hosting a share follows the managed relay policy - boots the real engine (temp HOME, own port, temp LUCID_MANAGED_CONFIG with allowedRelays) and calls /api/collab/*: an unlisted relay is refused with the join path's reason (start and the direct peer-to-peer status), a listed relay hosts, and this device's loopback relay hosts
	$(BUN) run harness/scripts/demo_pcollab22.ts
.PHONY: demo-P-COLLAB.9
demo-P-COLLAB.9: ## P-COLLAB.9 (ADR-0195): the STANDALONE relay broker (tools/relay) - spawns `bun run tools/relay/serve.ts` as a separate process exactly like a jumpbox/systemd would, waits for /healthz, then connects a REAL host + REAL guest THROUGH the deployed process (hello->welcome->live event->bye), and confirms /healthz reflects the live room + peer counts (never content). Validates the deployable, not just the in-process library. Self-contained (no npm deps); deploy on an office server / Ubuntu 24 jumpbox / DGX Spark
	$(BUN) run harness/scripts/demo_pcollab9.ts
.PHONY: demo-P-GPUFIX.1
demo-P-GPUFIX.1: ## P-GPUFIX.1 (ADR-0246): zombie-SID GPU-sandbox self-heal (electron/electron#51761) - on the 2nd fatal GPU child death BEFORE the first window renders, main.ts relaunches with --disable-gpu-sandbox (renderer sandbox intact) and persists a userData flag (survives the NSIS reinstall that re-inherits the zombie SID); a sandbox-off instance NEVER relaunches again (loop guard), post-render GPU crashes and normal lifecycle exits are ignored, the engine.log line self-diagnoses (0xC0000022 + the issue + the switch), and dev.on("error") tees a spawn failure into engine.log instead of swallowing it
	$(BUN) run desktop/scripts/demo_p_gpufix_1.ts

.PHONY: demo-P-COLLAB.6
demo-P-COLLAB.6: ## P-COLLAB.6 (ADR-0193): enterprise/MDM governance for the embedded relay - fail-closed + absolute allowlisting. Unmanaged = the user's call; a managed allowServe:false FORBIDS hosting (startRelayServer THROWS, no listener); under management a LAN/0.0.0.0 bind is REFUSED unless it's on the absolute host:port allowlist (localhost always ok); allowedRelays whitelists which relay endpoints a user may connect to (malformed fails closed). The 'be the relay' toggle UI reads this + managedLocks.collab
	$(BUN) run harness/scripts/demo_pcollab6.ts
.PHONY: demo-P-TRAINER.1
demo-P-TRAINER.1: ## P-TRAINER.1 (ADR-0252/0255): the pure interview engine over the WMO coverage map - a scripted extraction session opens with a SCENARIO probe, asks ONE question at a time (a second nextQuestion re-issues the pending one), chases deviation cues with capped five-whys followups before returning to the map, never re-asks L3-confirmed ground, and past the session cap it closes with a visible-progress recap instead of asking on
	$(BUN) run harness/scripts/demo_p_trainer_1.ts
.PHONY: demo-P-TRAINER.2
demo-P-TRAINER.2: ## P-TRAINER.2 (ADR-0253/0254): migration 0012 applies to kb_graph.duckdb and the trainer contract holds - the 13-objective WMO coverage map installs with stable ids (re-install is a no-op), knowledge units are APPEND-ONLY (a correction mints a successor + tombstones the original; the live set excludes it), and every trainer_* lifecycle event is in the frozen EventName contract while a typo'd one raises (invariant #8)
	$(BUN) run harness/scripts/demo_p_trainer_2.ts
.PHONY: demo-P-TRAINER.3
demo-P-TRAINER.3: ## P-TRAINER.3 (ADR-0254): the distiller is fail-closed at EVERY gate - a clean answer becomes an untrusted unit carrying its content_artifacts provenance; PII is redacted to typed placeholders BEFORE the model or the artifact store see the span (a raw SSN never lands anywhere) and a hard hit stores the unit QUARANTINED; a poisoned span mints NO unit; a DEAD scanner blocks capture (invariant #3), never passes
	$(BUN) run harness/scripts/demo_p_trainer_3.ts
.PHONY: demo-P-TRAINER.4
demo-P-TRAINER.4: ## P-TRAINER.4 (ADR-0254): teach-back confirmation IS the promotion approval - confirming a recited unit records the EXISTING promotion_approve approval_events action and promotes through promoteFactGated (keystone #2 untouched) with the fact keeping its artifact provenance, while a quarantined-source unit is REFUSED the one-click confirm and promotes nothing (the standard quarantine-release flow is the only path)
	$(BUN) run harness/scripts/demo_p_trainer_4.ts
.PHONY: demo-P-TRAINER.5
demo-P-TRAINER.5: ## P-TRAINER.5/.6 (ADR-0253/0255): the CLOSED flywheel + the extraction pack - one sitting runs extract (planner scenario) -> distill (fail-closed capture) -> teach back (confirm = promote, coverage visibly moves) -> a trainee quiz generated ONLY from confirmed units with source-unit citations -> a trainee miss re-opens the objective as an extraction target; then the signed lkgpack manifest carrying the coverage_map verifies, and a tampered coverage_map breaks the signature (refused)
	$(BUN) run harness/scripts/demo_p_trainer_5.ts
.PHONY: demo-P-MAINT.1
demo-P-MAINT.1: demo-maintainer ## Alias for demo-maintainer (P-MAINT.1)
.PHONY: demo-maintainer
demo-maintainer: ## P-MAINT.1: the Maintainer Agent spike - an OS-SCHEDULED agent that periodically re-reviews a repo it owns. Sweeps THIS repository's own manifests (npm/pypi/cargo/go), asks OSV (the official CVE+GHSA aggregator, no API key, edge-first) which pinned versions are known-vulnerable, hydrates each hit for its official ids + CVSS severity + the FIXED version, rebuilds a CycloneDX 1.5 SBOM and diffs it against the baseline under .omp/maintainer/, then renders the GitHub issue (markdown), the Azure DevOps work item (HTML in System.Title/System.Description/System.Tags, because ADO does not render markdown), and the PR body it WOULD file - plus this host's exact OS-native registration (schtasks / launchd plist / systemd user timer + crontab) whose registered command is the wrapper that runs the fail-closed `lucid check` preflight FIRST, never omp. Also forces the OFFLINE path in-process (unreachable host, same timeout) proving an unreachable feed degrades to a pinned "advisory feed unavailable" coverage gap, never to a silent clean report. DRY RUN: files nothing, writes only the SBOM baseline
	$(BUN) run harness/scripts/demo_maintainer.ts
.PHONY: demo-P-PLATFORM-UPGRADE-WALKTHROUGHS
demo-P-PLATFORM-UPGRADE-WALKTHROUGHS: ## Recovery portion: real HTTP transport faults, same-turn identity, observer lifetime and frontend restoration; no model credentials or active-engine restart
	$(BUN) test ./desktop/renderer/ndjson_stream.test.ts ./desktop/renderer/turn_restore.test.ts ./desktop/turn_recovery.test.ts ./desktop/chat_stream.test.ts
.PHONY: demo-P-PREVIEW-STICKY-PDF
demo-P-PREVIEW-STICKY-PDF: ## Session-state gate; real browser race proof additionally uses desktop/scripts/demo_preview_sticky_pdf.mjs with an isolated QA page
	$(BUN) test ./desktop/renderer/preview_session.test.ts
.PHONY: demo-P-PREVIEW-DISMISSAL
demo-P-PREVIEW-DISMISSAL: ## Live-endpoint isolation and state gate; real renderer dismissal scenarios additionally run via verifyPreviewSession on an isolated QA page
	$(BUN) test ./harness/omp/preview_extension_isolation.test.ts ./desktop/renderer/preview_session.test.ts

.PHONY: demo-P-PREVIEW-YOURS-PAN
demo-P-PREVIEW-YOURS-PAN: ## Companion syntax/isolation gate; actual drag proof: verifyPreviewPan(page, fixturePath) in desktop/scripts/demo_preview_pan.mjs on an isolated Chromium page
	node --check desktop/scripts/demo_preview_pan.mjs
	$(BUN) test ./harness/omp/preview_extension_isolation.test.ts ./desktop/renderer/preview_session.test.ts

.PHONY: demo-P-GATE-PATH.1
demo-P-GATE-PATH.1: ## P-GATE-PATH.1 (ADR-0356): the packaged engine handed omp `B:\~BUN\harness\omp\security_extension.ts` (Bun's VIRTUAL compiled root) on every spawn, so omp logged "Cannot find module" and ran UNGATED while every surface reported healthy. Proves: a virtualized source dir falls through to the on-disk binary's repo (Windows AND posix shapes), the probe tests the gate KEYSTONE not a bare root, a throwing probe is a failed probe, an unresolvable install is unproven + names every path tried, every omp -e asset acp_backend names is really on disk, the refusal is diagnosable from its own message, a gate-less argv refuses a fleet lane BY NAME and leaves no orphan lane, and the forbidden `join(import.meta.dir, "..")` cannot return to any of the four files whose paths cross a process boundary (comment-stripped, with a guard against the stripper going vacuous)
	$(BUN) test ./desktop/repo_root.test.ts ./desktop/fleet_lanes.test.ts ./harness/launcher/lucid_acp.test.ts

.PHONY: demo-P-OMPPROBE.1
demo-P-OMPPROBE.1: ## P-OMPPROBE.1: the security gate still sees every tool call - real omp acp, fake model, real gate, proof by files on disk; run it on a new omp version before raising the pin (OMP=x.y.z)
	$(BUN) run harness/omp/gate_probe/run.ts $(if $(OMP),--omp $(OMP))

.PHONY: demo-P-OMP-BOOT.1
demo-P-OMP-BOOT.1: ## P-OMP-BOOT.1 (ADR-0357): the v2.2.0 install shipped an omp shim it never proved runnable. `runtime.ts:findOmp()` was `firstExisting([...])` and the packaged shim ALWAYS exists, so needsBootstrap() said there was nothing to do and LUCID_OMP_BIN could name a path nobody had run. (ADR-0358 corrects the attribution: this was a real defect but the field outage was the 6s probe budget, see demo-P-OMP-BOOT.2.) Proves: main's install candidates ride the ONE probed resolver (ordered after envBin, deduped, null/blank dropped), an existing-but-unrunnable bundled shim loses to a managed one, nothing-runnable reports UNPROVEN so provisioning actually runs, the boot report NAMES every path tried and carries the remedy with no stack frames or credential-shaped strings, isOmpSpawnFailure recognizes all three real v2.2.0 messages plus the v2.0.0 target shape while NEVER swallowing an unrelated ENOENT/EPERM (a first pass matched `.omp\agent\agent.db` and would have hidden real errors), and a source guard that runtime.ts cannot return to existence-based resolution or to prepending a relative dir onto the agent's PATH
	$(BUN) test ./desktop/omp_bin.test.ts

.PHONY: demo-P-OMP-BOOT.2
demo-P-OMP-BOOT.2: ## P-OMP-BOOT.2 (ADR-0358): the REAL cause of the reported v2.2.0 outage, and the correction to ADR-0357's attribution. The capability probe had a 6 SECOND budget; the bundled omp is a shim over a 98 MB bun loading a large cli.js, so a cold antivirus-scanned launch on a 15 W laptop exceeds it. The resolver counted that timeout as a REJECTION and fell through to a bare `omp` a packaged install does not have, then cached it for the session: the field log shows 10 of 21 boots from ONE install declaring omp unrunnable while 11 ran it fine, plus 192 identical spawn stacks. Proves: a timeout is its own verdict and the slow candidate is USED (never degraded to the bare name), a candidate that actually answers still wins over a slow one, the first timeout wins in candidate order, a timed-out path is never listed as rejected, a genuine all-fail still reports not-proven, the bun and node verdict rules agree on exit 0 / non-zero / killed-with-no-exit / ETIMEDOUT while ENOENT stays a REAL failure, and source guards that runtime.ts keeps the shared budget (no local 6000) and treats indeterminate as usable
	$(BUN) test ./desktop/omp_bin.test.ts ./desktop/about.test.ts

.PHONY: demo-P-JEV.1
demo-P-JEV.1: ## P-JEV.1 (ADR-0374): Jev / TypeSafe judgment backend in Settings. The TypeSafe key card (same masked plumbing as ElevenLabs, excluded from every chat-model surface), the auto | typesafe | llm select for omp providers.judgmentProvider, delivered as a LUCID --config overlay rewritten at every omp spawn (master, util, fleet lane) from the stored choice + the LIVE AskSage lock: lockdown pins llm because a judgment ships session state to api.typesafe.ai. Proves the env name + enum against the pinned omp package bytes, the hub/count exclusion, the store round-trip, the clamp, and the overlay bytes flipping with the lock.
	$(BUN) test $(TEST_IGNORES) desktop/judgment_policy.test.ts
	$(BUN) run desktop/scripts/demo_p_jev_1.ts

.PHONY: demo-P-ACCT.1
demo-P-ACCT.1: ## P-ACCT.1 (ADR-0375): named multi-account providers. Several OAuth subscriptions and named API keys per provider, switchable from nested accordion cards in Settings and the Provider Hub. Switching rides omp's own soft-disable column (LUCID's cause only, never a row omp disabled itself) because omp auto-selects among active rows and stored OAuth outranks an env key. Proves derivation, lossless park/unpark on a real sqlite vault, key-switch parking, rename/remove, and the served renderer markers.
	$(BUN) test $(TEST_IGNORES) desktop/account_policy.test.ts
	$(BUN) run desktop/scripts/demo_p_acct_1.ts

.PHONY: demo-P-UX-JEV.1
demo-P-UX-JEV.1: ## P-UX-JEV.1 (ADR-0376): the link that restarted the front end, one LUCID sprite, one arcade control row, and the Jev guide. A link in a Preview guide could navigate the top frame, and did-fail-load then reloaded the whole window, destroying the user's unsent prompt. Navigation is now refused at the app window and links are handed to the OS browser; the injected preview shim asks the HOST to open one (fragments still work, non-web schemes refused) with no widening of the sandbox. The stage's second static ninja is gone, the composer runner yields to the arcade, its top lane runs the arcade gait, and he reacts to hover/click. Mini games reuse the ONE toolbar row, so Exit no longer stacks over Start. Proves all of it plus the served renderer bytes.
	$(BUN) test $(TEST_IGNORES) desktop/navigation_policy.test.ts desktop/renderer/mascot_runner.test.ts desktop/guides.test.ts desktop/preview_bridge.test.ts
	$(BUN) run desktop/scripts/demo_p_ux_jev_1.ts

.PHONY: demo-P-JEV.2
demo-P-JEV.2: ## P-JEV.2 (ADR-0377): Jev in the chat. omp answers typed judgments out of band and records none of them, so the user could never see whether Jev was used. A new in-process omp extension wraps pi-ai NativeJudge / TextJudge (the only place the question, the typed answers with probabilities, the backend, the latency and any error exist), AWAITS a token-d loopback POST so the desktop has each report before omp acts on the answer, and the chat draws a per-turn judgment window with one table per judgment (question / answer + probability bars / confidence, backend, ms, judged state). A turn with no judgment while Jev is configured gets a quiet "Jev not consulted" note; an unconfigured Jev shows nothing. Proves the wrap on the real classes, the ordering, the fallback capture, the master-only relay, the active gate and the served bytes.
	$(BUN) test $(TEST_IGNORES) harness/judgment/trace.test.ts harness/omp/judgment_extension.test.ts desktop/judgment_policy.test.ts
	$(BUN) run desktop/scripts/demo_p_jev_2.ts

.PHONY: demo-P-JEV.3
demo-P-JEV.3: ## P-JEV.3 (ADR-0378): name Jev for the agent. "Use JEV" produced "I am not sure what JEV refers to" and an idle Jev because nothing in the prompt said Jev is reached through eval judge(). A new frozen layer-3 policy (PREFIX_VERSION 10 -> 11) names Jev / JEV / TypeSafe as the typed-judgment engine behind judge(state, questions), tells the agent to call it on request and to report the typed answer, and points at Settings > Judgment when the chat-model fallback answered. Proves the steer is in the frozen prefix, that the prefix still changes only with the version, and that the live chat append chain, the audit mirror and the 8-policy list agree byte for byte.
	$(BUN) test $(TEST_IGNORES) harness/prompt/assembler.test.ts harness/prompt/prompt_audit.test.ts

.PHONY: demo-P-JEV.4
demo-P-JEV.4: demo-P-JEV.3 ## P-JEV.4 (ADR-0379): the Jev browser action policy, a TypeScript port of browser-use/jev-ultrafast. One new tool, browser_run, drives the already-open visible agent window toward a goal: an isolated-world DOM snapshot becomes an indexed element table, ONE typed judgment picks the operation plus a speculative target per operation, only the matching head executes through the existing sendInputEvent path, freshness guards refuse a stale decision, and every typed string is a value the calling agent supplied by name (no text-generating model, page content never becomes text). Proves the action space, the question heads, the fail-closed validation, the scripted loop through the real tool, the dev routes and main executor in the bytes, and the skill's discoverability.
	$(BUN) test $(TEST_IGNORES) harness/browser_policy.test.ts harness/omp/browser_extension.test.ts desktop/browser_snapshot.test.ts desktop/browser_control.test.ts
	$(BUN) run desktop/scripts/demo_p_jev_4.ts

.PHONY: demo-P-SESS.3
demo-P-SESS.3: ## P-SESS.3 (ADR-0380): past sessions load again on omp 18. The title slot omp 18 writes as line one of every session file hid the session record from a reader that trusted line one; one scanning sessionRecord() now resolves every transcript's id, proven by a fixture carrying the real omp 18 header.
	$(BUN) test $(TEST_IGNORES) desktop/sessions_index.test.ts desktop/sessions.test.ts

.PHONY: demo-P-PORTGUARD.3
demo-P-PORTGUARD.3: demo-portguard-2 ## P-PORTGUARD.3 (ADR-0382): reap our OWN orphaned engine after a warning. ADR-0381 refused to kill an arbitrary listener; this draws the line on the owner probe's evidence (process name lucid-engine, its image path, or the bun run desktop/dev.ts fallback), names the process in a dialog, and ends its tree only on the user's Stop. Both directions pinned: a stranger's bun server.ts and a name that merely contains lucid-engine are never reaped.
	$(BUN) test $(TEST_IGNORES) desktop/orphan_engine.test.ts desktop/port_guard.test.ts desktop/engine_boot.test.ts

.PHONY: demo-P-MODEL.4
demo-P-MODEL.4: ## P-MODEL.4 (ADR-0383): GPT-6 Sol and Luna. omp 18.2.7 -> 18.2.10 carries both ids natively; LUCID adds the cataloged prices (Astra 10/50, Sol 2/10, Luna 0.10/0.50), the 1M windows and cards, an Astra > Sol > Luna fresh-install order, and pins the Regular/Max walk across the three tiers.
	$(BUN) test $(TEST_IGNORES) desktop/model_pricing.test.ts desktop/renderer/model_families.test.ts desktop/renderer/agent_flow.test.ts desktop/startup_model.test.ts harness/prompt/prefix_compaction.test.ts

.PHONY: demo-P-MODEL.6
demo-P-MODEL.6: ## P-MODEL.6 (ADR-0422): Claude Sonnet 5.5 on omp 18.4.4. The six-package pin moves 18.2.10 -> 18.4.4 (three API moves: keys.setRuntime, cfg*.override, JudgeDeps.purpose); LUCID adds Sonnet 5.5's $2/$10 row on every route spelling, the 1M window, a card, and a default rank above Sonnet 5 below every flagship. R-07 re-pinned: StepFun gates behind the China-origin ACKNOWLEDGE and never resolves in lockdown; omp's on-device apple provider lists on darwin only (providerAllowedOnPlatform, engine platform via build-info).
	$(BUN) test $(TEST_IGNORES) harness/omp/provider_catalog.test.ts harness/prompt/prefix_compaction.test.ts harness/testing/echo.test.ts harness/prompt/prompt_audit.test.ts harness/omp/browser_extension.test.ts harness/hooks/quarantine_hook.test.ts desktop/model_pricing.test.ts desktop/renderer/model_families.test.ts desktop/renderer/agent_flow.test.ts desktop/startup_model.test.ts desktop/checker_model.test.ts desktop/build_flavor.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-MXC.1
demo-P-MXC.1: ## P-MXC.1 (ADR-0441): Microsoft eXecution Container behind the sandbox seam, Windows first. The pinned, hash-verified `wxc-exec.exe` (staged by `bun run mxc`, bundled under <resources>/mxc) is tried before the first-party helper; the request rides in an engine-only file passed as --config (P-SANDBOX.21, ADR-0826 amendment 2: it carries the agent's tokens, so never argv), the command as a vector; proxy env rides inside the request; raw egress is in no mapping; mediated mode on the AppContainer tier runs under the helper's moniker so ADR-0174's one loopback exemption serves both. The executor's own --probe gates the offer: pending host prep (system-drive metadata, NUL device) keeps MXC unoffered and the Security panel grows "Prepare host (administrator)", one UAC prompt for all three steps. Proves a-f and i on the REAL executor where staged, the seam order and the posture everywhere.
	$(BUN) test $(TEST_IGNORES) harness/runs/sandbox_mxc.test.ts harness/runs/sandbox_exec.test.ts desktop/mxc_runtime.test.ts desktop/sandbox_control.test.ts desktop/sandbox_status.test.ts desktop/renderer/sandbox_panel.test.ts harness/adr_numbering.test.ts
	$(BUN) run harness/scripts/demo_p_mxc_1.ts

.PHONY: demo-P-PROV.3
demo-P-PROV.3: ## P-PROV.3 (ADR-0444): OpenAI sign-in by device code. The OpenAI card offers "Connect with a device code" beside the redirect sign-in, running omp's `openai-codex-device` alias (no loopback :1455, the fix for a blocked callback or a proxy 403). The engine reads the one-time code with the guarded parser from issue #490 (ANSI stripped, only a standalone code AFTER the official instruction, bounded across chunks, URL allowlisted to auth.openai.com), files the credential under openai-codex, and the card shows the code large with Copy and Open; nothing is pasted back. Proven on the real broker in a browser smoke.
	$(BUN) test $(TEST_IGNORES) desktop/device_code.test.ts desktop/auth_status.test.ts desktop/auth_vault.test.ts desktop/oauth_failure.test.ts desktop/renderer/provider_hub.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-MODEL.7
demo-P-MODEL.7: ## P-MODEL.7 (ADR-0442): Claude Haiku 5.5 on omp 18.8.6. The six-package pin moves 18.4.4 -> 18.8.6 (no API moves; one packaging re-include for omp's archive declarations.d.ts); LUCID adds Haiku 5.5's $0.10/$0.50 row on both route spellings, the 1M window, a card, and it becomes the recommended checker when listed. R-07 re-pinned at 85 ids: factory-droid and snowflake listed as allied aggregators, helmcode's bare `glm5.3` gates behind the China-origin ACKNOWLEDGE. The omp-compat probe recognizes the ADR-0422 override spelling again (issue #491), proven by migrating the real regression file.
	$(BUN) test $(TEST_IGNORES) harness/omp/provider_catalog.test.ts harness/prompt/prefix_compaction.test.ts harness/testing/echo.test.ts harness/prompt/prompt_audit.test.ts desktop/model_pricing.test.ts desktop/renderer/model_families.test.ts desktop/renderer/agent_flow.test.ts desktop/startup_model.test.ts desktop/checker_model.test.ts desktop/packaged_boot.test.ts harness/adr_numbering.test.ts
	node -e 'import("./.github/scripts/omp-compat.mjs").then(m=>{const fs=require("fs");const src=fs.readFileSync("harness/prompt/prefix_compaction.test.ts","utf8");const cur=m.currentPin(JSON.parse(fs.readFileSync("package.json","utf8")),src);const out=m.migrateCandidateSource(src,cur,"99.0.0");if(!out.includes("const SUPPORTED_OMP = \"99.0.0\";"))throw new Error("probe migration lost the pin");console.log("omp-compat probe migrates the override-form regression from "+cur+" OK")})'
	$(BUN) run harness/scripts/demo02_prefix_hash.ts

.PHONY: demo-P-MODEL.8
demo-P-MODEL.8: ## P-MODEL.8 (ADR-0448): Gemini 4 Argon is the Gemini flagship (capability tier 2, first in the Gemini section, $4/$20 standard-rate estimate, exp 5 card) and Gemini 3.8 Flash is the Gemini default (the one exempt small-tier curated entry). A direct Gemini session's omp Thinking / Architect / Subtask roles (slow, plan, task) resolve to Argon, then the session's Flash, via a per-spawn --config overlay; Claude/GPT sessions, lockdown and an org deny get none. Live discovery self-skips without a GEMINI_API_KEY.
	$(BUN) test $(TEST_IGNORES) desktop/model_roles.test.ts desktop/model_pricing.test.ts desktop/renderer/model_families.test.ts desktop/checker_model.test.ts desktop/startup_model.test.ts desktop/renderer/agent_flow.test.ts harness/adr_numbering.test.ts
	$(BUN) run desktop/scripts/demo_p_model_8.ts

.PHONY: demo-P-SCHED.1
demo-P-SCHED.1: ## P-SCHED.1 + .2 (ADR-0443, issue #497): scheduled jobs that wake a Fleet lane while the operator is away. A pure local-time cron (Vixie day rule, @hourly/@daily/@weekly, DST-safe), a 0600 per-user job store (created disarmed, 60 min cap, missed = run once within 2 h), and a 30 s scheduler that prompts a live idle lane through its queue, waits on a busy one, brings a gone lane back from the ledger, applies the job's auto-mode snapshot only for the run, cancels at the cap, and suspends a job whose folder is gone. The rail gains a Jobs tile after LUCID points with a 7-day by hour hover and a sheet (add / arm / run now / history / delete); /api/jobs* is UI-token only. Proves cron, store, scheduler over fakes, and the tile/hover builders.
	$(BUN) run harness/scripts/demo_p_sched_1.ts
	$(BUN) test $(TEST_IGNORES) desktop/cron.test.ts desktop/scheduled_jobs.test.ts desktop/renderer/jobs_view.test.ts desktop/origin_guard.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-WAKE.1
demo-P-WAKE.1: ## P-WAKE.1 (ADR-0483, issue #765): an OS or cloud scheduler wakes LUCID through `lucid job wake <id> --trigger <name>` (the nonce comes from the 0600 job store, never argv), which never starts omp. The engine fires only an armed, unedited job presenting its arm-time nonce inside the wake window, through the scheduler's own fire path (the gate in-process); unknown, disarmed, edited, stale, forged, already-running and managed-off wakes are refused with an audit row and run nothing. Arming registers a launchd / systemd / Task Scheduler task two minutes early; disarm disables it, delete removes it. Cloud templates call the same command. Live proofs are opt-in: LUCID_WAKE_LIVE_LAUNCHD=1 (macOS, throwaway HOME) and LUCID_WAKE_LIVE_ENGINE=1 (isolated engine on 7888).
	$(BUN) run harness/scripts/demo_p_wake_1.ts
	$(BUN) test $(TEST_IGNORES) desktop/job_wake.test.ts desktop/job_wake_claims.test.ts desktop/job_wake_guards.test.ts desktop/job_wake_accept.test.ts desktop/job_wake_review.test.ts desktop/job_os_task.test.ts desktop/os_schedule.test.ts desktop/os_schedule.win32.test.ts desktop/scheduled_jobs.test.ts desktop/engine_discovery.test.ts desktop/renderer/jobs_view.test.ts harness/launcher/job_cli.test.ts harness/launcher/job_cli_accept.test.ts harness/maintainer/os_schedule.test.ts harness/security/gate.failclosed.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-LEGIBLE.1
demo-P-LEGIBLE.1: ## P-LEGIBLE.1 (ADR-0384, issue #302): legible to Defender / Agent 365 without a content path. Each launch writes a metadata-only local-agent manifest (Defender's vendor / relatedProcess / autoApprove / mcpServers / localMcps vocabulary) to userData; MCP entries keep only name, type, URL origin or command basename, so no header, arg, env, path or query can leak. No hook seam, no listener, gate untouched.
	$(BUN) test $(TEST_IGNORES) desktop/local_agent_manifest.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-LEGIBLE.2
demo-P-LEGIBLE.2: ## P-LEGIBLE.2 (ADR-0437, issue #302): the Defender / Agent 365 runbook corrected against Microsoft's sources (Entra Agent ID matters to Global Secure Access, not the Defender inventory; Shadow AI is a fixed catalog; Agent Registration API is Global-cloud only). Docs only: re-proves the metadata-only manifest shape and ADR numbering, gate untouched.
	$(BUN) test $(TEST_IGNORES) desktop/local_agent_manifest.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-SWITCH.1
demo-P-SWITCH.1: ## P-SWITCH.1 (ADR-0403, issue #390): opening a session never stops the running one unless you choose to. /api/session/load and /api/newSession answer 409 while Main is busy (turn, goal loop, automation) unless force; the sidebar and New session ask first and offer Open as a spoke (session resumed in a lane, composer attached) or Stop it and switch. A session a live spoke holds attaches to that spoke instead of loading a second copy. Proves the busy predicate on the real backend over the fake agent, the switch plan, and the sheet wording.
	$(BUN) test $(TEST_IGNORES) desktop/renderer/session_switch.test.ts desktop/acp_backend_recovery.test.ts desktop/renderer/composer_target.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-SWITCH.2
demo-P-SWITCH.2: demo-P-SWITCH.1 ## P-SWITCH.2 (ADR-0404, issue #390): one omp session, one owner. /api/session/load, /api/recovery/resume and /api/session/delete refuse a session a live spoke holds (409 heldBy, no override); a lane spawn or respawn refuses a session Main or another live lane holds, and creates nothing. /api/sessions stamps where each session is live and the sidebar shows it in the orbit colors. Proves the rule, the refusals against the real lane manager over the fake ACP agent, and the badge wording.
	$(BUN) test $(TEST_IGNORES) desktop/session_owner.test.ts desktop/fleet_lanes.test.ts desktop/renderer/session_switch.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-INTERJECT.5
demo-P-INTERJECT.5: ## P-INTERJECT.5 (ADR-0414): "Push not delivered" on an attached spoke. Notes no tool step picked up (attach / release notes on an idle spoke) now ride the target's next prompt instead of filling the 8-note cap across turns; a live push to an idle or unknown target is refused with a typed code; the toast quotes the engine's reason and the text is sent, staged or put back, never dropped. Proves it against the real lane manager over the fake ACP agent.
	$(BUN) test $(TEST_IGNORES) desktop/interject_delivery.test.ts desktop/interject_store.test.ts desktop/renderer/queue_model.test.ts harness/adr_numbering.test.ts
.PHONY: demo-P-JEV.5
demo-P-JEV.5: ## P-JEV.5 (ADR-0416): the Judge fixed, None by default, and no local model that failed more than once. omp 18.2.10 answers judgments through its `judge` model role; LUCID's legacy providers.judgmentProvider overlay was migrated into that role, whose default chain resolved `@tiny` through omp's smol priority patterns to the DGX local provider (dgx-spark/glm-5.3-flash), and a timeout there ended every judgment. LUCID now writes the role explicitly (none = no judge model, the default; llm = local providers then the chat model; typesafe/auto = Jev first), counts failed judgments per LOCAL model and bans it from the second on (left out at the next spawn, refused in-process at once). Proves it against omp's real Settings loader and role resolver, then the ledger and the in-process breaker.
	$(BUN) run desktop/scripts/demo_p_jev_5.ts
	$(BUN) run desktop/scripts/demo_p_jev_1.ts
	$(BUN) test $(TEST_IGNORES) desktop/judgment_policy.test.ts harness/judgment/judge_bans.test.ts harness/omp/judgment_extension.test.ts harness/adr_numbering.test.ts
.PHONY: demo-P-BROWSER.4
demo-P-BROWSER.4: ## P-BROWSER.4 (ADR-0415): the agent's visible browser came up as a white, unclosable rectangle. The engine had spawned omp with windowsHide, so omp had no console window and its daemon broker spawned the shared headed Chromium with SW_HIDE (omp hides its children's windows when it has no console). The engine now owns a HIDDEN console at boot and spawns a passthrough omp against it; the AppContainer spawn stays console-less. Proves the pure policy, then the real chain with real processes: a child started like the engine allocates a hidden console and its stdout still arrives; a grandchild in omp's seat inherits it hidden.
	$(BUN) run desktop/scripts/demo_p_browser_4.ts
	$(BUN) test $(TEST_IGNORES) desktop/console_host.test.ts desktop/acp.test.ts harness/adr_numbering.test.ts
.PHONY: demo-P-SWITCH.3
demo-P-SWITCH.3: demo-P-SWITCH.2 ## P-SWITCH.3 (ADR-0410/0411): a new session is a new hub. Every spoke records the master session it was born under and keeps it for life; the orbit draws only the current session's spokes (plus hubless ones, so none is unreachable) and lists the other hubs. Proves the stamp against the real lane manager over the fake ACP agent (whose lane children mint their own session ids), the hub filter and the hub list.
	$(BUN) test $(TEST_IGNORES) desktop/fleet_lanes.test.ts desktop/renderer/orbit_layout.test.ts harness/mcp/agent_firewall.integration.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-TUI.0
demo-P-TUI.0: ## P-TUI.0 (ADR-0419): the engine discovery seam. The engine publishes engine-discovery-<port>.json (0600, port + per-launch nonce + UI token) into ~/.lucid-engine/<key of its data folder: LUCID_DATA_ROOT, or ~/.omp standalone> (ADR-R014) on boot and removes it on exit; a terminal client (lucid herd, docs/TUI.md) finds it and must win the ADR-0305 health handshake against the file's own nonce before trusting anything - a stale file, a recycled port or a squatter verifies dead, fail-closed. Proves it against the REAL dev.ts engine: publish, verify, two concurrent token'd clients, squatter refusal, removal on SIGTERM.
	$(BUN) run desktop/scripts/demo_p_tui_0.ts
	$(BUN) test $(TEST_IGNORES) desktop/engine_discovery.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-CLI.1
demo-P-CLI.1: ## P-CLI.1 (ADR-0868, ADR-R012; was P-TUI.1): lucid in a terminal attaches to the engine. A real headless dev.ts engine, the real launcher (gate + scanner preflight), a scripted omp that loads the -e extensions and calls fleet_status: the answer comes from the engine over the session's own channel key, no engine token reaches the agent, the key is refused after exit, the engine stops. LUCID_LAUNCHER_BIN=<repo>/bin/lucid runs it against that program (the Rust launcher) in place of the TypeScript one. Addendum 1: with LUCID_CLI_CACHE_DEMO=1 two real turns through the launcher show cacheRead > 0 on turn 2 and no keepalive request (skipped otherwise: needs an omp sign-in).
	$(BUN) run desktop/scripts/demo_p_cli_1.ts
	$(BUN) run desktop/scripts/demo_p_cli_1_cache.ts
	$(BUN) test $(TEST_IGNORES) desktop/cli_attach_route.test.ts harness/launcher/tui_attach.test.ts desktop/master_extensions_parity.test.ts desktop/master_extensions.test.ts desktop/cli_attach.test.ts harness/launcher/tui_cache_bytes.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-TUI.1
demo-P-TUI.1: demo-P-CLI.1 ## The earlier name of demo-P-CLI.1, kept for one release (ADR-R012 point 10).

.PHONY: demo-P-HERD.1
demo-P-HERD.1: ## P-HERD.1 (ADR-0490, ADR-0541): Herd, the optional add-on: a hub server that outlives its terminal, clients that attach, detach and reattach, named instances with their own layout files and snapshots, the `lucid herd` client and server list|start|stop, the runtime host's /healthz, and the staged package.
	$(BUN) test $(TEST_IGNORES) plugins/herd/test/hub_server.test.ts plugins/herd/test/cli.test.ts plugins/herd/test/runtime_host.test.ts plugins/herd/test/stage.test.ts

.PHONY: demo-P-HERD.2
demo-P-HERD.2: ## P-HERD.2 (ADR-0491, ADR-0545): named layouts as untrusted files: the parser refuses a lane id, cwd, model or prompt, presets, slots by priority or name, save, apply, cycle, and export and import from the shell only.
	$(BUN) test $(TEST_IGNORES) plugins/herd/test/hub_layouts.test.ts

.PHONY: demo-P-HERD.3
demo-P-HERD.3: ## P-HERD.3 (ADR-0492, ADR-0545): the key model: prefix ctrl+b with terminal, prefix and navigate modes, hub-keys.json, directional focus and swap, resize by cells, copy mode with search and OSC 52 yank, pane move and rename.
	$(BUN) test $(TEST_IGNORES) plugins/herd/test/hub_keys.test.ts plugins/herd/test/hub_herd_keys.test.ts plugins/herd/test/copy_mode.test.ts

.PHONY: demo-P-HERD.4
demo-P-HERD.4: ## P-HERD.4 (ADR-0493, ADR-0545): agent wait, prompt --wait, spawn --wait and agent events over the per-lane watch streams, pane wait-output, agent_blocked on an open ask, agent_prompt_stalled, timeouts; no verb answers an ask.
	$(BUN) test $(TEST_IGNORES) plugins/herd/test/waits.test.ts

.PHONY: demo-P-HERD.5
demo-P-HERD.5: ## P-HERD.5 (ADR-0494, ADR-0545): attention: the seen ledger (done means not yet seen), needs-you first, `next` and ctrl+b a, the bell and terminal alerts with lane name and status only, notify rate limits.
	$(BUN) test $(TEST_IGNORES) plugins/herd/test/attention.test.ts

.PHONY: demo-P-HERD.6
demo-P-HERD.6: ## P-HERD.6 (ADR-0495, ADR-0545): Main as a pane: the engine's own conversation over /api/chat, the parked ask answered only by keys, main prompt refused agent_blocked while Main waits on a person, session list and open --as main|lane.
	$(BUN) test $(TEST_IGNORES) plugins/herd/test/hub_main_pane.test.ts

.PHONY: demo-P-HERD.7
demo-P-HERD.7: ## P-HERD.7 (ADR-0496, ADR-0549, ADR-0559): machines: engines on this box by --dir behind the nonce handshake with their own backoff, `<machine>/<lane>` refs, and the `spokes` machine listing Remote Spokes tasks (submit and follow-up only, a follow-up checks the task fresh, decisions refused human_only); a spoke task opens read-only in a pane; --ssh and --profile refused.
	$(BUN) test $(TEST_IGNORES) plugins/herd/test/hub_machines.test.ts plugins/herd/test/spoke_pane.test.ts

.PHONY: demo-P-HERD.8
demo-P-HERD.8: ## P-HERD.8 (ADR-0497, ADR-0549): the read-only mirror page Herd serves on the runtime port: tabs, split tree, agent status and attention over Server-Sent Events; loopback Host, GET only, no foreign Origin, host token, a CSP of default-src none.
	$(BUN) test $(TEST_IGNORES) plugins/herd/test/gui_mirror.test.ts plugins/herd/test/gui_server.test.ts

.PHONY: demo-P-FLEET.WT1
demo-P-FLEET.WT1: ## P-FLEET.WT1: a lane can run in its OWN git worktree (spawn option, the user accepts the merge-conflict risk): a new branch lucid/<name>-<id> from HEAD in <repo>.lucid-worktrees/<slug> beside the repo, the lane starting in the same subfolder the user picked; the original checkout is untouched, so the shared-checkout coordination (write waits, sweep refusals, check-ins) does not apply; a refused spawn removes the worktree, branch and folder it just made; not-a-repo and no-commits are named refusals.
	$(BUN) test $(TEST_IGNORES) desktop/lane_worktree.test.ts

.PHONY: demo-P-JEV.6
demo-P-JEV.6: ## P-JEV.6 (ADR-0421): a judge whose account says the model does not exist is not asked again, cloud or local. omp's smol priority patterns name gpt-5.3-codex-spark for the openai-codex OAuth provider and match openai/gpt-5.3-codex-spark under an API-key account with no such model; omp cools down only 401/402/403, so that judge answered every judgment with a 404 (model_not_found) before the chain moved on. P-JEV.5 counted only LOCAL failures. Now ONE missing-model answer bans (ledger + in-process breaker), a transient cloud failure still never does, and a banned chat model is not named in the chain. Proves it against the ledger, the breaker and omp's real role resolver.
	$(BUN) run desktop/scripts/demo_p_jev_6.ts
	$(BUN) test $(TEST_IGNORES) desktop/judgment_policy.test.ts harness/judgment/judge_bans.test.ts harness/omp/judgment_extension.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-CTRL.1
demo-P-CTRL.1: ## P-CTRL.1 (ADR-0426; design ADR-0425, issue #449): the seven controller_* event names (controller_paired/_unpaired/_turn_started/_turn_blocked/_auto_consented/_auto_revoked/_ruling) are in the frozen EventName contract. Each one emits through the real Telemetry envelope with the stable run/session ids; a typo'd controller_* name still raises UnknownEventError and writes nothing (invariant #8); the ADR numbering stays unique.
	$(BUN) run harness/scripts/demo_p_ctrl_1.ts
	$(BUN) test $(TEST_IGNORES) harness/telemetry/events.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-CTRL.2
demo-P-CTRL.2: ## P-CTRL.2 (ADR-0438; design ADR-0425, issue #449): the controller policy core on the REAL loopback engine. Pairing (UI token) mints a third-scope controller token shown once and stored only as an argon2id hash in a 0600 store under the data root; the token opens /api/controller/{lanes,spawn,prompt,status,result,cancel} (header only) and is 403 everywhere else; spawn runs in the pairing's fixed workspace, pinned supervised (fleet auto never reaches it); two controllers and the user's own lane are mutually invisible; a hidden-Unicode prompt is quarantined by the real scanner and a killed scanner refuses (fail-closed); unpair revokes at once; controller_* events carry run_id/session_id and never a token or prompt text.
	$(BUN) run desktop/scripts/demo_p_ctrl_2.ts
	$(BUN) test $(TEST_IGNORES) desktop/controller/controller.test.ts desktop/origin_guard.test.ts harness/telemetry/events.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-CTRL-RO.1a
demo-P-CTRL-RO.1a: ## P-CTRL-RO.1a (ADR-0560; design ADR-0449, issue #449): the read-only controller contract sub-step. controller_read is tail-appended to the frozen EventName contract and emits through the real Telemetry envelope with the stable run/session ids; a typo'd controller_* name still raises UnknownEventError and writes nothing (invariant #8); a pairing minted read-only round-trips the 0600 argon2id store with the capability intact; a legacy pairing without the flag loads as not read-only; a hand-edited non-boolean flag makes the store malformed so every token is refused (fail-closed). No guard, route or listener changes here (those are 1b+).
	$(BUN) run desktop/scripts/demo_p_ctrl_ro_1a.ts
	$(BUN) test $(TEST_IGNORES) harness/telemetry/events.test.ts desktop/controller/controller.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-CTRL-REMOTE.1
demo-P-CTRL-REMOTE.1: ## P-CTRL-REMOTE.1 (ADR-0531): remote controller lanes. The REAL lane manager and controller routes over the fake ACP agent: the engine's tier policy runs T0/T1 inside the workspace, refuses known destructive actions and edits outside with no way to approve, and parks the rest; only a decision the engine verifies against the paired root (approve scope, not revoked, this lane, this ask, this digest, in date) releases a parked ask; replay, misreport, revocation and expiry are refused; deny and cancel release; the off-task check only tightens.
	$(BUN) test $(TEST_IGNORES) desktop/controller/remote_approval.test.ts desktop/controller/controller.test.ts desktop/exec_policy.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-CTRL-LANES.1
demo-P-CTRL-LANES.1: ## P-CTRL-LANES.1 (ADR-0500/0501/0502): controller lane lifecycle over the REAL lane manager, the fake ACP agent and real git. close denies a parked ask, cancels the turn and frees the two-lane slot (another pairing's lane is the same 404); an engine booted from the files a dying engine left brings the lane back idle on its id and omp session, reports the cut-off turn interrupted and never re-runs it, and gives nothing back to a revoked pairing; a remote lane in a git workspace works in its own worktree on remote/<lane id>, the tier boundary follows it, and close commits the rest onto the branch, removes the worktree and keeps the branch.
	$(BUN) test $(TEST_IGNORES) desktop/controller/lane_lifecycle.test.ts desktop/controller/controller.test.ts desktop/controller/remote_approval.test.ts desktop/lane_worktree.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-CTRL-REMOTE.2
demo-P-CTRL-REMOTE.2: ## P-CTRL-REMOTE.2 (ADR-0507): user presence on remote approve. A pairing made with presence required releases a remote allow only when the decision carries presence evidence (a Windows Hello or Secure Enclave key's signature over that one decision) from the presence key the approver's root- or delegate-signed certificate names; no evidence, no presence key, a foreign key, evidence moved to another ask or flipped from a deny are refused and nothing is released; a signed deny needs no presence.
	$(BUN) test $(TEST_IGNORES) desktop/controller/remote_approval.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-CTRL-NONCE
demo-P-CTRL-NONCE: ## P-CTRL-NONCE (ADR-0503): the nonce-only discovery record. Beside the 0600 token-bearing engine-discovery-<port>.json the engine publishes engine-nonce-<port>.json (port, nonce, pid, version, flavor, startedAt; never the UI token), both in ~/.lucid-engine/<key of the data folder> (ADR-R014), the record 0600 by default, or chowned to LUCID_DISCOVERY_NONCE_GROUP and made 0640 in LUCID_DISCOVERY_NONCE_DIR; an unknown group or a refused chown publishes nothing. Proves it against the REAL dev.ts engine: the record has no token and the expected mode and group, a controller client wins the ADR-0305 handshake from it and reads /api/controller/lanes with only its controller token, a squatter verifies dead, exit removes both files, the token file is unchanged.
	$(BUN) run desktop/scripts/demo_p_tui_0.ts
	$(BUN) test $(TEST_IGNORES) desktop/engine_discovery.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-AZURE-ENTRA.1
demo-P-AZURE-ENTRA.1: ## P-AZURE-ENTRA.1 (ADR-0504): Azure OpenAI signed in with Microsoft Entra ID. omp's REAL Azure Responses provider, driven through the registered Entra stream against a fake IMDS and a fake Azure OpenAI v1 endpoint: the token is fetched once, sent as Authorization Bearer to /openai/v1/responses with no api-key header, reused, renewed 5 minutes before expiry and dropped on a 401; a failed sign-in ends the turn with a named error, sends nothing and leaks no token; the az mode runs the exact get-access-token command; key mode registers nothing; the Settings card offers exactly the engine's modes.
	$(BUN) test $(TEST_IGNORES) harness/omp/azure_entra.test.ts desktop/auth_status.test.ts harness/launcher/lucid_acp.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-IDE-SPOKES.1
demo-P-IDE-SPOKES.1: ## P-IDE-SPOKES.1 (ADR-0506): remote spokes in the IDE. The engine reaches the remote-spokes hub plugin only with the per-launch host token the REAL plugin runtime mints (a real server plugin accepts it, its MCP child never sees it, a restart rotates it); the view model maps each spoke's state, lanes, model and tasks; every action is gated by the hub certificate's scopes before anything is forwarded; recalled journal text passes the REAL fail-closed scanAndDecide and leaves only inside one UNTRUSTED_CONTENT envelope with embedded delimiters neutralized; an instruction hidden in invisible characters is withheld; a dead scanner withholds everything; a flagged parked action can only be denied
	$(BUN) test $(TEST_IGNORES) desktop/remote_spokes.test.ts desktop/renderer/remote_spokes_model.test.ts desktop/plugins/runtime.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-IDE-SPOKES.2
demo-P-IDE-SPOKES.2: ## P-IDE-SPOKES.2 (ADR-0508): the Start-a-task selector and each spoke's models. The view model maps the hub plugin's optional answer time, route, certificate region and classification and the spoke's models answer (signed-in providers only, every id validated, lists clipped; malformed or absent fields read as unknown, so an older plugin still works) and orders the selector's rows: eligible first, then fastest answer, each ineligible row saying why; visual proof: desktop/scripts/demo_p_ide_spokes_1_shot.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/remote_spokes_model.test.ts desktop/remote_spokes.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-RS-FLEET-OPS.1
demo-P-RS-FLEET-OPS.1: ## P-RS-FLEET-OPS.1 (ADR-0509): remote spokes sized to their machines and watched. A pairing may carry maxLanes (1 to 8, absent means 2): one granted 4 admits 4 lanes and refuses the 5th, 0 or 9 is refused at pair time and in the store file, and GET /api/controller/lanes reports it. The view model maps each spoke's machine (CPUs, memory, disk, GPUs and VRAM, local model endpoint) and lane policy, the hub's lastSeen, silentSince and alerts (validated, clipped, absent reads as unknown); a spoke the hub reports silent reads "silent since" and cannot take a task; alert lines name interrupted tasks; Resume is offered only where a follow-up can land and sends exactly the contract text; visual proof: desktop/scripts/demo_p_ide_spokes_1_shot.mjs
	$(BUN) test $(TEST_IGNORES) desktop/controller/controller.test.ts desktop/controller/lane_lifecycle.test.ts desktop/renderer/remote_spokes_model.test.ts desktop/remote_spokes.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-RS-TRUST.1
demo-P-RS-TRUST.1: ## P-RS-TRUST.1 (ADR-0510): the add-on's RS-ID-01 and RS-CRL-01 in the engine. A pairing may name its spoke (spokeNode, n_ and 32 hex, else 400); a delegate-certified approver decides only with that spoke's own certificate (spokeCert), which must verify under the paired root, chain included, and sit inside the approver delegation's label prefix, regions and classifications, else "the approver's delegation does not cover this spoke"; root-signed approvers are unaffected; a delegation's users limit admits only the listed approvers. A CRL more than 3 days past its nextUpdate refuses every decision; a legacy CRL never goes stale; once one with nextUpdate is held, a list without it is never taken. The view model maps the crl-stale and cert-expiring alerts and the laptop lane limit
	$(BUN) test $(TEST_IGNORES) desktop/controller/remote_approval.test.ts desktop/renderer/remote_spokes_model.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-RS-TASK-MODEL.1
demo-P-RS-TASK-MODEL.1: ## P-RS-TASK-MODEL.1 (ADR-0511): a model chosen per task. POST /api/controller/spawn may name a model, only one the engine lists as available (else 400 "this engine has no model <id>", nothing starts); the lane runs on it and its restart record keeps it; no model keeps the default. The IDE route forwards a well-formed model to the hub plugin; the Start-a-task selector offers the picked spoke's models, default first; visual proof: desktop/scripts/demo_p_ide_spokes_1_shot.mjs
	$(BUN) test $(TEST_IGNORES) desktop/controller/controller.test.ts desktop/remote_spokes.test.ts desktop/renderer/remote_spokes_model.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-RS-DEACTIVATE.1
demo-P-RS-DEACTIVATE.1: ## P-RS-DEACTIVATE.1 (ADR-0512): a spoke deactivated on purpose. The view model maps the hub plugin's optional deactivated {since, reason} to the deactivated state, which wins over silent: dim gray, never animated, "Deactivated since <date>: <reason>", no alert lines, no selector row and no panel action; the engine refuses every action and read for it before anything is forwarded; without the field (an older plugin, or after hub reactivate) every spoke behaves as before
	$(BUN) test $(TEST_IGNORES) desktop/renderer/remote_spokes_model.test.ts desktop/remote_spokes.test.ts harness/adr_numbering.test.ts

.PHONY: demo-CREATOR-DRIFT
demo-CREATOR-DRIFT: ## CREATOR-DRIFT (ADR-0430): CutWire Drift (GPL-3.0 Qt + FFmpeg video editor) as a Creator provider over its OWN localhost agent protocol, never spawned or scripted. The session Drift writes when the user turns on Agent access is discovered and folded into an on-device declaration whose status never carries the token; the probe is honest (not-installed, installed-but-Agent-access-off with the enable steps, unauthorized without echoing the token, ready with the version and only the attested set); the egress hiding inside Drift (cloud voices, the marketplace, ElevenLabs transcription) is refused BY NAME under CUI lockdown, recursively inside apply({ops}); an apply batch is one undo step reported exactly as Drift reports it (done / stopped / failed); an export lands in the library by its MAGIC BYTES, never its extension. The agent gets drift_status / drift_read / drift_apply / drift_export (project text fenced as untrusted data); the Studio gets a Drift tab with a live collaboration feed and Undo. Proven against a fake Drift speaking the real wire format.
	$(BUN) run desktop/scripts/demo_creator_drift.ts
	$(BUN) test $(TEST_IGNORES) harness/creator/drift_policy.test.ts desktop/creator_drift.test.ts desktop/creator_probe.test.ts desktop/creator_registry.test.ts harness/omp/drift_extension.test.ts desktop/renderer/creator_drift_view.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-KSYNC.L1
demo-P-KSYNC.L1: ## P-KSYNC.L1 + L6 (#360): memory.fact journaling at the gate's single-writer seam. OFF unless LUCID_KSYNC_JOURNAL names a sync root (identity from LUCID_KSYNC_IDENTITY, refused inside the root); the producer rebuilds every Knowledge Envelope v1 conformance vector byte-for-byte (HKDF + ChaCha20-Poly1305 + Ed25519, canonical lines on disk); a promoted fact journals as body_v-null memory.fact; an unwritable root degrades to no-emit with the fact kept and the gate still blocking; the spec + vectors are sha256-pinned so a spec edit fails loudly.
	$(BUN) run harness/scripts/demo_pksync_l1.ts
	$(BUN) test $(TEST_IGNORES) harness/knowledge/envelope.test.ts harness/knowledge/spec_pin.test.ts harness/security/gate.failclosed.test.ts

.PHONY: demo-CREATOR-WHISTLE
demo-CREATOR-WHISTLE: ## CREATOR-WHISTLE (ADR-0432): word timing measured IN-PROCESS by the pinned Whistle model (Needle wasm, no socket import): the three assets verify by size and sha256 and a one-byte flip refuses the load by name and both hashes, the real model transcribes a 16 kHz fixture at 90%+ token match with monotonic word times, a clip over 30 s is windowed with no word split, one substituted word becomes the ONE derived item capped at 0.7, load and transcribe make zero network attempts, a hot CPU refuses the align job with the measured reason, confidence 1.2 is rejected, and a scratch Creator engine's POST /api/creator/align returns a validated, model-pinned document the editor paints with measured chips. Fails (exit 1) when the assets are missing
	$(BUN) run harness/scripts/demo_creator_whistle.ts
	$(BUN) test $(TEST_IGNORES) harness/voice/whistle.test.ts harness/voice/whistle_client.test.ts harness/voice/resample.test.ts harness/voice/transcription.test.ts harness/creator/timeline.test.ts desktop/whistle_assets.test.ts desktop/whistle_stage.test.ts desktop/creator_registry.test.ts desktop/creator_probe.test.ts desktop/creator_editor.test.ts desktop/renderer/creator_editor.test.ts desktop/lockdown_route.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-PORTGUARD.4
demo-P-PORTGUARD.4: ## P-PORTGUARD.4 (ADR-0458): Creator beside Agent. A packaged app's own lucidBuildFlavor beats an inherited LUCID_BUILD_FLAVOR (the standard package is stamped agent), a LUCID engine whose parent app is alive is LIVE and never offered for reaping, and the owner probe carries the parent pid on win32 and POSIX. The busy-default-port roll and the inherited-env scrub live in main.ts and were proven on a real Electron launch (ADR-0458 Consequences)
	$(BUN) run desktop/scripts/demo_portguard.ts
	$(BUN) test $(TEST_IGNORES) desktop/build_flavor.test.ts desktop/orphan_engine.test.ts desktop/port_guard.test.ts desktop/build/electron-builder.creator.test.ts harness/adr_numbering.test.ts

.PHONY: demo-CREATOR-OPENFILM
demo-CREATOR-OPENFILM: ## CREATOR-OPENFILM (ADR-0457): OpenFilm (MIT, film.html + frame(t) pages) as an on-device Creator provider run ONLY as `--version`, `look` and `render` on a fixed argv: shell shims, package runners (npx, bunx, dlx) and the get/open/update/skill subcommands are refused before anything runs; the child env carries no engine secret and forces the browser, update-check and telemetry opt-outs (plus a dead download host under CUI lockdown); the CLI's own .film/opened marker is written so no detached Studio server is spawned; an external URL in any page refuses under lockdown; the look verdict (same t, same picture) is parsed with its untrusted text sanitized, only PNG sheets from .film/cache/look are stored; a render lands in the library as video and an exit-2 run fails its job
	$(BUN) run desktop/scripts/demo_creator_openfilm.ts
	$(BUN) test $(TEST_IGNORES) desktop/creator_openfilm.test.ts desktop/creator_registry.test.ts desktop/creator_probe.test.ts desktop/cui_policy.test.ts harness/omp/openfilm_extension.test.ts desktop/renderer/creator_video.test.ts harness/adr_numbering.test.ts

.PHONY: demo-CREATOR-IMG2THREEJS
demo-CREATOR-IMG2THREEJS: ## CREATOR-IMG2THREEJS (ADR-0562): img2threejs (image to procedural three.js, Apache-2.0) ported to pure TypeScript under harness/creator/img2threejs/ (no Python outside the sidecar, invariant 2) and exposed to the agent as img2threejs_probe / _assess / _validate / _generate / _state (Creator builds only, in-process, workspace-confined). Proves, through the REAL tools against a temp workspace: the strict-quality gate FAILS a shallow spec and PASSES the lantern fixture; blockout emits macro parts only; a locked pass and unported geometry are BLOCKED by name with nothing written; the factory is TypeScript Bun transpiles with every spec string a JSON literal; the checklist refuses evidence-free and out-of-order marks, reopens a pass on refine, and hard-stops at the loop limit; forged delimiters in a spec reach the model neutralized inside the fence
	$(BUN) run harness/scripts/demo_creator_img2threejs.ts
	$(BUN) test $(TEST_IGNORES) harness/creator/img2threejs/img2threejs.test.ts harness/omp/img2threejs_extension.test.ts desktop/creator_registry.test.ts desktop/creator_probe.test.ts desktop/renderer/skills.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-VAULT-KEYS.1
demo-P-VAULT-KEYS.1: ## P-VAULT-KEYS.1 (ADR-0472): provider keys, named-account keys, MCP bearer tokens and the TURN credential leave lucid-gui.json for an ENGINE-side OS vault (DPAPI / Keychain / libsecret master key, AES-256-GCM records) that headless engines open themselves. Real processes and the real backend: a plaintext settings file and its .bak migrate on the first engine start with no re-entry, a second engine reads the same keys, a missing master key reads as unreadable and rewrites nothing, a re-entered key sets the old vault aside, and the vault bundled for Node (Electron main) reports unavailable without touching a vault file
	$(BUN) run desktop/scripts/demo_p_vault_keys_1.ts
	$(BUN) test $(TEST_IGNORES) desktop/engine_vault.test.ts desktop/settings_vault.test.ts desktop/settings_store_atomic.test.ts desktop/auth_status.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-VAULT-V2.1
demo-P-VAULT-V2.1: ## P-VAULT-V2.1 (ADR-0474): one engine vault. Sealed format v2 with per-entry metadata (v1 read and upgraded on the first real write), the Electron safeStorage credential vault migrated into it (import, engine read-back, only then delete; crash-safe, idempotent), credentials resolved engine-side under the env names main injected, and the vault API (/api/vault/list|put|rotate|delete, UI token only; main-only routes behind a per-launch vault token). Real engines in a scratch dir: no route response ever carries a value
	$(BUN) run desktop/scripts/demo_p_vault_v2_1.ts
	$(BUN) test $(TEST_IGNORES) desktop/vault_v2.test.ts desktop/cred_migration.test.ts desktop/engine_vault.test.ts desktop/settings_vault.test.ts desktop/cred_vault.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-VAULT-DEST.1
demo-P-VAULT-DEST.1: ## P-VAULT-DEST.1 (ADR-0478): enterprise vault destinations, core half. Settings "Vault destinations (Enterprise)" over /api/vault/destinations*, /api/vault/push, /api/vault/pull (UI token only); requests to the add-on kms connector (put/list/pull/check, ADR-A044) written 0600 in a private temp dir and wiped after every call; name mapping char for char the add-on's; auto-backup on vaultPut/vaultRotate; honest not-installed state. Real engines in a scratch dir (set LUCID_ADDON_DIR to the add-on checkout): no route response or log line carries a value
	$(BUN) run desktop/scripts/demo_p_vault_dest_1.ts
	$(BUN) test $(TEST_IGNORES) desktop/vault_destinations.test.ts desktop/renderer/vault_dest_card.test.ts desktop/vault_v2.test.ts desktop/addon_seam.test.ts

.PHONY: demo-P-FIPS.1
demo-P-FIPS.1: ## P-FIPS.1 (ADR-0473): AES-256-GCM, PBKDF2-HMAC-SHA256, SHA-256, HMAC-SHA256 and the DRBG run in the OS FIPS 140 module (Windows CNG / Apple corecrypto / OpenSSL FIPS provider) after power-on known-answer tests; output is byte-identical to node:crypto so personal-kg.v1 stores open unchanged; fips is claimed only by the documented rule; LUCID_FIPS_REQUIRED=1 or managed security.crypto.requireFips fails every op closed when no validated module is usable; the Node (Electron main) bundle never loads bun:ffi
	$(BUN) run desktop/scripts/demo_p_fips_1.ts
	$(BUN) test $(TEST_IGNORES) harness/crypto/fips_crypto.test.ts harness/personal/personal.test.ts desktop/managed_config.test.ts

.PHONY: demo-P-BREW.1
demo-P-BREW.1: ## P-BREW.1: the Homebrew cask is an app cask over the release .zip - no pkg stanza, no allow_untrusted / package trust (deprecated in Homebrew 6), pinned per-arch sha256, and the cask url / electron-builder artifactName / update-cask job all name the same zips
	$(BUN) run tools/cask_check.ts
.PHONY: demo-P-HOLDER.1
demo-P-HOLDER.1: ## P-HOLDER.1 (ADR-0533, ADR-0534): a lane's agent runs under lucid-holder (Rust, native/lucid-holder), so an engine killed mid-turn (a crash, an update, a closed window) leaves the turn running; the next engine reattaches and the same turn settles on the same agent process, nothing re-sent, asks already answered not asked again, open ones asked again; stopping a lane ends the holder and the agent tree. Real engines, the real holder, the house fake agent. Needs `bun run build-holder` (Rust)
	cd desktop && $(BUN) run build-holder
	$(BUN) run desktop/scripts/demo_p_holder_1.ts
	$(BUN) test $(TEST_IGNORES) desktop/lane_holder.test.ts desktop/controller/lane_lifecycle.test.ts desktop/fleet_lanes.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-ENDPOINT.1
demo-P-ENDPOINT.1: ## P-ENDPOINT.1 (ADR-0789): a held lane's calls back (interject drain, check-in, commit gate, agent-route tools) follow its engine to a new port. Engine A on 7839 spawns a held lane, is killed, engine B boots with PORT=0 and takes the lane back; the same agent process calls back and reaches B through the endpoint file B wrote, with B's channel proof. Real engines, the real holder, the house fake agent. Needs `bun run build-holder` (Rust)
	cd desktop && $(BUN) run build-holder
	$(BUN) run desktop/scripts/demo_p_endpoint_1.ts
	$(BUN) test $(TEST_IGNORES) desktop/lane_endpoint.test.ts desktop/lane_channel.test.ts desktop/lane_holder.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-RECOVER.4
demo-P-RECOVER.4: ## P-RECOVER.4 (ADR-0481): the main window recovers its own renderer. A render-process-gone that is not a clean exit is logged with reason + exit code and the app is loaded again after a backoff (250ms to 10s), at most 5 reloads per 60s sliding window; past the cap the window is left as it is and the log says to relaunch; a clean exit is ignored; an unresponsive renderer is logged, never reloaded. Wiring lives in main.ts createWindow (proven on a real Electron launch, ADR-0481 Consequences)
	$(BUN) test $(TEST_IGNORES) desktop/renderer_watchdog.test.ts desktop/gpu_watchdog.test.ts desktop/navigation_policy.test.ts harness/adr_numbering.test.ts
.PHONY: demo-P-METRICS.1
demo-P-METRICS.1: ## P-METRICS.1 (ADR-0561): long-term download and clone tracking. The real collector CLI, tokens in its env as the repo-metrics workflow passes them, against a local server that answers like api.github.com: two runs a week apart keep clone history GitHub has dropped and show each release's 7-day change; no traffic token records releases and says traffic was not collected (no invented zeros); a 403 exits 1, names the permission, keeps the release snapshot; a failed release fetch writes nothing; no token in any output or file
	$(BUN) run tools/metrics/demo_p_metrics_1.ts
	$(BUN) test $(TEST_IGNORES) tools/metrics/repo_metrics.test.ts harness/adr_numbering.test.ts
.PHONY: demo-P-SETUX.1
demo-P-SETUX.1: ## P-SETUX.1 (ADR-0615..0619): Settings is a categorized window (opt-in side panel) above every panel, every UI button deep-links to its card (Workspace bar lands on Workspace), an Overview of what is connected, an official-vendor-only MCP Quick connect catalog (org list under managed policy), the UX PR gate, the Creator icon family and no em dash in either shortcut hover description
	$(BUN) test $(TEST_IGNORES) desktop/renderer/settings_nav.test.ts desktop/renderer/mcp_catalog.test.ts desktop/managed_config.test.ts tools/ux_pr_gate.test.ts desktop/build/electron-builder.creator.test.ts desktop/ask_lucid_features.test.ts harness/adr_numbering.test.ts
.PHONY: demo-P-PREVIEW-CURTAIN.1
demo-P-PREVIEW-CURTAIN.1: ## P-PREVIEW-CURTAIN.1 (ADR-0621): auto previews load behind a curtain chip and never show the user a blank or errored page; a ready chip swings the panel out on the preview's own tab; mini chips on fleet cards and orbit spokes; a body-less page keeps the inspect bridge whole
	$(BUN) test $(TEST_IGNORES) desktop/renderer/preview_curtain.test.ts desktop/preview_bridge.test.ts desktop/preview_file.test.ts desktop/renderer/preview_tabs.test.ts desktop/renderer/preview_session.test.ts harness/adr_numbering.test.ts
.PHONY: demo-P-VIZ.1
demo-P-VIZ.1: ## P-VIZ.1 (ADR-0622): Visualize, a three.js view of Main, agents and subagents with est. tok/s token flow, surges, power-down effects, 2D/3D, record and play back, throttled by the perf tier. Rendering is checked in a browser with ?vizDemo=1
	$(BUN) test $(TEST_IGNORES) desktop/renderer/viz_model.test.ts harness/adr_numbering.test.ts
.PHONY: demo-P-VIZ.2
demo-P-VIZ.2: ## P-VIZ.2 (ADR-0623): Visualize nodes are mini Lucid (pixel typing in 2D, a procedural 3D ninja with eight activities, rapid bursts and power-down states in 3D) in translucent glass cubes; a camera director frames where the action is and Auto camera unchecks itself when the user grabs the camera. Rendering is checked in a browser with ?vizDemo=1
	$(BUN) test $(TEST_IGNORES) desktop/renderer/viz_mini_look.test.ts desktop/renderer/viz_director.test.ts desktop/renderer/viz_model.test.ts harness/adr_numbering.test.ts
.PHONY: demo-P-VIZ.3
demo-P-VIZ.3: ## P-VIZ.3 (ADR-0624): Visualize figures are the anime LUCID mascot (option B, ninja mask) in 3D and flat 2D; emotion and effort live in a canvas-drawn eye band (focused, determined, strain, happy, calm, surprised, tired, pain, KO); keyframed activities with snappy strikes and procedural breathing. Rendering is checked in a browser with ?vizDemo=1
	$(BUN) test $(TEST_IGNORES) desktop/renderer/viz_anime_pose.test.ts desktop/renderer/viz_mini_look.test.ts desktop/renderer/viz_director.test.ts desktop/renderer/viz_model.test.ts harness/adr_numbering.test.ts
.PHONY: demo-P-VIZ.4
demo-P-VIZ.4: ## P-VIZ.4 (ADR-0625..0628): Visualize below the titlebar (header and window controls usable in Electron), a supervising boss, lane subagents from /api/subagents?laneId=, the node panel with output and a prompt box, stare and outburst reactions, plasma conduits and fiber-optic edges, and the professional office cast. Rendering is checked in the desktop app with ?vizDemo=1 or live agents
	$(BUN) test $(TEST_IGNORES) desktop/renderer/viz_model.test.ts desktop/renderer/viz_mini_look.test.ts desktop/renderer/viz_anime_pose.test.ts desktop/renderer/viz_office_pose.test.ts desktop/renderer/viz_plasma_math.test.ts desktop/renderer/viz_director.test.ts desktop/fleet_lanes.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-VIZ.5
demo-P-VIZ.5: ## P-VIZ.5 (ADR-0629..0631): the node panel beside its node, a self-measuring Visualize header, distinct Fleet layout icons, thin plasma with token particles, higher arcs, a thin professional line with red streaks, spaced subagents, and two alternating salt-and-pepper managers
	$(BUN) test $(TEST_IGNORES) desktop/renderer/viz_panel_place.test.ts desktop/renderer/viz_plasma_math.test.ts desktop/renderer/viz_model.test.ts desktop/renderer/viz_office_pose.test.ts desktop/renderer/viz_anime_pose.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-ASKPLUS.1
demo-P-ASKPLUS.1: ## P-ASKPLUS.1 (ADR-0632): the Ask Lucid "+" menu opens in front of the panel and above the bar in every dock mode; Esc closes only the menu; Visualize and Orbit give way to a docked Ask Lucid. Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_p_askplus_1.mjs against a QA instance
	$(BUN) test $(TEST_IGNORES) desktop/renderer/popover_place.test.ts desktop/renderer/attach_ui.test.ts tools/ux_pr_gate.test.ts harness/adr_numbering.test.ts
	$(BUN) run harness/scripts/demo_pvoice2.ts
	node --check desktop/scripts/demo_p_askplus_1.mjs

.PHONY: demo-P-782
demo-P-782: ## #782: Ask Lucid welcome suggestions show their labels docked right, docked bottom and floating at 1440x900, 960x640 and 940x600 in the dark, light and contrast themes. Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_p_782.mjs against a QA instance
	node --check desktop/scripts/demo_p_782.mjs

.PHONY: demo-P-792
demo-P-792: ## #792: command palette input draws no global focus ring. Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_p_792.mjs against a QA instance
	node --check desktop/scripts/demo_p_792.mjs

.PHONY: demo-P-SPACING.1
demo-P-SPACING.1: ## P-SPACING.1 (ADR-0633): Settings spacing audit in a running QA instance (both layouts, every category, every card and disclosure open): no touching boxes, stacked fields share a width, even card rhythm. Needs LUCID_DEMO_CDP_URL=ws://... and LUCID_DEMO_URL=http://127.0.0.1:<port>/
	$(BUN) test $(TEST_IGNORES) tools/ux_pr_gate.test.ts harness/adr_numbering.test.ts
	node desktop/scripts/demo_p_spacing_1.mjs

.PHONY: demo-P-SEARCH.1
demo-P-SEARCH.1: ## P-SEARCH.1 (ADR-0746): global fuzzy search; / or the title bar pill opens it, Enter opens the best match. Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_p_search_1.mjs against a QA instance
	$(BUN) test $(TEST_IGNORES) desktop/renderer/palette_rank.test.ts desktop/renderer/session_consent.test.ts desktop/renderer/kg_search.test.ts tools/ux_pr_gate.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_search_1.mjs

.PHONY: demo-799
demo-799: ## #799: Knowledge graph and Agent Builder keep a chat floor at 1440/960/940, Ask Lucid docked right or floating, sidebar collapsed or expanded. Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_799_chat_floor.mjs against a QA instance
	node --check desktop/scripts/demo_799_chat_floor.mjs

.PHONY: demo-P-UPDATE.1
demo-P-UPDATE.1: ## P-UPDATE.1 (ADR-0741): update check schedule and snooze, forward-only progress and ETA, a timer check against a local generic feed finds a release published while the app runs; with LUCID_DEMO_CDP_URL and LUCID_DEMO_URL set, the update card is driven in a QA instance (dark, light and contrast; wide, 940x600 and narrow; Ask Lucid docked right, bottom and floating; held behind every shared overlay incl. sheets; patched in place; focus and Esc)
	$(BUN) test $(TEST_IGNORES) desktop/update_schedule.test.ts desktop/update_progress.test.ts desktop/update_loop.test.ts desktop/update_lanes.test.ts desktop/renderer/update_card.test.ts desktop/managed_config.test.ts desktop/about.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_update_1.mjs
	node --check desktop/scripts/demo_p_update_1_layouts.mjs
	@if [ -n "$$LUCID_DEMO_CDP_URL" ]; then node desktop/scripts/demo_p_update_1.mjs && node desktop/scripts/demo_p_update_1_layouts.mjs; else echo "demo-P-UPDATE.1: set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to drive the card in a QA instance"; fi

.PHONY: demo-P-FLEET.HEAD2
demo-P-FLEET.HEAD2: ## P-FLEET.HEAD2 (ADR-0634): the Fleet header keeps one window control (Minimize); pill restore; Escape closes the More menu before the panel; header spacing clean. Needs LUCID_DEMO_CDP_URL and LUCID_DEMO_URL for a running QA instance
	$(BUN) test $(TEST_IGNORES) harness/adr_numbering.test.ts
	node desktop/scripts/demo_p_fleet_head_2.mjs

.PHONY: demo-P-VIZ.6
demo-P-VIZ.6: ## P-VIZ.6 (ADR-0635..0638): Visualize session ledger, throwables and Storm, a mixed cast, email and calendar connectors. Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/?vizDemo=1 node desktop/scripts/demo_p_viz_6.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/viz_ledger_model.test.ts desktop/renderer/viz_throw_math.test.ts desktop/renderer/viz_anime_pose.test.ts desktop/renderer/viz_office_pose.test.ts desktop/renderer/viz_mini_look.test.ts desktop/renderer/viz_model.test.ts desktop/renderer/mcp_catalog.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_viz_6.mjs

.PHONY: demo-P-AUTO.FULL1
demo-P-AUTO.FULL1: ## P-AUTO.FULL1 (ADR-0639): full auto runs the catastrophic set (danger mode, a T4 loop dial, Fleet full auto); only managed policy stops it. Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_p_auto_full_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/exec_policy.test.ts desktop/fleet_lanes.test.ts desktop/loop_report.test.ts harness/adr_numbering.test.ts
	$(BUN) run desktop/scripts/demo_p_exec_1.ts
	$(BUN) run desktop/scripts/demo_p_goal_13.ts
	node --check desktop/scripts/demo_p_auto_full_1.mjs

.PHONY: demo-P-FLEET.HEAD3
demo-P-FLEET.HEAD3: ## P-FLEET.HEAD3 (ADR-0647): a click on a Fleet card's header no longer takes the lane over into the main composer; the Promote button and the orbit spoke still do. Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ LUCID_DEMO_LANE=<lane id> node desktop/scripts/demo_p_fleet_head_3.mjs
	$(BUN) test $(TEST_IGNORES) harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_fleet_head_3.mjs

.PHONY: demo-P-FLEET.READ1
demo-P-FLEET.READ1: ## P-FLEET.READ1 (ADR-0646): a markdown table in a Fleet card keeps compact columns (times, numbers, dates) on one line and wraps text only between words; a reply's copy button stays in view and copies the reply's markdown. Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ LUCID_DEMO_LANE=<lane id> node desktop/scripts/demo_p_fleet_read_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/md_table_fit.test.ts desktop/renderer/lane_transcript.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_fleet_read_1.mjs

.PHONY: demo-P-PREVIEW.OVERFLEET1
demo-P-PREVIEW.OVERFLEET1: ## P-PREVIEW.OVERFLEET1 (ADR-0645): the Preview fly-out opens on top of a floating Fleet dock, its edge resizes it there and the width is saved, Fleet stays open. Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_p_preview_over_fleet_1.mjs
	$(BUN) test $(TEST_IGNORES) harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_preview_over_fleet_1.mjs

.PHONY: demo-P-FLEET.DRAIN1
demo-P-FLEET.DRAIN1: ## P-FLEET.DRAIN1 (ADR-0644): a staged lane prompt runs once even when status polls answer late and out of order (no duplicate user turn, no red "queue is empty"). Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ LUCID_DEMO_LANE=<lane id> node desktop/scripts/demo_p_fleet_drain_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/queue_model.test.ts desktop/fleet_lanes.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_fleet_drain_1.mjs

.PHONY: demo-P-PREVIEW.FIT1
demo-P-PREVIEW.FIT1: ## P-PREVIEW.FIT1 (ADR-0642): the Preview fits an oversized fixed page by default (Fit button), 100% scrolls across it, and every tab pans. Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_p_preview_fit_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/preview_zoom.test.ts desktop/preview_bridge.test.ts tools/ux_pr_gate.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_preview_fit_1.mjs
	node --check desktop/scripts/demo_preview_pan.mjs

.PHONY: demo-P-VIZ.7
demo-P-VIZ.7: ## P-VIZ.7 (ADR-0641): sponsors per model (TL187 for private models), size classes and variants, extra weapons and desk sets, Milton's stapler on the TPS stack, and the git commit animation (anime lightning into a storm cloud; office copier and TPS reports). Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/?vizDemo=1 node desktop/scripts/demo_p_viz_7.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/viz_brand.test.ts desktop/renderer/viz_model.test.ts desktop/renderer/viz_anime_pose.test.ts desktop/renderer/viz_office_pose.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_viz_7.mjs
.PHONY: demo-P-VIZ.REC1
demo-P-VIZ.REC1: ## P-VIZ.REC1 (ADR-0643): the Visualize header's Record, Recordings, View and Auto camera work (the header no longer shares the Fit button's data-viz-fit hook). Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/?vizDemo=1 node desktop/scripts/demo_p_viz_rec_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/viz_model.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_viz_rec_1.mjs

.PHONY: demo-P-VIZ.APPROVE1
demo-P-VIZ.APPROVE1: ## P-VIZ.APPROVE1 (ADR-0655): tool-call approvals inside Visualize: per-node asks in the model (Main's and each lane's, a subagent's on its parent; cleared on answer, timeout, auto-approve or turn end), a pulsing badge per node in 3D and 2D, its pop-out (Approve, Auto, Deny through the grid card's and chat card's own paths), the triage strip and View > Fly to approvals. Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/?vizDemo=1 node desktop/scripts/demo_p_viz_approve_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/viz_model.test.ts desktop/renderer/viz_panel_place.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_viz_approve_1.mjs

.PHONY: demo-P-FLEET.DOCK1
demo-P-FLEET.DOCK1: ## P-FLEET.DOCK1 (ADR-0659): the Fleet button brings a minimized grid dock back on top whichever view is pinned (a shown view still toggles closed), and a lane card seeds from the lane transcript and follows any turn it did not start (another client's prompt, the main composer, a turn running before the page loaded) without painting a turn twice. Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_p_fleet_dock_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/fleet_dock_model.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_fleet_dock_1.mjs

.PHONY: demo-P-WORLDS.1
demo-P-WORLDS.1: ## P-WORLDS.1 (ADR-0648): Lucid Agent Worlds: signed world packs (kind "world") import, load and render in Visualize with their stage, sky, throwables, storm and options; export the package. Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/?vizDemo=1 LUCID_DEMO_WORLD=<path to .lplugin.zip> node desktop/scripts/demo_p_worlds_1.mjs
	$(BUN) test $(TEST_IGNORES) harness/plugins desktop/plugins desktop/renderer/viz_worlds.test.ts desktop/renderer/plugin_catalog.test.ts tools/build_world.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_1.mjs

.PHONY: demo-P-WORLDS.CAST1
demo-P-WORLDS.CAST1: ## P-WORLDS.CAST1 (ADR-0649): balanced casting for world figures: world API v2 (appearance, castRoles), mixed world seeds so v1 packs vary too, one cast book per scene. Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/?vizDemo=1 [LUCID_DEMO_WORLD_KEY=<key>] node desktop/scripts/demo_p_worlds_cast_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/viz_cast.test.ts desktop/renderer/viz_worlds.test.ts desktop/renderer/viz_anime_pose.test.ts desktop/renderer/viz_office_pose.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_cast_1.mjs

.PHONY: demo-P-WORLDS.KIT2
demo-P-WORLDS.KIT2: ## P-WORLDS.KIT2 (ADR-0654): the shared character kit (WorldKit.character): body shapes for feminine, masculine and neutral in 4 builds, 16 hair styles at every tier with strand cards from ultra and capSafe variants, sleeve-safe shoulders (a shirt-material cap over the arm capsule's round top at every angle), the torso lathe and face features (no role-locked beards). Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/?vizDemo=1 [LUCID_DEMO_WORLD_KEY=<key>] [LUCID_DEMO_OUT=<dir>] node desktop/scripts/demo_p_worlds_kit_2.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/viz_world_character.test.ts desktop/renderer/viz_cast.test.ts desktop/renderer/viz_worlds.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_kit_2.mjs

.PHONY: demo-P-WORLDS.BUILD1
demo-P-WORLDS.BUILD1: ## P-WORLDS.BUILD1 (ADR-0653): world build sites: scaffolding (wireframe build-up, holo beams, panels, a progress ring, a lock-in flash; per-tier budgets) driven by subagent, tool and done or commit events, an artifact chip over the node, and the artifact popup (the engine's fail-closed security gate first, then a sandboxed allow-scripts frame with no network); world buildSites, miniGames and kit.scaffold. Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/?vizDemo=1 [LUCID_DEMO_WORLD_KEY=<key>] node desktop/scripts/demo_p_worlds_build_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/viz_build_model.test.ts desktop/renderer/viz_build.test.ts desktop/viz_artifact_gate.test.ts desktop/renderer/viz_model.test.ts desktop/renderer/viz_worlds.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_build_1.mjs

.PHONY: demo-P-WORLDS.BUILD2
demo-P-WORLDS.BUILD2: ## P-WORLDS.BUILD2 (ADR-0653): template samples: WorldMiniGame.sample validated (a whole HTML document, at most 64 KB; a malformed one is dropped), the ?vizDemo=1 builds rotate through the current world's samples (else the host's two canvas games), the node panel's Mini game row offers Build and Play sample per template, and the artifact popup is a framed card (Untrusted, Sample, Demo chips; Play or Restart, Keep, Discard, Close) with a 16:10 game area resizable within the viewport. Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/?vizDemo=1 [LUCID_DEMO_WORLD_KEY=<key>] node desktop/scripts/demo_p_worlds_build_2.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/viz_build_model.test.ts desktop/viz_artifact_gate.test.ts desktop/renderer/viz_worlds.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_build_2.mjs
	node --check desktop/scripts/demo_p_worlds_build_1.mjs

.PHONY: demo-P-VIZ.GPU1
demo-P-VIZ.GPU1: ## P-VIZ.GPU1 (ADR-0651): GPU-aware quality tiers: a GPU probe (WebGL renderer string plus Electron's feature status and GPU info over a read-only preload IPC) classifies software, integrated or discrete; Auto picks minimal, reduced/full or ultra and steps down one tier after a missed 3 s frame-time check; ultra (dpr 2, MSAA, contact shadows, 12000 particles, bloom on light themes) and cinematic (plus SSAO and depth of field on the auto camera); Quality reads "Auto · ultra (GPU name)". Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/?vizDemo=1 node desktop/scripts/demo_p_viz_gpu_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/gpu_probe.test.ts desktop/renderer/perf_tier.test.ts desktop/renderer/viz_model.test.ts desktop/renderer/orbit_mode.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_viz_gpu_1.mjs

.PHONY: demo-P-WORLDS.CAST2
demo-P-WORLDS.CAST2: ## P-WORLDS.CAST2 (ADR-0650): cast customization: the View menu's Cast section (Balanced fleet / Same for all, a 10-shade skin ramp with warm, neutral and cool undertones, natural and fashion hair colors, hair style chips), "Customize look" pins in the node panel, persisted in lucid.viz.cast.v1, and the world `swatch` option type. Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/?vizDemo=1 [LUCID_DEMO_WORLD_KEY=<key>] node desktop/scripts/demo_p_worlds_cast_2.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/viz_cast_prefs.test.ts desktop/renderer/viz_cast.test.ts desktop/renderer/viz_worlds.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_cast_2.mjs

.PHONY: demo-P-VIZ.UI1
demo-P-VIZ.UI1: ## P-VIZ.UI1: Visualize pop-out polish: the View menu, Customize look, Worlds and Recordings scroll inside their own padding (first header and last note never clipped), AA contrast labels and section headers, comfortable selects with a chevron, round ringed swatches; the node panel's padding and contrast; name pills with a contrast-safe role chip drawn over the scene. Real-UI proof on a light and a dark world (clipped text, contrast, auditBoxes, screenshots to LUCID_DEMO_OUT): LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/?vizDemo=1 [LUCID_DEMO_LIGHT_WORLD=world:hospital] [LUCID_DEMO_DARK_WORLD=world:magic-show] [LUCID_DEMO_OUT=<dir>] node desktop/scripts/demo_p_viz_ui_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/viz_worlds.test.ts desktop/renderer/viz_cast.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_viz_ui_1.mjs

.PHONY: demo-P-WORLDS.FX1
demo-P-WORLDS.FX1: ## P-WORLDS.FX1 (ADR-0652): plasma-light world streams (a saturated core tube in a sheath, normal-blended packets with a bright rim, spark trails from ultra), packet tokens (orb, coin, petal, snowflake, spark, custom; instanced spinning coins with an embossed face, a reeded edge and a glint), per-tier token budgets, and environmentFor(options) re-applied with the sky on every option change. Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/?vizDemo=1 [LUCID_DEMO_WORLD_KEY=<key>] node desktop/scripts/demo_p_worlds_fx_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/viz_plasma_math.test.ts desktop/renderer/viz_worlds.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_fx_1.mjs

.PHONY: demo-P-WORLDS.STORE1
demo-P-WORLDS.STORE1: ## P-WORLDS.STORE1: the worlds store in the Plugins drawer: Lucid Agent World Packs (Patron Class, Sponsor with its 6-world picker and world credits) above the worlds, every world and pack card plays its own loop, and Get more worlds opens the drawer on the work area without the Preview panel (X and Esc close only the drawer). Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ bun desktop/scripts/demo_p_worlds_store_1.mjs against a QA instance
	$(BUN) test $(TEST_IGNORES) desktop/renderer/plugin_catalog.test.ts desktop/renderer/plugins_flyout.test.ts desktop/renderer/market_gate.test.ts desktop/renderer/firebase_market_provider.test.ts desktop/renderer/market_stub_provider.test.ts desktop/renderer/viz_worlds.test.ts
	node --check desktop/scripts/demo_p_worlds_store_1.mjs
	@if [ -n "$$LUCID_DEMO_CDP_URL" ] && [ -n "$$LUCID_DEMO_URL" ]; then $(BUN) run desktop/scripts/demo_p_worlds_store_1.mjs; else echo "demo-P-WORLDS.STORE1: set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.STORE1b
demo-P-WORLDS.STORE1b: ## P-WORLDS.STORE1b: LIVE store proof from the desktop origin http://127.0.0.1: a throwaway account presses Buy on a world, Patron Class and Sponsor (6 picks) and each opens a real Stripe Checkout with the right price (unpaid sessions expire; the account is deleted). Opt-in: LUCID_DEMO_LIVE_STORE=1 LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/
	node --check desktop/scripts/demo_p_worlds_checkout_1.mjs
	@if [ "$$LUCID_DEMO_LIVE_STORE" = "1" ] && [ -n "$$LUCID_DEMO_CDP_URL" ] && [ -n "$$LUCID_DEMO_URL" ]; then $(BUN) run desktop/scripts/demo_p_worlds_checkout_1.mjs; else echo "demo-P-WORLDS.STORE1b: set LUCID_DEMO_LIVE_STORE=1, LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to run the live checkout proof"; fi

.PHONY: demo-P-VIZ.FLEET1
demo-P-VIZ.FLEET1: ## P-VIZ.FLEET1 (ADR-0680): Visualize draws every running fleet lane, including lanes born under an earlier Main session (a New session or an upgrade's restart no longer empties it), and its census matches. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7821): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7821/ node desktop/scripts/demo_p_viz_fleet_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/viz_model.test.ts desktop/renderer/orbit_layout.test.ts desktop/renderer/viz_ledger_model.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_viz_fleet_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_viz_fleet_1.mjs; else echo "demo-P-VIZ.FLEET1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.GAMES3
demo-P-WORLDS.GAMES3: ## P-WORLDS.GAMES3 (ADR-0691): the built-in mini games get real depth (Target tap: levels, moving, shrinking, armored, decoy, golden and freeze targets, a decaying combo meter; Memory cards: 4x3, 4x4 and 6x5 levels with procedural themes, Peek, stars and shuffle-on-mistake; new Agent runner: a three-lane perspective runner with bugs, firewalls, merge conflicts, commits and pickups), all with a start screen, pause, WebAudio and an end screen with the session best, single-file and sandbox-safe; the briefs describe the same mechanics and the sandbox rules. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7821): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7821/ node desktop/scripts/demo_p_worlds_games_3.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/viz_build_model.test.ts desktop/viz_artifact_gate.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_games_3.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_worlds_games_3.mjs; else echo "demo-P-WORLDS.GAMES3: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-VIZ.TRAY2
demo-P-VIZ.TRAY2: ## P-VIZ.TRAY2 (ADR-0690): a chevron at the throw tray's left end folds out four reactions (Celebrate, Wave, Coffee break, Dance) every figure plays, each with its own cooldown; collapsed by default, persisted, Esc folds it; worlds may bring their own (contract v2 `reactions`, `perform`). Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7821, lanes: bun desktop/scripts/fleet_demo/seed_fleet.mjs http://127.0.0.1:7821/ --every 20 --lanes 6): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7821/ node desktop/scripts/demo_p_viz_tray_2.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/viz_tray_reactions.test.ts desktop/renderer/viz_worlds.test.ts desktop/renderer/viz_throw_math.test.ts desktop/renderer/viz_anime_pose.test.ts desktop/renderer/viz_office_pose.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_viz_tray_2.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_viz_tray_2.mjs; else echo "demo-P-VIZ.TRAY2: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-VIZ.STYLEOPT1
demo-P-VIZ.STYLEOPT1: ## P-VIZ.STYLEOPT1 (ADR-0688): the built-in Anime and Professional styles have their own options in the View menu (seven backgrounds, stars, drift, accent, particles, lighting, name tags; Professional floor grid and desk floor; Anime floor plate), stored like a world's, with Reset. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7821): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7821/ node desktop/scripts/demo_p_viz_styleopt_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/viz_builtin_options.test.ts desktop/renderer/viz_worlds.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_viz_styleopt_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_viz_styleopt_1.mjs; else echo "demo-P-VIZ.STYLEOPT1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-VIZ.IDLE1
demo-P-VIZ.IDLE1: ## P-VIZ.IDLE1: the Agent Worlds panel reads an idle agent as idle (the lane's own status word, as on the Fleet card): Send says Send, Stop turn is off, the prompt is sent at once instead of staged. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7851): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7851/ node desktop/scripts/demo_p_viz_idle_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/lane_view_model.test.ts desktop/renderer/viz_model.test.ts
	node --check desktop/scripts/demo_p_viz_idle_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_viz_idle_1.mjs; else echo "demo-P-VIZ.IDLE1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-PROMPTBARS.1
demo-P-PROMPTBARS.1: ## P-PROMPTBARS.1 (ADR-0753, invariant #13): a prompt-bar fix lands on every prompt bar. tools/prompt_bars.json lists the bars; the PR gate asks a prompt-bar PR to name each one; a PDF staged from a Node Buffer is read (it used to be Blocked on every bar); the Agent Worlds panel takes files. P-STT.LANE1 (ADR-0754): the lane cards, the Agent Worlds panel and Ask Lucid get the main composer's Dictate button (one shared mic, dictation_mic.ts). Real-UI proof, every bar that carries files driven through its own "+" with a PDF and a PNG and every bar that carries dictation dictated into with Ctrl+D or its button (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7831; Chrome with --use-fake-ui-for-media-stream --use-fake-device-for-media-stream): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7831/ node desktop/scripts/demo_p_promptbars_1.mjs
	$(BUN) test $(TEST_IGNORES) tools/ux_pr_gate.test.ts harness/knowledge/pdf.test.ts desktop/attachments.test.ts desktop/renderer/attach_ui.test.ts desktop/renderer/dictation.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_promptbars_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_promptbars_1.mjs; else echo "demo-P-PROMPTBARS.1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-ORBIT.STAGE1
demo-P-ORBIT.STAGE1: ## P-ORBIT.STAGE1: a prompt staged in the composer stays with the agent it was staged on, Main's wait with Main, and one the engine refuses comes back. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7841): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7841/ node desktop/scripts/demo_p_orbit_stage_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/queue_model.test.ts
	node --check desktop/scripts/demo_p_orbit_stage_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_orbit_stage_1.mjs; else echo "demo-P-ORBIT.STAGE1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-COMPOSER.COMPACT
demo-P-COMPOSER.COMPACT: ## Compact Main in an isolated QA engine. Set CHROME_PATH and LUCID_DEMO_URL.
	node desktop/scripts/demo_p_compact_main.mjs

.PHONY: demo-P-CHATFLEET.1
demo-P-CHATFLEET.1: demo-P-CHATLINK.1 ## Chat media playback (ffmpeg) and Fleet tiling. Set the same QA engine and browser URLs as P-CHATLINK.1.
	$(BUN) test $(TEST_IGNORES) desktop/renderer/lane_layout.test.ts desktop/renderer/fleet_boards_view.test.ts harness/mcp/testing/fake_acp_script.test.ts
	node --check desktop/scripts/demo_p_chatfleet_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_chatfleet_1.mjs; fi

.PHONY: demo-P-CHATLINK.1
demo-P-CHATLINK.1: ## P-CHATLINK.1 (ADR-0869): a link to a workspace file in an answer opens it, a document in Preview and source in the editor, for Main and for an agent. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7843): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7843/ node desktop/scripts/demo_p_chatlink_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/chat_link.test.ts
	node --check desktop/scripts/demo_p_chatlink_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_chatlink_1.mjs; else echo "demo-P-CHATLINK.1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-VIZ.LANE1
demo-P-VIZ.LANE1: ## P-VIZ.LANE1 (ADR-0683): the Agent Worlds node panel is a Fleet lane card body (one renderer, lane_view.ts): live thinking and tool chips stream in, pasted or dropped images become mini chips with an x, a busy lane's Send stages onto the engine's queue with the strip's Update, Steer, reorder and remove, and the panel resizes by its edges and grip (keyboard too), persisted. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7821): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7821/ node desktop/scripts/demo_p_viz_lane_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/lane_view_model.test.ts desktop/renderer/viz_panel_size.test.ts desktop/renderer/viz_panel_place.test.ts desktop/renderer/viz_model.test.ts desktop/renderer/lane_transcript.test.ts desktop/renderer/fleet_dock_model.test.ts desktop/renderer/queue_model.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_viz_lane_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_viz_lane_1.mjs; else echo "demo-P-VIZ.LANE1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-SESSXFER.1
demo-P-SESSXFER.1: ## P-SESSXFER.1 (ADR-0682): offline session history export and import in one CDS-inspectable file (lucid-history/1: printable ASCII and LF, sorted keys, sha256 per session and payload, home path scrubbed, secrets redacted, every text scanned fail-closed both ways); imports land in the current project as omp transcripts marked imported and untrusted, identical sessions skipped, id conflicts never overwritten. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_sessxfer_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/session_transfer.test.ts desktop/sessions_search.test.ts desktop/sessions_index.test.ts desktop/sessions_archive.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_sessxfer_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_sessxfer_1.mjs; else echo "demo-P-SESSXFER.1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.UPDATE1
demo-P-WORLDS.UPDATE1: ## P-WORLDS.UPDATE1 (ADR-0685): a purchased world with a newer store version gets one "World updates available" notice (remembered engine-side, so a port-rolled launch never repeats it), a dot on the Worlds and Visualize buttons, and a one-line Update beside Export... in the Worlds menu that installs through the store card's verified path. Real-UI proof (QA engine: [QA_PLUGIN_DEV_LOOPBACK=1] bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7821): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7821/ [LUCID_DEMO_WORLD=<zip>] [LUCID_DEMO_WORLD_NEWER=<zip>] node desktop/scripts/demo_p_worlds_update_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/world_updates.test.ts desktop/renderer/plugin_catalog.test.ts desktop/renderer/plugins_flyout.test.ts desktop/renderer/viz_worlds.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_update_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_worlds_update_1.mjs; else echo "demo-P-WORLDS.UPDATE1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-TYPECHECK.1
demo-P-TYPECHECK.1: ## P-TYPECHECK.1 (ADR-0695): the root typecheck (harness, tools, plugins; no DOM lib) is clean again: the engine's settings_store loads the import-free world_update_keys.ts instead of the renderer's world_updates.ts, whose imports reached ui.ts and bridge.ts. Runs the CI job's typecheck and the announced-keys tests.
	$(BUN) x tsc --noEmit
	$(BUN) test $(TEST_IGNORES) desktop/renderer/world_updates.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-VIZ.MOTION1
demo-P-VIZ.MOTION1: ## P-VIZ.MOTION1 (ADR-0696): Visualize's View > Motion, Follow system (default, with a note on a reduced-motion system) or Always animate, which brings back the full Auto tier, particles and full-rate frames for this view only. Real-UI proof, wide and narrow, with prefers-reduced-motion emulated (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_viz_motion_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/perf_tier.test.ts desktop/renderer/viz_model.test.ts tools/ux_pr_gate.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_viz_motion_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_viz_motion_1.mjs; else echo "demo-P-VIZ.MOTION1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-VIZ.PREFS1
demo-P-VIZ.PREFS1: ## P-VIZ.PREFS1 (ADR-0697): the engine keeps Visualize's preferences (view, layout, style and world options, Motion, cast, panel size, ledger place, auto camera, Fly to approvals) behind /api/ui/prefs (ADR-0698's name), localStorage mirrors them, so a port-rolled launch keeps them. Real-UI proof, wide and narrow (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_viz_prefs_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/ui_prefs_store.test.ts desktop/renderer/viz_worlds.test.ts desktop/renderer/viz_cast_prefs.test.ts desktop/renderer/viz_panel_size.test.ts tools/ux_pr_gate.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_viz_prefs_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_viz_prefs_1.mjs; else echo "demo-P-VIZ.PREFS1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-FIRSTRUN.1
demo-P-FIRSTRUN.1: ## P-FIRSTRUN.1 (ADR-0698): one-time toasts ("Make LucidAgent yours", Lucid's holiday and What's new suggestions) stay one-time across a port-rolled launch: their memory, Lucid's suggestion state and the special theme are kept by the engine (/api/ui/prefs) and mirrored in localStorage. Real-UI proof, wide and narrow (fresh QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_firstrun_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/ui_prefs_store.test.ts desktop/renderer/lucid_suggest.test.ts tools/ux_pr_gate.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_firstrun_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_firstrun_1.mjs; else echo "demo-P-FIRSTRUN.1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-PLUGINS.PREMIUM2
demo-P-PLUGINS.PREMIUM2: ## P-PLUGINS.PREMIUM2 (ADR-0699): the Plugins drawer lands on Premium, the Lucid Agent Worlds fold to two rows under a Show all toggle, the Meeting Hub is $9.99/mo per license with Request a quote and the Trainer $9.99/mo. Real-UI proof, wide and narrow (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_plugins_premium_2.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/plugin_catalog.test.ts desktop/renderer/plugins_flyout.test.ts tools/ux_pr_gate.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_plugins_premium_2.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_plugins_premium_2.mjs; else echo "demo-P-PLUGINS.PREMIUM2: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-SHARE.RELAY1
demo-P-SHARE.RELAY1: ## P-SHARE.RELAY1 (ADR-0700): Session Share's "Use the LUCID relay" is a big centered theme-gradient button with an animated SVG glyph and a glow pulse, and the hosted relay reads as the TechLead 187 LLC relay, never self-hosted. Real-UI proof, dock floating and snapped, wide and narrow (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_share_relay_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/collab/manager.test.ts desktop/collab/collab_audit.test.ts tools/ux_pr_gate.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_share_relay_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_share_relay_1.mjs; else echo "demo-P-SHARE.RELAY1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-REPORTS.FIT1
demo-P-REPORTS.FIT1: ## P-REPORTS.FIT1 (ADR-0701): the Engineering Report is about the ticked repos (their logs, commits and PRs) over 7/14/30 days and leads with the measured activity; the panel fills the window. Real-UI proof with a seeded repo, wide and narrow (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_reports_fit_1.mjs
	$(BUN) test $(TEST_IGNORES) harness/brief/engineering_update.test.ts harness/brief/repo_activity.test.ts harness/brief/compliance.test.ts desktop/repo_collect.test.ts tools/ux_pr_gate.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_reports_fit_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_reports_fit_1.mjs; else echo "demo-P-REPORTS.FIT1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-WHATSNEW.1
demo-P-WHATSNEW.1: ## P-WHATSNEW.1 (ADR-0686): a one-time What's new popup after an upgrade (bundled manifest with pictures, seen version kept engine-side, never over onboarding or the suggestion toast), Dismiss points at About > What's new, About replays it read-only. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7821, fresh browser profile): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7821/ node desktop/scripts/demo_p_whatsnew_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/release_notes.test.ts desktop/renderer/whats_new.test.ts desktop/about.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_whatsnew_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_whatsnew_1.mjs; else echo "demo-P-WHATSNEW.1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-DOCS.2
demo-P-DOCS.2: ## P-DOCS.2 (ADR-0681): docs.lucid-agents.com linked from About (Documentation), the tour closer (Get started), the onboarding Connect a provider modal (How to connect your AI) and the palette (Help: open the documentation). Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7821): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7821/ node desktop/scripts/demo_p_docs_2.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/docs_links.test.ts desktop/about.test.ts desktop/tour.test.ts harness/adr_numbering.test.ts
	$(BUN) run desktop/scripts/demo_p_about_1.ts
	node --check desktop/scripts/demo_p_docs_2.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_docs_2.mjs; else echo "demo-P-DOCS.2: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-VIZ.FLASH1
demo-P-VIZ.FLASH1: ## P-VIZ.FLASH1 (ADR-0687): 3D Visualize never presents an empty frame while agents work (an HDR sanitize pass keeps stacked additive glows from overflowing half-float into Inf/NaN through bloom and the tone map). Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7821; Chrome with a GPU and a CDP port): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7821/ node desktop/scripts/demo_p_viz_flash_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/viz_model.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_viz_flash_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_viz_flash_1.mjs; else echo "demo-P-VIZ.FLASH1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.2
demo-P-WORLDS.2: ## P-WORLDS.2 (ADR-0679): eleven new world cards (Field Exercise, Flight Deck, Flight Line, Boot Camp, Sea Rescue, Orbital Ops, Cyber Ops, Special Operations, Florida, Texas, California), each with its own loop and poster, and the world package QA harness: import, draw, every throwable, the storm, a commit, every option value and the sample mini game with no page error, stills per world, and an optional filmed short for the card media. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7821): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7821/?vizDemo=1 LUCID_DEMO_WORLDS=<zip>;<zip> [LUCID_DEMO_OUT=<dir>] [LUCID_DEMO_FILM=1] node desktop/scripts/demo_p_worlds_2.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/plugin_catalog.test.ts desktop/renderer/viz_worlds.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_2.mjs
	@if [ -n "$$LUCID_DEMO_WORLDS" ] && { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_worlds_2.mjs; else echo "demo-P-WORLDS.2: set LUCID_DEMO_WORLDS, LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.3
demo-P-WORLDS.3: ## P-WORLDS.3 (ADR-0703): ten Coming next release cards, real served bytes, Sponsor readiness, hit targets and spacing. Requires LUCID_DEMO_ISOLATED=1, LUCID_DEMO_BROWSER_URL and LUCID_DEMO_URL for an isolated QA engine.
	$(BUN) test $(TEST_IGNORES) desktop/renderer/plugin_catalog.test.ts desktop/renderer/plugins_flyout.test.ts harness/adr_numbering.test.ts
	node desktop/scripts/demo_p_worlds_3.mjs

.PHONY: demo-P-WORLDS.4
demo-P-WORLDS.4: ## P-WORLDS.4 (ADR-0704): the next ten state worlds by population (Arizona to South Carolina) as Coming next release cards among seventy, real served bytes, hit targets and spacing. Requires LUCID_DEMO_ISOLATED=1, LUCID_DEMO_BROWSER_URL and LUCID_DEMO_URL for an isolated QA engine. Package QA: demo-P-WORLDS.2 with LUCID_DEMO_WORLDS listing the ten signed packages.
	$(BUN) test $(TEST_IGNORES) desktop/renderer/plugin_catalog.test.ts desktop/renderer/plugins_flyout.test.ts harness/adr_numbering.test.ts
	node desktop/scripts/demo_p_worlds_4.mjs

.PHONY: demo-P-WORLDS.5
demo-P-WORLDS.5: ## P-WORLDS.5 (ADR-0736): the next ten state worlds by population (Alabama to Arkansas) as Coming next release cards among seventy, real served bytes, hit targets and spacing. Requires LUCID_DEMO_ISOLATED=1, LUCID_DEMO_BROWSER_URL and LUCID_DEMO_URL for an isolated QA engine. Package QA: demo-P-WORLDS.2 with LUCID_DEMO_WORLDS listing the ten signed packages; avatar check: demo-P-WORLDS.5-check.
	$(BUN) test $(TEST_IGNORES) desktop/renderer/plugin_catalog.test.ts desktop/renderer/plugins_flyout.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_5.mjs
	@if [ "$$LUCID_DEMO_ISOLATED" = "1" ] && { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_worlds_5.mjs; else echo "demo-P-WORLDS.5: set LUCID_DEMO_ISOLATED=1, LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.5-check
demo-P-WORLDS.5-check: ## P-WORLDS.5 (ADR-0736): headless check that a Lucid Agent World's figures work as Knowledge World avatars, from the world's source folder (no package, engine or browser): arms on the harmonica, mouth, legs and slip, seated riders, carried props, face not covered, height, feet at y=0, facing +Z. The add-on sweep runs when ADDON=<add-on checkout> is set or ../wt-addon-worlds-4/worlds exists: bun tools/world_kgw_check.ts --root <add-on>/worlds --states (or --src <world dir>)
	$(BUN) test $(TEST_IGNORES) tools/world_kgw_check.test.ts desktop/renderer/kgw_harmonica_hold.test.ts desktop/renderer/kgw_gait.test.ts
	@dir="$${ADDON:-../wt-addon-worlds-4}"; if [ -d "$$dir/worlds" ]; then $(BUN) tools/world_kgw_check.ts --root "$$dir/worlds" --states --keys christmas,farm; else echo "demo-P-WORLDS.5-check: set ADDON=<add-on checkout> to check its worlds (e.g. ADDON=../wt-addon-worlds-4)"; fi

.PHONY: demo-P-POPOVER.PLACER1
demo-P-POPOVER.PLACER1: ## P-POPOVER.PLACER1 (ADR-0737): a popover refit no longer undoes a card's own placement (popover().setPlacer; the Visualize game card keeps Play, Keep and Discard in view). Real proof: demo-P-WORLDS.2 with LUCID_DEMO_WORLDS listing a world package.
	node --check desktop/scripts/demo_p_worlds_2.mjs
.PHONY: demo-P-WORLDS.KG1
demo-P-WORLDS.KG1: ## P-WORLDS.KG1 (ADR-0705): the Knowledge World: the knowledge graph as glowing banyan trees around the agent's cabin by a lake (gators, fireflies, a Reflector lake), treasures on hubs and loners collected into the Chest of Wonders and placed in the cabin, avatars from installed Agent Worlds. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7871): LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7871/ [LUCID_DEMO_WORLDS=<zip>;<zip>] node desktop/scripts/demo_p_worlds_kg1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/kgw_model.test.ts desktop/renderer/ui_prefs_store.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_kg1.mjs
	@if [ "$$LUCID_DEMO_ISOLATED" = "1" ] && { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_worlds_kg1.mjs; else echo "demo-P-WORLDS.KG1: set LUCID_DEMO_ISOLATED=1, LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.KG2
demo-P-WORLDS.KG2: ## P-WORLDS.KG2 (ADR-0706): the Knowledge World's lake, banyan bark and leaf clusters, grass, forest floor, sky and cabin materials drawn with procedural shaders ported from MIT projects (webgl-noise, realistic-forest, Ultra-Water, dryad, jungle-trail, glsl-studies, threejs-sims-house-builder, gremlin-church). Same real-UI proof as KG1, which also fails on any WebGL shader error and on missing KG2 served-bundle markers.
	$(BUN) test $(TEST_IGNORES) desktop/renderer/kgw_model.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_kg1.mjs
	@if [ "$$LUCID_DEMO_ISOLATED" = "1" ] && { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_worlds_kg1.mjs; else echo "demo-P-WORLDS.KG2: set LUCID_DEMO_ISOLATED=1, LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.POLISH1
demo-P-WORLDS.POLISH1: ## P-WORLDS.POLISH1 (ADR-0707): the host finish every Lucid Agent World inherits: streams fade near the camera, exposure and lights follow the world's sky, Full multisamples and grounds figures with contact shadows, a larger dithered and vignetted sky, a cel rim on every world figure. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881): LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7881/ LUCID_DEMO_WORLDS="<light-sky zip>;<dark-sky zip>" node desktop/scripts/demo_p_worlds_polish1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/viz_model.test.ts desktop/renderer/viz_worlds.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_polish1.mjs
	@if [ "$$LUCID_DEMO_ISOLATED" = "1" ] && { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ] && [ -n "$$LUCID_DEMO_WORLDS" ]; then node desktop/scripts/demo_p_worlds_polish1.mjs; else echo "demo-P-WORLDS.POLISH1: set LUCID_DEMO_ISOLATED=1, LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL), LUCID_DEMO_URL and LUCID_DEMO_WORLDS to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.TALK1
demo-P-WORLDS.TALK1: ## P-WORLDS.TALK1 (ADR-0708): click an Agent World figure and talk with it about its work: first-person answers in 5th-grade words from that agent's own scanned work (/api/agent-talk), a voice per agent (pinned, or picked to match its cast) on any ready engine, the mic, redirect cards sent through the panel's prompt path, Set up voices when none is ready. Real-UI proof (QA engine without cloud voice keys: env -u ELEVENLABS_API_KEY -u OPENAI_API_KEY bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881; a browser with --use-fake-ui-for-media-stream --use-fake-device-for-media-stream --autoplay-policy=no-user-gesture-required): LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7881/ LUCID_DEMO_WORLDS="<world zip>" node desktop/scripts/demo_p_worlds_talk1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/agent_talk_service.test.ts desktop/renderer/viz_voice.test.ts desktop/subagent_activity.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_talk1.mjs
	@if [ "$$LUCID_DEMO_ISOLATED" = "1" ] && { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ] && [ -n "$$LUCID_DEMO_WORLDS" ]; then node desktop/scripts/demo_p_worlds_talk1.mjs; else echo "demo-P-WORLDS.TALK1: set LUCID_DEMO_ISOLATED=1, LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL), LUCID_DEMO_URL and LUCID_DEMO_WORLDS to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.KG3
demo-P-WORLDS.KG3: ## P-WORLDS.KG3 (ADR-0709): the Knowledge World cabin's workshop wing: a crafting table, a workbench, a bell and four frames the avatar walks to (a click or E), Mini Lucid's one-step-at-a-time guide, WebAudio bell. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881): LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7881/ node desktop/scripts/demo_p_worlds_kg3.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/kgw_interact.test.ts desktop/renderer/kgw_model.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_kg3.mjs
	@if [ "$$LUCID_DEMO_ISOLATED" = "1" ] && { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_worlds_kg3.mjs; else echo "demo-P-WORLDS.KG3: set LUCID_DEMO_ISOLATED=1, LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.KG4
demo-P-WORLDS.KG4: ## P-WORLDS.KG4 (ADR-0710): crafting at the crafting table: a goal plus documents, a folder or just the idea becomes a reviewed draft (follow-up questions, a flat-graph draft window to inspect, add, delete, search and connect), added to a named knowledge graph (pre-checked auto-add), then the new leaves grow in, the camera flies to them and a reward lands in the chest. Same QA setup as KG3: node desktop/scripts/demo_p_worlds_kg4.mjs
	$(BUN) test $(TEST_IGNORES) desktop/kgw_draft.test.ts desktop/renderer/kgw_draft_edit.test.ts desktop/renderer/kgw_model.test.ts harness/mcp/testing/fake_acp_script.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_kg4.mjs
	@if [ "$$LUCID_DEMO_ISOLATED" = "1" ] && { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_worlds_kg4.mjs; else echo "demo-P-WORLDS.KG4: set LUCID_DEMO_ISOLATED=1, LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.KG5
demo-P-WORLDS.KG5: ## P-WORLDS.KG5 (ADR-0711): pictures in the cabin's frames (open and crop, or paint, at the frame's own size), a digital frame's slideshow, and the world asset store (magic-byte typed, capped, served under a no-script CSP) with the music, chat-file and system routes and the Grok export adapter for KG7/KG8. Same QA setup as KG3: node desktop/scripts/demo_p_worlds_kg5.mjs
	$(BUN) test $(TEST_IGNORES) desktop/kgw_assets.test.ts desktop/renderer/kgw_image_fit.test.ts desktop/renderer/kgw_model.test.ts desktop/renderer/kgw_exports.test.ts desktop/export_loader.test.ts desktop/lockdown_route.test.ts harness/personal/import_adapters.test.ts harness/voice/elevenlabs.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_kg5.mjs
	@if [ "$$LUCID_DEMO_ISOLATED" = "1" ] && { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_worlds_kg5.mjs; else echo "demo-P-WORLDS.KG5: set LUCID_DEMO_ISOLATED=1, LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.KG6
demo-P-WORLDS.KG6: ## P-WORLDS.KG6 (ADR-0712): the Knowledge World's Island style: a raised beach house on a crescent island around a moonlit bay, a pier, a jungle wall and volcanic mountains, the knowledge trees as palm groves linked by glowing lianas. Same QA setup as KG3: node desktop/scripts/demo_p_worlds_kg6.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/kgw_model.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_kg6.mjs
	@if [ "$$LUCID_DEMO_ISOLATED" = "1" ] && { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_worlds_kg6.mjs; else echo "demo-P-WORLDS.KG6: set LUCID_DEMO_ISOLATED=1, LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.KG7
demo-P-WORLDS.KG7: ## P-WORLDS.KG7 (ADR-0713): fishing off the dock or pier (cast, strike, reel by the line, cut it when a predator comes; a catch book per place), a fire pit to light and sit by, and music (a playlist from files or a folder, or ElevenLabs Compose with your key). QA engine WITHOUT cloud voice keys (Compose must refuse): env -u ELEVENLABS_API_KEY -u OPENAI_API_KEY bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881; then node desktop/scripts/demo_p_worlds_kg7.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/kgw_fishing_model.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_kg7.mjs
	@if [ "$$LUCID_DEMO_ISOLATED" = "1" ] && { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_worlds_kg7.mjs; else echo "demo-P-WORLDS.KG7: set LUCID_DEMO_ISOLATED=1, LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.KG8
demo-P-WORLDS.KG8: ## P-WORLDS.KG8 (ADR-0714): the workbench forges three finds into one and brings ChatGPT, Claude, Gemini or Grok history in (a step-by-step walkthrough with copyable links or, in the desktop app, a Fleet agent in the agent browser; reminders until imported), a progress pill while the user plays, a lighter world while the machine is busy, the bell and See it flat / in orbit at the end. Same QA setup as KG7 (run demo_p_worlds_kg4 first for three chest finds): node desktop/scripts/demo_p_worlds_kg8.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/kgw_forge.test.ts desktop/renderer/kgw_load.test.ts desktop/renderer/kgw_exports.test.ts harness/mcp/testing/fake_acp_script.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_kg8.mjs
	@if [ "$$LUCID_DEMO_ISOLATED" = "1" ] && { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_worlds_kg8.mjs; else echo "demo-P-WORLDS.KG8: set LUCID_DEMO_ISOLATED=1, LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.KG10
demo-P-WORLDS.KG10: ## P-WORLDS.KG10 (ADR-0715): lures forged, painted and named at the workbench (heat and hammer, an auto name you can change), packs lost with the line, lure kinds that catch different fish, rods crafted at the crafting table and kept in the cabin's rod rack, detailed 3D fish, and five old notes that unlock the Leviathan lure for the monsters (a giant alligator, a Goliath grouper, a tiger shark, the Loch Ness Monster). QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881; then node desktop/scripts/demo_p_worlds_kg10.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/kgw_tackle.test.ts desktop/renderer/kgw_fishing_model.test.ts desktop/renderer/kgw_fish_meshes.test.ts desktop/renderer/kgw_tackle_meshes.test.ts desktop/renderer/kgw_interact.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_kg10.mjs
	@if [ "$$LUCID_DEMO_ISOLATED" = "1" ] && { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_worlds_kg10.mjs; else echo "demo-P-WORLDS.KG10: set LUCID_DEMO_ISOLATED=1, LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.KG11
demo-P-WORLDS.KG11: ## P-WORLDS.KG11 (ADR-0716): every forged lure or rod offers a grooming pass (an agent reads a chat export, folder, files, a public page or a graph for missed connections and facts about you while you play; then the item is revealed with a fanfare and the proposals are reviewed and added only when chosen), points and tiers with perks and reward tackle, climbing the grove's trees with the arrow keys for treasures and tackle caches, and rack rods that read from above. QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881; then node desktop/scripts/demo_p_worlds_kg11.mjs
	$(BUN) test $(TEST_IGNORES) desktop/kgw_groom.test.ts desktop/kgw_groom_job.test.ts desktop/kgw_url_fetch.test.ts desktop/renderer/kgw_points.test.ts desktop/renderer/kgw_climb.test.ts desktop/renderer/kgw_tackle.test.ts desktop/renderer/kgw_tackle_meshes.test.ts harness/mcp/testing/fake_acp_script.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_kg11.mjs
	@if [ "$$LUCID_DEMO_ISOLATED" = "1" ] && { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_worlds_kg11.mjs; else echo "demo-P-WORLDS.KG11: set LUCID_DEMO_ISOLATED=1, LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.KG12
demo-P-WORLDS.KG12: ## P-WORLDS.KG12 (ADR-0717): the harmonica by the campfire: a face close-up of any avatar playing, Listen (public-domain country and folk, and pop culture classics; Zoom away while it plays), free play on the keyboard, lessons with notes gliding to the holes and a reward at 90%. QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881; then node desktop/scripts/demo_p_worlds_kg12.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/kgw_harmonica.test.ts desktop/renderer/kgw_harmonica_audio.test.ts desktop/renderer/kgw_harmonica_mesh.test.ts desktop/renderer/kgw_points.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_kg12.mjs
	@if [ "$$LUCID_DEMO_ISOLATED" = "1" ] && { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_worlds_kg12.mjs; else echo "demo-P-WORLDS.KG12: set LUCID_DEMO_ISOLATED=1, LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.KG13
demo-P-WORLDS.KG13: ## P-WORLDS.KG13 (ADR-0718): the avatar's hands hold the harmonica, for the mini Lucid and every Agent World figure (arms found from the figure's own joint tree, a two-bone solve after its pose; creatures play hands-free). QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881; then node desktop/scripts/demo_p_worlds_kg13.mjs (imports signed worlds from ../lucidagentIDEaddon/worlds/dist or LUCID_DEMO_WORLDS)
	$(BUN) test $(TEST_IGNORES) desktop/renderer/kgw_harmonica_hold.test.ts desktop/renderer/kgw_harmonica_mesh.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_kg13.mjs
	@if [ "$$LUCID_DEMO_ISOLATED" = "1" ] && { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_worlds_kg13.mjs; else echo "demo-P-WORLDS.KG13: set LUCID_DEMO_ISOLATED=1, LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.KG14
demo-P-WORLDS.KG14: ## P-WORLDS.KG14 (ADR-0719): agents' approval asks float in the Knowledge World's top-left corner (agent, model, kind, preview, reason, auto-deny countdown, Explain) and are answered there through the chat's and the Fleet's own routes. QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881; then node desktop/scripts/demo_p_worlds_kg14.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/kgw_asks.test.ts desktop/renderer/viz_model.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_kg14.mjs
	@if [ "$$LUCID_DEMO_ISOLATED" = "1" ] && { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_worlds_kg14.mjs; else echo "demo-P-WORLDS.KG14: set LUCID_DEMO_ISOLATED=1, LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.KG15
demo-P-WORLDS.KG15: ## P-WORLDS.KG15 (ADR-0720): every avatar walks with a procedural gait (legs found in its own rig, planted feet, walk and run) and roams the whole grove (WASD, Shift runs, click to walk, the fire, the dock, the trees and the door walked to, no teleports), with the third-person follow camera (either mouse button turns it around the avatar, the wheel zooms, walls pull it in). QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881; then node desktop/scripts/demo_p_worlds_kg15.mjs (imports every world package in ../lucidagentIDEaddon/worlds/dist or LUCID_DEMO_WORLDS; LUCID_DEMO_SWEEP=0 skips the avatar sweep)
	$(BUN) test $(TEST_IGNORES) desktop/renderer/kgw_gait.test.ts desktop/renderer/kgw_roam.test.ts desktop/renderer/kgw_follow_cam.test.ts desktop/renderer/kgw_harmonica_hold.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_kg15.mjs
	@if [ "$$LUCID_DEMO_ISOLATED" = "1" ] && { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_worlds_kg15.mjs; else echo "demo-P-WORLDS.KG15: set LUCID_DEMO_ISOLATED=1, LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.KG17
demo-P-WORLDS.KG17: ## P-WORLDS.KG17 (ADR-0732): Day mode for the Knowledge World (View menu Time of day: Night, Day, Auto). QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7842; browser: chrome --remote-debugging-port=9342 --user-data-dir=<temp dir> --autoplay-policy=no-user-gesture-required; then LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9342 LUCID_DEMO_URL=http://127.0.0.1:7842/ node desktop/scripts/demo_p_worlds_kg17.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/kgw_daylight.test.ts desktop/renderer/kgw_model.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_kg17.mjs
	@if [ "$$LUCID_DEMO_ISOLATED" = "1" ] && { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_worlds_kg17.mjs; else echo "demo-P-WORLDS.KG17: set LUCID_DEMO_ISOLATED=1, LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.KG18
demo-P-WORLDS.KG18: ## P-WORLDS.KG18 (ADR-0733): the roast keeps going with the cook panel closed (walk away, go indoors, fish or play the harmonica); a label over the spit near the fire, a chip elsewhere that walks you back, E or the spit reopens the cook panel at it, nudges at perfect and before it chars, saved across reopening the world. QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7843; browser on CDP 9343; then LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9343 LUCID_DEMO_URL=http://127.0.0.1:7843/ node desktop/scripts/demo_p_worlds_kg18.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/kgw_roast.test.ts desktop/renderer/kgw_cook.test.ts desktop/renderer/kgw_spit.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_kg18.mjs
	@if [ "$$LUCID_DEMO_ISOLATED" = "1" ] && { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_worlds_kg18.mjs; else echo "demo-P-WORLDS.KG18: set LUCID_DEMO_ISOLATED=1, LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.KG19
demo-P-WORLDS.KG19: ## P-WORLDS.KG19 (ADR-0734): the Sasquatch of the Knowledge World: prints and signs, peeks, runs past at 1.1x the avatar's run, drinks, thuds on the house that startle the avatar, never hurt by arrows, a theft and LEAVE ME BE after being shot at, a friend at the fire after a Leviathan-class catch who returns what it took and beams. QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7844; browser --remote-debugging-port=9344 --user-data-dir=<temp> --autoplay-policy=no-user-gesture-required; then LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9344 LUCID_DEMO_URL=http://127.0.0.1:7844/ node desktop/scripts/demo_p_worlds_kg19.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/kgw_sasquatch_model.test.ts desktop/renderer/kgw_sasquatch.test.ts desktop/renderer/kgw_points.test.ts desktop/renderer/kgw_hunt_model.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_worlds_kg19.mjs
	@if [ "$$LUCID_DEMO_ISOLATED" = "1" ] && { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_worlds_kg19.mjs; else echo "demo-P-WORLDS.KG19: set LUCID_DEMO_ISOLATED=1, LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.KG20
demo-P-WORLDS.KG20: ## P-WORLDS.KG20 (ADR-0735): the Knowledge World picture tour: the Tour button and View menu item, the first-open tour for a new user (waits for asks and dialogs), the New dot and What's new for a returning user, keys, dots, filmstrip, focus trap, lazy pictures and the missing-picture placeholder, wide and narrow; the pictures come from capture_kgw_tour.mjs. QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881; then LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7881/ node desktop/scripts/demo_p_worlds_kg20.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/kgw_tour_model.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/capture_kgw_tour.mjs
	node --check desktop/scripts/demo_p_worlds_kg20.mjs
	@if [ "$$LUCID_DEMO_ISOLATED" = "1" ] && { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_worlds_kg20.mjs; else echo "demo-P-WORLDS.KG20: set LUCID_DEMO_ISOLATED=1, LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-WORLDS.HEAL1
demo-P-WORLDS.HEAL1: ## P-WORLDS.HEAL1 (ADR-0662): purchased worlds and store plugins survive upgrades and glitches: an install ledger outside plugins/ plus a signed backup per package; at engine start (and GET /api/plugins/health, POST /api/plugins/restore) a missing or damaged install is moved to plugins-quarantine and reinstalled from its backup through every install gate (a tampered backup is refused); what is still missing reinstalls from the store when the account owns it, else the user is told how to restore it
	$(BUN) test $(TEST_IGNORES) desktop/plugins/restore.test.ts desktop/plugins/install.test.ts desktop/plugins/runtime.test.ts desktop/renderer/plugin_restore.test.ts desktop/renderer/plugins_flyout.test.ts desktop/renderer/viz_worlds.test.ts

.PHONY: demo-P-VIZ.NOFLASH1
demo-P-VIZ.NOFLASH1: ## P-VIZ.NOFLASH1 (ADR-0663): Visualize never flashes a black or white frame under CPU pressure: a tier change swaps the new scene in on its first whole frame (the old picture stays, relieved, until then), resize draws in the same task, the governor has hysteresis and steps (spaced) straight to the tier the measured frame time supports, a lost GPU context is rebuilt once, and a saved world is drawn from the first visible frame (the spinner waits for it). Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/?vizDemo=1 bun desktop/scripts/demo_p_viz_noflash_1.mjs against a QA instance (CPU throttled x6 then x10, screencast luminance per frame)
	$(BUN) test $(TEST_IGNORES) desktop/renderer/perf_tier.test.ts
	node --check desktop/scripts/demo_p_viz_noflash_1.mjs
	@if [ -n "$$LUCID_DEMO_CDP_URL" ] && [ -n "$$LUCID_DEMO_URL" ]; then $(BUN) run desktop/scripts/demo_p_viz_noflash_1.mjs; else echo "demo-P-VIZ.NOFLASH1: set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-FLEET.DEMO1
demo-P-FLEET.DEMO1: ## P-FLEET.DEMO1 (ADR-0657): the scripted fake fleet for QA and video: FAKE_ACP_MODE=script replays the security-first scripts (prose, tools, one permission ask, a delegation, cancel). Live: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811, then bun desktop/scripts/fleet_demo/seed_fleet.mjs http://127.0.0.1:7811/ --every 60
	$(BUN) test $(TEST_IGNORES) harness/mcp/testing/fake_acp_script.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/fleet_demo/start_qa_fleet.mjs
	node --check desktop/scripts/fleet_demo/seed_fleet.mjs

.PHONY: demo-P-SANDBOX.WIN1
demo-P-SANDBOX.WIN1: ## P-SANDBOX.WIN1 (ADR-0658): the Windows sandbox names the one concrete reason it is not isolated (headline + Prepare host under it), host prep pending skips the round trip, and the same UAC prompt registers the "LUCID MXC null device" boot task at a pinned copy under Program Files
	$(BUN) test $(TEST_IGNORES) desktop/mxc_runtime.test.ts harness/runs/sandbox_mxc.test.ts harness/runs/sandbox_exec.test.ts desktop/renderer/sandbox_panel.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-SANDBOX.GRANT1
demo-P-SANDBOX.GRANT1: ## P-SANDBOX.GRANT1 (ADR-0824): a sandbox folder approval lives in engine memory - a forged pending row in the agent-writable grants file claims nothing, and too-broad or redirected folders are refused before the ACL helper runs
	$(BUN) test $(TEST_IGNORES) desktop/sandbox_grants.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-SEC.SPAWNPATH1
demo-P-SEC.SPAWNPATH1: ## P-SEC.SPAWNPATH1 (ADR-0833): host spawns never run an exe from the child's working folder - git, gh, omp and every Windows system tool are named by absolute path (System32 or PATH's absolute entries), a git.exe/gh.exe planted in the spawn folder never runs (Windows real-process proof), the sandbox helper and a remote agent command are located by absolute path, the Azure CLI runs from a Program Files (x86) path, and no desktop/, harness/, tools/ or plugins/ source spawns a deny-listed bare name
	$(BUN) test $(TEST_IGNORES) desktop/exe_path.test.ts desktop/spawn_plant.test.ts desktop/spawn_bare_name.test.ts desktop/omp_bin.test.ts harness/runs/sandbox_exec.test.ts harness/omp/azure_entra.test.ts harness/mcp/acp_client.test.ts harness/launcher/lucid_acp.test.ts tools/appcontainer/lucid_appcontainer.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-SEC.STARTFOLDER1
demo-P-SEC.STARTFOLDER1: ## P-SEC.STARTFOLDER1 (ADR-0858): omp starts in LUCID's start folder and goes to the workspace with --cwd - the folder's own rule, what each kind of start sees, omp's worker threads and helper processes, the sandbox plans, and a scan over every start of omp and bun
	$(BUN) test $(TEST_IGNORES) desktop/start_folder.test.ts desktop/start_folder_sites.test.ts harness/omp/start_preload.test.ts harness/omp/dotenv_read.test.ts harness/omp/omp_reentry.test.ts harness/runs/sandbox_start_folder.test.ts desktop/omp_bin.test.ts harness/launcher/lucid_acp.test.ts harness/launcher/launch_env.test.ts harness/launcher/herd_cli.test.ts desktop/browser_relay_host.test.ts harness/adr_numbering.test.ts

.PHONY: demo-P-AUTH.RELOGIN1
demo-P-AUTH.RELOGIN1: ## P-AUTH.RELOGIN1 (ADR-0640): a sign-in omp dropped (or that vanished) gets a callout under the model pill and a Login row under the picker's model name; logging back in restores the displaced model. Real-UI proof: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_p_auth_relogin_1.mjs against a seeded QA engine (ADR-0640)
	$(BUN) test $(TEST_IGNORES) desktop/oauth_relogin.test.ts desktop/renderer/relogin.test.ts desktop/release_cleanup.test.ts desktop/auth_vault.test.ts tools/ux_pr_gate.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_auth_relogin_1.mjs

.PHONY: demo-P-DOCS.0
demo-P-DOCS.0: ## P-DOCS.0 (ADR-0660): the 2.6.1 docs release: every relative image README.md shows exists (markdown and <img> tags, fenced code skipped), README names v2.6.1 the current stable release, and ADR numbers stay unique with ADR-0660 (the docs.lucid-agents.com plan)
	$(BUN) test $(TEST_IGNORES) harness/adr_numbering.test.ts tools/readme_images.test.ts

.PHONY: demo-P-DOCS.1
demo-P-DOCS.1: ## P-DOCS.1 (ADR-0660): docs.lucid-agents.com. Recaptures every docs screenshot from the real app on an isolated QA engine (desktop/scripts/docs_capture_p_docs_1.mjs, steps in desktop/scripts/docs_shots/; a step that cannot find its element fails), then builds the docs repo checked out beside this one (../lucid-agent-docs, or DOCS_REPO=...) and fails on a broken link, an image without alt text, a video without captions, an em dash, a missing shot, or (P-DOCS.1b, in Chrome) a callout layer off its image or two callout numbers on top of each other. The worlds shots import signed world packages from ../lucidagentIDEaddon/worlds/dist (or LUCID_DOCS_WORLDS_DIR)
	$(BUN) test $(TEST_IGNORES) harness/adr_numbering.test.ts
	$(BUN) desktop/scripts/docs_capture_p_docs_1.mjs --docs $(or $(DOCS_REPO),../lucid-agent-docs)
	cd $(or $(DOCS_REPO),../lucid-agent-docs) && bun install --frozen-lockfile && bun run check

.PHONY: demo-P-PREVIEW.CHIP1
demo-P-PREVIEW.CHIP1: ## P-PREVIEW.CHIP1: one preview chip (preview_chip.ts, .pchip) in the composer, inside each fleet lane's transcript (upper-right, out of the header, never over the lane's composer; the page alone on a narrow card), above each orbit spoke and beside each agent and Main in Agent Worlds (stacked over its artifact chip, hover card with title, path, Open preview and the agent's snapshots); an Agent Worlds chip flies the Preview out over Visualize (z 94, resizable), X, Esc or a press on the world slides it back to the chip, a second Esc closes Visualize. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811, then bun desktop/scripts/fleet_demo/seed_fleet.mjs http://127.0.0.1:7811/ --lanes 2 --no-main): LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:7811/?vizScript=1 node desktop/scripts/demo_p_preview_chip_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/preview_curtain.test.ts desktop/renderer/preview_tabs.test.ts tools/ux_pr_gate.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_preview_chip_1.mjs
	@if [ -n "$$LUCID_DEMO_CDP_URL" ] && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_preview_chip_1.mjs; else echo "demo-P-PREVIEW.CHIP1: set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL (with ?vizScript=1) to run the real-UI proof"; fi

.PHONY: demo-P-AGENT.ACTIVATE1
demo-P-AGENT.ACTIVATE1: ## P-RAIL.AGENTS1 Activate: the Agents rail's hover module starts a Fleet lane in the folder (card up, input focused), an Agent World session (background lane, Visualize on its prompt panel, input focused), or takes over the main composer (Main's session continues in a Fleet lane resuming it; a busy Main asks first: Move it now, or After this turn with a cancellable pending status). Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811): LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_agent_activate_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/agent_activate.test.ts tools/ux_pr_gate.test.ts
	node --check desktop/scripts/demo_p_agent_activate_1.mjs
	@if [ -n "$$LUCID_DEMO_CDP_URL" ] && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_agent_activate_1.mjs; else echo "demo-P-AGENT.ACTIVATE1: set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-RAIL.AGENTS1
demo-P-RAIL.AGENTS1: ## P-RAIL.AGENTS1: the rail's Agents view: a mini Lucid toggle right of the expand button flips Metrics and Agents (lucid.rail.view; new installs land on Agents); one glass-brick Lucid per folder (recents, Main's folder, live lanes' folders, plus added or kept ones; lucid.agents.v1), typing while an agent works there, meditating and glancing when idle, the turn-end ring; thin arrows step 3 Agents or a page; drag or Alt+Arrow reorders (neighbors notice, FLIP); the hover module recolors, renames, activates and removes with confirm and Undo. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811): LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_rail_agents_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/agents_store.test.ts desktop/renderer/agents_rail.test.ts tools/ux_pr_gate.test.ts
	node --check desktop/scripts/demo_p_rail_agents_1.mjs
	@if [ -n "$$LUCID_DEMO_CDP_URL" ] && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_rail_agents_1.mjs; else echo "demo-P-RAIL.AGENTS1: set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-RAIL.AGENTS1c
demo-P-RAIL.AGENTS1c: ## P-RAIL.AGENTS1c: + Add agent on the rail opens a two-step popover, not the OS folder dialog: step 1 explains what an Agent is and that it lives in one folder (recent folders in a click, or Choose a folder), step 2 names it and asks what it will do (the workspace setup purposes, persisted as AgentRecord.purpose, shown in its module, and answering the setup's purpose question for that folder). Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811): LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_rail_agents_1c.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/agents_store.test.ts desktop/renderer/agents_rail.test.ts tools/ux_pr_gate.test.ts
	node --check desktop/scripts/demo_p_rail_agents_1c.mjs
	@if [ -n "$$LUCID_DEMO_CDP_URL" ] && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_rail_agents_1c.mjs; else echo "demo-P-RAIL.AGENTS1c: set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-BUDDY.1
demo-P-BUDDY.1: ## P-BUDDY.1: floating Agent buddies: a small glass-brick Lucid in its folder's color on the upper-left corner of the main composer, each Fleet card's composer and beside each Agent Worlds node; a few-pixel ellipse drift and a soft glow, drag anywhere (persisted, double-click resets); ideas from a smaller current model (POST /api/buddy/suggest, scanned and fenced, fail-closed) after each turn or on a click, each one runnable in a parallel worktree lane or handed to Ask Lucid, now in the Agents style with the boxless Lucid. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811): LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_buddy_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/agent_buddy.test.ts desktop/agent_buddy_service.test.ts desktop/checker_model.test.ts desktop/renderer/agents_rail.test.ts desktop/renderer/settings_nav.test.ts tools/ux_pr_gate.test.ts
	node --check desktop/scripts/demo_p_buddy_1.mjs
	@if [ -n "$$LUCID_DEMO_CDP_URL" ] && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_buddy_1.mjs; else echo "demo-P-BUDDY.1: set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-SPINUP.1
demo-P-SPINUP.1: ## P-SPINUP.1 (+ P-RAIL.AGENTS1d): a starting agent is shown, not just noted: a walking mini Lucid in its Agent's color crosses the top edge of the composer (Main booting, restoring or moving), of a starting Fleet card, or the starting lane's Agent Worlds node, under a glass status bubble that names the Agent and cycles playful lines (honest ones after 30 s and 90 s), then says it is ready and leaves; on the rail a working Agent stays at full opacity while idle ones rest at .55 (sidebar open or collapsed). Real-UI proof (QA engine: QA_AGENT_START_MS=6000 bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811): LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_spinup_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/agent_spinup.test.ts desktop/renderer/agent_buddy.test.ts desktop/renderer/agents_rail.test.ts tools/ux_pr_gate.test.ts
	node --check desktop/scripts/demo_p_spinup_1.mjs
	@if [ -n "$$LUCID_DEMO_CDP_URL" ] && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_spinup_1.mjs; else echo "demo-P-SPINUP.1: set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-PERF.IDLE1
demo-P-PERF.IDLE1: ## P-PERF.IDLE1: opening LUCID runs no git and an idle window draws nothing. The repo chip and every lane read branch, HEAD and push target from the .git files (no process); the lines tile shows the remembered count (kept across restarts) and runs git only when clicked; the omp session tree (19k files here) is one incremental, watched index instead of three 15 s re-walks; the usage ledger, code activity, compaction policy and obs DB reads are keyed on what they read; idle rail figures hold still and working ones are stepped 8 times a second. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_perf_idle_1.mjs
	$(BUN) test $(TEST_IGNORES) tools/session_files.test.ts desktop/repo_fs.test.ts desktop/repo_identity.test.ts harness/code_activity.test.ts harness/usage_ledger.test.ts desktop/sessions.test.ts desktop/sessions_index.test.ts desktop/sessions_asklucid.test.ts desktop/sessions_ingest.test.ts desktop/renderer/agents_rail.test.ts tools/ux_pr_gate.test.ts
	node --check desktop/scripts/demo_p_perf_idle_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_perf_idle_1.mjs; else echo "demo-P-PERF.IDLE1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-FLEET.CONN1
demo-P-FLEET.CONN1: ## P-FLEET.CONN1: with several agents working, the window's other requests to the engine are still answered. Every running agent, Main's turn and each Visualize watch hold one HTTP connection open; Chromium's six-per-host cap then queued fleet status forever (Visualize "0 agents", status "Checking"). main.ts lifts the cap for the loopback hosts; Visualize's fleet poll also gives up on a reply after 10 s instead of stopping. Proof in this repo's Electron: 8 open streams, then one quick request, pending without the switch and answered with it.
	$(BUN) run desktop/scripts/demo_p_fleet_conn_1.ts

.PHONY: demo-P-FLEET.CONN1-live
demo-P-FLEET.CONN1-live: ## P-FLEET.CONN1 live: real lanes on a real (local, zero-cost) model, their turns streamed by the window like the Fleet grid; every second the rail's working/idle tiles must match the engine within one poll cycle and the window must keep answering. LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9340 LUCID_DEMO_URL=http://127.0.0.1:5401/ LUCID_DEMO_MODEL=dgx-spark/glm-5.3-flash LUCID_DEMO_LANES=5 node desktop/scripts/demo_p_rail_live_1.mjs
	node --check desktop/scripts/demo_p_rail_live_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_rail_live_1.mjs; else echo "demo-P-FLEET.CONN1-live: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL), LUCID_DEMO_URL and LUCID_DEMO_MODEL to run it"; fi

.PHONY: demo-P-PREVIEW.CHIPX1
demo-P-PREVIEW.CHIPX1: ## P-PREVIEW.CHIPX1 (ADR-0678): hovering a Fleet lane's preview chip (its card or its Orbit spoke) shows a tiny red x on its upper-right corner (no clicks until then); a click hides the chip on the card, spoke and Agent Worlds node without a takeover, a toast offers Undo, and the same page written again keeps it hidden. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811, the page past first run): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_preview_chip_x1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/preview_curtain.test.ts tools/ux_pr_gate.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_preview_chip_x1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_preview_chip_x1.mjs; else echo "demo-P-PREVIEW.CHIPX1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-DIFFNOTE.1
demo-P-DIFFNOTE.1: ## P-DIFFNOTE.1 (ADR-0782): the agent card's Changes button opens Review changes: the agent's worktree diff as hunks, line notes by the gutter + or Shift-drag and c (Enter saves, Shift+Enter newline, Esc cancels), "Send N notes to agent" staging ONE scanned prompt with every note, and Commit opening the commit panel above the dialog. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7832, a browser with --remote-debugging-port=9342): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9342 LUCID_DEMO_URL=http://127.0.0.1:7832/ node desktop/scripts/demo_p_diffnote_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/lane_review_model.test.ts desktop/lane_review.test.ts harness/adr_numbering.test.ts tools/ux_pr_gate.test.ts
	node --check desktop/scripts/demo_p_diffnote_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_diffnote_1.mjs; else echo "demo-P-DIFFNOTE.1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-OVERLAP.1
demo-P-OVERLAP.1: ## P-OVERLAP.1 (ADR-0693): the four #677 overlaps: a toast raised in the Provider Hub is topmost over its backdrop; a lane's floating Agent sits above its approval bar, off the ask's text; a world buddy steps off its node's preview chip; the role legend steps aside under the Agent Worlds node panel. Real-UI proof, wide and narrow (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_overlap_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/agent_buddy.test.ts desktop/renderer/viz_panel_place.test.ts tools/ux_pr_gate.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_overlap_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_overlap_1.mjs; else echo "demo-P-OVERLAP.1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-PREVIEW.CHIPOFF1
demo-P-PREVIEW.CHIPOFF1: ## P-PREVIEW.CHIPOFF1 (ADR-0694): an Agent Worlds node's preview and artifact chips hide when the node leaves the stage (they used to pin themselves to its edge, under a docked node panel) and come back with it. Real-UI proof, wide and narrow (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_preview_chip_off1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/preview_curtain.test.ts desktop/renderer/agent_buddy.test.ts tools/ux_pr_gate.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_preview_chip_off1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_preview_chip_off1.mjs; else echo "demo-P-PREVIEW.CHIPOFF1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-PICK.1
demo-P-PICK.1: ## P-PICK.1 (ADR-0786): Pick element in the Preview panel: the Pick button or Ctrl+Shift+C arms it, a highlight with a tag/class label follows the pointer without taking it, a click picks without pressing the page, Esc stops; each pick (unique selector, capped outerHTML, style subset, box, screenshot in the desktop app, page, note) lands on the composer as a scanned chip named by its selector and reaches the model inside the untrusted delimiters. Real-UI proof, wide and narrow (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7836; browser --remote-debugging-port=9346 --user-data-dir=<temp dir>): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9346 LUCID_DEMO_URL=http://127.0.0.1:7836/ node desktop/scripts/demo_p_pick_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/preview_pick.test.ts desktop/preview_bridge.test.ts desktop/renderer/attach_ui.test.ts tools/ux_pr_gate.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_pick_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_pick_1.mjs; else echo "demo-P-PICK.1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-BUDDY.OFF1
demo-P-BUDDY.OFF1: ## P-BUDDY.OFF1 (ADR-0731): the red x on a floating Agent turns floating Agents off everywhere (persisted), a toast offers Undo and Settings; supersedes P-BUDDY.HIDE1. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7841): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7841/ node desktop/scripts/demo_p_buddy_off_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/agent_buddy.test.ts tools/ux_pr_gate.test.ts
	node --check desktop/scripts/demo_p_buddy_off_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_buddy_off_1.mjs; else echo "demo-P-BUDDY.OFF1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-ATTN.1
demo-P-ATTN.1: ## P-ATTN.1 (ADR-0781): "Needs you": the engine turns lane state entries into attention events (needs approval, waiting on you, likely stuck, finished; failed and canceled turns only mark the bell), keeps an inbox (/api/attention, ack), the desktop shows OS notifications that open the lane, and a title bar bell lists and opens them; Settings -> Notifications switches. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7831): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9341 LUCID_DEMO_URL=http://127.0.0.1:7831/ node desktop/scripts/demo_p_attn_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/attention.test.ts desktop/attention_center.test.ts desktop/attention_notifier.test.ts desktop/regulated_policy.test.ts desktop/collab/fleet_status.test.ts desktop/renderer/settings_nav.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_attn_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_attn_1.mjs; else echo "demo-P-ATTN.1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-ATTN.KEYS1
demo-P-ATTN.KEYS1: ## Review of #868, S10 to S12 and item 6: the Needs you dropdown above a corner toast, Esc and Clear all keep focus (bell), Pick element by keyboard with a trapped card and focus back on Pick, the review gutter + in the tab order, Edit and Delete disabled while sending; every Ask Lucid layout, wide and narrow. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7871): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9381 LUCID_DEMO_URL=http://127.0.0.1:7871/ node desktop/scripts/demo_p_attn_keys_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/attention_center.test.ts desktop/preview_pick.test.ts
	node --check desktop/scripts/demo_p_attn_keys_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_attn_keys_1.mjs; else echo "demo-P-ATTN.KEYS1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-SCHED.AGENT1
demo-P-SCHED.AGENT1: ## P-SCHED.AGENT1: an Agent's module on the right rail gets "Schedule this Agent" under Activate: once on a date (within a year), daily, weekdays, chosen days or a day of the month, at a time of day, with instructions or a goal (and an opt-in to approve its tool calls during the run). Saving writes an engine scheduled job targeting the Agent's folder (one-time jobs carry once:true and are disarmed after their fire); the module lists the Agent's schedules with pause, resume and delete. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811), including a real fire that starts a lane in the folder: LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_sched_agent_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/scheduled_jobs.test.ts desktop/renderer/agent_schedule.test.ts desktop/renderer/jobs_view.test.ts desktop/renderer/agents_rail.test.ts tools/ux_pr_gate.test.ts
	node --check desktop/scripts/demo_p_sched_agent_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_sched_agent_1.mjs; else echo "demo-P-SCHED.AGENT1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-AGENT.FOLDER1
demo-P-AGENT.FOLDER1: ## P-AGENT.FOLDER1 (ADR-0806): an Agent's module on the right rail gets "Change folder": Point at another folder as it is, Copy everything to a new folder (the copy is a new Agent), or Move (copy, check, remove the old folder, after a confirm). The folder's path is repointed in the Agent's own AGENTS.md, CLAUDE.md, skills and .mcp.json (every spelling, never a sibling like app2), and Main's folder and the Agent's schedules follow a move. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_agent_folder_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/agent_folder.test.ts desktop/renderer/agents_store.test.ts desktop/renderer/agents_rail.test.ts desktop/sessions_archive.test.ts desktop/timeline.test.ts desktop/scheduled_jobs.test.ts tools/ux_pr_gate.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_agent_folder_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_agent_folder_1.mjs; else echo "demo-P-AGENT.FOLDER1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-MARKET.AUTH2
demo-P-MARKET.AUTH2: ## P-MARKET.AUTH2 (ADR-0684): a store sign-in and its world receipts live in the engine vault (not the renderer origin's localStorage), the ID token renews silently before and after it lapses (only Google refusing the refresh token signs out; offline never does), and a fresh receipt keeps an owned world unlocked offline. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811, fresh browser profile): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_market_auth_2.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/market_auth.test.ts desktop/renderer/market_boot.test.ts desktop/renderer/viz_worlds.test.ts desktop/market_auth_routes.test.ts desktop/market_config.test.ts harness/adr_numbering.test.ts
	$(BUN) run harness/scripts/demo_premote2b.ts
	node --check desktop/scripts/demo_p_market_auth_2.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_market_auth_2.mjs; else echo "demo-P-MARKET.AUTH2: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-USAGE.1
demo-P-USAGE.1: ## P-USAGE.1 (ADR-0790): the status bar shows each provider's rate-limit usage from the headers of the user's own model calls (harness/omp/usage_capture_extension.ts on omp's after_provider_response, no extra request): "Claude 82% · Codex 40%", amber from 80%, red at the limit; the popover gives each window's percent, reset time, auth kind, model and age, and "not reported" for anything the headers did not carry. Real-UI proof with recorded header fixtures fed through the capture extension (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7840): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9350 LUCID_DEMO_URL=http://127.0.0.1:7840/ node desktop/scripts/demo_p_usage_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/usage_meter.test.ts harness/omp/usage_capture_extension.test.ts desktop/ratelimit_probe.test.ts desktop/lane_channel.test.ts tools/ux_pr_gate.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_usage_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_usage_1.mjs; else echo "demo-P-USAGE.1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-GITAI.1
demo-P-GITAI.1: ## P-GITAI.1 (ADR-0783): an agent card's commit panel, local only. Draft with AI fills the message from the staged diff and never commits; Commit runs the repository's own hooks, named before the press, and a hook's rejection shows its output; every git call goes through host_git.ts; under a managed policy that requires exec isolation Commit is refused with the reason. Real-UI proof in a temp repo with a failing hook (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7833): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9343 LUCID_DEMO_URL=http://127.0.0.1:7833/ node desktop/scripts/demo_p_gitai_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/git_ai.test.ts desktop/host_git.test.ts desktop/lane_worktree.test.ts desktop/regulated_policy.test.ts harness/mcp/testing/fake_acp_script.test.ts tools/ux_pr_gate.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_gitai_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_gitai_1.mjs; else echo "demo-P-GITAI.1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-JOBEDIT.1
demo-P-JOBEDIT.1: ## P-JOBEDIT.1 (ADR-0798): Edit on every scheduled job row opens the same form as New job, prefilled; Save sends only the changed fields to /api/jobs/update with the create path's validation; Cancel leaves the job unchanged; a new schedule applies from its next fire. Real-UI proof (boots its own isolated QA engine on 7855 and a fresh browser on CDP 9365): LUCID_DEMO_UI=1
	$(BUN) test $(TEST_IGNORES) desktop/renderer/jobs_view.test.ts desktop/scheduled_jobs.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_jobedit_1.mjs
	@if [ "$$LUCID_DEMO_UI" = "1" ]; then $(BUN) desktop/scripts/demo_p_jobedit_1.mjs; else echo "demo-P-JOBEDIT.1: set LUCID_DEMO_UI=1 to boot the isolated QA engine (7855) and browser (9365) and run the real-UI proof"; fi
.PHONY: demo-P-PERSIST.1
demo-P-PERSIST.1: ## P-PERSIST.1 (ADR-0796): what survives a restart. Unsent Review changes notes come back after the app restarts (a note whose lines are gone is removed and the dialog says so; a removed agent's notes go with it); the Needs you inbox is saved under the engine data root. Real-UI proof (boots its own isolated QA engine on 7853, restarts it over the same folder with start_qa_fleet --keep, and a fresh browser on CDP 9363; needs `cd desktop && bun run build-holder`): LUCID_DEMO_UI=1
	$(BUN) test $(TEST_IGNORES) desktop/attention_center.test.ts desktop/renderer/review_notes_store.test.ts desktop/renderer/ui_prefs_store.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_persist_1.mjs
	@if [ "$$LUCID_DEMO_UI" = "1" ]; then $(BUN) desktop/scripts/demo_p_persist_1.mjs; else echo "demo-P-PERSIST.1: set LUCID_DEMO_UI=1 to boot the isolated QA engine (7853) and browser (9363) and run the real-UI proof"; fi
.PHONY: demo-P-FLEET.MIN1
demo-P-FLEET.MIN1: ## P-FLEET.MIN1 (ADR-0751): no dock covers the titlebar (the window's drag handle) and the Fleet dock's Minimize button answers on every pixel; the dock pours into its status-bar pill and grows back out of it (instant under reduced motion or CPU/memory at 80%+); the pill has a padded hit area. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_fleet_min_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/dock_genie.test.ts desktop/renderer/share_dock.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_fleet_min_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_fleet_min_1.mjs; else echo "demo-P-FLEET.MIN1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-SEASON.2
demo-P-SEASON.2: ## P-SEASON.2 (ADR-0835): picking a theme in Settings while a holiday theme is pinned switches to it at once, unpins the holiday (the dropdown shows None) and says so once. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_season_2.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/seasons.test.ts desktop/renderer/theme.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_season_2.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_season_2.mjs; else echo "demo-P-SEASON.2: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-POLICY.5
demo-P-POLICY.5: ## P-POLICY.5 (ADR-0844): the machine file and Group Policy win over LUCID_MANAGED_CONFIG; a policy that is present and cannot be read is the strictest policy, and the window says so at start and in Settings; a setting of the wrong type has its strictest value. Real-UI proof (how to start the QA engine: desktop/scripts/demo_p_policy_5.mjs): LUCID_DEMO_POLICY=damaged|ignored LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/
	$(BUN) test $(TEST_IGNORES) desktop/policy_file.test.ts desktop/policy_registry.test.ts desktop/policy_settings.test.ts desktop/policy_goal_loop.test.ts desktop/managed_config.test.ts desktop/git_ai.test.ts desktop/compliance_report.test.ts desktop/exec_policy.test.ts desktop/egress_policy.test.ts harness/crypto/fips_crypto.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_policy_5.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_policy_5.mjs; else echo "demo-P-POLICY.5: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-ATTACH.2
demo-P-ATTACH.2: ## P-ATTACH.2 (ADR-0836): a file dropped anywhere on the chat attaches once; document text is sanitized (zero-width, bidi controls) before the scan and the chip says how much was removed; tag-character text still blocks, in words. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_attach_2.mjs
	$(BUN) test $(TEST_IGNORES) desktop/attachments.test.ts desktop/renderer/attach_ui.test.ts harness/adr_numbering.test.ts
	$(BUN) run desktop/scripts/demo_p_attach_1.ts
	node --check desktop/scripts/demo_p_attach_2.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_attach_2.mjs; else echo "demo-P-ATTACH.2: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-ACCT.2
demo-P-ACCT.2: ## P-ACCT.2 (ADR-0831): "Add another account" on a signed-in provider; a login lands as the one active account and parks the others; a usage limit offers one click onto the other account, never automatic. Real-UI proof (QA engine: QA_AGENT_MODEL=anthropic/claude-sonnet-4-5 bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_acct_2.mjs
	$(BUN) test $(TEST_IGNORES) desktop/auth_vault.test.ts desktop/account_policy.test.ts desktop/turn_recovery.test.ts desktop/acp_backend_recovery.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_acct_2.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_acct_2.mjs; else echo "demo-P-ACCT.2: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-FLEET.PROMOTE1
demo-P-FLEET.PROMOTE1: ## P-FLEET.PROMOTE1 (ADR-0830): "Talk to this agent from the main chat" minimizes the Fleet dock and focuses the composer; the composer shows every tool call, seeded and live, as an expandable chip with its detail, one chip per call. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_fleet_promote_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/lane_thread.test.ts desktop/renderer/composer_target.test.ts desktop/renderer/fleet_dock_model.test.ts desktop/fleet_lanes.test.ts desktop/interject_delivery.test.ts harness/adr_numbering.test.ts
	$(BUN) run harness/scripts/demo_pfleetl8.ts
	node --check desktop/scripts/demo_p_fleet_promote_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_fleet_promote_1.mjs; else echo "demo-P-FLEET.PROMOTE1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-CRASHDUMP.1
demo-P-CRASHDUMP.1: ## P-CRASHDUMP.1 (ADR-0748, issue #764): local crash dumps under <userData>/crash-dumps (Windows: %LOCALAPPDATA%\<userData name>\crash-dumps; crashReporter, uploadToServer false), pruned at startup to the newest 5 within 14 days plus the newest main-process dump, WER LocalDumps from the per-machine installer, folder shown in Settings > Developer. Forces a dev-build main-process crash and asserts a minidump. Real-UI note check (isolated QA engine with LUCID_CRASH_DUMP_DIR set): LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_p_crashdump_note.mjs
	$(BUN) test $(TEST_IGNORES) desktop/crash_dumps.test.ts desktop/crash_dumps_installer.test.ts desktop/local_agent_manifest.test.ts
	node --check desktop/scripts/demo_p_crashdump_note.mjs
	cd desktop && $(BUN) run build && $(BUN) scripts/demo_p_crashdump_1.mjs

.PHONY: demo-P-ULTRA.1
demo-P-ULTRA.1: ## P-ULTRA.1 (ADR-0808): omp 19.4.10 and the Google AI Ultra plan card. Unit proof: the card, LUCID's own acceptance (personal accounts, Unpaid Services Terms, pilot end), no stdin line to omp's broker, the accounts.google.com-only URL, the CUI-lockdown refusal and routing, R-07 at 103 ids, the classic TUI on the 19.4.10 stack, the relay host's Helium folder. Real-UI proof (both themes, wide and narrow, spacing audited): LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ against an isolated QA engine
	$(BUN) test $(TEST_IGNORES) desktop/auth_status.test.ts desktop/lockdown_route.test.ts desktop/browser_relay_host.test.ts harness/omp/provider_catalog.test.ts harness/prompt/prefix_compaction.test.ts harness/adr_numbering.test.ts plugins/herd
	node --check desktop/scripts/demo_p_ultra_1.mjs
	@if [ -n "$$LUCID_DEMO_CDP_URL" ] && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_ultra_1.mjs; else echo "demo-P-ULTRA.1: set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-PARITY-CAPTURE
demo-P-PARITY-CAPTURE: ## P-PARITY-CAPTURE (ADR-R001 parity gate): the capture harness (desktop/scripts/parity_capture, manifest docs/parity/captures/manifest.json) in stills mode, its default (no video is recorded or encoded): it is interrupted once by SIGTERM and must leave its engine and Chromium ports free, then walks two entries on the electron backend (isolated QA engine on port 7881, managed headless Chromium; one entry's target is below the fold and must be scrolled into view, and it takes an extra still) and the zenity stand-in on the native backend (private Xvfb, AT-SPI), and asserts that every annotated still exists, is 1440x944 and is not blank, that the index says mode stills, and that no clip was written. Linux only; needs node, bun, chromium, ffmpeg (image filters), ImageMagick, Xvfb, xdotool and ~/.agents/skills/frame-stepped-capture (virtual clock)
	$(BUN) test $(TEST_IGNORES) desktop/scripts/parity_capture
	node desktop/scripts/demo_p_parity_capture.mjs

.PHONY: demo-P-DESK.POLISH1
demo-P-DESK.POLISH1: ## P-DESK.POLISH1 (ADR-0860, ADR-0861): a schedule picks its model, keeps 50 runs in view and can write an HTML report (lucid-sketch diagrams, charts, tables); Fleet Side by Side comes back from Minimize as it was; the lane mic is inside the prompt box; plugin apps run at desktop width in Preview or in the OS browser; Preview mute. Real-UI proof (QA engine: QA_AGENT_MODEL=anthropic/claude-opus-5-5,anthropic/claude-haiku-5-5 bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811; Chrome with --use-fake-ui-for-media-stream --use-fake-device-for-media-stream): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_desk_polish_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/job_report.test.ts desktop/scheduled_jobs.test.ts desktop/job_wake.test.ts desktop/preview_bridge.test.ts desktop/renderer/jobs_view.test.ts desktop/renderer/plugins_flyout.test.ts harness/mcp/testing/fake_acp_script.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_desk_polish_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_desk_polish_1.mjs; else echo "demo-P-DESK.POLISH1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-GOAL.15
demo-P-GOAL.15: ## P-GOAL.15 (ADR-0845): loop reports, memory and the run log stay plain files in the workspace loops folder; archive and restore never replace a report and say so. Real-UI proof (own engine and browser): LUCID_DEMO_CHROME=/path/to/chrome-headless-shell bun desktop/scripts/demo_p_goal_15.mjs
	$(BUN) test $(TEST_IGNORES) desktop/goal_memory.test.ts desktop/goal_memory_files.test.ts harness/adr_numbering.test.ts
	@if [ -n "$$LUCID_DEMO_CHROME" ]; then $(BUN) desktop/scripts/demo_p_goal_15.mjs; else echo "demo-P-GOAL.15: set LUCID_DEMO_CHROME to run the real-UI proof"; fi

.PHONY: demo-P-FLEET.L21
demo-P-FLEET.L21: ## P-FLEET.L21 (ADR-0846): a clone token belongs to the host it was typed or saved for: one host decision for typed, saved and CI tokens, the header in git's environment scoped to the address origin, same-origin renames only. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_clonehost_1.mjs
	$(BUN) test $(TEST_IGNORES) desktop/renderer/clone_token_host.test.ts desktop/renderer/clone_token_host_http.test.ts desktop/workspace_token_host.test.ts desktop/workspace_host_decision.test.ts desktop/workspace_clone_redirect.test.ts desktop/saved_token_host.test.ts desktop/clone_token_round3.test.ts desktop/workspace.test.ts desktop/git_url.test.ts
	node --check desktop/scripts/demo_p_clonehost_1.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_clonehost_1.mjs; else echo "demo-P-FLEET.L21: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-REPORT.12
demo-P-REPORT.12: ## P-REPORT.12 (ADR-0851): every git LUCID starts on a repository goes through host git; the report fetches into a copy LUCID keeps and names what it did not read, down to one branch; an origin's user info and repository text stay plain. Real-UI proof (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811): LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_report_12.mjs
	$(BUN) test $(TEST_IGNORES) desktop/report_host_git.test.ts desktop/report_copy.test.ts desktop/host_git_callers.test.ts desktop/host_git_sites.test.ts desktop/host_git.test.ts desktop/repo_collect.test.ts desktop/repo_fs.test.ts desktop/git_sweep.test.ts desktop/git_broker.test.ts desktop/vault_env_import.test.ts harness/brief/repo_activity.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_report_12.mjs
	@if { [ -n "$$LUCID_DEMO_CDP_URL" ] || [ -n "$$LUCID_DEMO_BROWSER_URL" ]; } && [ -n "$$LUCID_DEMO_URL" ]; then node desktop/scripts/demo_p_report_12.mjs; else echo "demo-P-REPORT.12: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to run the real-UI proof"; fi

.PHONY: demo-P-ASK.2
demo-P-ASK.2: ## P-ASK.2 (ADR-0863): every approval omp asks for goes through LUCID's rules. The installed omp with an offline model: in Ask mode write, edit and eval wait for the user, in Agent mode eval does. Real-UI proof (cards with a long text, wide and narrow, both themes, spacing audited, own engine): CHROME_PATH=<a Chromium> after `cd desktop && bun run build-renderer`
	$(BUN) test $(TEST_IGNORES) desktop/tool_approval.test.ts desktop/ask_mode_live.test.ts desktop/fleet_lanes.test.ts desktop/acp_client_caps.test.ts desktop/exec_policy.test.ts harness/adr_numbering.test.ts
	@if [ -n "$$CHROME_PATH" ]; then $(BUN) desktop/scripts/demo_p_ask_2.mjs; else echo "demo-P-ASK.2: set CHROME_PATH to a Chromium to run the real-UI proof"; fi

.PHONY: demo-P-BROWSER.APPROVAL
demo-P-BROWSER.APPROVAL: ## P-BROWSER.APPROVAL: headless browser egress, standing approvals and one-time operation approvals with pinned omp
	$(BUN) test $(TEST_IGNORES) desktop/ask_mode_live.test.ts desktop/tool_approval.test.ts desktop/fleet_lanes.test.ts desktop/egress_policy.test.ts

.PHONY: demo-P-EGRESS.3
demo-P-EGRESS.3: ## P-EGRESS.3 (ADR-0864): a web address given as a path goes through the website rules. The installed omp with an offline model: a page read by the agent, by grep or by a sub-agent waits for the user and is never asked for after a no. Real-UI proof (website card, wide and narrow, both themes, spacing audited, a lane, own engine): CHROME_PATH=<a Chromium> after `cd desktop && bun run build-renderer`
	$(BUN) test $(TEST_IGNORES) harness/omp/web_read_gate.test.ts desktop/web_read_policy.test.ts desktop/web_read_live.test.ts desktop/fleet_lanes.test.ts desktop/lane_channel.test.ts desktop/tool_approval.test.ts desktop/egress_policy.test.ts harness/adr_numbering.test.ts
	@if [ -n "$$CHROME_PATH" ]; then $(BUN) desktop/scripts/demo_p_egress_3.mjs; else echo "demo-P-EGRESS.3: set CHROME_PATH to a Chromium to run the real-UI proof"; fi

.PHONY: demo-P-AUTO.FULL2
demo-P-AUTO.FULL2: ## P-AUTO.FULL2 (ADR-0865): full auto for the main chat, and full auto for sub-agents too. The installed omp with an offline model, main chat and Fleet lane: rm -rf, eval, a write and a page run without a card, a sub-agent's too; without full auto a sub-agent's command asks like its parent's. Real-UI proof (Agent's two kinds, risk note, badge, restart, wide and narrow, both themes, spacing audited, own engine): CHROME_PATH=<a Chromium> after `cd desktop && bun run build-renderer`
	$(BUN) test $(TEST_IGNORES) desktop/full_auto_live.test.ts harness/omp/web_read_gate.test.ts desktop/build_flavor.test.ts desktop/egress_policy.test.ts desktop/fleet_lanes.test.ts desktop/lane_channel.test.ts harness/adr_numbering.test.ts
	@if [ -n "$$CHROME_PATH" ]; then $(BUN) desktop/scripts/demo_p_auto_full2.mjs; else echo "demo-P-AUTO.FULL2: set CHROME_PATH to a Chromium to run the real-UI proof"; fi

.PHONY: demo-P-GOAL.DIAL2
demo-P-GOAL.DIAL2: ## P-GOAL.DIAL2 (ADR-0866): every row of the /goal dial holds. The installed omp with an offline model runs goals: the default writes files and delegates but removes nothing, a row turned down stops its calls, a sub-agent's too, and a goal started in full auto runs everything. Real-UI proof (the setup sheet's dial, wide and narrow, both themes, own engine): CHROME_PATH=<a Chromium> after `cd desktop && bun run build-renderer`
	$(BUN) test $(TEST_IGNORES) desktop/full_auto_live.test.ts desktop/goal_dial.test.ts desktop/exec_policy.test.ts desktop/loop_report.test.ts harness/omp/web_read_gate.test.ts harness/adr_numbering.test.ts
	@if [ -n "$$CHROME_PATH" ]; then $(BUN) desktop/scripts/demo_p_goal_dial2.mjs; else echo "demo-P-GOAL.DIAL2: set CHROME_PATH to a Chromium to run the real-UI proof"; fi

.PHONY: demo-P-FLEET.ASK1
demo-P-FLEET.ASK1: ## P-FLEET.ASK1 (ADR-0862): an answer to a Fleet request names the request, an allow counts 500 ms after it opened, and every window sends the id it painted. Needs `bun run build-holder` (Rust). Real-UI proof (every window, wide and narrow, both themes, spacing audited, own engine): CHROME_PATH=<a Chromium> after `cd desktop && bun run build-renderer`
	cd desktop && $(BUN) run build-holder
	$(BUN) test $(TEST_IGNORES) desktop/fleet_answer.test.ts desktop/fleet_lanes.test.ts desktop/lane_holder.test.ts desktop/controller/remote_approval.test.ts desktop/collab/fleet_remote.test.ts desktop/collab/ask_press.test.ts desktop/collab/pwa_view.test.ts desktop/collab/lane_event_adapter.test.ts desktop/renderer/viz_model.test.ts desktop/renderer/kgw_asks.test.ts harness/launcher/hub_tui.test.ts harness/adr_numbering.test.ts
	node --check desktop/scripts/demo_p_fleet_ask_1.mjs
	@if [ -n "$$CHROME_PATH" ]; then $(BUN) desktop/scripts/demo_p_fleet_ask_1.mjs; else echo "demo-P-FLEET.ASK1: set CHROME_PATH to a Chromium to run the real-UI proof"; fi
