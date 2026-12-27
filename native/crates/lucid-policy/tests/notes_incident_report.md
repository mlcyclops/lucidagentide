# incident_report: test map and contract notes

TS tests in desktop/incident_report.test.ts: 10. Rust tests: 10 (tests/ts_incident_report.rs).
The TS file imports both incident_report.ts and incident_store.ts; 7 of its tests drive the store, so
tests/ts_incident_report.rs also depends on `lucid_policy::incident_store` (they compile only once both land).

| TS test | Rust test |
| --- | --- |
| redact burns credentials, e-mail, long hex and the home folder, in every path spelling | ts_incident_report_redact_burns_credentials_e_mail_long_hex_and_the_home_folder_in_every_path_spelling |
| the public issue body carries the summary but never log text; the local report carries both | ts_incident_report_the_public_issue_body_carries_the_summary_but_never_log_text_the_local_report_carries_both |
| log tails are clipped to the newest text | ts_incident_report_log_tails_are_clipped_to_the_newest_text |
| an incident is written redacted, listed unseen, then settled under the same id | ts_incident_report_an_incident_is_written_redacted_listed_unseen_then_settled_under_the_same_id |
| the home folder is used for redaction and never written to disk | ts_incident_report_the_home_folder_is_used_for_redaction_and_never_written_to_disk |
| AskSage developer diagnostics never reach a report or the disk, whole or split | ts_incident_report_asksage_developer_diagnostics_never_reach_a_report_or_the_disk_whole_or_split |
| a record edited on disk cannot change the public issue, the report, or the report path | ts_incident_report_a_record_edited_on_disk_cannot_change_the_public_issue_the_report_or_the_report_path |
| incidents are kept only under a data root outside the agent-writable ~/.omp | ts_incident_report_incidents_are_kept_only_under_a_data_root_outside_the_agent_writable_omp |
| ids from the window cannot address files outside the incident folder | ts_incident_report_ids_from_the_window_cannot_address_files_outside_the_incident_folder |
| only the newest incidents are kept | ts_incident_report_only_the_newest_incidents_are_kept |

## API the tests assume (incident_report)

- `enum IncidentKind { UncleanShutdown, LeftoverProcesses, SessionUnrecoverable, EngineUnreachable, AgentChildFailed, RecoveryExhausted }`, `enum IncidentOutcome { Recovered, NotRecovered, Pending }`: Copy, PartialEq, Debug, `as_str()`, `FromStr`.
- Process action union -> `enum IncidentProcessAction { Stopped, LeftRunning, StopFailed }` (name chosen here; TS inline union).
- `struct IncidentEvent { at: i64, what: String }` (epoch ms as i64; TS number).
- `struct IncidentProcess { pid: i64, name, role: String, started_at: Option<String>, action: IncidentProcessAction }`.
- `struct IncidentLog { name: String, text: String }` (TS anonymous `{ name; text }`, name chosen here).
- `struct IncidentInput { kind, outcome, product, version, platform, arch, summary: String, events: Vec<IncidentEvent>, processes: Option<Vec<IncidentProcess>>, logs: Option<Vec<IncidentLog>>, home: Option<String> }` (tests build it with a full struct literal, so no extra pub fields).
- `struct Incident { id: String, created_at: i64, kind, outcome, markdown, issue_title, issue_body: String }`.
- consts `INCIDENT_REPO: &str`, `LOG_TAIL_CHARS: usize`, `ISSUE_BODY_MAX: usize`.
- `strip_diagnostics(text: &str) -> String`; `redact(text: &str, home: Option<&str>) -> String`.
- `is_incident_kind(v: &str) -> bool`, `is_incident_outcome(v: &str) -> bool`.
- `incident_id(now: i64, rand: impl FnMut() -> f64) -> String`.
- `build_incident(i: &IncidentInput, now: i64, rand: impl FnMut() -> f64, fixed_id: Option<&str>) -> Incident`. TS defaults (Date.now, Math.random) are explicit params; tests pass `T0` and `|| 0.5` where TS used defaults (assertions do not depend on them).
- `issue_url(issue_title: &str, issue_body: &str, repo: Option<&str>) -> String` (TS takes `Pick<Incident, "issueTitle"|"issueBody">`, used with both Incident and IncidentMeta, so the two fields are passed directly; None = INCIDENT_REPO). Query encoding is URLSearchParams (application/x-www-form-urlencoded: space -> `+`, unreserved `*-._` raw, everything else %XX uppercase of UTF-8).
- Lengths (LOG_TAIL_CHARS, ISSUE_BODY_MAX clipping) are JS UTF-16 code units in TS; diff cases use only BMP text across clip points, so char counts and UTF-16 units agree there.

## API the tests assume (incident_store, used by 7 tests)

- `INCIDENT_KEEP: usize`.
- `incident_dir(data_root: Option<&str>, home: Option<&str>) -> Option<PathBuf or String>` (None data_root = read env LUCID_DATA_ROOT; None home = OS home). Tests compare via `PathBuf::from`.
- `record_incident(input: &IncidentInput, dir: Option<&Path>, now: i64) -> Option<IncidentMeta>`.
- `list_incidents(dir: Option<&Path>) -> Vec<IncidentMeta>`; `read_incident(id: &str, dir: Option<&Path>) -> Option<IncidentMeta>`; `incident_report(id, dir) -> Option<String>`; `mark_incident_seen(id, dir) -> bool`.
- `struct IncidentPatch { outcome: IncidentOutcome, events: Option<Vec<IncidentEvent>>, summary: Option<String> }`; `update_incident(id: &str, patch: &IncidentPatch, dir: Option<&Path>, home: Option<&str>) -> Option<IncidentMeta>`.
- `IncidentMeta { id: String, seen: bool, outcome: IncidentOutcome, issue_title, issue_body: String, report_path: (String or PathBuf), ... }`.
- On-disk JSON: the tests edit it without serde by locating keys `"v"`, `"id"`, `"input"` then `"kind"`/`"summary"` inside it, and insert extra top-level keys after the first `{`. Any whitespace layout works; key `"input"` must appear before the input's own keys, and no `"home"` key may appear anywhere.

## Ambiguity choices

- `issue_url` takes title and body, not a struct.
- Env test: removes LUCID_DATA_ROOT with `unsafe { remove_var }` (edition 2024), restores it after.
- TS `new URL(...).protocol/host` checks became `starts_with("https://github.com/")`; `searchParams.get("body")` is a local form-urlencoded decoder.

## Differential JSON shapes (diff/cases_incident_report.ts)

- stripDiagnostics: input `{ "text": str }`, output str.
- redact: input `{ "text": str, "home": str|null }`, output str.
- incidentId: input `{ "now": number, "r": number }` (rand always returns r), output str.
- isIncidentKind / isIncidentOutcome: input `{ "v": str }`, output bool.
- buildIncident: input `{ "input": IncidentInput JSON (camelCase TS keys: kind, outcome, product, version, platform, arch, summary, events[{at,what}], processes?[{pid,name,role,startedAt?,action}], logs?[{name,text}], home? (absent when undefined)), "now": number, "r": number, "fixedId": str|null }`, output `{ id, createdAt, kind, outcome, markdown, issueTitle, issueBody }`.
- issueUrl: input `{ "issueTitle": str, "issueBody": str, "repo": str|null }`, output str.
