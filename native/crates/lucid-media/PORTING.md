# PORTING: desktop/ to native/crates/lucid-media

Regenerate fixture: `bun native/crates/lucid-media/diff/gen.ts` from repo root.

## creator_jobs

TS: `desktop/creator_jobs.ts`, sha `e031e42ca72b13dbb591d14d7f29d1dcf901b4ff`.

Ledger lines are read with `lucid_base::json::parse`, so a title cut through an emoji (a lone surrogate escape) keeps its record. A line that cannot be held (`1e999`, nesting past 127) is still skipped, where TS keeps it with `Infinity`.

| TS export | Rust |
|---|---|
| `CreatorJobKind`, `CREATOR_JOB_KINDS` | `enum CreatorJobKind` (serde lowercase), `const CREATOR_JOB_KINDS: [CreatorJobKind; 9]` |
| `CreatorJobState`, `CREATOR_JOB_STATES` | `enum CreatorJobState` (serde lowercase), `const CREATOR_JOB_STATES: [CreatorJobState; 6]` |
| `"done" \| "failed" \| "cancelled"` (finishJob arg) | `enum JobOutcome`, `impl From<JobOutcome> for CreatorJobState` |
| `JobAdmissionSnapshot` | `struct JobAdmissionSnapshot` (camelCase; pct fields `Option<f64>`) |
| `CreatorJob` | `struct CreatorJob` (camelCase; times `i64` ms, `started_at`/`ended_at: Option<i64>`, `artifacts` `#[serde(default)]`) |
| `JobIo` | `trait JobIo { ensure_dir, read_text, append_line, now -> i64, id -> String }`, all `&mut self` |
| `jobsDir(base)`, `jobsLedger(base)` | `jobs_dir(&str) -> String`, `jobs_ledger(&str) -> String` |
| `JOB_HISTORY_MAX` | `const JOB_HISTORY_MAX: usize = 200` |
| `canTransition(from, to)` | `can_transition(CreatorJobState, CreatorJobState) -> bool` |
| `foldJobs(jsonl)` | `fold_jobs(&str) -> Vec<CreatorJob>` |
| `CreateJobInput` | `struct CreateJobInput { kind, label: String, provider: Option<String>, admission: Option<JobAdmissionSnapshot> }` |
| `createJob(io, base, input)` | `create_job(&mut impl JobIo, &str, &CreateJobInput) -> CreatorJob` |
| `startJob(io, base, id, admission?)` | `start_job(&mut impl JobIo, &str, &str, Option<&JobAdmissionSnapshot>) -> bool` |
| `recordJobArtifact(io, base, id, artifactId)` | `record_job_artifact(&mut impl JobIo, &str, &str, &str) -> bool` |
| `finishJob(io, base, id, state, error = "")` | `finish_job(&mut impl JobIo, &str, &str, JobOutcome, &str) -> bool` (pass "" for the default) |
| `requestJobCancel(io, base, id)` | `request_job_cancel(&mut impl JobIo, &str, &str) -> CancelResult { ok, error: Option<String> }` (error omitted from JSON when None) |
| `listJobs(io, base)` | `list_jobs(&mut impl JobIo, &str) -> Vec<CreatorJob>` |
| `JobStats`, `jobStats(jobs)` | `struct JobStats { total, active, done, failed, refused: usize }`, `job_stats(&[CreatorJob]) -> JobStats` |
| `jobDurationMs(job, now)` | `job_duration_ms(&CreatorJob, i64) -> Option<i64>` |

| TS test | Rust test |
|---|---|
| only legal transitions exist, and a settled job is final | `ts_creator_jobs_only_legal_transitions_exist_and_a_settled_job_is_final` |
| a job runs, records artifacts, and settles with a duration | `ts_creator_jobs_a_job_runs_records_artifacts_and_settles_with_a_duration` |
| the admission snapshot is recorded, so 'why did this run' is answerable later | `ts_creator_jobs_the_admission_snapshot_is_recorded_so_why_did_this_run_is_answerable_later` |
| a REFUSED admission is written as a job, not silently dropped | `ts_creator_jobs_a_refused_admission_is_written_as_a_job_not_silently_dropped` |
| a late runner cannot overwrite a settled outcome | `ts_creator_jobs_a_late_runner_cannot_overwrite_a_settled_outcome` |
| cancel is a REQUEST: the state changes only when the runner confirms | `ts_creator_jobs_cancel_is_a_request_the_state_changes_only_when_the_runner_confirms` |
| a queued job can be cancelled before it ever starts | `ts_creator_jobs_a_queued_job_can_be_cancelled_before_it_ever_starts` |
| a torn tail or an unknown op costs one record, never the ledger | `ts_creator_jobs_a_torn_tail_or_an_unknown_op_costs_one_record_never_the_ledger` |
| an op for an unknown job id is ignored | `ts_creator_jobs_an_op_for_an_unknown_job_id_is_ignored` |
| an illegal transition in the LEDGER is skipped on fold, not applied | `ts_creator_jobs_an_illegal_transition_in_the_ledger_is_skipped_on_fold_not_applied` |
| history is bounded and newest first | `ts_creator_jobs_history_is_bounded_and_newest_first` |
| stats separate active work from settled outcomes | `ts_creator_jobs_stats_separate_active_work_from_settled_outcomes` |
| duration is null until a job starts, and freezes when it ends | `ts_creator_jobs_duration_is_null_until_a_job_starts_and_freezes_when_it_ends` |

char_ tests (10): `char_creator_jobs_paths_collapse_repeated_slashes`, `char_creator_jobs_full_transition_table`, `char_creator_jobs_create_writes_ensure_dir_and_a_create_record`, `char_creator_jobs_label_provider_and_error_are_clamped_in_utf16_units`, `char_creator_jobs_start_without_admission_keeps_the_create_snapshot_and_omits_the_key`, `char_creator_jobs_artifact_guards`, `char_creator_jobs_finish_and_start_refuse_unknown_and_illegal`, `char_creator_jobs_fold_cancel_request_applies_even_to_a_settled_job`, `char_creator_jobs_fold_recreate_replaces_and_equal_created_at_keeps_insertion_order`, `char_creator_jobs_duration_clamps_to_zero_when_now_precedes_start`.

Differential: jobsDir 10, jobsLedger 10, canTransition 36 (full 6x6 table), foldJobs 20, jobStats 10, jobDurationMs 10, scenario 5. `scenario` is not a TS export: it replays a script of createJob / startJob / recordJobArtifact / finishJob / requestJobCancel / listJobs against a deterministic fake IO (clock 1_700_000_000_000 + 1000 per call, ids `job1..`), and checks every result plus the final ledger. Ledger lines compare as parsed JSON with numbers compared by value, so key order and `22` vs `22.0` are not checked.

Behavior notes:
- `join` is `parts.join("/")` then collapse runs of `/`: `jobs_dir("")` is `/jobs`, `jobs_dir("/creator/")` is `/creator/jobs`. Backslashes are left alone.
- Fold is insertion-ordered like a JS `Map`: a second `create` for an existing id replaces the value but keeps the original slot; the final sort is stable on `createdAt` descending, then truncated to 200. Impl needs an order-preserving map plus a stable sort.
- Fold record rules: a line must parse as JSON with string `op` and string `id`; `create` needs `job` with string `job.id` (the map key is `job.id`, not `rec.id`, and `at` is not required); `start` only from a state that can go to `running`, sets `startedAt = at` and `admission = rec.admission ?? cur.admission`; `cancel-request` sets `cancelRequested` with NO state check (also on settled jobs); `artifact` needs a non-empty string; `finish` needs a legal transition, sets `endedAt = at`, `error = rec.error ?? ""`. Unknown ops are skipped.
- `createJob` clamps `label` to 200 and `provider` (default `local`) to 40, `finishJob` clamps `error` to 500. These are JS `slice` on UTF-16 code units; Rust must count UTF-16 units, not bytes or chars.
- A refused admission (`ok: false`) writes `state: refused`, `endedAt = createdAt`, `error = admission.reason`. `ensureDir(jobsDir)` is called on every create.
- `startJob` with no admission omits the `admission` key from the ledger record (JSON.stringify drops undefined), so the create-time snapshot survives the fold.
- `recordJobArtifact` has no state check: a queued or settled job can still gain artifacts.
- `requestJobCancel` errors are exact: `That job is not in the ledger.` and `That job already <state>.`.
- `jobDurationMs` is `max(0, (endedAt ?? now) - startedAt)`, null when `startedAt` is null.

Behavior notes and ambiguities (flagged):
- TS `createJob` maps an unknown `kind` to `image`; the Rust enum cannot hold an unknown kind, so that branch is unreachable.
- Typed fold: the TS fold spreads whatever object the ledger holds, so a hand-edited `create` record with an unknown `kind`/`state` or a missing field still folds in TS. Rust deserializes into `CreatorJob` and such a record would be skipped. Same for non-integer `at` (Rust times are `i64`). Not exercised by the fixture; a real Creator ledger only ever holds records this module wrote.
- Splitting a surrogate pair at the 200/40/500 boundary gives a lone surrogate in JS (serialized as `\udXXX`); Rust `String` cannot hold it, so the dangling half is dropped (jsutil::slice_utf16). The fixture avoids that boundary on purpose.
- `f64` percentages serialize as `22.0` in a Rust-written ledger where TS writes `22`; both read back the same. Impl may emit integral floats as integers for byte parity, not required by the tests.

Not ported: nothing (the module is pure plus injected IO). New deps: none.

## creator_library

TS: `desktop/creator_library.ts`, sha `36c19343d0547974a1c067a57da3452716ac27d8`.

Ledger lines are read with `lucid_base::json::parse`, so a title cut through an emoji (a lone surrogate escape) keeps its record. A line that cannot be held (`1e999`, nesting past 127) is still skipped, where TS keeps it with `Infinity`.

| TS export | Rust |
|---|---|
| `TrackOrigin`, `TRACK_ORIGINS` | `enum TrackOrigin` (serde kebab-case: `suno`, `elevenlabs`, `dots-tts`, `comfyui`, `local`), `const TRACK_ORIGINS: [TrackOrigin; 5]` |
| `TrackKind` | `enum TrackKind { Original, Remix, Reprompt }` (serde lowercase) |
| `CreatorTrack` | `struct CreatorTrack` (camelCase; `bytes: u64`, times `i64`, `rating: Option<f64>`, `parent_id: Option<String>`) |
| `TrackPatch` | `struct TrackPatch` with `Option` fields (None = absent); `rating: Option<Option<f64>>` (`Some(None)` = explicit null, clears) |
| `LibraryIo` | `trait LibraryIo`, all `&mut self`; `copy_in -> io::Result<u64>`, `read_base64 -> io::Result<String>`, `remove_file -> io::Result<()>` (the three calls TS wraps in try/catch); the rest infallible |
| `TRACK_MIME` | `const TRACK_MIME: [(&str, &str); 7]` (ext, mime) in TS key order |
| `MAX_TRACK_BYTES` | `const MAX_TRACK_BYTES: u64 = 200 * 1024 * 1024` |
| `libraryDir`, `libraryLedger`, `libraryAudioDir` | `library_dir`, `library_ledger`, `library_audio_dir`: `(&str) -> String` |
| `normalizeTags(raw: unknown)` | `normalize_tags(&serde_json::Value) -> Vec<String>` (untyped like TS: non-array gives `[]`, non-strings skipped) |
| `extensionOf(path)` | `extension_of(&str) -> String` |
| `foldLibrary(jsonl)` | `fold_library(&str) -> Vec<CreatorTrack>` |
| `applyPatch(track, patch, at)` | `apply_patch(&CreatorTrack, &TrackPatch, i64) -> CreatorTrack` |
| `AddTrackInput` | `struct AddTrackInput` (camelCase, `Default`; `source_path: String`, the rest `Option`) |
| `LibraryResult` | `struct LibraryResult { ok, error, track, tracks }` (Options omitted from JSON when None) |
| `addTrack`, `updateTrack`, `removeTrack` | `add_track(&mut impl LibraryIo, &str, &AddTrackInput)`, `update_track(.., id: &str, &TrackPatch)`, `remove_track(.., id: &str)`, all `-> LibraryResult` |
| `trackAudio` (inline return type) | `track_audio(&mut impl LibraryIo, &str, &str) -> TrackAudio { ok, error, audio_b64, mime, title }` (camelCase, Options omitted when None) |
| `lineageOf(tracks, id)` | `lineage_of(&[CreatorTrack], &str) -> Vec<CreatorTrack>` (clones) |
| `LibraryStats`, `libraryStats` | `struct LibraryStats { tracks, remixes, reviewed: usize, bytes: u64, origins: BTreeMap<String, usize> }`, `library_stats(&[CreatorTrack])` |

| TS test | Rust test |
|---|---|
| an mp3 lands in the library with its prompt, tags, and derived title | `ts_creator_library_an_mp3_lands_in_the_library_with_its_prompt_tags_and_derived_title` |
| the destination comes from a generated id, so a hostile source name cannot steer the write | `ts_creator_library_the_destination_comes_from_a_generated_id_so_a_hostile_source_name_cannot_steer_the_write` |
| a non-audio file is refused by extension, and a missing file is refused honestly | `ts_creator_library_a_non_audio_file_is_refused_by_extension_and_a_missing_file_is_refused_honestly` |
| an oversized file is rolled back rather than half-imported | `ts_creator_library_an_oversized_file_is_rolled_back_rather_than_half_imported` |
| a remix or re-prompt without a parent is refused | `ts_creator_library_a_remix_or_re_prompt_without_a_parent_is_refused` |
| extensionOf handles windows paths and dotless names | `ts_creator_library_extensionof_handles_windows_paths_and_dotless_names` |
| review, rating, and tags are editable; identity and bytes are not | `ts_creator_library_review_rating_and_tags_are_editable_identity_and_bytes_are_not` |
| rating null clears it, and an empty title keeps the old one | `ts_creator_library_rating_null_clears_it_and_an_empty_title_keeps_the_old_one` |
| a remix chain keeps its lineage oldest first and is cycle-safe | `ts_creator_library_a_remix_chain_keeps_its_lineage_oldest_first_and_is_cycle_safe` |
| remove drops the row and the file, and the ledger keeps folding | `ts_creator_library_remove_drops_the_row_and_the_file_and_the_ledger_keeps_folding` |
| playback returns base64 plus the mime, and a missing file says so instead of throwing | `ts_creator_library_playback_returns_base64_plus_the_mime_and_a_missing_file_says_so_instead_of_throwing` |
| a torn or unknown line costs one record, never the library | `ts_creator_library_a_torn_or_unknown_line_costs_one_record_never_the_library` |
| an update for an unknown id is ignored, and a fresh library folds to empty | `ts_creator_library_an_update_for_an_unknown_id_is_ignored_and_a_fresh_library_folds_to_empty` |
| stats count remixes, reviews, bytes, and origins | `ts_creator_library_stats_count_remixes_reviews_bytes_and_origins` |

