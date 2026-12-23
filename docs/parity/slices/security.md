# SECURITY slices

Cut of the SECURITY rows that were `missing` or `partial` at `staging/rust-integration` d19c26192 (215 missing,
6 partial). One slice is about one PR and ends in something a user can see in the Rust app. Order is by what
unblocks the most. Sizes: S under 400 lines, M under 1000, L above.

Rules for every slice:

- Fail closed (AGENTS.md invariant 3): a security read or decision with no valid answer blocks, and never
  reads as clean, allowed or zero.
- Structs that hold a secret get a redacting `Debug`.
- Engine behaviour stays in TypeScript (`docs/parity/README.md`). The Rust slice ports what the user sees of
  it, and its row cites the engine file plus the Rust surface and test.
- Stay out of `areas/mod.rs` and `areas/chat/mod.rs` where the table says so.

"UI" paths are under `native/crates/lucid-ui/src`.

| ID | Title | SECURITY rows | TS sources | Engine routes | Rust files | Depends on | Acceptance | Size |
|---|---|---|---|---|---|---|---|---|
| SEC-01 | Security panel: counters, review queues, findings, audit tables | 266-270 (also APPC-216, 217, 224-229, APPD-480-482) | `renderer/app.ts:14400-14506`, `:21148-21187`, `renderer/sec_review.ts`, `security_ack.ts` | `GET /api/security`, `POST /api/security/ack` | UI `shell/security.rs`, `shell/mounts.rs`, `shell/mod.rs` | none | Reviewing a row posts its id and the panel reads again; a failed read shows no counts | M |
| SEC-02 | Live blocks and the awaiting-review badge | 127, 129, 271 (APPC-219-222, APPC-291) | `renderer/app.ts:14443-14471`, `:15195-15218`, `security_log.ts:100-160` | `POST /api/security/approve`, `/dismiss`, `/dismiss-all` | UI `shell/security.rs`, `shell/mod.rs` (badge); approve-and-retry resend needs `areas/chat` | SEC-01 | Dismiss keeps the call blocked; "Dismiss all" takes two clicks; badge counts live blocks and unreviewed approvals, "99+" cap | M |
| SEC-03 | Runtime sandbox posture | 090-100 (APPC-218) | `renderer/sandbox_panel.ts:64-200` | `GET /api/security` (`sandbox`) | UI `shell/security.rs`, existing `areas/settings/security/sandbox_panel.rs` | SEC-01 | Each posture (isolated, blocked, off, not isolated) shows its pill; section opens itself when not isolated | M |
| SEC-04 | Sandbox switch, MXC prep and folder grants | 101-117, 119 | `renderer/sandbox_panel.ts:20-165`, `renderer/app.ts:21033-21090`, `sandbox_control.ts`, `sandbox_grants.ts` | `POST /api/security/sandbox/mode`, `/mxc/prepare`, `/sandbox-grant/add`, `/revoke` | UI `shell/security.rs`, `sandbox_panel.rs` | SEC-03 | Revoke and switch buttons post and toast the engine's reason on refusal | M |
| SEC-05 | Command approval card | 033-051 | `exec_policy.ts`, `renderer/app.ts:1922-2100` | chat `permission` event, `POST /api/chat/permission` | UI `areas/chat/approvals.rs` | none | A risky command docks a card with exactly the engine's choices; no answer denies | M |
| SEC-06 | Website approval card | 052-063 | `egress_policy.ts`, `renderer/app.ts:1922-2100` | same | UI `areas/chat/approvals.rs` | SEC-05 | Local files read as local files; allow-all shows locked under policy | S |
| SEC-07 | Needs you: events and bell behaviour | 172, 173, 177, 179, 181-190 | `renderer/attention_bell.ts`, `attention.ts`, `attention_center.ts`, `attention_routes.ts` | `GET /api/attention`, `POST /api/attention/ack` | UI `areas/jobs/attention/`, `shell/mod.rs` | none | An agent needing approval raises one item; looking at it ends it; the dropdown stays above toasts | M |
| SEC-08 | Notifications settings card | 199-208 | `renderer/attention_bell.ts:160-210`, `renderer/app.ts:7057` | `/api/settings` (ui prefs `lucid.attention.v1`) | UI `areas/settings/cards/notifications.rs` | none | Master off disables the other switches; values survive a restart | S |
| SEC-09 | OS notifications | 067, 068, 191-198 | `attention_notifier.ts`, `attention.ts:130-173`, `regulated_policy.ts` | `GET /api/attention` | `lucid-shell/src/os/attention.rs`, `lucid-app` | SEC-07, SEC-08 | No notification for the focused agent; names hidden under regulated policy | M |
| SEC-10 | Government CUI first run and setup | 254-265 | `renderer/app.ts:5452-5550`, `renderer/gov_onboarding.ts` | credential and settings routes used by the AskSage card | UI `areas/onboarding`, existing `areas/settings/security/gov_onboarding.rs` | none | The key field is masked and its struct redacts; lockdown is not on unless the engine confirms | M |
| SEC-11 | CUI lockdown labels and refusals | 069-074, 131-135 | `cui_policy.ts`, `lockdown_route.ts` | settings lockdown toggle, Creator run routes | UI `areas/settings/cards/asksage.rs`, `areas/creator` | SEC-10 | Each refusal shows "CUI lockdown: <reason>" | M |
| SEC-12 | Managed policy locks in Settings | 008-010, 012-019, 021, 022, 030 | `managed_config.ts:200-230`, `:590-851` | `GET /api/security` managed policy and the settings reads | UI `areas/settings/cards/`, attribution prompt | none | A locked control is disabled and names the organization; an unreadable policy does not unlock | L |
| SEC-13 | Managed policy: other surfaces | 011, 023-029 | `managed_config.ts:394-419`, `:680-836` | update, folder, jobs, fleet and relay routes | UI `areas/jobs`, `areas/fleet`, `areas/remote` | SEC-12 | A refused action shows the engine's reason | M |
| SEC-14 | Startup recovery and incident reports | 212-217, 226-236 | `renderer/app.ts:14019-14070`, `renderer/recovery_supervisor.ts`, `incident_report.ts`, `incident_store.ts` | `/api/incidents*` | UI `areas/jobs/recovery/`, `shell/mounts.rs` | none | After an unclean exit the notice names the outcome; reports open redacted | M |
| SEC-15 | Fleet goal: header, criteria, controls, budget | 138-149 | `aos.ts:124-320` | `/api/fleet/goal`, `/criterion`, `/control` | UI `areas/fleet` | none | A goal without both budgets is refused | M |
| SEC-16 | Fleet goal: tasks and checks | 150-157 | `aos.ts:322-521` | `/api/fleet/goal/task`, `/check`, `/cancel` | UI `areas/fleet` | SEC-15 | A check with no verdict fails the attempt | M |
| SEC-17 | SIEM events and AI-authored code ledger | 240-248 | `renderer/app.ts:14586-14743`, `ailoc_capture.ts`, `ailoc_view.ts` | dev and code-activity reads | UI Logs and Memory panels in the inspector | SEC-01 | Empty and filled states of both accordions | M |
| SEC-18 | Device code login in Settings | 162-164 | `device_code.ts` | provider login routes | UI `areas/settings/cards/providers.rs`, `areas/providers` | none | Only an https auth.openai.com address opens | S |
| SEC-19 | Remote Agents admin window | 158-161 | `admin_window.ts` | remote spokes admin URL | `lucid-shell`, `lucid-app`, `lucid-webview` | none | Other-origin links leave for the system browser or are refused | M |
| SEC-20 | Engine-only rows: move out of the gate or evidence in place | 001-007, 020, 031, 032, 042, 058, 066, 075, 118, 120-124, 130, 136, 137 | `managed_config.ts`, `gate_audit.ts`, `compliance_routes.ts`, `sandbox_grants.ts`, `security_ack.ts`, `origin_guard.ts` and others | none new | `docs/parity/engine-behaviors.md`, `inventory.md` | lead decision | Each row either has an engine test cited or moves to `engine-behaviors.md` | S |

SEC-20 needs a decision: `docs/parity/README.md` says the TypeScript engine is not a row, but these rows
describe engine behaviour with no screen of their own.
