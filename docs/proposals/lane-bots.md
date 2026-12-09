# Lane bots: asking a Lucid lane from Slack, GitHub and Linear

**Status:** Proposed (ADR-0792). Design only; no code ships with this document.
**Prior art:** Orca Bots ([quickstart](https://orca.dev/docs/bots), [security](https://orca.dev/docs/bots/security), [connectors](https://orca.dev/docs/bots/connectors)).

## 1. What the user gets

A **lane bot** is a named, persistent Fleet lane profile: purpose, model, home folder, permission profile, allow list and connectors. Teammates ask it where they work: `@scout` in Slack, a mention on a GitHub issue or pull request, `@scout` or the label `bot:scout` in Linear. The engine wakes the lane the way scheduled jobs do (`job_scheduler.ts`: prompt a live idle lane, recover a gone one from the ledger). Code work runs in a lane worktree (`lane_worktree.ts`) and arrives as a draft pull request. The answer is posted in the same thread with an "asked by" line. Anything needing a human becomes the lane's attention state (`LANE_ATTENTION`) for the owner.

Unlike Orca: no vendor cloud, more rules enforced in code, and every outside word handled under invariant 5.

**Non-goals:** Google or mail connectors, cross-machine bot groups, bot import, any Lucid-operated cloud service.

## 2. Transport: no inbound port, queueing while asleep

Orca's computer connects out to Orca Cloud, which holds a request up to a day. Lucid has no cloud. Two ways in feed one engine module (proposed `desktop/bot_ingress.ts`) and one queue.

**Mode R, the Remote Spokes relay.** The relay already is the internet-facing piece: root-signed certificates and revocation, sealed envelopes, durable relay mail kept 72 hours, per-sender quotas, a streaming 320 KiB body cap and relay-bound signatures (add-on `FEATURES.md`; RS-RELAY-01 to 03 in `SECURITY-REVIEW.md` fixed). We add one bot endpoint per provider. For each delivery the relay:

1. verifies the provider signature (Slack signing secret, GitHub `X-Hub-Signature-256`, Linear webhook signature, Lucid HMAC for generic webhooks) and refuses anything unsigned;
2. drops duplicates by delivery id;
3. checks the asker against the owner-signed allow list (section 3);
4. seals the raw body and signature headers to the owner's hub key and queues it.

The engine polls out through the remote-spokes plugin, like any hub. While the laptop sleeps the envelope waits; on wake the engine drains the queue oldest first and re-verifies each signature. The relay sees plaintext only while verifying, stores only sealed bytes, and never holds a posting token.

**Mode D, direct, core only.** The engine connects out itself: Slack Socket Mode, the GitHub App's installation API and Linear's GraphQL API, both polled. It works only while awake. On wake, GitHub and Linear are read from the last cursor; Slack does not hold events for a disconnected app for long, so the engine scans the bot's channels for newer mentions within a bounded window (D3). Generic webhooks need Mode R.

Replies go from the engine straight to the provider API, never through the relay.

## 3. Who may ask

Each bot has an **allow list** the owner edits and the hub key signs. Entries are provider ids, never display names: Slack team and user id, GitHub numeric user id, Linear user id. Rights per entry: `ask` (default), `steer` (follow up on or stop a running ask), `merge-request` (the structured command in section 5).

**Enforced before delivery, twice.** The relay checks before it seals (Mode R); the engine checks again before any lane sees anything (both modes) and is authoritative. The list is versioned and the relay refuses an older one (the newer-only rule spokes use for revocation lists). An engine that cannot read its list treats it as "owner only".

**Unknown askers go to the owner.** No lane wakes. The owner gets a Needs you item (who, where, the scanned text) with **Answer once**, **Add to allow list** and **Ignore**. On Slack the asker gets a private note that the owner was told; on GitHub and Linear, nothing by default (D2).

In a thread the bot is in, messages from unlisted people reach it as labeled context but cannot start or steer work. **Per-asker limits** (enforced): asks per hour, and one running ask per asker per bot; excess waits visibly in the queue.

## 4. Identity and attribution

- **Slack:** one app per Lucid install and workspace, created by the owner from a Lucid-generated manifest, so no configuration token sits in anyone's cloud. Each bot posts with its own name and picture (`chat:write.customize`). Orca makes one app per bot (D1).
- **GitHub:** a GitHub App the owner creates from a Lucid-generated manifest. Its private key is sealed in the OS key store, as hub node keys are. Replies, comments and draft pull requests come from `<app>[bot]`; pushes to the lane branch use the owner's git login, as lanes do today (D4).
- **Linear:** an OAuth application the owner registers, acting as an app actor.

**The engine writes attribution, not the model.** The bot holds no posting credential; it calls engine tools (`bot_reply`, `bot_comment`, `bot_open_pr`, `bot_label`), and the engine composes the final text with a footer such as `asked by Maya via scout (Lucid ask a_7k2)`. Bot commits get `Asked-by:` and `Lucid-Ask:` trailers from the commit gate; pull request bodies get the footer; scheduled and event runs say `started by <job> (<trigger>)`. Orca adds the line when it can tell; every Lucid run carries an origin record, and a post without one is refused.

## 5. Enforced versus instructed

Orca's review, merge and draft rules are instructions only. Lucid moves them into tool policy.

| Rule | Orca | Lucid | How Lucid holds it |
|---|---|---|---|
| Only listed people can ask | Enforced | **Enforced twice** | Relay and engine check the signed list; unreadable list means owner only |
| Unknown askers go to the owner | Enforced | **Enforced** | Needs you item; lane not woken |
| "Asked by" on what the bot writes | Some surfaces, when known | **Every post, comment, PR body, bot commit** | Engine composes; no origin record, no post |
| Pull requests are drafts | Not stated | **Enforced** | `bot_open_pr` opens drafts; bot exec profile blocks `gh pr create` without `--draft` and `gh pr ready` |
| Approve, request changes, merge only when asked | Instructed | **Enforced** | Tools exist only with a merge capability (below); profile blocks `gh pr merge`, `gh pr review`, `gh api` writes, and pushes to any branch but the lane's |
| Outside text is information | Instructed, some sources marked | **Scan and delimiting enforced; obeying it instructed** | Section 6 |
| No instructions from outside text into memory | Instructed | **Enforced** | Semantic-promotion gate (section 8) |
| Never ask for tokens or bypass a missing sign-in | Instructed | **Enforced by absence** | Lane environment stripped of `GH_TOKEN`, `GITHUB_TOKEN`, `SLACK_*`, `LINEAR_*`; credentials live in the engine |
| Look-around run is read-only | Enforced | **Enforced** | `plan` mode, read-only profile, no posting tools |
| Memory tidy-up has no tools | Enforced | **Enforced** | Zero tools |
| Risky actions wait for approval | Permission mode; the asker may approve | **T2 and up park for the owner only** | `exec_policy.ts` tiers; a bot lane cannot arm in full auto (D5) |
| Webhooks need a secret | Optional | **Enforced** | Relay refuses unsigned calls |
| Post only where asked or configured | Instructed | **Enforced** | `bot_*` tools refuse any target that is not the ask's origin or on the connector list |
| New bots and connectors need the owner | Enforced | **Enforced** | Owner-only routes; the agent's loopback token never reaches them |
| Accurate answers; private content kept out of public threads | Instructed | **Instructed** | Purpose text, standing rules, owner review of drafts |

**Merge capability.** When a listed asker holding `merge-request` writes `@scout merge #123` or `@scout approve #123`, the ingress parses it in code, never through the model. The engine mints a capability bound to repository, pull request and head SHA, valid 30 minutes, single use. Only a run holding it sees `bot_merge` or `bot_approve`; a new push voids it.

**Honest limit.** Bot lanes run as the owner's OS user, so an arbitrary program could reach the owner's git credentials. Enforcement rests on unknown programs being risky in `exec_policy.ts` (parked for the owner in the bot profile) and on OS isolation (MXC on Windows). A bot lane should refuse to arm without isolation (D6).

## 6. Message text is untrusted content (invariant 5)

Every Slack message, GitHub issue, comment, review, pull request body and diff, Linear issue and webhook body:

1. is recorded as `content_ingested` and scanned with the strict `DEFAULT_POLICY` through `scanAndDecide`; a dead scanner means quarantined (invariant 3);
2. if quarantined, never reaches a model: the owner gets a Needs you item;
3. otherwise has embedded delimiters neutralized and enters the prompt only through `wrapUntrusted`, inside `UNTRUSTED_CONTENT_START`/`UNTRUSTED_CONTENT_END`, labeled with its source (`github:<repo>#<n>`, `slack:<channel>/<ts>`) and `untrusted` or `suspicious`, in the tail after the cache breakpoint.

Purpose and memory are stored text, so they too enter the tail delimited, labeled `trusted` only for owner-approved lines. The frozen prefix is untouched. Authority never comes from the model's reading of the text: only commands the ingress parses in code (merge, approve, stop) carry it, within the asker's rights. Audit reuses existing event names (`content_scanned`, `artifact_quarantined`, `approval_*`, `tool_call_blocked`, `memory_promotion_blocked`, `run_*`); no new `EventName` (D8).

## 7. Scheduled and event triggers

Extend `ScheduledJob` (`scheduled_jobs.ts`) rather than add a second scheduler. A job gains a `trigger`: `{ kind: "cron", cron }` (today's behavior) or `{ kind: "event", source, event, filter }` with `source` one of `github`, `linear`, `slack`, `webhook`. Events include pull request opened, check failed, workflow run completed, issue opened or labeled, Linear issue created, assigned or moved, a message in a named Slack channel, and a webhook call. The filter names repository, project or channel, optionally authors and labels.

Existing knobs carry over: created disarmed (ADR-0047), the `autoApprove` snapshot, `maxMinutes`, `waiting` instead of preempting a busy lane, and history plus audit. For events that arrived during sleep, `missed: run-once` coalesces them into one run listing them (delimited), a new `each` runs them one by one up to a cap, and `skip` drops those past the grace window.

Event triggers are separate from the allow list, as in Orca, but for human-authored events the author filter defaults to allow-list members (D7). A loop guard ignores events whose actor is the bot's own app.

## 8. Bot memory as reviewable Markdown

Each bot has `~/.omp/lucid-bots/<bot-id>/` (per user, like the scheduled jobs store) with `PURPOSE.md` and `MEMORY.md` in a small git repository: every change is a commit with a diff and a **Revert** in the Bots panel.

- The model cannot write these files. It proposes lines through `bot_memory_propose`; the engine runs the semantic-promotion gate (`harness/memory/promotion_gate.ts`, keystone 2) on each line's provenance.
- Lines with untrusted or suspicious provenance wait for owner review; secret-looking lines are refused.
- Nightly tidy-up runs with no tools and yields a diff the owner accepts or discards.

## 9. Relation to the Meeting Hub agent bot (AB-1)

The Meeting Hub agent bot proposal AB-1 brings an agent into meetings. Lane bots should reuse its allow-list format, attribution line and untrusted envelope rather than define a second convention. Neither depends on the other.

## 10. Open decisions for the owner

Recommended option first.

- **D1.** Slack: one app per install and workspace, or one per bot (Orca).
- **D2.** Unknown asker on GitHub or Linear: silent with the owner notified, or a public "ask my owner" reply (Orca).
- **D3.** Mode D Slack catch-up after sleep: 24 hours, or none.
- **D4.** Bot pushes: the owner's git login (as lanes), or the GitHub App.
- **D5.** Approving parked actions: owner only, or also askers with a new `approve-actions` right through a Slack button (needs Mode R).
- **D6.** No OS isolation: the bot lane refuses to arm, or arms with a warning.
- **D7.** Human-authored event triggers: allow-list authors by default, or anyone (Orca).
- **D8.** Refused asks: reuse `tool_call_blocked` and `approval_denied`, or a dedicated event name (a frozen-contract change with its own ADR).
- **D9.** Mode R lives in the Remote Spokes add-on, which owns the relay and its license, or in core.
- **D10.** The relay holds verification secrets and enforces the allow list before delivery, with engine re-verification; or a secret-free relay forwards everything sealed and only the engine checks.
- **D11.** Queue lifetime while asleep: 72 hours (the relay's), or 24 hours (Orca).

## 11. Phased build plan

Each phase is its own increment with an ADR, focused tests and a real-UI demo.

1. **P-BOTS.1, bot profile and GitHub in Mode D.** Bot store and Bots panel (`desktop/renderer/bots.ts`); allow list; bot exec profile and environment stripping; isolation check; `bot_ingress.ts` polling the GitHub App; scan and delimit; `bot_reply` and `bot_open_pr` with attribution; Needs you for unknown askers. Proof: a listed and an unlisted asker on a test repository, and a blocked `gh pr merge`.
2. **P-BOTS.2, Slack and Linear in Mode D, merge capability.** Socket Mode with catch-up, Linear polling and labels, ingress-parsed commands, `bot_merge` and `bot_approve` bound to head SHA.
3. **P-BOTS.3, event triggers.** The `trigger` union, filters, loop guard, missed-event coalescing.
4. **P-BOTS.4, Mode R.** Relay bot endpoints, signed allow-list publication, sealed queueing while asleep, generic webhooks with required HMAC and key rotation.
5. **P-BOTS.5, memory and look-around.** Memory repository with gated proposals and Revert, no-tools tidy-up, read-only look-around in `plan` mode listing suggestions under Needs you.