char_ tests (12): `char_creator_library_an_add_the_ledger_cannot_record_fails_and_leaves_no_copy`, `char_creator_library_an_update_or_remove_the_ledger_cannot_record_fails`, `char_creator_library_paths_and_mime_table`, `char_creator_library_extension_of_edge_cases`, `char_creator_library_normalize_tags_bounds_and_whitespace`, `char_creator_library_add_error_messages_are_exact`, `char_creator_library_add_copy_failure_and_exact_limit`, `char_creator_library_add_defaults_and_lineage_fields`, `char_creator_library_apply_patch_clamps_and_rounds`, `char_creator_library_update_ledger_stores_the_raw_patch_and_fold_reclamps`, `char_creator_library_fold_remove_then_readd_and_stats_review_whitespace`, `char_creator_library_lineage_bounded_to_twenty_and_missing_id_is_empty`.

Test fake notes: the TS oversized-file test builds a 200 MB string; the Rust fake keeps a separate `big` map of size-only files so the same path (copy, size check, rollback) runs without the allocation. The fake's `copy_in` returns the UTF-16 length like JS `string.length`. The playback test compares `audio_b64` with the literal base64 of `ID3-bytes` (`SUQzLWJ5dGVz`) instead of decoding (the test carries a small encoder; no base64 crate).

Differences:
- `LibraryIo::append_line` returns `io::Result<()>`. A failed append refuses the add, update or remove with `Could not record that in the library ledger.`; an add also deletes the copy it made. TS lets `appendFileSync` throw.

Differential: libraryDir 10, libraryLedger 10, libraryAudioDir 10, normalizeTags 15, extensionOf 15, foldLibrary 15, applyPatch 14, lineageOf 12, libraryStats 10, scenario 5. `scenario` is not a TS export: it replays addTrack / updateTrack / removeTrack / trackAudio (plus a raw file delete) against a deterministic fake IO (utf8 string files, clock 1_700_000_000_000 + 1000 per call, ids `trk1..`, `readBase64` = utf8 base64) and checks every result and the final file map. `.jsonl` files compare as parsed JSON lines with numbers by value; audio files compare as raw text.

Behavior notes:
- Paths: same `join` as creator_jobs (join with `/`, collapse runs of `/`).
- `normalize_tags`: per string item `trim`, lowercase, collapse `\s+` to one space, slice to 40 UTF-16 units; skip empty and duplicates; stop at 12. JS `trim` and `\s` strip U+FEFF and do NOT strip U+0085, unlike Rust `char::is_whitespace`; the fixture includes U+00A0, U+FEFF, U+2003 and U+3000, so Impl needs the JS whitespace set. Lowercasing includes the final-sigma rule (`ΣΟΦΟΣ` -> `σοφος`) and `İ` -> `i̇`.
- `extension_of`: backslashes to `/`, take the last segment, `lastIndexOf(".")` must be > 0 (dotfiles and `.mp3` have none), the rest lowercased.
- `add_track` order: trim `sourcePath` (empty -> `Pick an audio file to add.`), extension must be in `TRACK_MIME` (`.<ext> is not an audio container ...` or `That file is not ...` when there is no extension), `exists(src)` (`That file is not there any more.`), kind/parent check (`A remix or re-prompt needs the track it came from.`; an original drops any parentId; empty parentId counts as missing), then `id()`, `ensure_dir(audio dir)`, `copy_in(src, audioDir/<id>.<ext>)` (failure -> `Could not copy that file into the library.`), size `> MAX_TRACK_BYTES` -> remove the copy and `That file is larger than the 200 MB library limit.`, then `now()` and the `add` record. Note `id()` is consumed before the copy, so a failed copy or oversize still advances the id sequence, but `now()` is not called.
- Title: `title` sliced to 200 then trimmed, else the fallback = source basename (backslashes normalized) minus its last `.ext`, not trimmed.
- `apply_patch`: `rating` null clears, a finite number becomes `clamp(round(n), 1, 5)` (JS `Math.round`, half up), a non-finite keeps the old value; `title` slice 200 then trim, empty keeps the old title; `prompt`/`review` slice 4000, `lyrics` slice 20000 (empty strings are applied); `tags` renormalized; `updatedAt = at`. All slices are UTF-16 units.
- `update_track` appends the RAW patch (`{op:"update", at, id, patch}`, unclamped: a rating 9 is stored as 9) and returns `apply_patch(cur, patch, at)`; the fold re-clamps. Absent patch fields must be omitted from the record, `rating: null` must be written as null.
- Fold: `add` needs object `track` with string `id` (tags renormalized; `at` not needed); `remove` deletes by string `id` (a later `add` of the same id goes to the END of the JS Map order); `update` needs string `id` and a `patch` and an existing track, uses `at` when it is a number else keeps `cur.updatedAt`. Output is a stable sort on `createdAt` descending (no history cap here, unlike jobs).
- `remove_track` ignores a failed file removal (ledger is the truth). `track_audio` errors: `That track is not in the library.`, `The audio file for that track is missing.`, `Could not read that track.`.
- `lineage_of`: builds an id map (last duplicate wins), walks parents while unseen and chain length < 20, returns oldest first.
- `library_stats`: `reviewed` counts `review.trim() != ""` or a non-null rating; `remixes` counts every non-original kind.

Behavior notes and ambiguities (flagged):
- TS `addTrack` does not catch a throw from `removeFile` during the oversize rollback (it would escape as an exception). Rust `remove_file` returns `io::Result`; the Rust contract is to return the same over-limit error and ignore the rollback failure. Deliberate, untested divergence on an error-only path.
- Typed inputs: TS accepts `unknown` patch values from JSON (`clampText` turns a non-string into "", so `{"prompt": 5}` clears the prompt; a non-number rating keeps the old one). Rust `TrackPatch` is typed, so such a ledger record fails to deserialize and the whole update is skipped. Same for `add` records with missing or mistyped fields, and for an unknown `origin` (TS `addTrack` maps an unknown origin to `local`; the Rust enum cannot hold one). Not exercised by the fixture.
- Lone surrogates from a JS slice landing inside a surrogate pair cannot exist in a Rust `String`; the dangling half is dropped (jsutil::slice_utf16). The fixture avoids that boundary.
- `rating` is `f64`: a Rust-written ledger stores `9.0` where TS stores `9`; both fold the same.
- `LibraryResult.tracks` is never set by any function; kept for API parity.

Not ported: nothing (pure plus injected IO; the real fs/Bun `Buffer` adapter lives in the caller). New deps: none.

## creator_preamble

TS: `desktop/creator_preamble.ts`, sha `6e3002bcdf5c137aa732cb16672f904a27d2c406`.

| TS export | Rust |
|---|---|
| `CreatorPreambleOptions` | `struct CreatorPreambleOptions { creator_build: bool, active: bool }` (serde camelCase) |
| `CREATOR_MODE_PREAMBLE` | `const CREATOR_MODE_PREAMBLE: &str` (byte-exact copy of the TS template literal) |
| `creatorModePreamble(opts)` | `creator_mode_preamble(&CreatorPreambleOptions) -> &'static str` |

| TS test | Rust test |
|---|---|
| it appears ONLY when a Creator build is also in Creator mode | `ts_creator_preamble_it_appears_only_when_a_creator_build_is_also_in_creator_mode` |
| it never claims elevated trust and never softens a gate | `ts_creator_preamble_it_never_claims_elevated_trust_and_never_softens_a_gate` |
| it forbids invented provider APIs and demands capability discovery | `ts_creator_preamble_it_forbids_invented_provider_apis_and_demands_capability_discovery` |
| external media is DATA, and missing telemetry is not spare capacity | `ts_creator_preamble_external_media_is_data_and_missing_telemetry_is_not_spare_capacity` |
| voice cloning requires scope-matched consent | `ts_creator_preamble_voice_cloning_requires_scope_matched_consent` |
| it is tail guidance: no frozen-prefix import, and no em dash anywhere | `ts_creator_preamble_it_is_tail_guidance_no_frozen_prefix_import_and_no_em_dash_anywhere` |

char_ tests: `char_creator_preamble_constant_is_byte_exact_and_has_no_trailing_newline`.

Differential: creatorModePreamble 4 (the whole boolean domain, so fewer than 10 by necessity), CREATOR_MODE_PREAMBLE 1 (constant byte check against TS).

Behavior notes:
- TS tests 2 to 6 assert on the constant only. The Rust ports read the text through `creator_mode_preamble(true, true)` so they stay red until the fn is implemented; the assertions are the same.
- The constant is a real value in the skeleton (literal data). The differential pins it byte for byte against the TS export.

Not ported: nothing. New deps: none.

## figma_client

TS: `desktop/figma_client.ts`, sha `6708b76e315a24427e226b09cb404777ec5b9a32`.

| TS export | Rust |
|---|---|
| `FIGMA_API` | `pub const FIGMA_API: &str` |
| `MAX_FRAMES` | `pub const MAX_FRAMES: usize = 24` |
| `parseFigmaFileKey(input)` | `parse_figma_file_key(&str) -> Option<String>` |
| `FigmaNode` | `struct FigmaNode { id, name, node_type (serde "type"), children }`, all `Option` |
| `FrameRef` | `struct FrameRef { id, name, page }` |
| `collectTopFrames(document, cap = MAX_FRAMES)` | `collect_top_frames(Option<&FigmaNode>, cap: usize) -> Vec<FrameRef>` (no default arg: pass `MAX_FRAMES`) |
| `BoardFrame` | `struct BoardFrame { name, page, data_url (serde "dataUrl") }` |
| `figmaBoardHtml(fileName, frames)` | `figma_board_html(&str, &[BoardFrame]) -> String` |

| TS test | Rust test |
|---|---|
| extracts the key from file/design/proto URLs and bare keys | `ts_figma_client_extracts_the_key_from_file_design_proto_urls_and_bare_keys` |
| rejects non-Figma / too-short input | `ts_figma_client_rejects_non_figma_too_short_input` |
| collects FRAME/COMPONENT/SECTION nodes across pages with their page name | `ts_figma_client_collects_frame_component_section_nodes_across_pages_with_their_page_name` |
| caps the number of frames + tolerates an empty/missing document | `ts_figma_client_caps_the_number_of_frames_tolerates_an_empty_missing_document` |
| renders a labeled card per frame with the PNG inlined; escapes names | `ts_figma_client_renders_a_labeled_card_per_frame_with_the_png_inlined_escapes_names` |
| a non-image dataUrl becomes a placeholder | `ts_figma_client_a_non_image_data_url_becomes_a_placeholder_only_data_image_is_ever_set_as_a_src` |
| empty board shows a friendly message | `ts_figma_client_empty_board_shows_a_friendly_message` |

char_ tests: `char_figma_client_parse_proto_case_insensitive_and_trim`, `char_figma_client_frame_types_defaults_and_cap_zero`, `char_figma_client_board_plural_and_title_escaping`.

Differential: parseFigmaFileKey 15, collectTopFrames 10, figmaBoardHtml 10 (exact HTML string compare).

Behavior notes:
- URL regex is case-insensitive (`/i`), unanchored, key is `[A-Za-z0-9]{10,}` greedy; `board/` paths are rejected. Input is trimmed first. A regex-free implementation is fine as long as the differential passes; the `regex` crate is not required.
- Page name: `(page.name || "Page").trim()`: a whitespace-only name is truthy, so it trims to `""` (quirk kept). Frame name same with `"Frame"`.
- Node type is uppercased before matching; FRAME, COMPONENT, COMPONENT_SET, SECTION, INSTANCE. Nodes without an id are skipped. The cap check happens before each child, so `cap = 0` yields `[]`.
- Only `data:image/` (case-insensitive, at the very start, no trim) is accepted as src. Escaping covers `& < > " '`. The board HTML template (including the U+00B7 middle dot in the header) must be byte-identical.
- JS `toUpperCase`/`trim` are Unicode-aware; Rust `to_uppercase` / `trim` differ in rare cases (e.g. `ß`), flagged as an ambiguity, not covered by tests.

Not ported: nothing (module is pure). New deps: none.

## voice_flags

TS: `desktop/voice_flags.ts`, sha `20d3122dffa79e65535ddbf7a41fb3337b0d7282`.

| TS export | Rust |
|---|---|
| `ReadAloudFlags` | `struct ReadAloudFlags { tts_auto_speak, tts_conversation, tts_digest }` (serde camelCase) |
| `Partial<ReadAloudFlags>` | `struct ReadAloudPatch` with three `Option<bool>` (None = absent) |
| `effectiveReadAloud(stored)` | `effective_read_aloud(&ReadAloudPatch) -> ReadAloudFlags` |
| `applyReadAloudPatch(cur, patch)` | `apply_read_aloud_patch(ReadAloudFlags, &ReadAloudPatch) -> ReadAloudFlags` |
| `touchesReadAloud(patch: object)` | `touches_read_aloud(&serde_json::Map<String, Value>) -> bool` |

