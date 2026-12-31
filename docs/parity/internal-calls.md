# What the Rust engine asks the TypeScript engine to do

While both engines run side by side, a group in Rust sometimes needs something from a group that is still TypeScript. These calls replace a function call in one process. TypeScript: `desktop/internal_routes.ts`. Rust: `InternalCalls` in `native/crates/lucid-engine/src/internal.rs`.

**Who may call.** The calls exist only on the engine's socket file, and only in an engine that got an `internalToken` in its start line ([engine-start-line.md](engine-start-line.md)). The token is new for each start of `lucid-engine-rs` and goes into the header `x-lucid-internal`. The tokens of the page, of the agents and of the settings path are refused, and this one alone opens nothing else. Added to a request that is allowed anyway, it also opens the routes that a group lends ([README.md](README.md), "Lent routes"). `lucid-engine-rs` answers 403 to every `/internal/` path on the port the app knows. It makes a call only to the process that it started itself.

**Form.** `POST` with a JSON object as body, at most 64 KiB.

| Path | Body | Answer |
|---|---|---|
| `/internal/agent/restart` | `{}` | `{"ok": true, "data": null}`. The agent program ends; the next message starts a new one with what is stored then |
| `/internal/agent/prepare` | `workspace`, a full path | `{"ok": true, "data": {"skills": "...", "env": {...}, "mcpServers": [...]}}`. For a main agent that the Rust engine starts there: each provider keeps one active sign-in, `skills` is the settings file with the workspace's skills, `env` the addresses this engine gives its own main agent, with the agents' token, `mcpServers` the tool servers of a session. Status 500 when one of them cannot be had, and then no agent is started |
| `/internal/chat/preamble` | `session`, `creator` (whether the window is in Creator mode) | `{"ok": true, "data": {"preamble": "..."}}`. What stands before the text of the next turn of a chat that the Rust engine runs: persona, skill, profile, design rules, voice, other writers in the checkout. A session gets the recalled memory once |
| `/internal/chat/ask` | `model` (the one it would run on), `asked` (the body of `POST /api/chat` without its images). Up to 16 MB | `{"ok": true, "data": {"text": "...", "shown": "...", "note": "..."}}`: what the agent gets, what the windows show, what a running turn gets as a note. The files of the message are read and scanned for it. Or `{"refused": "..."}`, why it goes nowhere |
| `/internal/chat/startup-model` | `configOptions` (what omp offers), `remembered` (the model the chat ran on last). Up to 16 MB | `{"ok": true, "data": {"model": "..."}}`: the model a new session starts on, by the accounts that are connected. Empty: omp's own stands |
| `/internal/chat/ended` | `session`, `asked`, `answer`, `model`, and when omp got the prompt `ran` with `startedAt`, `tookMs`, `ok` and maybe `firstMs`, `tokensIn`, `costUsd`. Up to 16 MB | `{"ok": true, "data": null}`. The turn goes to the profile, the turn log and the latency log |
| `/internal/chat/usage-limit` | `error`, what a provider said | `{"ok": true, "data": {"limited": true}}`, whether the account's limit is used up |
| `/internal/chat/events` | `session`, whose turn runs | `{"ok": true, "data": {"events": [...]}}`: what the agent's tools and extensions told this engine for that turn since the last call, as events of the window's stream, and `{"type": "beat"}` for a sign of life. Waits up to 20 s for the first. The Rust engine asks again and again while a turn runs |
| `/internal/chat/handoff` | `title`, `args` of a tool call. Up to 16 MB | `{"ok": true, "data": {"events": [...]}}`: the agent or the slash command it drafts for the user, only when it is valid and holds no secret |
| `/internal/credentials/reload` | `{}` | `{"ok": true, "data": null}`. The stored keys are read again; ones that are gone are removed. Running agents keep theirs until a restart |
| `/internal/security/block` | `tool`, `severity`, `findings`, `reason`, optional `sessionId`, all text | `{"ok": true, "data": {"id": "..."}}`. The block is in the Security panel and in the audit. Never the blocked content |
| `/internal/session` | `{}` | `{"ok": true, "data": {"sessionId": "..."}}`, `null` without a session |
| `/internal/history/live` | `{}` | `{"ok": true, "data": {"appVersion": "...", "sessionId": "...", "busy": false, "driven": "...", "lanes": [...]}}`: the engine's version (a history export names it), the main chat's session and whether it is at work, the session of the lane the main composer drives, and every lane's `id`, `name`, `sessionId` and `status`. A missing session is `null` |
| `/internal/history/steps` | `sessionId`, text; `userTotal`, a number | `{"ok": true, "data": {"steps": [...]}}`: the activity recorded beside the session, after the recorder counts on from `userTotal`, the user messages of the transcript. Rust takes up to 32 MiB of this answer |
| `/internal/busy` | `{}` | `{"ok": true, "data": {"busy": "..."}}`: what would be cut off if the engine ended now, `null` for nothing |
| `/internal/workspace/clone` | `url` | `{"ok": true, "path": "..."}` or `{"ok": false, "error": "..."}`. Clones into LUCID's folder for clones or finds the repository there |
| `/internal/security/event` | `type`: `report_fetch` or `report_pr_list`; `tool`: `git` for the first, `gh` for the second; `reason`, 1 to 300 characters | `{"ok": true, "data": null}`. A report reached out to the network: the audit gets it, as `egress`, `allow`, `info`. Anything else is 400 |
| `/internal/command/event` | `event`: `command_created` or `command_rejected`; `name`, a command name (`COMMAND_NAME_RE`), empty only for a rejected draft without one; `mode` (`send` or `skill`) for the first, `reason` (1 to 300 characters) for the second | `{"ok": true, "data": null}`. The telemetry of a drafted `/` command. Never its text |
| `/internal/skills/discover` | `workspace`, a full path; optional `names` | `{"ok": true, "data": {"skills": [...]}}`: `name`, `description`, `source`, `filePath`, `baseDir` and, when the running session knows it by one, `nativeInvocation`; hidden and nameless skills are left out. The list is empty when omp cannot find them out. With `names` set to `true` the answer is `{"ok": true, "data": {"names": [...]}}` instead: every name omp has a skill under, hidden ones included, and status 500 when omp cannot find them out. Rust takes up to 4 MiB of this answer and of `/internal/history/live`, 32 MiB of `/internal/history/steps`, and 64 KiB of the others |

| Status | Meaning |
|---|---|
| 400 | not a JSON object, or a field is missing or of the wrong kind. Nothing was done |
| 403 | no token or a wrong one |
| 404 | this engine takes no internal calls, or there is no such call |
| 405 | another method |
| 500 | it failed; the reason is in the engine's log |

**Once.** A call is sent at most once. The Rust side tells three failures apart: the engine did not get it, the engine refused it, and no answer came, so that nobody knows whether it was done. It waits 30 seconds for an answer, and for a clone as long as git takes; when they run out before the request went out, the engine did not get it. A change of owner waits for a call on its way, as it does for a request, before it ends the engine. The three records (`security/block`, `security/event`, `command/event`) go one after the other, in their order. One that the engine did not get waits in memory and is sent once an engine is up; the log says so for each. At most 200 wait: then the oldest goes, and the log counts those. One that got no answer may have arrived and is not sent again. A record is dated when it arrives, not when it happened. What still waits when the Rust program ends is lost, and the log says how many.

A call of a new kind gets a row here, a case in `handleInternal`, an entry in the group `center` of `engine-owners.json` and its cases in `desktop/engine_owners.test.ts` and `native/crates/lucid-engine/tests/owner_switch.rs`.