| TS test | Rust test |
|---|---|
| auto-speak off turns conversation off, and turning auto-speak back on does not revive it | `ts_voice_flags_auto_speak_off_turns_conversation_off_and_turning_auto_speak_back_on_does_not_revive_it` |
| off wins inside one patch, and the same click twice lands on the same flags | `ts_voice_flags_off_wins_inside_one_patch_and_the_same_click_twice_lands_on_the_same_flags` |
| digest is a preference about HOW to speak: it survives auto-speak off | `ts_voice_flags_digest_is_a_preference_about_how_to_speak_it_survives_auto_speak_off` |
| a stored conversation under auto-speak off reads as off (older settings files) | `ts_voice_flags_a_stored_conversation_under_auto_speak_off_reads_as_off_older_settings_files` |
| off, then on again: conversation stays off, in the view AND on disk | `ts_voice_flags_off_then_on_again_conversation_stays_off_in_the_view_and_on_disk` |
| a legacy file storing conversation under auto-speak off does not bring it back | `ts_voice_flags_a_legacy_file_storing_conversation_under_auto_speak_off_does_not_bring_it_back` |
| a user click is remembered, so the Agent stage leaves the flags alone | `ts_voice_flags_a_user_click_is_remembered_so_the_agent_stage_leaves_the_flags_alone` |

char_ tests: `char_voice_flags_effective_defaults_and_digest_independent`, `char_voice_flags_empty_patch_normalizes_conversation_without_auto`, `char_voice_flags_touches_read_aloud_checks_key_presence_only`.

Differential: effectiveReadAloud 27 (every absent/false/true combo), applyReadAloudPatch 216 (8 cur x 27 patches), touchesReadAloud 10.

Behavior notes:
- The last three TS tests drive `settings_store.ts` (file-backed, not part of this port). They are ported against a small in-test store that copies the read-aloud lines of `setVoiceSettings` / `voiceSettings` verbatim (touches -> apply(effective(stored), patch) -> store; `ttsReadAloudChosen` only ever set to true; view digest = digest && auto). This pins the rule the store applies, not the store's disk IO. `ttsReadAloudChosen` stickiness is store behavior, mirrored in the test helper only.
- TS `=== true` on non-boolean values (e.g. `1`) reads false; the Rust patch type is `Option<bool>` so non-boolean values other than `null` are not representable (they fail serde). A present `null` deserializes to `Some(false)` (TS `null === true` turns the flag off). JSON has no `undefined`, so "key present with undefined" maps to None for apply, while `touches_read_aloud` sees key presence (a `null` value counts, like TS `in`).
- `effective_read_aloud` does NOT gate digest on auto-speak (the store's view does).

Not ported: settings_store integration (out of scope). New deps: none.

## whisper_binaries

TS: `desktop/whisper_binaries.ts`, sha `0094a8822d1bb686209fbf9901329dc662f189fa`.

| TS export | Rust |
|---|---|
| `WHISPER_VERSION` | `pub const WHISPER_VERSION: &str = "1.9.1"` |
| `WhisperPrebuilt` / `WhisperSource` / `WhisperBinarySpec` | `enum WhisperBinarySpec { Prebuilt { asset, url, sha256, bytes, member }, Source { member } }`, serde tag `kind` lowercase, `&'static str` fields |
| `WHISPER_BINARIES` | `pub const WHISPER_BINARIES: [(&str, WhisperBinarySpec); 5]` (TS key order; real literal data, URLs expanded) |
| `whisperBinarySpec(platform, arch)` | `whisper_binary_spec(&str, &str) -> Option<WhisperBinarySpec>` |
| `keepWhisperMember(basename)` | `keep_whisper_member(&str) -> bool` |

| TS test | Rust test |
|---|---|
| Windows x64 -> the pinned, verified release asset | `ts_whisper_binaries_windows_x64_the_pinned_verified_release_asset` |
| Linux x64 + arm64 -> pinned prebuilt tarballs, server member is whisper-server (loop over 2 arches, one test) | `ts_whisper_binaries_linux_x64_arm64_pinned_prebuilt_tarballs_server_member_is_whisper_server` |
| macOS -> build-from-source | `ts_whisper_binaries_macos_build_from_source_no_prebuilt_server_asset_exists_upstream` |
| unknown platform/arch -> null | `ts_whisper_binaries_unknown_platform_arch_null` |
| keeps the server binary on every platform | `ts_whisper_binaries_keeps_the_server_binary_on_every_platform` |
| keeps whisper + ggml shared libs across so / dylib / dll, versioned + symlinks | `ts_whisper_binaries_keeps_whisper_ggml_shared_libs_across_so_dylib_dll_versioned_symlinks` |
| drops the other binaries + libs the archives ship | `ts_whisper_binaries_drops_the_other_binaries_libs_the_archives_ship` |
| finds the binary bundled under <resources>/whisper | `ts_whisper_binaries_finds_the_binary_bundled_under_resources_whisper` |
| uses whisper-server.exe under the bundle on Windows | `ts_whisper_binaries_uses_whisper_server_exe_under_the_bundle_on_windows` |
| an explicit LUCID_WHISPER_BIN still wins over the bundle | `ts_whisper_binaries_an_explicit_lucid_whisper_bin_still_wins_over_the_bundle` |
| no env, no bundle, nothing on PATH -> null | `ts_whisper_binaries_no_env_no_bundle_nothing_on_path_null_the_ui_then_offers_guided_setup` |

The last four use `lucid_media::whisper_manager::{BinResolveIo, BinSource, ResolvedBin, resolve_whisper_bin}` (signature agreed with the whisper_manager owner).

char_ tests: `char_whisper_binaries_table_order_and_lookup_is_exact_key`, `char_whisper_binaries_keep_filter_edge_cases`.

Differential: whisperBinarySpec 12 (JSON of the tagged enum equals the TS object), keepWhisperMember 30.

Behavior notes:
- Lookup key is the string `${platform}-${arch}`; exact, case-sensitive.
- Shared lib = `/\.(so|dylib)(\.[0-9]+)*$/` or endsWith `.dll` (case-sensitive). `libwhisper*` / `libggml*` prefixes accept any such lib, including `libwhisper.dll` (kept). `ggml*.dll` via `/^ggml.*\.dll$/`. `.so` alone is a lib but matches no prefix.
- The pin table is literal data; `ts_` tests on it pass against the implemented lookup fn.

Not ported: nothing (pure). New deps: none.

## whisper_capability

TS: `desktop/whisper_capability.ts`, sha `b4e6d277062343efb7ea81683f42970e6ec20f5e`. Rust: `src/whisper_capability.rs`. Pure, no IO.

### API

| TS export | Rust |
| --- | --- |
| `type WhisperTier` | `enum WhisperTier { Tiny, Base, Small, Medium, LargeTurbo }`, serde kebab-case (`"large-turbo"`), `fn as_str(self) -> &'static str` |
| `WHISPER_TIERS` | `const WHISPER_TIERS: [WhisperTier; 5]` |
| `interface MachineSpecs` | `struct MachineSpecs { arch: String, platform: String, total_ram_gb: f64, cpu_cores: u32, accel: Option<Accel> }` (JSON keys `totalRamGB`, `cpuCores`; `accel` optional) |
| `accel` union | `enum Accel { Metal, Cuda, Cpu }` (lowercase) |
| `interface TierCapability` | `struct TierCapability { tier, runnable, comfortable, reason: String }` |
| `interface WhisperCapability` | `struct WhisperCapability { capable, recommended: Option<WhisperTier>, tiers: Vec<TierCapability>, summary: String }` (`None` = `null`) |
| `whisperCapability(specs)` | `fn whisper_capability(specs: &MachineSpecs) -> WhisperCapability` |

All structs derive `Serialize + Deserialize` so the differential runner and whisper_install/runtime can round-trip them.

### Tests

| TS test | Rust test |
| --- | --- |
| a tiny machine can still run the smallest tier | `ts_whisper_capability_a_tiny_machine_can_still_run_the_smallest_tier` |
| a very constrained machine (1GB) is NOT capable | `ts_whisper_capability_a_very_constrained_machine_1gb_is_not_capable` |
| an 8GB machine recommends 'small' (comfortable), can RUN medium but not comfortably | `ts_whisper_capability_an_8gb_machine_recommends_small_comfortable_can_run_medium_but_not_comfortably` |
| a workstation (M3 Ultra, 512GB) recommends the largest tier | `ts_whisper_capability_a_workstation_m3_ultra_512gb_recommends_the_largest_tier` |
| unknown RAM (0) degrades to not-capable rather than guessing yes | `ts_whisper_capability_unknown_ram_0_degrades_to_not_capable_rather_than_guessing_yes` |

TS 5, Rust ts_ 5. Characterization (8): `char_whisper_capability_tiers_listed_in_order_with_ts_ids`, `char_whisper_capability_reason_strings`, `char_whisper_capability_unknown_ram_reason_says_unknown`, `char_whisper_capability_nan_ram_is_treated_as_zero`, `char_whisper_capability_ram_is_rounded_half_up_like_math_round`, `char_whisper_capability_summary_formats`, `char_whisper_capability_recommendation_ladder`, `char_whisper_capability_specs_json_shape`.

Differential: `whisperCapability` 23 cases (RAM 0, 0.4, 1, 1.5, 1.999, 2 .. 512, 1e6, -2.5, -3; accel absent/cpu/cuda/metal; empty and unicode arch/platform), `WHISPER_TIERS` 1.

### Behavior notes

- RAM floors (GB, run/comfort): tiny 2/3, base 3/4, small 4/6, medium 6/12, large-turbo 8/16. Comparisons are `>=`.
- Non-finite `totalRamGB` (NaN, +/-Infinity) is treated as 0.
- `recommended` = last comfortable tier in list order, else first runnable, else `None`.
- Summary when capable: `"<round(ram)>GB RAM · <arch>[ · <accel>] - recommended model: <tier>"`; the accel part is omitted for `cpu` and for absent accel. The separator is U+00B7 (middle dot).

### Behavior notes

- RAM is rounded with JS `Math.round` (half rounds toward +infinity): `-2.5` prints `-2GB`, so the impl must not use `f64::round` (half away from zero) directly.
- `ram` truthiness decides "unknown": `0.4` prints `have 0GB`, only exactly 0 (or non-finite) prints `have unknown`. Negative RAM is accepted and printed (`have -3GB`).
- The `ram ? ... : ""` prefix in the capable summary is dead code (capable implies ram >= 2).
- JS number-to-string of huge rounded values (>= 1e21 prints exponent form) is not mirrored; inputs that large are out of scope (flag).
- `accel` is a closed enum in Rust; TS would print any runtime string. JSON with an unknown accel fails to deserialize in Rust.

### Not ported

Nothing; the module is pure.

### Deps

None new (serde/serde_json already present).

## whistle_assets

TS: `desktop/whistle_assets.ts`, sha `2d1ebde9ffde4b62b4e124b2207558749a24e1f1`.

| TS export | Rust |
|---|---|
| `WhistleAssetName` | `enum WhistleAssetName { NeedleJs, NeedleWasm, WhistleCact }` + `as_str()`, serde as the file name |
| `WhistleAssetSpec` | `struct WhistleAssetSpec { name, url: &'static str, sha256: &'static str, bytes: u64 }` |
| `WHISTLE_ASSETS` | `pub const WHISTLE_ASSETS: [WhistleAssetSpec; 3]` (real literal data, URLs expanded) |
| `WHISTLE_MODEL_SHA256` | `pub const WHISTLE_MODEL_SHA256: &str` |
| `WhistleDirIO & { env }` | `struct WhistleDirIo<'a> { env: &HashMap<String,String>, resources_path: Option<&str>, staged_dir: Option<&str>, exists: &dyn Fn(&str) -> bool }` |
| `WhistleDir` | `struct WhistleDir { dir: String, source: WhistleDirSource }`, `enum WhistleDirSource { Env, Bundled, Staged }` (serde lowercase) |
| `resolveWhistleDir(io)` | `resolve_whistle_dir(&WhistleDirIo) -> Option<WhistleDir>` |
| `AssetVerdict` | `type AssetVerdict = Result<(), String>` (Err = reason) |
| `verifyWhistleAsset(spec, bytes, sha256Hex)` | `verify_whistle_asset(&WhistleAssetSpec, &[u8], &str) -> AssetVerdict` |
| (node `path.join`) | `join_path(&str, &str) -> String` (new pub helper: posix `path.join` with normalization) |

| TS test | Rust test |
|---|---|
| three assets in order with the committed sizes and hashes | `ts_whistle_assets_three_assets_in_order_with_the_committed_sizes_and_hashes` (green already: constants are literal data) |
| env wins over bundled over staged when each holds all three | `ts_whistle_assets_env_wins_over_bundled_over_staged_when_each_holds_all_three` |
| a dir missing one file is skipped and the next candidate wins | `ts_whistle_assets_a_dir_missing_one_file_is_skipped_and_the_next_candidate_wins` |
| no complete dir anywhere resolves to null | `ts_whistle_assets_no_complete_dir_anywhere_resolves_to_null` |
| size mismatch refuses first, naming the file and both sizes | `ts_whistle_assets_size_mismatch_refuses_first_naming_the_file_and_both_sizes_before_the_hash_is_consulted` |
| hash mismatch names the file and the first 12 hex of both hashes | `ts_whistle_assets_hash_mismatch_names_the_file_and_the_first_12_hex_of_both_hashes` |
| right size and hash passes; the hash comparison is case-insensitive | `ts_whistle_assets_right_size_and_hash_passes_the_hash_comparison_is_case_insensitive` |

char_ tests: `char_whistle_assets_exact_reason_strings`, `char_whistle_assets_join_path_normalizes_like_node`, `char_whistle_assets_resolver_probes_normalized_paths`.

Differential: resolveWhistleDir 12 (`exists` encoded as a list of present paths), verifyWhistleAsset 11 (buffer encoded as its length; verdict compared as `{ok}` / `{ok,reason}` JSON).

Behavior notes:
- Candidate order env, bundled (`join(resourcesPath, "whistle")`), staged. Empty strings for env / resourcesPath / stagedDir are falsy and skipped. The env and staged dirs are returned as given (not normalized), the bundled one is normalized by `join`; existence probes use `join(dir, name)` (normalized) and stop at the first missing file per candidate.
- `join_path` must match Node posix `path.join` (Linux host). On Windows Node would use `\`; not ported, posix only.
- Hash compare lowercases the input only (spec hash assumed lowercase). Reason slices are 12 UTF-16 code units in both (`jsutil::slice_utf16`); the differential has non-ASCII and astral hash cases.
- Size compare is on byte length.

Not ported: nothing (pure). New deps: none.

## whisper_install

TS: `desktop/whisper_install.ts`, sha `7889dc94593307da4125745d23e0a8e21951596a`. Rust: `src/whisper_install.rs`. Pure, no IO. Depends on `whisper_capability`.

### API

| TS export | Rust |
| --- | --- |
| `export type { WhisperTier }` | `pub use crate::whisper_capability::WhisperTier` |
| `interface WhisperModel` | `struct WhisperModel { tier, label: &'static str, file_name: &'static str, url: &'static str, approx_mb: u32, multilingual: bool }` (Serialize only; JSON keys `fileName`, `approxMB`) |
| (private) `HF` | `const HF: &str` |
| `DEFAULT_WHISPER_TIER` | `const DEFAULT_WHISPER_TIER: WhisperTier` |
| `WHISPER_MODELS` (Record) | `const WHISPER_MODELS: [WhisperModel; 5]` in tier order + `fn whisper_model(tier) -> &'static WhisperModel` for `WHISPER_MODELS[tier]` |
| `OFFERED_TIERS` | `const OFFERED_TIERS: [WhisperTier; 3]` |
| `isOfferedTier(tier)` | `fn is_offered_tier(tier: WhisperTier) -> bool` |
| `offeredRecommendation(caps)` | `fn offered_recommendation(caps: &WhisperCapability) -> Option<WhisperTier>` |
| `InstallPlan \| InstallBlocked` | `Result<InstallPlan, InstallBlocked>`; `struct InstallPlan { tier, model: &'static WhisperModel, already_installed }`, `struct InstallBlocked { reason: String }`. The `ok` tag is the Result arm (serde output omits `ok`). |
| opts `{ tier?, presentModels? }` | `struct InstallOpts<'a> { tier: Option<WhisperTier>, present_models: Option<&'a HashSet<String>> }` (Default) |
| `planWhisperInstall(caps, opts)` | `fn plan_whisper_install(caps: &WhisperCapability, opts: &InstallOpts) -> Result<InstallPlan, InstallBlocked>` |
| `planFromSpecs(specs, opts)` | `fn plan_from_specs(specs: &MachineSpecs, opts: &InstallOpts) -> Result<InstallPlan, InstallBlocked>` |
| `whisperServeUrl(port)` | `fn whisper_serve_url(port: u16) -> String` |
| `whisperServerArgs(modelPath, port)` | `fn whisper_server_args(model_path: &str, port: u16) -> Vec<String>` |
| `looksLikeWhisperModel(head, sizeBytes, expectedMB)` | `fn looks_like_whisper_model(head: &[u8], size_bytes: u64, expected_mb: f64) -> ModelCheck`; `struct ModelCheck { ok: bool, reason: Option<&'static str> }` (reason omitted from JSON when `None`) |
| `whisperModelFileNames()` | `fn whisper_model_file_names() -> Vec<&'static str>` |

### Tests

| TS test | Rust test |
| --- | --- |
| defaults to the tiny tier when no tier is picked (cheap no-code start) | `ts_whisper_install_defaults_to_the_tiny_tier_when_no_tier_is_picked_cheap_no_code_start` |
| honors the hardware-recommended tier when passed explicitly (small on 8GB) | `ts_whisper_install_honors_the_hardware_recommended_tier_when_passed_explicitly_small_on_8gb` |
| marks a model already on disk as installed | `ts_whisper_install_marks_a_model_already_on_disk_as_installed` |
| honors an explicit runnable tier even if not comfortable (small on 4GB) | `ts_whisper_install_honors_an_explicit_runnable_tier_even_if_not_comfortable_small_on_4gb` |
| refuses a no-longer-offered tier even when the hardware could run it (medium on 8GB) | `ts_whisper_install_refuses_a_no_longer_offered_tier_even_when_the_hardware_could_run_it_medium_on_8gb` |
| the DEFAULT tier is tiny on ANY hardware (P-STT.6 autostart decision), never the raw capability pick | `ts_whisper_install_the_default_tier_is_tiny_on_any_hardware_p_stt_6_autostart_decision_never_the_raw_capability_pick` |
| offeredRecommendation: nothing larger than small is ever recommended | `ts_whisper_install_offered_recommendation_nothing_larger_than_small_is_ever_recommended` |
| refuses a tier the machine can't run (large-turbo on 4GB) | `ts_whisper_install_refuses_a_tier_the_machine_cant_run_large_turbo_on_4gb` |
| refuses entirely on an incapable machine | `ts_whisper_install_refuses_entirely_on_an_incapable_machine` |
| serve URL is loopback with NO /v1 (the STT backend appends it) | `ts_whisper_install_serve_url_is_loopback_with_no_v1_the_stt_backend_appends_it` |
| spawn argv binds the model to loopback on the port | `ts_whisper_install_spawn_argv_binds_the_model_to_loopback_on_the_port` |
| every catalog model has a real HF url + filename | `ts_whisper_install_every_catalog_model_has_a_real_hf_url_filename` (TS regex checked by hand: no regex crate) |
| accepts a plausible binary of the expected size | `ts_whisper_install_accepts_a_plausible_binary_of_the_expected_size` |
| rejects an HTML error page saved as .bin | `ts_whisper_install_rejects_an_html_error_page_saved_as_bin` |
| rejects a truncated download well under the expected size | `ts_whisper_install_rejects_a_truncated_download_well_under_the_expected_size` |

TS 15, Rust ts_ 15. Characterization (9): `char_whisper_install_blocked_reason_strings`, `char_whisper_install_missing_tier_entry_is_insufficient_resources`, `char_whisper_install_present_models_only_matches_the_planned_file`, `char_whisper_install_plan_from_specs_equals_capability_then_plan`, `char_whisper_install_offered_recommendation_ladder`, `char_whisper_install_is_offered_tier_and_default`, `char_whisper_install_catalog_lookup_and_file_names`, `char_whisper_install_integrity_reasons_and_floor`, `char_whisper_install_plan_json_shape`.

Differential cases: `isOfferedTier` 5 (the whole tier domain, cannot reach 10), `offeredRecommendation` 20 (14 RAM sizes + 6 hand-built capabilities incl. empty tiers and out-of-order tiers), `planWhisperInstall` 114 (14 RAM sizes x 6 picks with rotating present-model sets, plus 6 hand-built capabilities x 5 picks), `planFromSpecs` 84, `whisperServeUrl` 10 (0 .. 65535), `whisperServerArgs` 10 (empty, relative, Windows, UNC, spaces, unicode, flag-like, shell metachars), `looksLikeWhisperModel` 15 (both floor boundaries, empty head, `<`/`{`, fractional MB), plus single-case constant checks `whisperModelFileNames`, `WHISPER_MODELS`, `OFFERED_TIERS`, `DEFAULT_WHISPER_TIER`. Plan outputs are compared as `{ ok: true, ...plan }` / `{ ok: false, reason }`.

### Behavior notes

- Check order in `plan_whisper_install`: not capable, then not offered, then tier entry missing or not runnable. So large-turbo on 4GB is refused as "no longer offered", not as "won't run".
- `offered_recommendation` walks `caps.tiers` in the given order (last comfortable offered, else first runnable offered); it does not re-sort.
- `char_whisper_install_integrity_reasons_and_floor` pins the model integrity check.

### Behavior notes

- `plan_whisper_install` trusts `caps.capable` and the per-tier `runnable` flags as given, even when inconsistent (hand-built caps with `capable: false` and a runnable tier are refused).
- `whisper_serve_url` and `whisper_server_args` take `u16`: a port is a u16; differential inputs stay in range.
- `looks_like_whisper_model` `size_bytes` is `u64`; `expected_mb` stays `f64` so fractional MB floors match TS.
- `WhisperModel` fields are `&'static str` (catalog is compile-time data), so it is Serialize-only.

### Not ported

Nothing; the module is pure. TS comment mentions `LUCID_WHISPER_URL_BASE` mirroring, but the TS code never reads it; nothing to port.

### Deps

None new.

## whisper_runtime

TS: `desktop/whisper_runtime.ts`, sha `2673c9d9a7e7c808a4915439d96055f868764643`.

| TS export | Rust |
|---|---|
| `WhisperProc` | `struct WhisperProc { pid: u32, kill: Box<dyn Fn() + Send>, failure: Option<Box<dyn Fn() -> Option<String> + Send>> }` |
| `WhisperRuntimeDeps` | `struct WhisperRuntimeDeps<'a>` of boxed closures (`+ 'a`); async deps are synchronous; `spawn` returns `Result<WhisperProc, String>` (Err = TS throw); optional deps (`reap_port`, `remove_model`, `model_size_mb`) are `Option<Box<..>>` |
| `WhisperTierView` | `struct WhisperTierView` (camelCase, `approxMB: u32`, `diskMB: Option<f64>`) |
| `WhisperInstallPhase` | `enum WhisperInstallPhase` (serde lowercase) |
| `WhisperInstallState` | `struct WhisperInstallState { active, tier: Option<WhisperTier>, fraction: f64, phase, reason: Option<String> }` |
| `WhisperStatusView` | `struct WhisperStatusView` (camelCase, `port: u16`) |
| `WhisperActionResult` | `struct WhisperActionResult { ok, reason: Option<String>, tier: Option<WhisperTier> }` (None fields omitted from JSON) |
| module state (`proc`, `running`, `adopted`, `installState`), `DEFAULT_PORT` | `struct WhisperRuntime` (`new(default_port: u16)`, `from_env()`), `const DEFAULT_WHISPER_PORT: u16 = 9111`, `default_port_from_env(Option<&str>) -> u16` |
| `BIN_HINT` (private) | `pub const BIN_HINT: &str` |
| `whisperInstallState()` | `WhisperRuntime::whisper_install_state(&self) -> WhisperInstallState` |
| `whisperStatus(deps)` | `WhisperRuntime::whisper_status(&self, &WhisperRuntimeDeps) -> WhisperStatusView` |
| `installWhisper(deps, tier, onProgress)` | `WhisperRuntime::install_whisper(&self, &WhisperRuntimeDeps, Option<WhisperTier>, &mut dyn FnMut(f64)) -> WhisperActionResult` |
| `startWhisper(deps, opts)` | `WhisperRuntime::start_whisper(&self, &WhisperRuntimeDeps, StartOptions { tier, port: Option<u16>, on_progress: Option<&mut dyn FnMut(f64)> }) -> WhisperActionResult` |
| `stopWhisper(deps?)` | `WhisperRuntime::stop_whisper(&self, Option<&WhisperRuntimeDeps>) -> WhisperActionResult` |
| `removeWhisperModel(deps, tier)` | `WhisperRuntime::remove_whisper_model(&self, &WhisperRuntimeDeps, WhisperTier) -> WhisperActionResult` |
| `shouldAutostartWhisper(status, voice)` | `should_autostart_whisper(&WhisperStatusView, &AutostartVoice { stt_provider, stt_url }) -> bool` |
| `whisperModelFiles()` | `whisper_model_files() -> Vec<&'static str>` |
| `whisperOwned()` | `WhisperRuntime::whisper_owned(&self) -> bool` |
| (none: `DEFAULT_PORT` is read at load) | `WhisperRuntime::set_default_port(&self, u16)`, for a port decided later |

| TS test | Rust test |
|---|---|
| reports capability, binary availability, and which tiers are installed | `ts_whisper_runtime_reports_capability_binary_availability_and_which_tiers_are_installed` |
| flags a missing binary with an actionable hint | `ts_whisper_runtime_flags_a_missing_binary_with_an_actionable_hint` |
| marks tiny/base/small offered and medium/large remove-only | `ts_whisper_runtime_marks_tiny_base_small_offered_and_medium_large_remove_only` |
| carries a reason for a non-runnable tier so the UI can gray it out (not hide it) | `ts_whisper_runtime_carries_a_reason_for_a_non_runnable_tier_so_the_ui_can_gray_it_out_not_hide_it` |
| reports the real on-disk size for installed models, null otherwise | `ts_whisper_runtime_reports_the_real_on_disk_size_for_installed_models_null_otherwise` |
| clamps the recommendation (and the summary) to the offered set on a workstation | `ts_whisper_runtime_clamps_the_recommendation_and_the_summary_to_the_offered_set_on_a_workstation` |
| deletes an installed model's file (any tier, offered or not) | `ts_whisper_runtime_deletes_an_installed_model_s_file_any_tier_offered_or_not` |
| is idempotent when the file is already absent (never calls the remover) | `ts_whisper_runtime_is_idempotent_when_the_file_is_already_absent_never_calls_the_remover` |
| refuses the tier the RUNNING server has loaded, allows it after stop | `ts_whisper_runtime_refuses_the_tier_the_running_server_has_loaded_allows_it_after_stop` |
| reports a filesystem failure instead of pretending | `ts_whisper_runtime_reports_a_filesystem_failure_instead_of_pretending` |
| reports removal as unavailable when the build has no remover (fail-closed, not silent) | `ts_whisper_runtime_reports_removal_as_unavailable_when_the_build_has_no_remover_fail_closed_not_silent` |
| downloads a missing model, spawns, health-checks, wires STT, and reports running | `ts_whisper_runtime_downloads_a_missing_model_spawns_health_checks_wires_stt_and_reports_running` |
| skips the download when the model is already present | `ts_whisper_runtime_skips_the_download_when_the_model_is_already_present` |
| reclaims a squatted port before spawning (reap works -> fresh server, accurate tier) | `ts_whisper_runtime_reclaims_a_squatted_port_before_spawning_reap_works_fresh_server_accurate_tier` |
| adopts an unkillable squatter instead of double-spawning (no reaper available) | `ts_whisper_runtime_adopts_an_unkillable_squatter_instead_of_double_spawning_no_reaper_available` |
| stop reaps an adopted server's port (no pid handle to kill) | `ts_whisper_runtime_stop_reaps_an_adopted_server_s_port_no_pid_handle_to_kill` |
| fails fast with a hint when no binary is available (no spawn) | `ts_whisper_runtime_fails_fast_with_a_hint_when_no_binary_is_available_no_spawn` |
| refuses on an incapable machine | `ts_whisper_runtime_refuses_on_an_incapable_machine` |
| stops + fails when the server never becomes healthy | `ts_whisper_runtime_stops_fails_when_the_server_never_becomes_healthy` |
| downloads the tiny default when no tier is picked | `ts_whisper_runtime_downloads_the_tiny_default_when_no_tier_is_picked` |
| is a no-op when already installed | `ts_whisper_runtime_is_a_no_op_when_already_installed` |
| tracks downloading -> starting -> done through a successful start | `ts_whisper_runtime_tracks_downloading_starting_done_through_a_successful_start` |
| marks phase=error (active false) with the reason when the download fails | `ts_whisper_runtime_marks_phase_error_active_false_with_the_reason_when_the_download_fails` |
| goes straight to starting (no download) when the model is already present | `ts_whisper_runtime_goes_straight_to_starting_no_download_when_the_model_is_already_present` |
| installWhisper alone reports downloading and still fires the caller's onProgress | `ts_whisper_runtime_install_whisper_alone_reports_downloading_and_still_fires_the_caller_s_on_progress` |
| status exposes the tiny default tier for the picker | `ts_whisper_runtime_status_exposes_the_tiny_default_tier_for_the_picker` |
| autostarts when a binary resolves: whisper STT, no custom url, capable | `ts_whisper_runtime_autostarts_when_a_binary_resolves_whisper_stt_no_custom_url_capable` |
| never races a non-whisper STT engine | `ts_whisper_runtime_never_races_a_non_whisper_stt_engine` |
| loopback sttUrls stay managed; a REMOTE url is the user's own server (no clobber) | `ts_whisper_runtime_loopback_stt_urls_stay_managed_a_remote_url_is_the_user_s_own_server_no_clobber` |
| requires a resolved binary and capable hardware (a fresh dev checkout stays quiet) | `ts_whisper_runtime_requires_a_resolved_binary_and_capable_hardware_a_fresh_dev_checkout_stays_quiet` |
| skips when the managed server already runs | `ts_whisper_runtime_skips_when_the_managed_server_already_runs` |

TS 31 tests, Rust 31 `ts_` tests. Characterization tests (20):
- `char_whisper_runtime_idle_status_has_default_port_no_serve_url_and_idle_install`
- `char_whisper_runtime_missing_binary_hint_is_the_exact_bin_hint`
- `char_whisper_runtime_summary_unchanged_when_recommendation_already_offered`
- `char_whisper_runtime_status_clears_a_failed_proc_and_reports_error`
- `char_whisper_runtime_spawn_error_is_reported_with_prefix`
- `char_whisper_runtime_failure_during_health_poll_stops_and_reports_it`
- `char_whisper_runtime_unhealthy_timeout_reason_and_probe_count`
- `char_whisper_runtime_start_passes_server_args_and_bin_path_to_spawn`
- `char_whisper_runtime_install_dest_strips_one_trailing_slash_only`
- `char_whisper_runtime_start_forwards_download_progress_to_on_progress`
- `char_whisper_runtime_install_failures_report_reason_and_error_phase`
- `char_whisper_runtime_unoffered_tier_cannot_be_installed_or_started`
- `char_whisper_runtime_restart_kills_the_previous_proc`
- `char_whisper_runtime_stop_without_reaper_forgets_an_adopted_server`
- `char_whisper_runtime_adopted_server_allows_removing_any_tier`
- `char_whisper_runtime_remove_reason_strings`
- `char_whisper_runtime_running_tier_refusal_reason_names_the_tier`
- `char_whisper_runtime_autostart_gate_edges`
- `char_whisper_runtime_default_port_from_env_follows_js_number`
- `char_whisper_runtime_model_files_lists_the_catalog_in_tier_order`

Behavior notes:
- Module state becomes a `WhisperRuntime` value with interior mutability (`Mutex`), methods take `&self`. Tests read `whisper_install_state()` from inside the injected `download`/`spawn` closures, so the implementation must never hold the lock while calling a dep or a `WhisperProc` closure. Each test owns a fresh runtime; this replaces the TS `afterEach(stopWhisper)` reset.
- TS cycle (runtime imports `DownloadResult`/`ResolvedBin` types from manager, manager imports `WhisperProc` from runtime) is kept as is: each type stays in its TS home module and the two Rust modules `use` each other.
- `start_whisper` order: resolve bin, plan, set install state (starting/1 when present, else downloading/0), download, stop a previous proc, probe the port; when occupied: `reap_port`, sleep 300, probe again, adopt if still up; else spawn, sleep 300, then up to 60 rounds of (failure check, health, sleep 500). `char_whisper_runtime_unhealthy_timeout_reason_and_probe_count` pins 61 probes and 61 sleeps.
- `should_autostart_whisper` hostname check follows WHATWG URL parsing (`new URL(..).hostname`): `http://127.1` and `http://0x7f.0.0.1` normalize to 127.0.0.1 (true), `http://[::1]` keeps its brackets (true), `localhost:9000` parses with scheme `localhost:` and empty host (false), `http://localhost.:9000` is not loopback (false), an unparseable url (`not a url`, `/relative/path`) counts as unset (true), surrounding spaces are trimmed. Parsed with the `url` crate (see Implementation notes).
- Differential: `whisperStatus` (12 cases) and `removeWhisperModel` (11) on a fresh module with injected fake deps, `shouldAutostartWhisper` (24), `whisperModelFiles` (1, zero-argument). The generator deletes `LUCID_WHISPER_PORT` before a dynamic import so `port` is always 9111.

Behavior notes:
- `stop_whisper(None)` on an adopted server forgets it (`char_whisper_runtime_stop_without_reaper_forgets_an_adopted_server`).
- An adopted server never claims a tier, so `remove_whisper_model` allows deleting the model it may have loaded.
- The model dir strips only ONE trailing `/` (`/models//` gives `/models//ggml-tiny.en.bin`); removal reasons name the raw `model_dir`.
- `whisper_status` on a failed proc clears it and sets phase error, but leaves `install.tier`/`fraction` as they were.
- Summary rewrite only replaces the exact substring `recommended model: <raw>`.

Not ported / deviations:
- `default_port_from_env` falls back to 9111 for any value that is not an integer in 1..=65535 (`char_whisper_runtime_default_port_from_env_follows_js_number`).
- `removeWhisperModel` with an unknown tier string (`unknown model tier: ..`): unrepresentable, `WhisperTier` is a closed enum.
- Rejections of injected async deps (`health`, `reapPort`, `sleep`, `download`) propagating out of `startWhisper`/`installWhisper`: Rust deps are infallible (except `spawn`); `stopWhisper` swallowed those anyway.
- `installWhisper`/`startWhisper`/`stopWhisper` are not differential (async + module state); covered by the ported tests.

New deps: none.

## whisper_binary_stage

TS: `desktop/whisper_binary_stage.ts`, sha `49c34308db538cd40ba03038350b368b4f7b8452`. Rust: `src/whisper_binary_stage.rs`.

| TS export | Rust |
|---|---|
| `StageResult` | `enum StageResult { Ok { path }, Err { reason } }` |
| `StageIO` | `struct StageIo<'a> { fetch: &dyn Fn(&str) -> Result<HttpResponse, String>, platform, arch, env }`; all given, no defaults |
| `stageWhisperBinary(destDir, io)` | `stage_whisper_binary(&Path, &StageIo) -> StageResult` |

| TS test | Rust test |
|---|---|
| macOS refuses with the guided source-build message | `ts_whisper_binary_stage_macos_refuses_with_the_guided_source_build_message` |
| an unknown platform refuses and names LUCID_WHISPER_BIN | `ts_whisper_binary_stage_an_unknown_platform_refuses_and_names_lucid_whisper_bin` |
| an HTTP failure reports the status and stages nothing | `ts_whisper_binary_stage_an_http_failure_reports_the_status_and_stages_nothing` |
| a size mismatch is refused before hashing, nothing staged | `ts_whisper_binary_stage_a_size_mismatch_is_refused_before_hashing_nothing_staged` |
| a right-sized wrong-content download fails the hash gate, nothing staged | `ts_whisper_binary_stage_a_right_sized_wrong_content_download_fails_the_hash_gate` |

char_ test: `char_whisper_binary_stage_a_failed_fetch_is_the_reason`.

Differences:
- Both archive kinds are extracted with the system `tar` (`System32\tar.exe` reads a `.zip` too); the TypeScript reads a `.zip` with `harness/personal/unzip.ts`. A failed `.zip` extract therefore reads `tar extract failed: ...` where the TypeScript says `whisper-server extract failed: ...`.
- The scratch folder is made beside the destination folder, not in the system temp folder.

Not ported: nothing. New deps: none.

## whistle_stage

TS: `desktop/whistle_stage.ts`, sha `ac8af50072df86606e4a1b9ee07b29673d30b830`. Rust: `src/whistle_stage.rs`.

| TS export | Rust |
|---|---|
| `StageResult` | `Result<Vec<WhistleAssetName>, String>`: the downloaded names, or the reason; `dir` is the caller's own |
| `WhistleStageIO` | the `fetch: &dyn Fn(&str) -> Result<HttpResponse, String>` argument; the file system is the real one |
| `stageWhistleAssets(io, dir, specs)` | `stage_whistle_assets(fetch, &Path, &[WhistleAssetSpec])`; `specs` is always given |

| TS test | Rust test |
|---|---|
| downloads all three, writes .part then renames, nothing else left behind | `ts_whistle_stage_downloads_all_three_writes_part_then_renames_nothing_else_left_behind` |
| a present and verified file is skipped, the rest are fetched | `ts_whistle_stage_a_present_and_verified_file_is_skipped_the_rest_are_fetched` |
| a present but corrupt file is replaced, not trusted | `ts_whistle_stage_a_present_but_corrupt_file_is_replaced_not_trusted` |
| a size mismatch is refused by name before hashing and the .part is deleted | `ts_whistle_stage_a_size_mismatch_is_refused_by_name_before_hashing_and_the_part_is_deleted` |
| a right-sized wrong-content download fails the hash gate and keeps no .part | `ts_whistle_stage_a_right_sized_wrong_content_download_fails_the_hash_gate_and_keeps_no_part` |
| an HTTP failure reports the status by name and writes nothing for that asset | `ts_whistle_stage_an_http_failure_reports_the_status_by_name_and_writes_nothing_for_that_asset` |
| a throwing fetch is reported, not thrown | `ts_whistle_stage_a_throwing_fetch_is_reported_not_thrown` |
| a mkdir failure is reported with the dir | `ts_whistle_stage_a_mkdir_failure_is_reported_with_the_dir` |

char_ tests: `char_whistle_stage_a_folder_that_is_not_whole_is_never_found`, `char_whistle_stage_a_file_that_cannot_take_its_name_leaves_no_part`, `char_whistle_stage_no_part_file_name_is_shared`.

Differential: `diff_whistle_stage_leaves_the_same_folder_and_gives_the_same_answers` runs `stageWhistleAssets` under `bun` and `stage_whistle_assets` over 13 cases with the same seeded files and fake fetch (three of them two stages at once), and compares the answers and every file of the folder.

Differences:
- A download is checked before it is written, not after.
- Each download is written with `lucid_base::atomic_file::write_atomic`: a new temporary file `<name>.<pid>.<8 hex>.tmp`, synced, then renamed to `<name>`, which has mode 0600 (best effort on Windows). `<name>.part` is removed when a download for `<name>` arrives. A run killed between the write and the rename leaves its temporary file.
- The text after `write failed:` and `cannot create <dir>:` is the Rust I/O error.

Not ported: `mustOwn("voice")`, the refusal of an engine that does not own the voice files; the caller of this function holds that group. New deps: none.

## whisper_manager

TS: `desktop/whisper_manager.ts`, sha `81114aad9548955fc2fb0235de0514474bbe5e13`.

| TS export | Rust |
|---|---|
| `BinResolveIO` | `struct BinResolveIo<'a> { env: &HashMap<String, String>, exists: &dyn Fn(&str) -> bool, which: &dyn Fn(&str) -> Option<String>, resources_path: Option<&str>, staged_dir: Option<&str>, platform: &str }` |
| `ResolvedBin` | `struct ResolvedBin { path: String, source: BinSource }`, `enum BinSource { Env, Bundled, Staged, Path }` (serde lowercase) |
| `resolveWhisperBin(io)` | `resolve_whisper_bin(&BinResolveIo) -> Option<ResolvedBin>` |
| `spawnWhisperServer(bin, args)` | `spawn_whisper_server(&str, &[String]) -> WhisperProc` (std::process, no shell; on Linux `LUCID_WHISPER_STARTED_BY=<this pid>` in its environment) |
| `leftWhisperServers()` | `left_whisper_servers() -> Vec<u32>` (Linux `/proc`; empty elsewhere) |
| `DownloadIO` | `struct DownloadIo<'a>` of boxed closures: `fetch(&str) -> Result<HttpResponse, String>`, `write_stream(&str, Box<dyn Read>, &mut dyn FnMut(u64)) -> Result<u64, String>`, `read_head(&str, usize) -> Result<Vec<u8>, String>`, `rename`, `remove` -> `Result<(), String>` (Err = rejected promise) |
| fetch `Response` (fields read) | `struct HttpResponse { ok, status: u16, content_length: Option<String>, body: Option<Box<dyn Read>> }` |
| `DownloadResult` | `enum DownloadResult { Ok { path, bytes: u64 }, Err { reason } }` (untagged serde), `is_ok()` |
| `downloadWhisperModel(model, dest, io, onProgress?)` | `download_whisper_model(&WhisperModel, &str, &DownloadIo, Option<&mut dyn FnMut(f64)>) -> DownloadResult` |

| TS test | Rust test |
|---|---|
| prefers an explicit LUCID_WHISPER_BIN that exists | `ts_whisper_manager_prefers_an_explicit_lucid_whisper_bin_that_exists` |
| falls back to a bundled binary in the packaged app | `ts_whisper_manager_falls_back_to_a_bundled_binary_in_the_packaged_app` |
| resolves the staged binary when no bundle exists | `ts_whisper_manager_resolves_the_staged_binary_when_no_bundle_exists` |
| the bundle still wins over the staged dir; staged wins over PATH | `ts_whisper_manager_the_bundle_still_wins_over_the_staged_dir_staged_wins_over_path` |
| uses a binary on PATH for a dev who already has whisper.cpp | `ts_whisper_manager_uses_a_binary_on_path_for_a_dev_who_already_has_whisper_cpp` |
| returns null when nothing resolves (UI then flags the bundle step) | `ts_whisper_manager_returns_null_when_nothing_resolves_ui_then_flags_the_bundle_step` |
| uses the .exe name on Windows | `ts_whisper_manager_uses_the_exe_name_on_windows` |
| resolves build-staged assets in a dev resources directory with spaces | `ts_whisper_manager_resolves_build_staged_assets_in_a_dev_resources_directory_with_spaces` |
| does not mistake a CLI-only PATH installation for an HTTP server | `ts_whisper_manager_does_not_mistake_a_cli_only_path_installation_for_an_http_server` |
| preserves spaced and quoted argv and reports the real child exit and stderr | `ts_whisper_manager_preserves_spaced_and_quoted_argv_and_reports_the_real_child_exit_and_stderr` |
| reports a missing executable without waiting for the health timeout | `ts_whisper_manager_reports_a_missing_executable_without_waiting_for_the_health_timeout` |
| bounds diagnostics from a noisy failed native process | `ts_whisper_manager_bounds_diagnostics_from_a_noisy_failed_native_process` |
| streams, integrity-checks, and atomically renames on success | `ts_whisper_manager_streams_integrity_checks_and_atomically_renames_on_success` |
| fails on an HTTP error, never throwing | `ts_whisper_manager_fails_on_an_http_error_never_throwing` |
| rejects (and cleans up) an HTML error page saved as .bin | `ts_whisper_manager_rejects_and_cleans_up_an_html_error_page_saved_as_bin` |

TS 15 tests, Rust 15 `ts_` tests. Characterization tests (14):
- `char_whisper_manager_empty_or_missing_env_bin_falls_through`
- `char_whisper_manager_empty_dirs_are_skipped_and_windows_falls_back_to_bare_name_on_path`
- `char_whisper_manager_bundled_and_staged_paths_use_forward_slash_and_platform_exe`
- `char_whisper_manager_download_without_body_reports_http_status`
- `char_whisper_manager_download_fetches_the_model_url`
- `char_whisper_manager_fetch_error_cleans_up_and_returns_the_message`
- `char_whisper_manager_rename_error_is_reported_and_part_removed`
- `char_whisper_manager_truncated_download_fails_the_size_floor`
- `char_whisper_manager_progress_uses_content_length_and_clamps_to_one`
- `char_whisper_manager_progress_falls_back_to_approx_size_on_bad_content_length`
- `char_whisper_manager_streams_the_body_to_the_part_file`
- `char_whisper_manager_json_error_page_is_rejected`
- `char_whisper_manager_spawn_prefixes_ld_library_path_with_the_binary_dir`
- `char_whisper_manager_running_child_reports_no_failure_until_killed`
- `char_whisper_manager_a_spawned_server_names_this_engine_and_is_not_left`

Behavior notes:
- Resolution order env, bundled (`<resources>/whisper/<exe>`), staged (`<staged>/<exe>`), PATH (`which(exe)` then `which("whisper-server")`). `exe` is `whisper-server.exe` only when platform is exactly `win32`. Paths are joined with a literal `/` (no normalization, a trailing `/` doubles). Empty strings are falsy: empty `LUCID_WHISPER_BIN`, `resources_path`, `staged_dir` are skipped and an empty `which` result counts as not found.
- Download: `<dest>.part`, `total = Number(content-length) || approxMB * 1024 * 1024` (JS `Number`: missing, empty, `0`, non-numeric fall back), progress `min(1, seen / total)` per chunk, integrity via `looks_like_whisper_model(head[16], bytes, approx_mb)`; any Err from fetch/write/read/rename yields `Err { reason: message }` after a best-effort `remove(.part)` whose own error is ignored. `!ok || body missing` gives `download failed (HTTP <status or 0>)` without cleanup.
- Spawn: stdin/stdout ignored, stderr piped, last 2000 chars kept; Linux prefixes `LD_LIBRARY_PATH` with the binary's directory. `failure()` is None while running; launch error `Could not start whisper-server: <msg>`; exit `whisper-server exited (<code>)`, or the signal NAME (`SIGTERM`, as Node reports it) when killed; then `: <trimmed stderr>` if any. The first failure wins (`??=`). `pid` is 0 when unknown. `kill` never panics.
- Real processes: TS `spawnWhisperServer` is not injectable, and its 3 TS tests spawn real children. The Rust ports keep real children (`/bin/sh`, `#[cfg(unix)]` where a shell is needed, 3 s poll deadline, temp dirs under `std::env::temp_dir()` with spaces in the name), approved by the lead. The TS argv test serialized argv with `JSON.stringify` from a node script; the Rust port echoes the raw arg from `sh` and asserts it verbatim. `char_whisper_manager_spawn_prefixes_ld_library_path_with_the_binary_dir` (linux) and `char_whisper_manager_running_child_reports_no_failure_until_killed` (unix, pins `exited (SIGTERM)`) also spawn.
- Differential: `resolveWhisperBin` (22 cases: env, bundled, staged, PATH, win32, empty strings, backslash and unicode paths, trailing slash).

Behavior notes:
- `which` may return a CLI-only binary only if it is named `whisper-server[.exe]`; `whisper-cli` is never considered.
- The no-body/HTTP error path leaves no `.part` cleanup (nothing was written).
- A `content-length` larger than the real body makes progress stop below 1; a smaller one clamps at 1.

Not ported:
- Node `ReadableStream` body: replaced by `Box<dyn std::io::Read>`; `typeof fetch` replaced by the `fetch` closure returning `HttpResponse`.
- `downloadWhisperModel` and `spawnWhisperServer` are not differentially checkable (async I/O, real processes); covered by ported and `char_` tests.

New deps: none.


## tts_backend (WAV helpers)

TS: `harness/brief/tts_backend.ts`, sha `e0e8bc5687701bd8e498f87e81ece503b3de1eb5`. Only the WAV half is ported.

| TS export | Rust |
|---|---|
| `WavFormat` | `struct WavFormat { channels: u16, sample_rate: u32, bits_per_sample: u16 }` (camelCase) |
| `parseWav(bytes)` | `parse_wav(&[u8]) -> Result<Wav { fmt, data: &[u8] }, WavError>` |
| `buildWav(fmt, data)` | `build_wav(WavFormat, &[u8]) -> Vec<u8>` |
| `concatWav(segments)` | `concat_wav(&[&[u8]]) -> Result<Vec<u8>, WavError>` |

TS tests: the 6 `WAV helpers` tests are `ts_tts_backend_*`. The 3 `OpenAiCompatibleTtsBackend` tests are not ported with the backend (an HTTP client over `PodcastScript`, not in this unit). `char_` tests (3) cover truncation, hostile sizes and word alignment. Differential: buildWav 12, parseWav 12, concatWav 5.

Differences:
- Chunk sizes are unsigned, `data` is clamped to the buffer and the scan ends there.
- A `fmt ` chunk that declares under 16 bytes, or is cut before byte 16, is refused (`WAV fmt chunk is truncated`).
- `build_wav` saturates the two length fields above 4 GiB (TS wraps). Unreachable: every caller caps far lower.

## resample

TS: `harness/voice/resample.ts`, sha `45a5fd338f6e50638a0fb9834d00c53add6e2057`.

| TS export | Rust |
|---|---|
| `resampleLinearPcm(input, from, to)` | `resample_linear_pcm(&[f32], f64, f64) -> Result<Vec<f32>, ResampleError>` |
| `pcm16ToMonoFloat(data, channels)` | `pcm16_to_mono_float(&[u8], u16) -> Result<Vec<f32>, ResampleError>` |

TS tests: all 6 are `ts_resample_*`; 1 `char_` test. Differential: resampleLinearPcm 10 (compared within 1e-6), pcm16ToMonoFloat 4.

Differences:
- A ratio `from/to` above 1024, or an output above `MAX_RESAMPLED_SAMPLES` (2^27), returns `ResampleError::TooLarge` before anything is allocated.
- `channels` is a `u16`, so the TS "not an integer" and negative cases cannot be written; only 0 is refused.

## timeline

TS: `harness/creator/timeline.ts`, sha `95a6214e48638b18b0f330e4670507f23b4f6122`.

Times are `f64` milliseconds (the JS number on the wire; Rust writes `100.0` where TS writes `100`, same value). `OpResult` is `Result<TimelineDoc, String>` with the TS messages. Every export is ported under their snake_case names; differences in shape: `trim_clip(doc, id, head_ms, tail_ms)` takes 0 for an absent trim, `aligned_by` in `doc_from_source` is an `Option`, `span_of`/`delete_span`/`replace_span`/`move_span` take `&[&str]`, `EditHistory` functions take the history by value, and `SourceAudio` owns its bytes.

TS tests: all 50 are `ts_timeline_*`; 7 `char_` tests cover zero-size frames, the render limit, 8-bit reads, `toFixed` ties, a split inside an emoji and a negative or NaN source offset. Differential: deriveAlignment 28 (with frameEnergy and speechRuns), alignFromMeasured 30, alignFromVendor 11 (with tokenizeWords), 6 random edit sequences (every op, then validateDoc and renderTimeline bytes), waveformPeaks 25, durationOfWav 5.

Differences:
- `TimelineDoc.sample_rate`/`channels`/`bits_per_sample` are `u32`/`u16`/`u16`; TS holds any number.
- `render_timeline` refuses over `MAX_RENDER_BYTES` (512 MiB, `that timeline is too long to render`) before allocating. A NaN source offset or length is refused.
- `duration_of_wav` refuses a zero sample rate, a frame under one byte and a sample rate above `i32::MAX`. `frame_energy` and `waveform_peaks` return nothing and zeros for a zero-byte frame.
- `split_item` never cuts a surrogate pair: the whole character goes to the right part.
- `move_span` breaks equal start times by byte order of the id (TS `localeCompare`; same for the lowercase ids it mints).

New deps: `regex` (workspace; the `\p{L}\p{N}` classes of `normalizeWord`), `icu_normalizer` without default features (NFKC is not in std; already in `Cargo.lock` through `url`, no new crate).

## creator_editor

TS: `desktop/creator_editor.ts`, sha `11b5af75b75c801b41e33439013d6415a7750557`.

| TS | Rust |
|---|---|
| `EditorIo` | `trait EditorIo: LibraryIo { write_bytes }` |
| `openEditor` | `open_editor(&mut impl LibraryIo, base, &OpenEditorInput) -> Result<EditorSession, String>` |
| `measureEditorAlignment` | `measure_editor_alignment(&mut impl LibraryIo, base, &MeasureEditorInput, &mut impl WhistleTranscriber) -> Result<MeasuredEditorAlignment, String>` |
| `saveEdit` | `save_edit(&mut impl EditorIo, base, &SaveEditInput) -> Result<SavedEdit, String>` |
| `decodeTimelineDoc` | `decode_timeline_doc(&serde_json::Value) -> Result<TimelineDoc, String>` |
| `WhistleTranscriber` (`harness/voice/whistle_client.ts`) | `trait WhistleTranscriber { model_sha256, transcribe(&[f32], &WhistleOptions) }`, synchronous like the crate's other injected deps; word timestamps are part of the contract |

`Result` stands for the TS `{ ok, error, session|doc|... }`; a route layer adds `ok`. All 26 TS tests are `ts_creator_editor_*`; 11 `char_` tests. Differential: openEditor 11, measureEditorAlignment 5 (result, sample count, keywords, language; on 4 kHz files of their own, `measureSeeds`), saveEdit 11 (result, ledger row, file bytes), decodeTimelineDoc 29.

Differences:
- `decode_timeline_doc` refuses a sample rate, channel count or bit depth that is not a whole number in `u32`/`u16` (`that timeline does not declare its audio format`).
- A WAV with no channels, no sample rate or a sample rate above `i32::MAX` is `not a readable RIFF/WAVE file`.
- `measure_editor_alignment` refuses a source rate under 4 kHz (`that recording declares NHz; measuring needs at least 4000Hz`) before reading any sample: the 16 kHz buffer is then at most 4 times as long as the file's frames.
- A save whose ledger append fails is an error (see creator_library).
- Base64 from `read_base64` is decoded strictly; `Buffer.from` skips what it cannot read. The IO encodes it itself.
- Numbers of 1e21 and up print in full in messages, where TS prints `1e+21`.
- `measure_editor_alignment` refuses when words of text times words heard passes 2^26 (`that text is too long to align against this recording`).
- A rate ratio `resample_linear_pcm` refuses comes back as its message.

New dep: `base64` 0.22 (already used by `lucid-ui` and `lucid-relay-client`).

## mix

TS: `harness/creator/mix.ts`, sha `83f30adfc8251d72328c650a83897710b705b201`.

Every export is ported under its snake_case name. `renderMix` is `render_mix(&MixGraph, &HashMap<String, SourceAudio>) -> Result<MixRenderOk, String>` (`bytes` is `wav.len()`), `NewTrackInput` is a `Default` struct with `gain`/`pan` as `Option`.

TS tests: all 35 are `ts_mix_*`; 3 `char_` tests. Differential: renderMix 50 random graphs (file bytes, peak, clipped, silent tracks, errors, mixSourceIds, validateMix), validateMix 2, envelope 15 (normalize + gain).

Differences:
- `sample_rate`/`channels`/`bits_per_sample` are `u32`/`u16`/`u16`.
- `render_mix` refuses over `MAX_MIX_RENDER_BYTES` (256 MiB of output; the sum takes four times that) with `that mix is too long to render`, before allocating.
- A NaN clip time is refused by `validate_mix` (TS renders nothing for it).
- `render_mix` walks each track's envelope once per clip with a cursor. Same output.

## creator_mixer

TS: `desktop/creator_mixer.ts`, sha `7e658cd5ed848d8a129f8d4f8acb2e43083957ce`.

| TS | Rust |
|---|---|
| `mixerTracks` | `mixer_tracks(&mut impl LibraryIo, base) -> MixerTracks` (the TS result is never a failure, so no `ok`) |
| `renderAndSaveMix` | `render_and_save_mix(&mut impl EditorIo, base, &RenderMixInput) -> Result<SavedMix, String>` |
| `mixProvenance`, `mixerStageDir` | `mix_provenance`, `mixer_stage_dir` |
| `decodeMixGraph` | `decode_mix_graph(&Value) -> Result<MixGraph, String>` |

TS tests: all 34 are `ts_creator_mixer_*`; 6 `char_` tests. Differential: mixerTracks 2, renderAndSaveMix 16 (result, ledger row, file bytes, provenance), decodeMixGraph 24.

Differences:
- The over-limit refusal is computed from the graph before rendering; same message.
- `decode_mix_graph` refuses a format that is not whole numbers in `u32`/`u16`, as the editor's gate does.
- A source declaring 0 Hz, no channels, under 8 bits or a rate above `i32::MAX` is `not a readable RIFF/WAVE file`; TS names the rate, channel count or depth (`source "x" is 4-bit; only 16-bit PCM is supported`). A source with no channels or under 8 bits at another rate also loses the TS sample rate message.
- A save whose ledger append fails is an error (see creator_library).

## creator_monitor

TS: `desktop/creator_monitor.ts`, sha `b3242159a7dbc1f9817b47849aef1fa6210a9616`.

Every export is ported under its snake_case name; `ExecIo` is `trait GpuExec` (any `FnMut(&[&str]) -> io::Result<String>`), `ProfileIo`, `cpu_totals`, `busy_pct`, `fmt_mb` and `ProcGroup` come from `lucid_base::system_profile`, and `CreatorJobNeed` is a struct. TS default arguments (`linePct`, `sustainMs`, `delayMs`, `platform`) are plain arguments. The structs serialize with the TS names, and whole numbers without `.0`.

TS tests: all 28 are `ts_creator_monitor_*`; 3 `char_` tests (refusal messages and the redacted `Debug`, the route's JSON, a scrape of many devices). Differential: every export is compared as JSON (`parseNvidiaSmi` 12, `parsePrometheusText` 9, `gpuFromDcgm` 7, `telemetryFromAgentJson` 11, `validateRemoteTarget` 12, `creatorAdmission` and the window functions).

Differences:
- `RemoteTargetDef`'s `Debug` hides `url` and `vaultRef`.
- The secret pattern is `lucid_policy::creator_registry::looks_like_secret`, the one copy.
- `parse_prometheus_text`: only the wanted names are read (`ts_creator_monitor_prometheus_text_parsing_keeps_labels_and_drops_nan_and_inf`). It returns names in byte order, TS in first-seen order.
- DCGM device keys that are not numbers sort after the numbers, in first-seen order. The TS comparator returns NaN for them, so its order is the engine's.
- The local GPU exec, the remote fetch and their timeouts stay with the caller.

## blender_cli

TS: `harness/creator/blender_cli.ts`, sha `d4807a3ddb578a4b9856e505578b156e6d58404a`.

`blenderRenderArgv` is `blender_render_argv(&BlenderRenderInput) -> Result<BlenderArgv, String>` and `classifyBlenderOutput` is `classify_blender_output(Option<i64>, &str, &str) -> BlenderOutcome`; `MAX_BLENDER_FRAMES` and `ARGV_UNSAFE_CHARS` keep their names. `format` and `engine` stay strings so the refusal of an unknown one is the TS message.

TS tests: all 45 are `ts_blender_cli_*`. Differential (in `creator_blender.ts`): argv 28, classify 15.

Differences:
- An exit code is an integer, so the TS refusal of a non-integer one has no Rust form.
- Numbers of 1e21 and up print in full, in refusals and in the argv (`-f`), where TS writes `1e+21`.

## creator_blender

TS: `desktop/creator_blender.ts`, sha `458bb604156ddf2fa24f8034c6b40334724f2f67`.

`SpawnLike` is `trait BlenderSpawn`, `runBlenderRender(deps, base, input)` is `run_blender_render(&mut BlenderDeps, base, &BlenderRunInput)`, synchronous like the crate's other injected deps; `blenderJobNeed` returns `creator_monitor::CreatorJobNeed`.

TS tests: all 23 are `ts_creator_blender_*`; 2 `char_` tests (redacted `Debug`, `admission` in a body). Differential: blenderJobNeed 5, runBlenderRender 11 (result, spawn options, ledger lines).

Differences:
- A runner cannot "return nothing"; an empty error string gives that message.
- A failed run's error text is the runner's string; TS writes `String(err)`, which puts `Error: ` before an `Error`'s message.
- `SpawnResult`'s `Debug` shows only the output lengths.
- `BlenderRunInput` does not deserialize `admission`: the engine sets it, as the TS route does.
- The process, its kill on timeout and the output capture stay with the caller (`dev.ts` `blenderSpawn`, not ported).

## imaging

TS: `harness/creator/imaging.ts`, sha `e74086dc8d61d5e41c87dda930dd6d1fd0606971`, and `imaging_core.ts`.

`encodePng`, `quantize`, `encodeGif`, `spriteSheetLayout`, `composeSpriteSheet`, `spriteCss`, `sheetManifest` and `lzwEncode` under their snake_case names, over `RgbaFrame`; TS throws become `Err` with the same message. CRC-32 and deflate are `flate2`'s. The meme layout (`memeLayout`, `wrapLines`) is not ported: nothing in this crate uses it.

TS tests: 19 of 23 are `ts_imaging_*`; the other 4 are the meme layout. Differential (in `creator_image.ts`): 6 frame sets compare the palette and indices, the GIF bytes, the layout, the PNG scanlines, the CSS and the manifest.

Differences:
- The PNG's compressed bytes differ from zlib's, so a sheet's `bytes` and `sha256` differ too.
- A sheet too large to allocate is refused (`Those frames could not be composed.`).

## comfy_stream

TS: `harness/creator/comfy_stream.ts`, sha `2ccb8b42aace65714249981a4e000f0a7d0a7d44`. Only `parseHistoryOutputs` with `ComfyOutputRef` and `MediaKind`, which `creator_image` needs, and `sniffMime`, which `creator_drift` needs; the progress socket and `mimeMismatch` are not ported.

TS tests: the 21 `parseHistoryOutputs` and 3 `sniffMime` tests of 88 are `ts_comfy_stream_*`.

## creator_image

TS: `desktop/creator_image.ts`, sha `f2b0fe2482543723c61f59cf7aae94175565cb12`.

Every export is ported under its snake_case name. `ComfyClient` takes the HTTP through `trait ComfyTransport` (the upload form is `ComfyBody::Upload`) and its poll takes `trait Waiter`; it is synchronous like the crate's other injected deps. `Result<_, String>` stands for the TS `{ ok, error }`. A real transport is not in this crate.

TS tests: all 26 are `ts_creator_image_*`; 6 `char_` tests. Differential: model discovery, templating, history parsing, `/view` URLs, request URLs, headers and bodies, the ledger fold, stores, wire frames, data URLs and both builders.

Differences:
- Only `http` and `https` addresses without user info are contacted, and a note shows the address without it and does not repeat an address of another scheme that holds `@` (`char_creator_image_only_a_plain_http_address_is_contacted`, `char_creator_image_an_address_without_a_scheme_is_not_repeated`).
- `ComfyTransport::send` never follows a redirect and returns the 3xx, which every client takes as a failure.
- Replies are capped at `MAX_JSON_BYTES` (32 MiB) and `MAX_MEDIA_BYTES` (512 MiB), and only the listed media types are stored.
- A ledger append that fails is an error (`char_creator_image_a_failed_write_refuses_and_a_missing_sidecar_does_not`).
- `is_prompt_finished` counts only keys the reply holds.
- A ledger row's missing or mistyped fields fold as empty or 0.
- Replies and ledger rows are read with `lucid_base::json`, so an unpaired surrogate escape reads as U+FFFD. A reply that cannot be held (`1e999`, nesting past 127) ends the call, the history poll too, with `that server sent a reply that cannot be read`. Such a ledger row is skipped.
- A `prompt_id` that is empty, `.` or `..` is refused (`char_creator_image_a_prompt_id_that_names_no_prompt_is_refused`).
- An inline `{{seed}}` of 1e21 and up prints in full, where TS writes `1e+21`.

## creator_hyperframes

TS: `desktop/creator_hyperframes.ts`, blob `02ef204ddef988fdd71a2c2cacb95916b37895a9`. Rust: `src/creator_hyperframes.rs`.

Names are the TS names in snake case. `checkHyperframesLauncher`, the argv and plan functions and `preflightHyperframes` return `Result` with the TS message. `HyperframesSpawn` is a trait; the file calls of `HyperframesDeps` are the `RenderFiles` trait; the env is `vars_os` pairs filtered to `ChildEnv`, whose keys come from the allowlist. `ensureDir` is not carried: the runner never calls it.

Differences:
- A shell launcher name is matched with trailing dots and spaces removed; `RenderFiles` reads take a size limit (16 MiB for a page, the artifact limit for a video).
- A URL or an error tail cut inside a surrogate pair drops the dangling half.
- Under lockdown an external URL or an item that cannot be scanned anywhere in the project refuses the run, as `creator_openfilm` describes.
- The spawn seam has a required answer, `HyperframesSpawn::network`. A locked run needs the child's network blocked by the caller (`HyperframesSpawnOptions::offline`, `HyperframesRunOptions::locked`), and any answer but `ChildNetwork::Blocked`, an error included, means the child does not start (`char_locked_a_render_starts_only_when_the_child_network_is_blocked`, `char_locked_a_run_starts_only_when_the_child_network_is_blocked`). `OpenFilm` runs through the same seam.
- `format` and `quality` are text, checked by the planner.

Tests: `tests/ts_creator_hyperframes.rs` (12 of 12 TS tests and 1 `char_`); differential: plan, version argv, external refs, env and preflight.

## creator_openfilm

TS: `desktop/creator_openfilm.ts`, blob `0be31c83ff0fe4e30df69eeb04be31cf9e44bcad`. Rust: `src/creator_openfilm.rs`.

Names are the TS names in snake case. `OpenfilmDeclared` is `HyperframesDeclared`, the format enum is `HyperframesFormat` and the spawn trait is `HyperframesSpawn` (TS `OpenfilmSpawn = HyperframesSpawn`). The file calls are `RenderFiles` plus `OpenfilmFiles` (`ensure_dir`, and `create_marker` for the TS `writeText(marker, "")`). `OPENFILM_SCAN_LIMITS` is three constants. `preflight_openfilm` takes the project folder, the only plan field it reads.

Differences:
- The locked scan of the project (both renderers use it) refuses external URLs and whatever it cannot follow, in more files and spellings (the `char_locked_*` tests of `tests/ts_creator_openfilm.rs`). It refuses early and readably; the block on the child's network is what the spawn seam asks for.
- A launcher name is read with trailing dots and spaces removed. The marker is created without following links. Reads take a size limit.
- Text cut at a UTF-16 limit drops half a surrogate pair.

Tests: `tests/ts_creator_openfilm.rs` (23 of 23 TS tests and 5 `char_`); differential: both plans, version argv, look parsing, external refs and URL literals, sheet paths, env.

## creator_drift

TS: `desktop/creator_drift.ts`, blob `3d6f9c38dc2af42e5391714995739dbe132fcf8e`. Rust: `src/creator_drift.rs`.

Names are the TS names in snake case. `DriftFetch` is the crate's one HTTP seam, `ComfyTransport`; `DriftClient` methods take it. `DriftInitResult` is `Result<DriftInit, DriftRpcError>`. `DRIFT_LIBRARY_MIME` is the match in `plan_drift_library_import`. `CreatorEndpointDef` is `lucid_policy`'s.

Differences:
- A 2xx reply without a `result` or an `error` is a failure; no request goes to an address that is not `http(s)` without credentials; a session URL with credentials is no session; a reply over 32 MiB is no answer.
- A tool text that is JSON and cannot be held (`1e999`, nesting past 127) makes the call an error, since it may say the call failed. Text that is not JSON is a success without a payload, as in TS.
- `ok` and `error` are read from the whole tool text, and the result keeps its first 4 MiB (`char_a_failed_call_stays_failed_when_its_text_is_cut`).
- A session file or a reply with a BOM or a lone surrogate escape is read (the surrogate as U+FFFD); `JSON.parse` of the file refuses a BOM.
- Kept: `latest(0)` gives every entry, as `slice(-0)` does.

Tests: `tests/ts_creator_drift.rs` (12 of 12 TS tests and 3 `char_`); differential: session path, session parsing, executable paths, library import, tool call replies.

## creator_dgx_avatar, creator_dgx_cad

TS: `desktop/creator_dgx_avatar.ts` (blob `7aaf8b867f4b9ba7f04551f5766998a2f40b570a`) and `desktop/creator_dgx_cad.ts` (blob `fbd44165c1656c0389f45f249f6d94239edb472c`). Rust: `src/creator_dgx_avatar.rs`, `src/creator_dgx_cad.rs`, and `src/dgx_client.rs` for the request and error the clients share (TS repeats it in each).

Names are the TS names in snake case. `ClientResult<T>` is `Result<T, ClientError>`. `FetchLike` is `ComfyTransport`, which gained `ComfyBody::Bytes`, `ComfyBody::Form` and the reply's `content-disposition`. `modelRunBody(req, true)` is `model_run_body(req, ExecApproved)`, and only it builds a `CadModelRunBody`. The TS input objects stay JSON values, so each wrong type gets its TS message.

Differences:
- No request to an address that is not `http(s)` without credentials; an avatar job id of `.`, `..` or nothing is refused, from the caller and from the service that accepts a job; a download name that is `.`, `..` or holds a control character becomes `<id>.bin`; replies are bounded (32 MiB for JSON, 512 MiB for a file).
- An avatar job reply that names another job is refused (`char_a_reply_about_another_job_is_refused`).
- A lone surrogate escape in a reply reads as U+FFFD.
- An address holding `@` is not repeated in an error line.

Tests: `tests/ts_creator_dgx_avatar.rs` and `tests/ts_creator_dgx_cad.rs` (11 of 11 TS tests of `creator_dgx_clients.test.ts`, and `char_` tests); differential: health, templates, job, spec, inspect name, model request and result, inspect result.

## creator_dgx_vision

TS: `desktop/creator_dgx_vision.ts`, blob `36ac941b8d19c6de6cdd32c12c87947ffbdd0d67`. Rust: `src/creator_dgx_vision.rs`.

Names are the TS names in snake case. The limits, the image sniffer, the decode budget and the SVG check are `lucid_design`'s (the port of `harness/creator/design/`), so there is one copy; `lucid-media` depends on it. `isRecord` is `Value::is_object`. `VisionHealthCap` keys are the fields of `VisionCapabilities`. `run` takes a `VisionOp` and refuses the two job operations, which `submit` takes as `VisionJobOp`. `png_info` reads the header only; no codec is here.

Differences:
- No request to an address that is not `http(s)` without credentials; the sizes the box reports in a refusal line are stripped and capped.
- An oversized reply is the transport's `FileTooLarge`, or a body over the limit; TS also reads the `content-length` header.
- A job reply that names another job is refused (`char_a_reply_about_another_job_is_refused`).
- A lone surrogate escape reads as U+FFFD.

Tests: `tests/ts_creator_dgx_vision.rs` (20 of 20 TS tests and 1 `char_`); differential: requests, results, health, job views, the ledger, untrusted text, input images, base64.

## creator_probe

TS: `desktop/creator_probe.ts`, blob `99e26e0316b5ae74f412921048a8b10072b56903`. Rust: `src/creator_probe.rs`.

Names are the TS names in snake case. `ProbeDeps` is the trait `ProbeHost`, whose supertrait `ComfyTransport` is the TS `fetchImpl`. An absent `driftSession` or `whistle` is a method answering `None`. `probeDgxHealth`'s provider literal is `DgxService`. `probe_http_service` takes the paths and the attested list; the TS default paths are written at the two callers.

Differences:
- Only a 2xx counts as an answer (a 3xx that reaches the probe attests nothing); no request to an address that is not `http(s)` without credentials; an address holding `@` is not repeated in a line; Drift's 2xx without a result is unreachable, as in `creator_drift`.
- A provider added to the closed set later is skipped with "Nothing probes this provider."

Tests: `tests/ts_creator_probe.rs` (44 of 44 TS tests and 1 `char_`); differential: every provider against scripted replies, `ComfyUI` and `ElevenLabs` attestation, freshness.

## Implementation notes

Written by the implementer; per module, what the Rust does beyond the TS notes above. Not ported items stay in each module section.

### creator_jobs

# creator_jobs impl notes
- Fold parses each line as serde_json Value, checks string op and id, then handles per op; create deserializes job into CreatorJob (typed: unknown kind/state or missing fields skip the record, TS would fold it).
- Insertion order kept with a Vec plus linear find; re-create replaces in place. Stable sort_by_key Reverse(created_at), truncate 200.
- start: admission null or missing keeps cur.admission; an admission that fails to deserialize skips the record. startedAt / endedAt take rec.at via as_i64 (non-integer at becomes None, TS keeps the float).
- artifact: only non-empty strings (TS would also push a truthy non-string).
- Slices are UTF-16 unit counts; a surrogate pair straddling the limit drops the whole char (no lone surrogate).
- start_job omits the admission key when None. Kinds: Rust enum, so the unknown-kind to image branch is unreachable.


### creator_library

# creator_library impl notes
- JS whitespace set (\s and trim) hand-coded: includes U+FEFF and U+1680, U+2000..U+200A, U+2028/2029, U+202F, U+205F, U+3000, U+00A0; excludes U+0085.
- Lowercase via str::to_lowercase (handles final sigma and dotted I like JS).
- Math.round as floor(n + 0.5), then clamp 1..5.
- Fold: ordered Vec like a JS Map: a repeated add replaces in its original slot; remove deletes, so a later add goes to the end.
- update requires a JS-truthy patch; patch deserialized into TrackPatch, failure skips the record. at taken as f64 cast to i64.
- Oversize rollback ignores a remove_file error (TS would throw).
- Fallback title mirrors /\.[^.]+$/: strip from last dot only when at least one char follows it.
- lineage_of treats empty parentId as no parent (JS falsy).
- Slices count UTF-16 units; a straddling surrogate pair is dropped whole.


### creator_preamble

- Straight port: returns the constant only when creator_build and active, else "".


### figma_client

- parse_figma_file_key is regex free: ASCII case insensitive scan for every "figma.com/" occurrence followed by file/, design/ or proto/, then greedy ASCII alnum run of at least 10. Same result as the unanchored /i regex. Input trimmed with Rust trim (Unicode whitespace, near JS trim).
- Bare key check: whole trimmed string ASCII alnum, length at least 10.
- `(x || fallback).trim()`: empty string falls back, whitespace only trims to "" (quirk kept).
- Node type uses Rust to_uppercase (differs from JS only in rare cases like ß, untested). Empty id skipped like JS falsy.
- data URL check: first 11 bytes equal "data:image/" ignoring ASCII case, no trim.
- Board HTML is a byte exact raw string template with literal U+00B7.


### voice_flags

- Option<bool> maps TS undefined to None; non boolean values not representable.
- apply: set present keys, then auto off wins, else conversation on forces auto on, then no auto means no conversation.
- touches_read_aloud checks key presence only (null counts).


### whisper_binaries

- Lookup builds `<platform>-<arch>` and scans WHISPER_BINARIES linearly; exact, case-sensitive; returns a clone.
- `/\.(so|dylib)(\.[0-9]+)*$/` done by hand: strip trailing `.<digits>` groups, then require `.so` or `.dylib`. Empty digit group (`lib.so.`) does not match, as in JS.
- `/^ggml.*\.dll$/` done by hand; JS `.` excludes \n, \r, U+2028, U+2029, so a middle containing those is rejected (mirrors the regex).
- No regex crate.


### whisper_capability

- JS Math.round mirrored as floor(x + 0.5) cast to i64; -0 prints `0` like JS.
- Non-finite RAM becomes 0; only exactly 0 prints `unknown`.
- recommended = last comfortable tier, else first runnable; summary prints `null` if somehow none (unreachable when capable).
- Huge RAM (>= 1e21) exponent formatting not mirrored (i64 cast saturates).


### whistle_assets

- join_path reimplements Node posix path.join: drop empty args, join with "/", normalize (collapse slashes, drop ".", resolve "..", keep ".." above root when relative, drop at root when absolute, keep trailing slash, empty result becomes ".").
- Empty env, resourcesPath or stagedDir skipped (JS falsy). Env and staged dirs returned unnormalized; bundled normalized.
- Hash reason slices 12 UTF-16 units via `jsutil::slice_utf16`, same as TS (astral differential cases pin it); lowercase via Rust to_lowercase on input only.


### whisper_install

- whisper_model scans WHISPER_MODELS (always found).
- plan blocked reasons copied verbatim; cap lookup is the first tier entry matching, missing entry gives `insufficient resources`.
- already_installed is an exact, case-sensitive set membership on the planned file name.


### whisper_runtime

# whisper_runtime impl notes

- Module state lives in `WhisperRuntime { default_port, state: Mutex<RuntimeState> }`. The lock is never held while a dep closure or a `WhisperProc` closure runs, so callbacks may call `whisper_install_state()` / `whisper_status()` mid call.
- The running proc is stored as `Arc<Mutex<WhisperProc>>` (private field type changed from the skeleton's `Option<WhisperProc>`; no public signature touched). Reason: its `failure`/`kill` closures must run outside the runtime lock, and `Box<dyn Fn>` cannot be cloned. `Arc::ptr_eq` mirrors the TS `proc === started` check. `WhisperRuntime` stays `Send + Sync`.
- `stop_whisper` takes the proc out of state BEFORE calling `kill` (TS nulls it after). Only observable if a kill callback reads status; avoids a self deadlock on the proc mutex.
- `failure()` results follow JS truthiness: `Some("")` counts as no failure (status and the health poll loop).
- `default_port_from_env` uses a JS `Number()` port (`whisper_manager::js_number`, pub(crate)): hex/octal/binary prefixes, exponents, surrounding JS whitespace; then requires an integer in 1..=65535, else 9111 (documented deviation from TS which keeps fractions and > 65535).
- `TS setInstall({ ...reason: undefined })` maps to `reason = None`.
- Summary rewrite uses `replacen(.., 1)` (JS String.replace with a string pattern replaces the first match only).
- `should_autostart_whisper` takes `new URL(x).hostname` from the `url` crate (`Url::parse`, `host_str`; a host-less parse such as `localhost:9000` gives an empty hostname, a parse failure counts as unset). Dep reason: WHATWG parsing (IPv4 forms, IPv6 serialization, IDNA) is the spec behavior TS relies on; the hand parser is gone. The 24 fixture cases pass unchanged.
- Invalid UTF-8 after host percent decoding fails the parse.


### whisper_manager

# whisper_manager impl notes

- `resolve_whisper_bin`: exact TS order env, bundled, staged, PATH. `which(exe) ?? which("whisper-server")` kept: only a missing (None) result falls back; `Some("")` stops the chain and resolves to None.
- `download_whisper_model`: `?`-style inner closure models the TS try/catch; every `Err` from fetch/write/read_head/rename runs a best-effort `remove(.part)` and returns its message. HTTP error / missing body returns `download failed (HTTP <status>)` with no cleanup. `content-length` parsed with JS `Number()` (`js_number`, pub(crate), shared with whisper_runtime); 0 or NaN falls back to `approxMB * 1024 * 1024`. Progress is `seen / total` clamped like `Math.min(1, f)` (NaN passes through, negative totals kept).
- `js_number`: JS whitespace trim (Unicode White_Space minus U+0085, plus U+FEFF), empty = 0, `0x/0o/0b` (no sign) accumulated as f64 (exact to 2^53; JS rounds huge literals exactly, flag), `[+-]Infinity`, decimal grammar validated by hand then `str::parse::<f64>` (rejects Rust-only spellings like `inf`/`nan`).
- `spawn_whisper_server`: `std::process::Command`, no shell, stdin/stdout null, stderr piped. Linux prefixes `LD_LIBRARY_PATH` with Node `path.posix.dirname(bin)` (`<dir>:<old>` when the old value is non empty). Windows sets CREATE_NO_WINDOW (Node windowsHide).
- Launch error: `pid 0`, no-op kill, failure `Could not start whisper-server: spawn <bin> ENOENT` (Node message shape; NotFound -> ENOENT, PermissionDenied -> EACCES, other kinds print the io error).
- Exit detection is lazy: `failure()` and `kill()` call `try_wait` under a per-child mutex. On the first exit sighting, failure waits up to 250 ms for the stderr reader thread to reach EOF (so stderr written right before exit is included; Node has the same race but delivers buffered data first). A grandchild holding stderr open only costs that 250 ms once.
- Exit label: Node `signal ?? code ?? "unknown"`; signal names from per OS tables (Linux, else BSD/macOS numbering), unnamed signals print their number.
- `kill()`: SIGTERM via `kill(2)` declared in an `unsafe extern "C"` block (std links libc; no new dep), only while `try_wait` says the child is still running, so the pid cannot be a recycled one. Non unix uses `Child::kill`. Never panics.
- Stderr: raw bytes bounded to 8192 (always more than 2000 UTF-16 units), decoded lossily when failure is read, last 2000 UTF-16 units kept (`slice(-2000)`), a surrogate pair cut in half is dropped whole, then JS `trim()`. Invalid UTF-8 split across reads decodes as U+FFFD per bad byte (Node's streaming decoder may differ on malformed input).


## Kept deviations and open review items

- `looks_like_whisper_model` ignores a NaN floor. Unreachable: catalog sizes are never NaN.
- `js_round` in whisper_capability uses `floor(x + 0.5)`, which differs from `Math.round` only at 0.49999999999999994 and near 2^52. Unreachable for RAM values.
- `creator_jobs`' IO trait still has `append_line` without a result, so a job record lost to a full disk goes unseen.
- `join` and `slice_utf16` live once in `src/jsutil.rs`.
- A `creator_library` ledger row whose `file` is not a plain file name is neither read nor deleted (`char_creator_library_a_ledger_file_that_is_not_a_plain_name_is_neither_read_nor_deleted`).
- `slice_utf16` split-pair boundary (e.g. 11 ASCII chars then an emoji cut at 12 units): TS yields a lone surrogate, Rust drops the half because a `String` cannot hold one. Not fixture-checkable (serde_json rejects the lone surrogate).
