# Porting notes: lucid-base

Rust port of 27 modules from `desktop/` (the pure, Electron-free base of the engine). One `src/<name>.rs` per TypeScript module, same snake_case name. Library only, no async runtime. `mxc_runtime.ts` is out of scope this round (it imports other crates).

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/navigation_policy.ts` | `c7cf4dad3b7c832dc8c56bc948427b0302cdd2eb` | `1e782219ed` |
| `desktop/plugins/ports.ts` | `ebb4e18e398dbd933e259c5c2e952f86c6a36288` | `1e782219ed` |
| `harness/security/gate.ts` (`decideFromFindings`, `scanAndDecide`) | `fdba1f82e37e408dcf32f18a738a5bd4171f7180` | `c7fbd4fe5` |
| `harness/security/scanner_client.ts` (all but the scanner beside it) | `fb9c0d3b5deac26fa1c5ff101ff6700483a078b9` | `c7fbd4fe5` |

## Checks

```
cd native && cargo fmt -p lucid-base --check && cargo clippy -p lucid-base --all-targets -- -D warnings && cargo test -p lucid-base
bun native/crates/lucid-base/diff/gen.ts && bun native/crates/lucid-base/diff/cases_leftover_reaper.ts && git diff --exit-code native/crates/lucid-base/tests/fixtures
```

## Conventions shared by every module

- Names: `camelCase` functions become `snake_case`; string unions become enums with an `as_str()` that returns the wire spelling.
- TS defaults that read the process (`process.env`, `process.platform`, `Date.now`, `os.homedir()`) are explicit parameters, so every function is testable without touching the host. The one exception is `Default for CompactionWatch`, which uses the system clock.
- `unknown` and JSON-shaped inputs are `&serde_json::Value`. Env maps are `&HashMap<String, String>`.
- `node:path` rules that the TS selects by platform string (`path.posix`, `path.win32`) live in the private `jsnode` module (join, normalize, basename, extname, dirname, resolve), plus JS `trim()` and `Number()` helpers. It carries its own unit tests.
- `child` runs the programs the crate starts: a timeout, a byte cap per stream, and the child is killed when it passes either. A read error on a pipe fails the run, whatever was read before it. A timeout too large for the clock starts nothing. `child::run_bounded` (stdout only, the whole process group killed on unix) is what `leftover_reaper` and `lucid-workspace` use; `addon_seam` and `native_dialog` use the crate-private `child::run` under it (stdin, both streams, output kept at a timeout).
- Numbers that the TS contract defines on NaN or infinity stay `f64` (`health_watch`, `parent_watch`).
- Test naming: `ts_<file>_<test name snake_case>` for a ported TS test, `char_<module>_<behavior>` for a characterization test (modules with no TS tests: `atomic_file`, `process_view`, `version`). Differential: `tests/differential/` runs the Rust port on `tests/fixtures/differential.json`, which `diff/gen.ts` writes from the original TS modules.

## Dependencies

- `url` (runtime): `url_policy` needs the WHATWG parser behind `new URL()`. `origin_guard` keeps its own subset.
- `serde_json` (runtime): the TS calls `JSON.parse` on `package.json`, the run ledger, health bodies, connector replies and `Get-Process` output; std has no JSON parser.
- `libc` (runtime, unix): signals and process identity for `leftover_reaper`, `waitid` and `getpgid` for `owned_child`, the process group of `child::run_bounded`.
- `windows-sys` (runtime, Windows): job objects, process and thread handles for `owned_child` and `leftover_reaper`, the process table for `windows_processes`.
- Nothing else: no regex crate (the few patterns are matched by hand), no random crate (the temp-file suffix comes from `RandomState`), no async runtime.

## Modules

### leftover_reaper

Source: `desktop/leftover_reaper.ts` with the rules of ADR-0848 (PR #1138, `48d957b0a`). Used by `lucid-shell` (`Supervisor`, run ledger) and `lucid-app` (startup recovery). What is stopped and what is only reported is in the module's own documentation.

- `tests/ts_leftover_reaper.rs`: the tables of `leftover_reaper.test.ts`, `leftover_listing.test.ts` and `leftover_stop.test.ts`, named after their titles, some of the listing cases in one test. Left out: the test of the `taskkill` arguments, which are not used here. `whisper_reap.test.ts` belongs to `whisper_runtime.ts`, which is not ported: nothing here stops a process by its port. `char_` tests add what the tables do not have; some signal real children of the test process.
- Differential: `diff/cases_leftover_reaper.ts` writes `tests/fixtures/diff_leftover_reaper.json`; the shell's golden cases are `native/fixtures/lucid-shell/engine/reaper.json`. Both come from the TypeScript on this branch. `tests/differential/leftover_reaper.rs` replays them, except their `taskkill` sections; for an engine that is gone it checks the rules of ADR-0848. Once #1138 is here, regenerate both, drop those exceptions, and have ADR-0848 name that a stop of an engine that had exited can be `verified` here (`lucid-shell/PORTING.md`).
- API: `plan_leftovers`, `current_engine_targets`, `strict_descendants`, `held_lanes`, `recorded_alive`, `may_be_same`, `role_of`, `engine_record_from_probe`, `process_list_spec`, `parse_process_list`, `read_process_list` (`checkProcessList` plus the exit status), `list_until`, `stop_processes` over the `ProcessOps` trait, which also carries the clock (`pause`, `now`). `SystemProcesses` is the real one: it reads the table from the system (`processes` on Linux and macOS, `windows_processes`) and starts no program. `process_list_spec`, `parse_process_list` and `read_process_list` are the original query and its parsers; the tests compare the system's list with them. The engine record is `run_ledger::EngineRecord`, a helper's is `ChildRecord`. All calls block, and end by the moment they are given.
- `SystemProcesses` runs a query on a thread of its own, one at a time in the whole process, and answers `TimedOut` when it is not done by its limit. While such a query still runs, every later one answers `TimedOut` at once (`limited`; `lucid-shell`, `a_quit_ends_the_engine_in_time_when_the_process_list_does_not_answer` and `a_restart_does_not_wait_for_a_process_list_that_does_not_answer`; `lucid-app`, `a_start_after_an_unclean_end_works_when_the_process_list_does_not_answer`).
- `ProcRow::argv0` is the first argument as it was given, before it is made printable. An engine is the recorded one when that or the start of the command line is the recorded program (`an_engine_whose_path_is_not_ascii_is_known`).
- `EngineRecord::start_ticks`: on Linux the record of an engine also has its start in clock ticks since boot. Where the record and the listing both have them, they decide in place of the start time (`char_leftover_reaper_a_moved_clock_does_not_hide_the_recorded_engine`). `run_ledger` neither reads nor writes them; the ledger of `lucid-shell` does.

The list on Linux and macOS (`processes`) has the rows of `ps -e -o pid=,ppid=,lstart=,args=` with `LC_ALL=C TZ=UTC0`:

- Linux reads `/proc/<pid>/stat` and `cmdline`; the start is `btime` of `/proc/stat` plus the ticks, in whole seconds. Arguments read as `procps-ng` prints them: a line break is a blank, other bytes outside printable ASCII are `?`, an empty command line is `[name]`. A command line is cut at 128 KiB.
- macOS reads the `kinfo_proc` table (`sysctl` `KERN_PROC`), which holds every user's processes, and `KERN_PROCARGS2` for the arguments, written as `strvis` in the C locale writes them. `proc_pidinfo` would give no start time for another user's process.
- On macOS `ps` runs as root (it is setuid) and shows the arguments of other users' processes. Without that the system does not give them, and the command reads `(name)`.
- A process that ends while it is read is left out.
- Asked about one process that runs and that this user may not see, the answer is `PermissionDenied`, not an empty list (`a_process_that_may_not_be_seen_is_not_gone`).
- Linux: when `/proc/self` does not name this process, `/proc` belongs to another pid namespace and the query fails (`the_proc_of_another_pid_namespace_is_not_read`).
- macOS: `(name)` stands only for arguments that the system refuses. Any other failure is asked again for a moment and is then an error (`only_a_refusal_hides_the_arguments_of_a_mac_process`, which runs on Linux too).

`processes::pid_alive` is the one "does this pid exist" of the workspace: `kill(pid, 0)` on unix, `OpenProcess` on Windows. Only "no such process" says no. `processes::has_ended` is the one "has it ended": gone, or ended and not yet waited for by its parent (Linux from `/proc/<pid>/stat`, macOS from `KERN_PROC_PID`).

Each with its test:

- Also reported: descendants of a live engine whose start time is unknown.
- A stop target counts as stopped only when two listings in a row do not show it.
- SIGKILL goes only to a target that got SIGTERM (`char_leftover_reaper_a_target_that_got_no_sigterm_gets_no_sigkill`).
- On Windows the job of a running engine has a veto: a target that the job does not hold is reported, not ended. Without an answer of the job, and on Linux and macOS, the parent pids decide (`lucid-shell`, `on_windows_only_what_the_job_holds_is_ended`).
- Held lanes (`lucid-holder`, known by its program file, and what runs under it) are left out of every list.
- An engine that a start could not stop stays on record and is ended at a later start, on the same proof: pid, program and start time (`lucid-app`, `recovery_ends_every_recorded_engine_and_names_the_helpers_it_leaves`).
- When the run that held the ledger dies during ours, its engine is ended then, on the same proof (`lucid-app`, `a_run_that_dies_after_our_start_is_recovered_from`).

Also different: a signal goes through the process itself, checked at that moment: start in clock ticks through a pidfd (Linux), start time (macOS), creation time through the handle that ends it (Windows, with `TerminateProcess` in place of `taskkill`). A lone surrogate in the win32 JSON becomes U+FFFD. `SystemProcesses` never signals pid 0-4, its own pid or anything that is not one positive `pid_t`, and calls the system itself. On Linux the rows also carry the start in clock ticks from `/proc/<pid>/stat`, and processes that have ended are left out, also when their parent has not collected them yet.

Kept in `parse_process_list`: a `ps` line whose command holds a line terminator is not understood; dates roll over as in `Date` (`Feb 31` is Mar 2, `25:61:61` is the next day); a year `00`..`99` means 19xx. `Debug` of `ProcRow` redacts the command line.

### owned_child

No TypeScript original. `OwnedChild` starts the engine in a process group (Linux, macOS) or a job object (Windows) of its own and says which processes of a listing are in it. On unix the child is not reaped before the value is dropped, so the group's id stays its own. `windows-sys` (Windows only) is there for this and for ending a process through its handle.

Tests with real processes: `tests` on unix, `windows_tests` on Windows (an engine started suspended runs and its exit code arrives; a helper whose parent has ended stays in the job; a process with another creation time is left alone and the right one is ended; a process leaves a `KillJob` only where `Breakaway` allows it). `lucid-app`'s `boot::tests` run real processes on both, on Windows through `windows_processes`.

### url_policy

Sources: `externalHttpUrl` and `pluginSelfNavigation` in `desktop/navigation_policy.ts`, `pluginOrigin` and the plugin port range in `desktop/plugins/ports.ts`. Shared by `lucid-shell` and `lucid-webview`. Tested against both crates' golden fixtures (`native/fixtures/webview/`, `native/fixtures/lucid-shell/os/`).

### atomic_file

Source: `desktop/atomic_file.ts` @ `a26cb31c9724b96e3eb542b30dc151e1d3ca8c41`

**Test mapping**

| TS test name | Rust test name |
|---|---|
| (none) | char_atomic_file_retryable_is_eperm_ebusy_eacces_in_order |
| (none) | char_atomic_file_err_code_names_raw_os_errors |
| (none) | char_atomic_file_err_code_is_none_for_an_error_without_an_os_code |
| (none) | char_atomic_file_err_code_reads_a_real_fs_failure |
| (none) | char_atomic_file_with_retry_returns_the_first_success_without_retrying |
| (none) | char_atomic_file_with_retry_retries_retryable_codes_then_succeeds |
| (none) | char_atomic_file_with_retry_gives_up_after_ten_attempts_with_the_last_error |
| (none) | char_atomic_file_with_retry_rethrows_a_non_retryable_error_at_once |
| (none) | char_atomic_file_with_retry_rethrows_an_error_without_a_code_at_once |
| (none) | char_atomic_file_write_atomic_creates_the_file_with_the_bytes |
| (none) | char_atomic_file_write_atomic_replaces_existing_content_wholesale |
| (none) | char_atomic_file_write_atomic_writes_empty_and_utf8_data_byte_exact |
| (none) | char_atomic_file_write_atomic_stat_matches_the_final_file |
| (none) | char_atomic_file_write_atomic_result_is_user_only_0600 |
| (none) | char_atomic_file_write_atomic_renames_a_pid_tagged_temp_sibling |
| (none) | char_atomic_file_write_atomic_temp_names_differ_between_writes |
| (none) | char_atomic_file_write_atomic_failed_rename_leaves_old_bytes_and_no_temp |
| (none) | char_atomic_file_write_atomic_retries_a_busy_rename |
| (none) | char_atomic_file_write_atomic_exhausted_retries_clean_up_the_temp |
| (none) | char_atomic_file_write_atomic_missing_parent_fails_without_calling_rename |

Differential (unix only, run in a temp dir): RETRYABLE 1, withRetry 11 (scripted errno sequences, compares call count and final code), writeAtomic 13 (text, empty, unicode, raw bytes, 4097 bytes, overwrite, CRLF, injected rename failures retryable / non-retryable / code-less / exhausted, missing parent dir; compares ok, code, size, rename calls, final bytes, mode, leftover files).

- `data: string | Uint8Array` becomes `&[u8]` (callers pass `s.as_bytes()`; node writes strings as UTF-8, same bytes). The default `rename = renameSync` becomes two fns: `write_atomic` and `write_atomic_with`.
- `errCode(e: unknown)` reads `.code` off any thrown value; the Rust `err_code(&io::Error)` maps raw OS error numbers to node's errno names (the libuv mapping on Windows). Errors with no OS code give None, like a plain `new Error()` in TS.
- `withRetry` blocks the thread with a 15 ms sleep (Bun.sleepSync) up to 9 times, about 135 ms worst case; kept as is.
- The temp name is appended to the full target path (`<path>.<pid>.<8hex>.tmp`), so a target name near NAME_MAX can fail with ENAMETOOLONG on the temp file even though the target name itself is valid.
- Kept: the returned stat is the temp file's fstat before rename (rename keeps mtime and size).
- The 0600 chmod is best-effort (errors ignored).

**Behavior notes**

- `data` is `&[u8]` (the TS accepts `string | Uint8Array`; Rust callers encode first).
- `Bun.sleepSync(15)` is `thread::sleep`. The temp suffix is 8 random hex digits from `RandomState` (the TS: `randomUUID().slice(0, 8)`), no extra dependency.
- `err_code` maps `raw_os_error()` to the libuv names (unix: EPERM, ENOENT, EACCES, EBUSY, EEXIST, EXDEV; Windows: the libuv translation). Errors without an OS code have no code, so they are never retried.
- Kept: retry only on EPERM, EBUSY, EACCES, at most 10 calls, then the last error; the temp file is removed on any failure and the original error is returned.
- Not ported: the `string` form of `data`, and node's `fchmodSync` try/catch on Windows (the mode is set best effort on unix, ignored elsewhere).

**Not differentially checked**

- errCode: its TS input is any thrown JS value (`e?.code`); the Rust input is an io::Error built from an OS error number. The two have no shared input shape. Its outputs are still compared indirectly: every withRetry and writeAtomic case records `errCode` of the final error.
- Mode and the retry cases run on unix only (the fixture is generated on POSIX; Windows permission bits and errno numbers differ).

### build_capabilities

Source: `desktop/build_capabilities.ts` @ `1d43cca56a6cf128e5116c8e2a4ef3c7e3c48e8f`

**Test mapping**

| TS test name | Rust test name |
|---|---|
| the set is closed and exactly the ten names of the review on #851 | ts_build_capabilities_the_set_is_closed_and_exactly_the_ten_names_of_the_review_on_851 |
| normalize keeps known names once, in canonical order, and drops everything else | ts_build_capabilities_normalize_keeps_known_names_once_in_canonical_order_and_drops_everything_else |
| the comma list (env form) parses the same way | ts_build_capabilities_the_comma_list_env_form_parses_the_same_way |
| absent key, unreadable file, malformed JSON, non-object and non-array mean none | ts_build_capabilities_absent_key_unreadable_file_malformed_json_non_object_and_non_array_mean_none |
| a stamped array yields its known names; unknown names are dropped, duplicates collapse | ts_build_capabilities_a_stamped_array_yields_its_known_names_unknown_names_are_dropped_duplicates_collapse |
| a packaged build ignores LUCID_BUILD_CAPABILITIES entirely | ts_build_capabilities_a_packaged_build_ignores_lucid_build_capabilities_entirely |
| a dev run honors LUCID_BUILD_CAPABILITIES and ignores the package key | ts_build_capabilities_a_dev_run_honors_lucid_build_capabilities_and_ignores_the_package_key |
| the stamped package.json is read out of app.asar, else app/package.json; anything else is null | ts_build_capabilities_the_stamped_package_json_is_read_out_of_app_asar_else_app_package_json_anything_else_is_null |
| a packaged engine handed a wider list than its stamp (LUCID_MAIN_TOKEN and LUCID_BUILD_CAPABILITIES set by hand) gets the stamp, never more | ts_build_capabilities_a_packaged_engine_handed_a_wider_list_than_its_stamp_lucid_main_token_and_lucid_build_capabilities_set_by_hand_gets_the_stamp_never_more |
| packaged: main's handoff and the engine's own read of the same stamp agree; a narrower handoff narrows | ts_build_capabilities_packaged_main_s_handoff_and_the_engine_s_own_read_of_the_same_stamp_agree_a_narrower_handoff_narrows |
| a dev engine reads the variable (main's handoff, or a standalone run's own) | ts_build_capabilities_a_dev_engine_reads_the_variable_main_s_handoff_or_a_standalone_run_s_own |
| the handoff carries only canonical known names | ts_build_capabilities_the_handoff_carries_only_canonical_known_names |
| none until fixed; the first fix wins and cannot be widened later | ts_build_capabilities_none_until_fixed_the_first_fix_wins_and_cannot_be_widened_later |
| empty by default, the resolved list when given | ts_build_capabilities_empty_by_default_the_resolved_list_when_given |
| neither the standard build nor the Creator overlay names a capability | ts_build_capabilities_neither_the_standard_build_nor_the_creator_overlay_names_a_capability |

**Behavior notes**

- `normalizeBuildCapabilities(raw: unknown)` takes `&serde_json::Value` (Main decision); `undefined` folds into `Value::Null`. `isBuildCapability(1)` and `parseBuildCapabilitiesList(["github"])` assertions: a non-string cannot reach a `&str`/`Option<&str>` parameter, so the type system enforces them (the `1` case is checked as the string "1").
- `Object.isFrozen(buildCapabilities())` does not port: the returned `&'static [BuildCapability]` is immutable by type.
- The process list is a `OnceLock`; only one test in tests/ts_build_capabilities.rs touches it (tests in a binary share one process).
- "packaging stamps nothing by default" reads desktop/package.json (serde_json) and greps desktop/build/electron-builder.creator.cjs for the key, from the repo checkout (crate must stay inside the repo for this test).
- A negative read start (from a negative `offset` string) is `None` here (fixture case "offset-negative").
- `Number(offset)` treats "" as 0 (fixture "offset-empty" reads package.json). 0x/0o/0b offsets: not required in Rust.
- TextDecoder strips a leading UTF-8 BOM and replaces invalid bytes with U+FFFD; Rust must do the same (fixture "bom-and-invalid-utf8", loose BOM file).
- A loose `app/package.json` that reads as empty bytes returns Some("") (truthy Uint8Array), not None.

- Inputs typed `unknown` in TS are `&serde_json::Value`; `Env` is `Option<&HashMap<String, String>>`.
- The per-process list is a `OnceLock` (TS: a module `let`). First call wins; unset reads as none (fail closed). `Object.freeze` has no analogue: the returned slice is immutable by type.
- `package_json_from_asar` reads the Electron asar layout exactly; text is decoded like `TextDecoder` (lossy UTF-8, one leading BOM stripped).
- Divergences: a negative asar `start` is `None` here; `serde_json` stops at nesting depth 128 where `JSON.parse` does not; JS `Number()` accepts `0x`/`0o`/`0b` prefixes, the port does not.

**Not differentially checked**

- fixBuildCapabilities, buildCapabilities, hasBuildCapability: one process-wide list, first call wins. A fixture run would fix the generator's own list once; covered by ts_build_capabilities_none_until_fixed_the_first_fix_wins_and_cannot_be_widened_later.

### crash_dumps

Source: `desktop/crash_dumps.ts` @ `463852c8d9b5daff00e2b5e68701fecef5789fce`

**Test mapping**

| TS test | Rust test |
| --- | --- |
| crash_dumps.test.ts: the cap is small and positive | ts_crash_dumps_the_cap_is_small_and_positive |
| crash_dumps.test.ts: at or under the cap nothing is deleted | ts_crash_dumps_at_or_under_the_cap_nothing_is_deleted |
| crash_dumps.test.ts: over the default cap the oldest dumps go and the newest CRASH_DUMP_KEEP stay | ts_crash_dumps_over_the_default_cap_the_oldest_dumps_go_and_the_newest_crash_dump_keep_stay |
| crash_dumps.test.ts: an explicit keep is honored | ts_crash_dumps_an_explicit_keep_is_honored |
| crash_dumps.test.ts: only minidumps count toward the cap and only minidumps are ever deleted | ts_crash_dumps_only_minidumps_count_toward_the_cap_and_only_minidumps_are_ever_deleted |
| crash_dumps.test.ts: dumps older than the maximum age go even under the cap | ts_crash_dumps_dumps_older_than_the_maximum_age_go_even_under_the_cap |
| crash_dumps.test.ts: a renderer or GPU crash loop never evicts the newest main-process dump | ts_crash_dumps_a_renderer_or_gpu_crash_loop_never_evicts_the_newest_main_process_dump |
| crash_dumps.test.ts: deletes the oldest dumps beyond the cap, including crashpad's nested report folders | ts_crash_dumps_deletes_the_oldest_dumps_beyond_the_cap_including_crashpads_nested_report_folders |
| crash_dumps.test.ts: uses CRASH_DUMP_KEEP by default | ts_crash_dumps_uses_crash_dump_keep_by_default |
| crash_dumps.test.ts: keeps the newest main-process dump: crashpad ptype=browser and WER dumps of a recorded main pid | ts_crash_dumps_keeps_the_newest_main_process_dump_crashpad_ptype_browser_and_wer_dumps_of_a_recorded_main_pid |
| crash_dumps.test.ts: detects a crashpad main-process dump but not a renderer one | ts_crash_dumps_detects_a_crashpad_main_process_dump_but_not_a_renderer_one |
| crash_dumps.test.ts: a missing folder prunes nothing and does not throw | ts_crash_dumps_a_missing_folder_prunes_nothing_and_does_not_throw |
| crash_dumps.test.ts: a per-app LocalDumps key under HKLM, named for the executable | ts_crash_dumps_a_per_app_local_dumps_key_under_hklm_named_for_the_executable |
| crash_dumps.test.ts: minidumps, capped, written under the data root | ts_crash_dumps_minidumps_capped_written_under_the_data_root |
| crash_dumps.test.ts: the dump folder follows the data root it is given | ts_crash_dumps_the_dump_folder_follows_the_data_root_it_is_given |
| crash_dumps.test.ts: refuses anything but a bare executable name, so the key cannot escape LocalDumps | ts_crash_dumps_refuses_anything_but_a_bare_executable_name_so_the_key_cannot_escape_local_dumps |
| crash_dumps_installer.test.ts: DumpFolder matches werLocalDumps() | ts_crash_dumps_installer_dump_folder_matches_wer_local_dumps |
| crash_dumps_installer.test.ts: DumpCount matches werLocalDumps() | ts_crash_dumps_installer_dump_count_matches_wer_local_dumps |
| crash_dumps_installer.test.ts: DumpType matches werLocalDumps() | ts_crash_dumps_installer_dump_type_matches_wer_local_dumps |
| crash_dumps_installer.test.ts: the key path matches werLocalDumps() | ts_crash_dumps_installer_the_key_path_matches_wer_local_dumps |
| crash_dumps_installer.test.ts: only per-machine installs write HKLM | ts_crash_dumps_installer_only_per_machine_installs_write_hklm |
| crash_dumps_installer.test.ts: the dump folder name follows Electron's userData name per flavor | ts_crash_dumps_installer_the_dump_folder_name_follows_electrons_user_data_name_per_flavor |
| crash_dumps_installer.test.ts: the Creator branch keys on the Creator product name main passes to app.setName | ts_crash_dumps_installer_the_creator_branch_keys_on_the_creator_product_name_main_passes_to_app_set_name |
| crash_dumps_installer.test.ts: HKLM writes and the uninstall delete use the 64-bit registry view WER reads | ts_crash_dumps_installer_hklm_writes_and_the_uninstall_delete_use_the_64_bit_registry_view_wer_reads |
| crash_dumps_installer.test.ts: a real uninstall (not an update) removes the dump folders and their -<port> siblings | ts_crash_dumps_installer_a_real_uninstall_not_an_update_removes_the_dump_folders_and_their_port_siblings |
| crash_dumps_installer.test.ts: the installer never writes a Roaming dump folder | ts_crash_dumps_installer_the_installer_never_writes_a_roaming_dump_folder |
| crash_dumps_installer.test.ts: Windows uses LOCALAPPDATA with the userData folder name, per port | ts_crash_dumps_installer_windows_uses_localappdata_with_the_user_data_folder_name_per_port |
| crash_dumps_installer.test.ts: Windows without LOCALAPPDATA gets no folder rather than a roaming one | ts_crash_dumps_installer_windows_without_localappdata_gets_no_folder_rather_than_a_roaming_one |
| crash_dumps_installer.test.ts: macOS and Linux keep <userData>/crash-dumps | ts_crash_dumps_installer_mac_os_and_linux_keep_user_data_crash_dumps |
| crash_dumps_installer.test.ts: shows the folder main started the reporter with | ts_crash_dumps_installer_shows_the_folder_main_started_the_reporter_with |
| crash_dumps_installer.test.ts: hides the note when main did not start it (unset, empty, relative) | ts_crash_dumps_installer_hides_the_note_when_main_did_not_start_it_unset_empty_relative |
| crash_dumps_installer.test.ts: the dump folder sits under the real LOCALAPPDATA, never APPDATA | ts_crash_dumps_installer_the_dump_folder_sits_under_the_real_localappdata_never_appdata |
| crash_dumps_installer.test.ts: prune keeps a WER dump of a recorded main pid on NTFS | ts_crash_dumps_installer_prune_keeps_a_wer_dump_of_a_recorded_main_pid_on_ntfs |

**Behavior notes**

- Both TS files map into tests/ts_crash_dumps.rs. The installer test loop over werLocalDumps() values became three named tests (DumpFolder, DumpCount, DumpType).
- The two `describe.skipIf(process.platform !== "win32")` tests are `#[cfg_attr(not(windows), ignore)]`, so they compile everywhere and run on Windows only.
- The installer tests read desktop/build/installer.nsh (CARGO_MANIFEST_DIR/../../desktop) and pin it to the Rust wer_local_dumps(); the TS regexes are reproduced with a small literal + `\s+` + `[\s\S]*?` matcher in the test file (no regex dependency). The Creator test reads lucid_base::build_flavor::CREATOR_FLAVOR.product_name.
- RegValue's TS `type` + `data` (number | string) became one enum RegData { Dword(u32), ExpandSz(String) } with type_name().
- Times are f64 epoch ms (node mtimeMs is fractional). PruneOptions fields are Option; `now` None means the current clock.
- plan_dump_prune keeps by element identity like the TS Set of objects: duplicate paths are distinct entries (diff case "same.dmp" x3).
- Only the newest 20 dumps are scanned for a main-process marker (SCAN_FILES); an older main dump is not protected (diff case with 25 GPU dumps).
- next_main_pids: JS `\s+` split and ASCII `^\d+$`; Arabic-Indic digits are dropped (diff case). U+FEFF is JS whitespace but not Rust White_Space: not exercised, note for the impl.
- isMainProcessDump needles are length-prefixed ("ptype", "browser" with a u32 LE length); the test's trailing NUL is not part of the needle.
- wer_local_dumps rejects names containing "..", any of `\/:"*?<>|`, or not ending in .exe (case-insensitive).

- Times are `f64` epoch milliseconds (node `mtimeMs` is fractional). `PruneOptions` fields are optional with the TS defaults; `now` defaults to the system clock.
- `RegValue.type` rides on the `RegData` variant (`type_name()` returns the REG name).
- Kept: a dump can hold secrets, so everything older than the age limit goes whatever the count; the newest fresh main-process dump is never evicted by the count; only the newest 20 are scanned for main.
- Divergences: directory entries are listed sorted by name (node's recursive `readdir` order is OS defined); symlinked directories are not followed; modification times of equal value keep listing order.

**Not differentially checked**

- plan_dump_prune / prune_crash_dumps with `now` absent: reads the wall clock. Every fixture case passes an explicit `now` (prune cases set mtimes relative to a fixed NOW); the default path is covered by ts_crash_dumps_uses_crash_dump_keep_by_default.
- isMainProcessDump on an unreadable (permission-denied) file: depends on the running user; covered by "missing file" case instead.
Covered: constants, crashDumpDirFor (21), reportedCrashDumpDir (12), planDumpPrune (14), nextMainPids (10), werLocalDumps (18), isMainProcessDump (14, temp dir), pruneCrashDumps (13, temp dir, relative sorted output).

### exe_path

Source: `desktop/exe_path.ts` @ `d9f31aee3b48582fb6cec6ead55af5c4e769c199`

**Test mapping**

| TS test | Rust test |
| --- | --- |
| exe_path.test.ts: a copy in the working folder or a relative PATH entry is never chosen; an absolute PATH entry is | ts_exe_path_a_copy_in_the_working_folder_or_a_relative_path_entry_is_never_chosen_an_absolute_path_entry_is |
| exe_path.test.ts: the lookup's platform decides the rules: win32 joins with \\ and honors PATHEXT, posix skips relative entries | ts_exe_path_the_lookups_platform_decides_the_rules_win32_joins_with_backslash_and_honors_pathext_posix_skips_relative_entries |
| exe_path.test.ts: win32: a drive-less rooted (\\tools) or drive-relative (C:tools) entry is the working folder's drive, so skipped | ts_exe_path_win32_a_drive_less_rooted_tools_or_drive_relative_c_tools_entry_is_the_working_folders_drive_so_skipped |
| exe_path.test.ts: a name that already has a PATHEXT extension is matched as given; a name with a folder is never a PATH lookup | ts_exe_path_a_name_that_already_has_a_pathext_extension_is_matched_as_given_a_name_with_a_folder_is_never_a_path_lookup |
| exe_path.test.ts: by their System32 path; a relative or missing SystemRoot falls back to C:\\Windows | ts_exe_path_by_their_system32_path_a_relative_or_missing_system_root_falls_back_to_c_windows |
| exe_path.test.ts: the command interpreter: an absolute ComSpec naming cmd.exe, else System32, else nothing | ts_exe_path_the_command_interpreter_an_absolute_com_spec_naming_cmd_exe_else_system32_else_nothing |
| exe_path.test.ts: on this Windows host each one exists where we name it | ts_exe_path_on_this_windows_host_each_one_exists_where_we_name_it |
| exe_path.test.ts: nothing on PATH is an error naming the program, never the bare name back | ts_exe_path_nothing_on_path_is_an_error_naming_the_program_never_the_bare_name_back |
| exe_path.test.ts: an argv[0] already absolute is kept; a bare one is resolved | ts_exe_path_an_argv0_already_absolute_is_kept_a_bare_one_is_resolved |

**Behavior notes**

- Env params are &HashMap<String, String> (Main's decision); TS defaults (process.env, process.platform, isExecutable) are explicit params. env_value over a HashMap with two keys differing only in case is unspecified (TS: first in insertion order); no test relies on it.
- The first test changes the process cwd (TS process.chdir) for the duration of the lookups; only this test in its binary touches cwd.
- "on this Windows host each one exists where we name it" is `#[cfg_attr(not(windows), ignore)]`.
- require_program/absolute_program/system_tool return Result<String, ProgramNotFound>; Display carries the exact TS Error message.
- PATHEXT entries are trimmed, lowercased and must start with "."; "cmd" without a dot is dropped (diff case). Empty PATHEXT falls back to .COM;.EXE;.BAT;.CMD like JS `||`.
- Duplicate PATH entries are probed twice (no dedup), kept.
- system_shell(Some(""), ..) behaves like None (JS falsy).

- TS defaults (`process.env`, `process.platform`, `isExecutable`) are explicit parameters; `is_exec` closures receive `(path, platform)`.
- `node:path` `posix`/`win32` join, basename and extname are re-implemented in the private `jsnode` module because the platform string, not the host, selects the rules.
- Kept: bare names, names with a folder, and relative PATH entries are refused; a failed lookup is an error that never returns the bare name.
- Quirk: with a `HashMap`, two env keys differing only in case pick an unspecified one (TS: the first inserted).

**Not differentially checked**

- isExecutable cases pin POSIX mode bits; the Rust side skips them on non-unix hosts.
Covered: isFullyQualified (20), envValue (10), pathEnvFrom (10), findOnPath (21, probe order recorded), systemShell (11), system32Exe (10), powershellExe (10), programPath/requireProgram/absoluteProgram/systemTool (15 each, probe order recorded), isExecutable (16, temp dir).

### git_url

Source: `desktop/git_url.ts` @ `2ab22a203202fccaa61d5eb5d76a44fb316a520c` (the head of ADR-0846, `a2fed4c396`)

ADR-0846: `web_host` and `token_host` (the host an address names, and the https host a token may go to), `git_saved_host_env_name`, `git_label_host_env_name` and `host_from_label`; `parse_git_remote` refuses a backslash, white space, a control character, a trailing dot on the host, `?` or `#` before the path, and an http(s) address whose host the URL parser reads differently. Their tests are in `lucid-workspace/tests/ts_clone_token.rs`.

**Test mapping**

| TS test name | Rust test name |
|---|---|
| https remotes parse, with .git and query junk stripped | ts_git_url_https_remotes_parse_with_git_and_query_junk_stripped |
| both ssh spellings parse as ssh, port and user discarded | ts_git_url_both_ssh_spellings_parse_as_ssh_port_and_user_discarded |
| self-hosted hosts are recognized by name; anything else is `other`, never guessed | ts_git_url_self_hosted_hosts_are_recognized_by_name_anything_else_is_other_never_guessed |
| a local path is NEVER a remote - the scp-like form demands a dotted host | ts_git_url_a_local_path_is_never_a_remote_the_scp_like_form_demands_a_dotted_host |
| embedded credentials are DISCARDED, never carried into the parsed remote | ts_git_url_embedded_credentials_are_discarded_never_carried_into_the_parsed_remote |
| host -> vault ref -> env name round-trips, and the ref is filename-safe for the vault | ts_git_url_host_vault_ref_env_name_round_trips_and_the_ref_is_filename_safe_for_the_vault |
| the LEGACY host-agnostic ref is never read as a host-scoped one | ts_git_url_the_legacy_host_agnostic_ref_is_never_read_as_a_host_scoped_one |
| the auth hint names the credential the remote actually takes - keys for ssh, a PAT per provider | ts_git_url_the_auth_hint_names_the_credential_the_remote_actually_takes_keys_for_ssh_a_pat_per_provider |

Differential: parseGitRemote 51, gitHostSlug 16, gitCredRef 16, gitTokenEnvName 16, gitEnvNameFromRef 13, providerLabel 5 (every GitProvider value; the closed set has only 5), gitAuthHint 10, constants 1.

- The TS test imports `isValidRef` from desktop/cred_vault.ts (outside this crate); the Rust test carries its regex `^[A-Za-z0-9_-]{1,120}$` as a local helper.
- JSON.stringify secret check ported as a `{:?}` check on the parsed remote.
- Fixtures pin URL parsing, host classification, slugs and env names, corner cases included.
- JS regex details the port must keep: `.` does not match `\n`/`\r`/U+2028/U+2029 (interior newline -> null); host charset ASCII only (IDN hosts -> null).
- Not in the fixture: input with U+FEFF (JS trim strips it, Rust str::trim does not); a TS `null`/`undefined` argument (`String(raw ?? "")`) has no Rust equivalent with `&str`.

**Behavior notes**

- The three regexes are matched by hand (std only) with JS semantics: `.` excludes `\n`, `\r`, U+2028, U+2029; `\d` is ASCII; the scheme words are case-insensitive; host charsets are ASCII.
- Fixtures pin URL parsing and host slug corner cases.

**Not differentially checked**

- All exports are checked. providerLabel has 5 cases because GitProvider is a closed set of 5 values (all covered).
- Inputs with U+FEFF are left out: JS `trim()` strips the BOM, Rust `str::trim()` does not (port.md: exotic whitespace goes in the notes, not in a shim).

### health_watch

Source: `desktop/health_watch.ts` @ `c6018198752799eb723f5ad0c2c34c111eb98664`

**Test mapping**

| TS test name | Rust test name |
| --- | --- |
| only this session's unfinished context rewrites explain silence, never a dead child | ts_health_watch_only_this_session_s_unfinished_context_rewrites_explain_silence_never_a_dead_child |
| a compaction that never ends holds the watchdog off only up to the ceiling, timed from its first start | ts_health_watch_a_compaction_that_never_ends_holds_the_watchdog_off_only_up_to_the_ceiling_timed_from_its_first_start |
| a recovery with a live session resumes, and SAYS so in the words the user reads | ts_health_watch_a_recovery_with_a_live_session_resumes_and_says_so_in_the_words_the_user_reads |
| a USER Stop is never resumed | ts_health_watch_a_user_stop_is_never_resumed |
| a session that failed to reload is never resumed (no talking to a phantom session) | ts_health_watch_a_session_that_failed_to_reload_is_never_resumed_no_talking_to_a_phantom_session |
| the budget is spendable exactly RESUME_MAX_PER_RUN times, then it stops for good | ts_health_watch_the_budget_is_spendable_exactly_resume_max_per_run_times_then_it_stops_for_good |
| a garbage counter or budget cannot authorize an extra restart | ts_health_watch_a_garbage_counter_or_budget_cannot_authorize_an_extra_restart |
| every refusal still explains itself in one plain non-empty sentence | ts_health_watch_every_refusal_still_explains_itself_in_one_plain_non_empty_sentence |
| nothing is authorized until the watchdog sets it | ts_health_watch_nothing_is_authorized_until_the_watchdog_sets_it |
| THE INVARIANT: taken exactly once, so a second failure cannot reuse one authorization | ts_health_watch_the_invariant_taken_exactly_once_so_a_second_failure_cannot_reuse_one_authorization |
| a user Stop clears it: stopping means stop, never restart automatically | ts_health_watch_a_user_stop_clears_it_stopping_means_stop_never_restart_automatically |
| a fresh run cannot inherit the previous run's authorization | ts_health_watch_a_fresh_run_cannot_inherit_the_previous_run_s_authorization |
| it is harness-authored operator origin, like the probe note | ts_health_watch_it_is_harness_authored_operator_origin_like_the_probe_note |
| THE POINT: it forbids starting over and demands re-verifying a half-written file | ts_health_watch_the_point_it_forbids_starting_over_and_demands_re_verifying_a_half_written_file |
| it carries the original request, the last output, and what was open | ts_health_watch_it_carries_the_original_request_the_last_output_and_what_was_open |
| it stays SHORT: session/load already restored the conversation | ts_health_watch_it_stays_short_session_load_already_restored_the_conversation |
| missing pieces are omitted rather than rendered as empty quotes | ts_health_watch_missing_pieces_are_omitted_rather_than_rendered_as_empty_quotes |
| blank pending labels are dropped, and an unusable clock does not print NaN | ts_health_watch_blank_pending_labels_are_dropped_and_an_unusable_clock_does_not_print_nan |
| not busy is `ok` whatever the silence | ts_health_watch_not_busy_is_ok_whatever_the_silence |
| dead while NOT busy is still `recover`: a dead child cannot take the next prompt either | ts_health_watch_dead_while_not_busy_is_still_recover_a_dead_child_cannot_take_the_next_prompt_either |
| dead OUTRANKS openCalls, which nothing else does | ts_health_watch_dead_outranks_opencalls_which_nothing_else_does |
| dead still respects the recover budget, so a wedged child is not a respawn loop | ts_health_watch_dead_still_respects_the_recover_budget_so_a_wedged_child_is_not_a_respawn_loop |
| busy and silent 10s is `ok` | ts_health_watch_busy_and_silent_10s_is_ok |
| silent 91s is `quiet`, no action | ts_health_watch_silent_91s_is_quiet_no_action |
| silent 181s with no open call is `probe` | ts_health_watch_silent_181s_with_no_open_call_is_probe |
| silent 181s with one open call is `quiet`, and the reason names the open call | ts_health_watch_silent_181s_with_one_open_call_is_quiet_and_the_reason_names_the_open_call |
| silent 421s with no open call is `recover` | ts_health_watch_silent_421s_with_no_open_call_is_recover |
| every reason is a non-empty sentence | ts_health_watch_every_reason_is_a_non_empty_sentence |
| busy, silent 500s, openCalls 1 is `quiet` and NOT `recover` | ts_health_watch_busy_silent_500s_opencalls_1_is_quiet_and_not_recover |
| no silence at all escalates past `quiet` while a call is open: 3 minutes or 10 hours | ts_health_watch_no_silence_at_all_escalates_past_quiet_while_a_call_is_open_3_minutes_or_10_hours |
| an UNREADABLE open-call count is treated as an open call, not as zero | ts_health_watch_an_unreadable_open_call_count_is_treated_as_an_open_call_not_as_zero |
| exactly quietMs is `quiet`, one ms under is `ok` | ts_health_watch_exactly_quietms_is_quiet_one_ms_under_is_ok |
| exactly probeMs is `probe`, one ms under is `quiet` | ts_health_watch_exactly_probems_is_probe_one_ms_under_is_quiet |
| exactly recoverMs is `recover`, one ms under is `probe` | ts_health_watch_exactly_recoverms_is_recover_one_ms_under_is_probe |
| probes at maxProbes never probes again, and escalation still happens at recoverMs | ts_health_watch_probes_at_maxprobes_never_probes_again_and_escalation_still_happens_at_recoverms |
| recovers at maxRecovers pins at `quiet` and says the harness stopped retrying | ts_health_watch_recovers_at_maxrecovers_pins_at_quiet_and_says_the_harness_stopped_retrying |
| a budget the caller left unusable is spent, not infinite | ts_health_watch_a_budget_the_caller_left_unusable_is_spent_not_infinite |
| a would-be probe inside the gap is `quiet` | ts_health_watch_a_would_be_probe_inside_the_gap_is_quiet |
| a would-be recover inside the gap is `quiet`, even for a dead child | ts_health_watch_a_would_be_recover_inside_the_gap_is_quiet_even_for_a_dead_child |
| past the gap the action fires again | ts_health_watch_past_the_gap_the_action_fires_again |
| an action we cannot time holds, and a fresh episode is not muzzled | ts_health_watch_an_action_we_cannot_time_holds_and_a_fresh_episode_is_not_muzzled |
| the gap never suppresses `ok` | ts_health_watch_the_gap_never_suppresses_ok |
| a broken lastActivityAt or now yields `ok` and never throws | ts_health_watch_a_broken_lastactivityat_or_now_yields_ok_and_never_throws |
| a broken clock outranks even a dead child: unreadable input is reported, not acted on | ts_health_watch_a_broken_clock_outranks_even_a_dead_child_unreadable_input_is_reported_not_acted_on |
| a clock that runs backwards reads as zero silence, not as a stall | ts_health_watch_a_clock_that_runs_backwards_reads_as_zero_silence_not_as_a_stall |
| an unusable threshold is unreachable, so an escalation nobody configured cannot fire | ts_health_watch_an_unusable_threshold_is_unreachable_so_an_escalation_nobody_configured_cannot_fire |
| newEpisode starts empty at `now` with no action stamp | ts_health_watch_newepisode_starts_empty_at_now_with_no_action_stamp |
| onActivity zeroes both counters and moves startedAt | ts_health_watch_onactivity_zeroes_both_counters_and_moves_startedat |
| onProbe and onRecover each increment exactly one counter and stamp the action | ts_health_watch_onprobe_and_onrecover_each_increment_exactly_one_counter_and_stamp_the_action |
| a garbage counter cannot mint budget | ts_health_watch_a_garbage_counter_cannot_mint_budget |
| a full round trip: quiet, probe, wait out the gap, probe, then recover, then stop | ts_health_watch_a_full_round_trip_quiet_probe_wait_out_the_gap_probe_then_recover_then_stop |
| HEALTH_PROBE_NOTE asks for status, orders the model to continue, and stays short | ts_health_watch_health_probe_note_asks_for_status_orders_the_model_to_continue_and_stays_short |
| healthLabel is non-empty for all four actions | ts_health_watch_healthlabel_is_non_empty_for_all_four_actions |
| healthLabel never invents a duration it was not given | ts_health_watch_healthlabel_never_invents_a_duration_it_was_not_given |
| no operator-facing string contains an em dash | ts_health_watch_no_operator_facing_string_contains_an_em_dash |


- All numbers stay `f64` (times, counters, budgets, open-call count): the TS contract is defined on NaN, Infinity and negatives, and 20 of the 55 tests feed exactly those. Integer types would make those tests unportable.
- `compacting?: boolean` becomes `compacting: bool` (undefined == false). `cfg = HEALTH_DEFAULTS` default param becomes an explicit `&HEALTH_DEFAULTS` argument.
- `CompactionWatch` default clock is `Date.now`; Rust `Default` uses the system clock in epoch ms. The test that relies on it (first test) only needs "some clock", not a value.
- `CompactionWatch.observe(method, session: unknown, owner)`: session typed `&str`. An empty owner string is falsy in TS, so `Some("")` returns false exactly like `None` (kept, covered by a diff case).
- `CompactionWatch.reset()` clears depth only, never `since` (kept).
- An `end` at depth 0 returns false (not consumed) while an `end` at depth > 0 returns true (kept).
- `RecoverMarker.take` returns the same object in TS; Rust moves it out (`Option::take`). No observable difference.
- `clip()` counts UTF-16 code units in TS; the Rust port counts chars. Identical for BMP text; astral characters (emoji) differ and are left out of the diff cases.
- `clip()` whitespace class: JS `\s` vs Rust `char::is_whitespace` differ on U+FEFF and U+0085 only; not in the diff cases.
- Numbers interpolated into strings use JS `String(n)`; for whole floats below 1e21 Rust `{}` on f64 prints the same. Values >= 1e21 (exponent form in JS) are a documented divergence, unreachable from real inputs.
- `humanMs` uses `Math.round`; only non-negative values reach it, where `f64::round` agrees.
- Test "it stays SHORT" asserts `n.length < 1400` in UTF-16 units; the Rust test counts chars (ASCII input, same number).
- TS regex `/waiting on:\s*\./` is checked by a small scan in Rust (no regex dependency).

**Behavior notes**

- Every time, duration, counter and budget is `f64`: the TS contract is defined on NaN, infinities and negatives. `usable`, `threshold` and `count` keep the TS meanings.
- `CompactionWatch` takes an injected clock (`Default` uses the system clock), like the TS constructor parameter.
- Divergences: numbers inside reason strings print like Rust `f64` (identical to JS below 1e21); `clip` counts chars where JS counts UTF-16 units (differs for astral characters) and collapses `char::is_whitespace` where JS `\s` also matches U+FEFF and not U+0085.

**Not differentially checked**

- `CompactionWatch::default()` (system clock): output depends on wall time. Every other path of CompactionWatch runs in the diff with an injected clock (12 scripts).
- Constants (`HEALTH_DEFAULTS`, `HEALTH_PROBE_NOTE`, `COMPACTION_CEILING_MS`, `HEALTH_ACTION_GAP_MS`, `RESUME_MAX_PER_RUN`): not functions; they feed every verdict/note case, and HEALTH_PROBE_NOTE is asserted by the ported tests.
- Inputs excluded on purpose (documented divergences): astral characters in clipped text (UTF-16 vs char length), U+FEFF/U+0085 whitespace, numbers >= 1e21 inside strings.

### origin_guard

Source: `desktop/origin_guard.ts` @ `5ae401a4af7e2fba9828e10059fc23bd423c7113`

**Test mapping**

| TS test name | Rust test name |
|---|---|
| accepts loopback authorities on the right port | ts_origin_guard_accepts_loopback_authorities_on_the_right_port |
| rejects a foreign Host (rebound attacker domain) and wrong port | ts_origin_guard_rejects_a_foreign_host_rebound_attacker_domain_and_wrong_port |
| same-origin GET passes | ts_origin_guard_same_origin_get_passes |
| GET with a foreign Host is rejected (rebinding) | ts_origin_guard_get_with_a_foreign_host_is_rejected_rebinding |
| same-origin JSON POST passes | ts_origin_guard_same_origin_json_post_passes |
| cross-site POST is rejected even with a JSON body (drive-by CSRF) | ts_origin_guard_cross_site_post_is_rejected_even_with_a_json_body_drive_by_csrf |
| same-origin POST without a JSON content-type is rejected (form CSRF) | ts_origin_guard_same_origin_post_without_a_json_content_type_is_rejected_form_csrf |
| local non-browser POST (no Origin) with JSON passes | ts_origin_guard_local_non_browser_post_no_origin_with_json_passes |
| a malformed Origin is rejected | ts_origin_guard_a_malformed_origin_is_rejected |
| accepts the exact token | ts_origin_guard_accepts_the_exact_token |
| rejects a wrong, short, or missing token | ts_origin_guard_rejects_a_wrong_short_or_missing_token |
| fails closed when no token is configured | ts_origin_guard_fails_closed_when_no_token_is_configured |
| extracts the guard-relevant headers from a Request | ts_origin_guard_extracts_the_guard_relevant_headers_from_a_request |
| the UI token keeps its reach: header anywhere, ?t= on query routes only | ts_origin_guard_the_ui_token_keeps_its_reach_header_anywhere_t_on_query_routes_only |
| the agent token opens only the agent routes, by header or ?t= | ts_origin_guard_the_agent_token_opens_only_the_agent_routes_by_header_or_t |
| fail-closed: no token, a wrong token, or an unset agent token | ts_origin_guard_fail_closed_no_token_a_wrong_token_or_an_unset_agent_token |
| only this engine's loopback origin | ts_origin_guard_only_this_engine_s_loopback_origin |

**Behavior notes**

- `reqShape(Request)`: Rust has no fetch Request; `req_shape(method, &[(name, value)])` with case-insensitive names, duplicate values joined ", " (Headers.get). Method kept as given (fetch uppercases the standard methods). Not differentially checkable.
- `ApiAuthInput` optional booleans `controllerAuthorized?`/`channelAuthorized?` become `bool` (TS compares `=== true`).
- The fixtures pin which token, `Origin` and content type values the guards read and how.
- An Origin with an explicit default port ("http://localhost:80" against a server on port 80) is REJECTED, because URL.host drops ":80" and the allowlist expects "localhost:80". Same for https :443. Fixture covers both.
- `isEngineDocument`/origin parsing need a WHATWG URL subset (std has no URL parser); the fixture pins whitespace trimming, case folding, userinfo, leading-zero ports, port > 65535 failure, default-port dropping, IPv6 brackets, trailing-dot host.
- `tokenValid` compares UTF-16 code units in TS; result is the same as byte equality (equal strings, equal lengths), so the Rust compare may run on bytes.

- `req_shape(method, headers)` replaces `reqShape(Request)`: Rust has no fetch `Request`. Header names match case-insensitively; repeated headers join with ", " like `Headers.get`.
- std has no WHATWG URL parser, so `parse_url` implements the subset the guards read: scheme, userinfo, host (lowercased, IPv6 canonicalized), port (leading zeros dropped, default port dropped, > 65535 fails), tab/newline stripping, special-scheme slash handling.
- Divergences, all failing closed: IPv4 shorthand and hex hosts, IDNA/punycode and percent-decoded hosts are not modeled, so a non-ASCII host never matches loopback.
- `token_valid` compares UTF-16 units with no early exit.

**Not differentially checked**

- reqShape: takes a fetch Request (Bun runtime object). The Rust port takes (method, header list) instead; covered by ts_origin_guard_extracts_the_guard_relevant_headers_from_a_request.

### parent_watch

Source: `desktop/parent_watch.ts` @ `bb6f0dcb33e4947e5a30f9fb496934dcbc0b4e65`

**Test mapping**

| TS test name | Rust test name |
| --- | --- |
| watches the pid main handed down, at the default cadence | ts_parent_watch_watches_the_pid_main_handed_down_at_the_default_cadence |
| a standalone engine run is NOT watched | ts_parent_watch_a_standalone_engine_run_is_not_watched |
| garbage, non-positive, and self pids disable the watchdog rather than guessing | ts_parent_watch_garbage_non_positive_and_self_pids_disable_the_watchdog_rather_than_guessing |
| the interval override is clamped, so no setting can spin or sleep forever | ts_parent_watch_the_interval_override_is_clamped_so_no_setting_can_spin_or_sleep_forever |
| a signal-0 probe that returns means the parent is up | ts_parent_watch_a_signal_0_probe_that_returns_means_the_parent_is_up |
| ESRCH - and only ESRCH - means the parent is gone | ts_parent_watch_esrch_and_only_esrch_means_the_parent_is_gone |
| EPERM means alive-but-not-ours: an engine must never exit on someone else's pid | ts_parent_watch_eperm_means_alive_but_not_ours_an_engine_must_never_exit_on_someone_else_s_pid |
| an unrecognized probe failure keeps the engine running (fail-safe, not fail-closed) | ts_parent_watch_an_unrecognized_probe_failure_keeps_the_engine_running_fail_safe_not_fail_closed |


- `env: Record<string, string | undefined>` becomes `&HashMap<String, String>` (lead decision); missing key == undefined.
- pids are `u64` (TS accepts any safe integer up to 2^53 - 1; u32 would silently reject large values). `self_pid` is `u64` too; callers pass `std::process::id().into()`.
- `Number(s)` conversion: the port matches JS for decimal input (trim, empty => 0, sign, fraction, exponent, so "4242.0" is pid 4242 and "1e3" is pid 1000). JS also accepts `0x`/`0o`/`0b` prefixes ("0x10" => 16); the port treats them as NaN. Documented divergence, kept out of the diff cases.
- `parentAlive(pid, probe)`: the probe's throw becomes `Err(Option<String>)` carrying the errno code name; `Err(None)` is an Error with no `code`. Only `Err(Some("ESRCH"))` (exact, case-sensitive) means dead (kept: "esrch" and "ESRCH " count as alive).
- `LUCID_PARENT_WATCH_MS` "0.5" passes the `> 0` check then truncates to 0 and clamps to 100 (kept).

**Behavior notes**

- `LUCID_MAIN_PID` / `LUCID_PARENT_WATCH_MS` go through a `Number()` equivalent (decimal literals only; `0x`/`0o`/`0b` prefixes are NaN here, valid in JS).
- `parent_alive` takes the probe result as `Result<(), Option<String>>`: `Err(Some(code))` is an errno name, `Err(None)` a failure without a code. Only `ESRCH` means dead.

**Not differentially checked**

- All public fns are covered (parentWatchConfig 37 cases, parentAlive 12 cases with an injected probe).
- Inputs excluded on purpose: `0x`/`0o`/`0b` prefixed numbers (JS `Number()` accepts them, the port does not; documented divergence).

### path_guard

Source: `desktop/path_guard.ts` @ `38374565471c5521ecab0ab3739f043bef0697c5`

**Test mapping**

| TS test name | Rust test name |
|---|---|
| pathWithin > accepts the root itself and descendants | ts_path_guard_accepts_the_root_itself_and_descendants |
| pathWithin > rejects traversal that escapes the root | ts_path_guard_rejects_traversal_that_escapes_the_root |
| pathWithin > rejects the sibling-prefix bypass | ts_path_guard_rejects_the_sibling_prefix_bypass |

Differential: pathWithin 31 (absolute roots only).

- Rust tests are `#![cfg(unix)]`: the TS test leans on node's platform `resolve`, and the POSIX strings are what it pins on Linux/macOS. Windows resolve (drive letters, `\`) is not pinned.
- Root `/` rejects every descendant, because the check is `startsWith(r + sep)` = `"//"`; only `/` itself (or `..`) passes.
- `\` is an ordinary character on POSIX (`a\..\..\b` stays inside); `~` is not expanded.
- Relative roots resolve against the process cwd, which is asked for only then: an absolute root works from a removed folder (`char_path_guard_absolute_paths_need_no_current_folder`). Not differentially checked (machine-specific path in output).

**Behavior notes**

- Resolves like node `path.resolve`.
- Root `/` rejects every descendant, because the check is a string prefix on `root + sep`, i.e. `//`.
- Windows resolve rules (drive letters) are modeled through `std::path` components, not pinned by any test.

**Not differentially checked**

- pathWithin with a relative root (or relative root plus relative candidate): resolves against process.cwd(), so the output holds a machine-specific path. Covered only by the API note; the differential uses absolute roots.

### process_view

Source: `desktop/process_view.ts` @ `9365cc28a8c68b97d1dfb20599659ed84f225b9c`

**Test mapping**

| TS test name | Rust test name |
| --- | --- |
| (none; characterization) | char_process_view_kind_as_str_master_turn_is_hyphenated |
| (none; characterization) | char_process_view_kind_as_str_covers_every_kind |
| (none; characterization) | char_process_view_kind_as_str_values_are_distinct |
| (none; characterization) | char_process_view_browser_processes_is_empty_before_any_source_is_registered |
| (none; characterization) | char_process_view_browser_processes_returns_the_source_snapshot_in_order |
| (none; characterization) | char_process_view_browser_processes_swallows_a_failing_source |
| (none; characterization) | char_process_view_browser_processes_passes_an_empty_source_through |
| (none; characterization) | char_process_view_browser_processes_calls_the_source_on_every_read |
| (none; characterization) | char_process_view_browser_processes_keeps_every_field_verbatim |
| (none; characterization) | char_process_view_set_browser_process_source_replaces_the_previous_source |
| (none; characterization) | char_process_view_set_browser_process_source_a_failing_source_can_be_replaced_by_a_working_one |
| (none; characterization) | char_process_view_set_browser_process_source_registries_are_independent |


- TS keeps the browser source in a module-level `let`. The port makes it a caller-owned `ProcessRegistry` (port guide: global mutable state becomes a struct the caller owns); this also keeps parallel Rust tests from sharing state. The TS functions become methods with the same names.
- A throwing source becomes a source returning `Err(Box<dyn Error + Send + Sync>)`; both yield `[]` (fail-quiet kept). A panicking source is not caught (no `catch_unwind`); documented difference.
- TS `Array.isArray(out) ? out : []` guards a source that returns a non-array; the Rust type rules it out, so there is no equivalent branch.
- `kind` string union becomes `ProcessKind` with `as_str()` giving the TS strings; `startedAt`/`lastActivityAt` `number | null` become `Option<f64>`.

**Behavior notes**

- The TS keeps the browser source in a module-level `let`; the port makes the caller own a `ProcessRegistry`, which also keeps parallel tests independent.
- A throwing source is a source returning `Err`; both give an empty list. The `Array.isArray` guard has no analogue (a `Vec` is always a list), and a panicking source is not caught.

**Not differentially checked**

- `setBrowserProcessSource` has no output of its own; it is exercised by every `browserProcesses` scenario (12 cases: none, throws, empty, ordered lists, nulls, unicode, path separators, duplicates).
- A source returning a non-array (TS `Array.isArray` guard): TS-only, unrepresentable in Rust.
- A panicking source: no TS equivalent distinct from a throw; Rust does not catch panics.

### repo_root

Source: `desktop/repo_root.ts` @ `d097e5c2c2abc4477a461b552f6f37d861efb258`

**Test mapping**

| TS test | Rust test |
| --- | --- |
| repo_root.test.ts: source-relative is tried before the binary's own location | ts_repo_root_source_relative_is_tried_before_the_binarys_own_location |
| repo_root.test.ts: THE REGRESSION (Windows shape): a virtualized source dir falls through to the on-disk binary | ts_repo_root_the_regression_windows_shape_a_virtualized_source_dir_falls_through_to_the_on_disk_binary |
| repo_root.test.ts: same fall-through on a posix compiled binary | ts_repo_root_same_fall_through_on_a_posix_compiled_binary |
| repo_root.test.ts: a dev checkout is answered by the source-relative candidate, binary never consulted | ts_repo_root_a_dev_checkout_is_answered_by_the_source_relative_candidate_binary_never_consulted |
| repo_root.test.ts: the probe is handed the KEYSTONE path, never the bare root | ts_repo_root_the_probe_is_handed_the_keystone_path_never_the_bare_root |
| repo_root.test.ts: a throwing probe is a failed probe, not a crash and not an accepted candidate | ts_repo_root_a_throwing_probe_is_a_failed_probe_not_a_crash_and_not_an_accepted_candidate |
| repo_root.test.ts: nothing carries the gate: unproven, both probed paths named, root still nameable | ts_repo_root_nothing_carries_the_gate_unproven_both_probed_paths_named_root_still_nameable |
| repo_root.test.ts: gatePath() resolves to a file that is actually on disk in this checkout | ts_repo_root_gate_path_resolves_to_a_file_that_is_actually_on_disk_in_this_checkout |
| repo_root.test.ts: every extension file a session starts with is on disk under the resolved root | ts_repo_root_every_extension_file_a_session_starts_with_is_on_disk_under_the_resolved_root |
| repo_root.test.ts: repoAsset builds under the resolved root | ts_repo_root_repo_asset_builds_under_the_resolved_root |
| repo_root.test.ts: the refusal NAMES every path it probed, so a broken install is diagnosable from the message | ts_repo_root_the_refusal_names_every_path_it_probed_so_a_broken_install_is_diagnosable_from_the_message |
| repo_root.test.ts: acp_backend.ts derives no repo root from import.meta | ts_repo_root_acp_backend_ts_derives_no_repo_root_from_import_meta |
| repo_root.test.ts: agent_run.ts derives no repo root from import.meta | ts_repo_root_agent_run_ts_derives_no_repo_root_from_import_meta |
| repo_root.test.ts: addon_seam.ts derives no repo root from import.meta | ts_repo_root_addon_seam_ts_derives_no_repo_root_from_import_meta |
| repo_root.test.ts: ../harness/launcher/lucid_acp.ts derives no repo root from import.meta | ts_repo_root_harness_launcher_lucid_acp_ts_derives_no_repo_root_from_import_meta |
| repo_root.test.ts: the comment-stripper does not simply blank the file (the guard must still be looking at code) | ts_repo_root_the_comment_stripper_does_not_simply_blank_the_file_the_guard_must_still_be_looking_at_code |
| repo_root.test.ts: acp_backend.ts resolves its paths through repo_root.ts | ts_repo_root_acp_backend_ts_resolves_its_paths_through_repo_root_ts |
| repo_root.test.ts: agent_run.ts resolves its paths through repo_root.ts | ts_repo_root_agent_run_ts_resolves_its_paths_through_repo_root_ts |
| repo_root.test.ts: addon_seam.ts resolves its paths through repo_root.ts | ts_repo_root_addon_seam_ts_resolves_its_paths_through_repo_root_ts |
| repo_root.test.ts: ../harness/launcher/lucid_acp.ts resolves its paths through repo_root.ts | ts_repo_root_harness_launcher_lucid_acp_ts_resolves_its_paths_through_repo_root_ts |
| repo_root.test.ts: repo_root.ts is the only production module allowed to read import.meta.dir for the root | ts_repo_root_repo_root_ts_is_the_only_production_module_allowed_to_read_import_meta_dir_for_the_root |

**Behavior notes**

- The 2 test.each guards over 4 cross-process files became 8 named tests. They still guard the TS sources (desktop/acp_backend.ts, agent_run.ts, addon_seam.ts, harness/launcher/lucid_acp.ts), since the forbidden expression lives there; the comment stripper and the regexes are reproduced in the test (whitespace-tolerant sequence match; UTF-16 length for the > 500 check).
- RepoCandidateInput carries fn-pointer join/dirname like the TS injection; tests supply posix/win32 node-style stand-ins.
- A throwing probe becomes `FnMut(&str) -> io::Result<bool>`; Err counts as a failed probe.
- resolved_repo() has no import.meta.dir: source_dir is CARGO_MANIFEST_DIR/../.. (native/, directly under the repo root like desktop/), exec_path is current_exe(). The compile-time path is probed by debug builds only; a release build anchors on the executable, because the build path exists on disk on other machines if someone creates it. Only absolute keystone paths count.
- gateRefusal's default param became explicit: gate_refusal(resolved_repo()).

- `join` and `dirname` are injected as `fn` pointers like the TS; `resolved_repo()` is memoized in a `OnceLock`.
- Anchor change: the TS anchors on `import.meta.dir` (`<repo>/desktop`); the port anchors on `CARGO_MANIFEST_DIR` joined with `../..` (`<repo>/native`), which also sits directly under the repo root. Release builds drop this anchor and use the executable's directory.
- `gate_refusal` takes the resolution explicitly (the TS default parameter `resolvedRepo()`); callers pass `resolved_repo()`.
- Kept: the keystone is the security extension, never a cheap marker; a throwing probe is a failed probe; unproven roots are returned so callers can name what was tried.

**Not differentially checked**

- resolvedRepo, repoAsset, gatePath: memoized per process and answer with this checkout's absolute paths (TS: import.meta.dir of desktop/, Rust: CARGO_MANIFEST_DIR/..), so outputs carry host paths and differ by design. Covered by ts_repo_root gate-contract tests.
Covered: KEYSTONE, repoCandidates (15), resolveRepo (15, posix and win32 join flavors, accepting/throwing probes, probe order), gateRefusal (10).

### run_ledger

Source: `desktop/run_ledger.ts` @ `755aa0acd27eb0b2741feb7b33bdcfe795da20f4`

**Test mapping**

| TS test | Rust test |
| --- | --- |
| run_ledger.test.ts: a run that never reached a clean quit is unclean and keeps its engine record | ts_run_ledger_a_run_that_never_reached_a_clean_quit_is_unclean_and_keeps_its_engine_record |
| run_ledger.test.ts: a run that quit normally is clean | ts_run_ledger_a_run_that_quit_normally_is_clean |
| run_ledger.test.ts: a crash before the engine spawned is unclean with no engine to claim | ts_run_ledger_a_crash_before_the_engine_spawned_is_unclean_with_no_engine_to_claim |
| run_ledger.test.ts: missing, corrupt, foreign-version, or malformed ledgers make no claim | ts_run_ledger_missing_corrupt_foreign_version_or_malformed_ledgers_make_no_claim |
| run_ledger.test.ts: a ledger naming this very process is not a previous run | ts_run_ledger_a_ledger_naming_this_very_process_is_not_a_previous_run |
| run_ledger.test.ts: the unclean-then-clean lifecycle reads back through the file | ts_run_ledger_the_unclean_then_clean_lifecycle_reads_back_through_the_file |
| run_ledger.test.ts: an unwritable path reports failure instead of throwing | ts_run_ledger_an_unwritable_path_reports_failure_instead_of_throwing |

**Behavior notes**

- RunLedger drops the constant `version: 1` field; serialize_ledger always writes it. PreviousRun is an enum None | Clean(RunLedger) | Unclean(RunLedger).
- pid is u64, port u16, times f64. Deliberate difference: TS accepts an integer-valued pid above u64::MAX (e.g. 1e20); Rust rejects it. A pid above 2^53 (9007199254740993) parses to a different value in JS (rounded), so that input is not in the differential fixture.
- Integer checks are by value: 4000.0 and 4.0e3 are valid pids, version 1.0 is version 1 (diff case).
- The engine key must be present: an absent engine makes the whole ledger no claim (TS: undefined is not an object), while null means "no engine" (diff case without("engine")).
- An array top level or array engine fails because of missing fields, not because of its type (typeof [] === "object").
- Duplicate JSON keys: last one wins, like JSON.parse (diff cases).
- appVersion of any non-string type becomes "".
- run_ledger_path returns PathBuf via Path::join (no lexical normalization, unlike node join); not in the differential fixture.
- serialize_ledger must print numbers like JS (1790000000000, 1.25, 123.456) and escape strings like JSON.stringify; numbers >= 1e21 or < 1e-6 (JS exponent form) are outside the fixture.

- `version: 1` is a constant, not a field. Pids are `u64` (an integer above `u64::MAX` is rejected; the TS accepts them as doubles).
- `serialize_ledger` is hand-written to equal `JSON.stringify(ledger, null, 2)` (key order, two-space indent, JS number text, `engine: null`).
- Kept: an absent `engine` key makes the whole ledger `None` (TS: `undefined` is not an object); an array engine passes the object test and then fails its fields.
- Divergence: numbers outside JS's plain decimal range (below 1e-6 or from 1e21) would print differently; not reachable from real timestamps.

**Not differentially checked**

- runLedgerPath: Rust returns PathBuf via Path::join (no node-style lexical normalization); trivial, covered by ts_run_ledger_the_unclean_then_clean_lifecycle_reads_back_through_the_file.
- writeLedger's tmp file name embeds the process id; only the observable result (wrote, text read back) is compared.
Covered: RUN_LEDGER_FILE, parseLedger (50), serializeLedger (10), markClean (10), withEngine (20), freshLedger (10), assessPreviousRun (11), readLedgerText + writeLedger (11, temp dir).

### step_text

Source: `desktop/step_text.ts` @ `c96858f10fc9c103260b247a5633d77e2ade6e0b`

**Test mapping**

| TS test name | Rust test name |
| --- | --- |
| text resumed after a tool call starts a new paragraph, chunks within a message stay joined | ts_step_text_text_resumed_after_a_tool_call_starts_a_new_paragraph_chunks_within_a_message_stay_joined |
| a turn that opens with a tool call gets no leading break; one already on a new line gets no extra | ts_step_text_a_turn_that_opens_with_a_tool_call_gets_no_leading_break_one_already_on_a_new_line_gets_no_extra |
| reset starts a fresh turn: a tool call at the end of the last turn never separates the next | ts_step_text_reset_starts_a_fresh_turn_a_tool_call_at_the_end_of_the_last_turn_never_separates_the_next |


- An empty chunk returns immediately and leaves state unchanged, so a pending paragraph break survives it and lands on the next non-empty chunk (kept, diff case).
- "Opens on a new line" is `/^[ \t]*\n/`: "\r\n" does NOT count, so a CRLF chunk after a tool still gets "\n\n" prepended; a leading NBSP also does not count (kept, diff cases).
- `tool()` before any text in the turn never arms the break (kept).

**Behavior notes**

- Kept: an empty chunk is returned as is and changes no state; `"\r\n"` does not count as opening on a new line.

**Not differentially checked**

- Nothing skipped: the StepTextJoiner class is driven by 17 scripted turns (tool, text, reset) and every per-step return is compared.

### synced_path

Source: `desktop/synced_path.ts` @ `784e12b688343be981edac0b4481a2536b68eca4`

**Test mapping**

| TS test | Rust test |
| --- | --- |
| synced_path.test.ts: a path under an announced OneDrive root is synced, a sibling is not | ts_synced_path_a_path_under_an_announced_one_drive_root_is_synced_a_sibling_is_not |
| synced_path.test.ts: the Windows roaming profile (%APPDATA%) counts as synced; the local temp dir does not | ts_synced_path_the_windows_roaming_profile_appdata_counts_as_synced_the_local_temp_dir_does_not |
| synced_path.test.ts: client folder names anywhere in the path are synced (Known Folder Move, business, team, macOS File Provider) | ts_synced_path_client_folder_names_anywhere_in_the_path_are_synced_known_folder_move_business_team_mac_os_file_provider |
| synced_path.test.ts: the conventional client folders under home are roots even without env vars | ts_synced_path_the_conventional_client_folders_under_home_are_roots_even_without_env_vars |
| synced_path.test.ts: Windows and macOS compare case-insensitively | ts_synced_path_windows_and_mac_os_compare_case_insensitively |

**Behavior notes**

- SyncedPathEnv's optional fields (process.env, os.homedir(), process.platform) are required fields; env is &HashMap<String, String>.
- The TS test uses host node:path; the Rust tests are POSIX-only (`#![cfg(unix)]`) and use literal "/home/ada/..." paths.
- Env lookups here are exact-case (env.OneDrive), unlike exe_path::env_value.
- The platform field never changes the path flavor: a win32 platform on a POSIX host still joins with "/" and treats a "C:\\..." APPDATA as relative (dropped) (diff case).
- Segment split is on runs of "/" or "\\" even on POSIX, so "/data/x\\Dropbox\\y" is synced (diff case).
- JS `.` in `( - .+)?` excludes \n, \r, U+2028, U+2029: "OneDrive - a\u2028b" is not synced (diff case).
- The final "Windows and macOS compare case-insensitively" test is satisfied by the segment rule as well as by the root rule (TS quirk: the uppercased path still has an ONEDRIVE segment).

- `process.env`, `os.homedir()` and `process.platform` are explicit fields of `SyncedPathEnv`. Path rules are the host's `node:path`; `platform` only picks the extra roots and whether comparison is case-folded.
- The segment regexes are hand-matched; they are compared ASCII case-insensitively.
- Kept: env keys are exact-case (`env.OneDrive`), unlike `exe_path::env_value`; a backslash splits segments even in a POSIX path.

**Not differentially checked**

- Relative inputs: resolved against the process cwd, which would put a host path in the fixture; all fixture paths are absolute.
- The whole module diff is unix-only: the fixture pins node's POSIX path rules.
Covered: syncedRoots (12), isSyncedPath (49).

### util_conn

Source: `desktop/util_conn.ts` @ `668b1bd56b94ec4184962e5dc99f63195efcba02`

**Test mapping**

| TS test name | Rust test name |
| --- | --- |
| a ready dedicated connection → the dedicated path (true concurrency) | ts_util_conn_a_ready_dedicated_connection_the_dedicated_path_true_concurrency |
| no dedicated connection → the shared-connection fallback (fail-safe, today's behavior) | ts_util_conn_no_dedicated_connection_the_shared_connection_fallback_fail_safe_today_s_behavior |
| only the shared fallback yields to a live chat turn; the dedicated path never does | ts_util_conn_only_the_shared_fallback_yields_to_a_live_chat_turn_the_dedicated_path_never_does |


- `CompletionPath` string union becomes an enum with `as_str()` returning the TS strings. TS `needsChatYield` accepts any string at runtime (only "shared-fallback" yields); the enum makes other strings unrepresentable.

**Behavior notes**

- `CompletionPath` is an enum with `as_str()` for the wire spelling.

**Not differentially checked**

- Nothing skipped, but both functions have a two-value domain (`bool`, two-variant enum), so the diff is exhaustive at 2 cases each instead of 10. Repeating identical inputs would add nothing.

### version

Source: `desktop/version.ts` @ `6dbbcdd38bbde312b6217c15428e48184746f7be`

**Test mapping**

| TS test name | Rust test name |
|---|---|
| (none; characterization) | char_version_app_version_is_the_ts_value |
| (none; characterization) | char_version_app_version_is_semver_core_plus_optional_prerelease |
| (none; characterization) | char_version_app_version_has_no_surrounding_whitespace_or_v_prefix |

Differential: APP_VERSION 1 (the module exports one constant and no functions).

- The module is 910 lines of release-notes comment plus `export const APP_VERSION`. The unit-prompt lists "omp-legacy-pi-modules" as an external import, but that name only appears inside a comment (desktop/version.ts:458); there is no runtime import, so nothing is left unported.
- version.ts says desktop/package.json mirrors APP_VERSION. That is not tested from the crate: it would reach outside native/crates/lucid-base and go red on any TS version bump while the port is pinned to the shas.txt snapshot. Rule: Bump APP_VERSION in src/version.rs with each release; regenerating the differential fixture catches drift.

**Behavior notes**

- The TS file is 910 lines of release-notes comments plus one export, `APP_VERSION`. It imports nothing at runtime (`omp-legacy-pi-modules` appears only inside a comment), so nothing is left unported. The comments are not carried over.

**Not differentially checked**

- No functions; the one constant APP_VERSION is checked (1 case).

### addon_seam

Source: `desktop/addon_seam.ts` @ `e756ab026f700ce208bbb26138d5e2a6478881a1`

**Test mapping**

| TS test | Rust test |
| --- | --- |
| addon_seam.test.ts: without the add-on, status is installed:false with an actionable note (never a fake feature) | ts_addon_seam_without_the_add_on_status_is_installed_false_with_an_actionable_note_never_a_fake_feature |
| addon_seam.test.ts: env LUCID_ADDON_DIR overrides the sibling default | ts_addon_seam_env_lucid_addon_dir_overrides_the_sibling_default |
| addon_seam.test.ts: an installed connector is dispatched and its one-line JSON reply is returned | ts_addon_seam_an_installed_connector_is_dispatched_and_its_one_line_json_reply_is_returned |
| addon_seam.test.ts: a connector that fails, or replies with garbage, is reported as failure, never success | ts_addon_seam_a_connector_that_fails_or_replies_with_garbage_is_reported_as_failure_never_success |

**Behavior notes**

- addon_dir() reads LUCID_ADDON_DIR from the process env at call time, like the TS; the Rust tests serialize env changes behind a Mutex and use unsafe set_var/remove_var (edition 2024).
- Tests 3 and 4 run real `bun` connectors from PATH, as the TS does.
- run_connector takes a Duration timeout (TS default 60_000 ms is passed explicitly).
- runConnectorReply (async in TS) is the blocking run_connector_reply in Rust: no async runtime in the crate. ConnectorReply.reply is Option<serde_json::Map>.
- On timeout the TS sync form reports "connector exited null" and the async form "connector exited 137" (128 + SIGKILL); the port must keep both (diff case "slow").
- run_connector treats a JSON array reply as an object (ok false, "connector reported failure"); run_connector_reply treats it as no reply ("connector reply was not JSON: [1,2]" on exit 0). Kept.
- The sync form ignores the JSON line of a failing connector (detail is the raw line); the async form parses it whatever the exit code (diff cases failJson*).
- Connector name handling is a lexical normalization of the connectors/ path.

**Intended differences**

- A connector that prints more than 8 MiB on one stream (`MAX_CONNECTOR_OUTPUT_BYTES`) is killed and reported as a failure.
- The TS test name "a connector that fails, or replies with garbage, is reported as failure" ends with an em dash clause in the original; quoted here with a comma.

- `Bun.spawnSync` and `Bun.spawn` become `std::process::Command` with piped output, two drain threads, and a poll loop that kills the child at `timeout`. Output is collected only until that deadline (plus 100 ms), so a process the connector left holding a pipe cannot block the caller. `runConnectorReply` is blocking here (no async runtime in this crate; the TS is async only to keep the event loop free).
- `bun` is resolved through `exe_path::require_program` on the process environment, never a bare name.
- Kept: every failure returns `ok: false` with a reason; a killed or signalled child has no exit code and prints as `connector exited null`; `detail` is cut to 500 chars (first 200 for a bad reply line), counted in UTF-16 units without splitting a char.
- Not differentially checked: the spawn paths need `bun` and a connector tree; they are exercised by the ported tests.
- Bun reports a signalled child of the async form as exit 137 (128 + signal); `run_connector_reply` maps a killed child the same way, while the sync `run_connector` keeps `connector exited null`.

**Not differentially checked**

- addonDir without LUCID_ADDON_DIR: answers with this checkout's absolute sibling path; covered by ts_addon_seam_env_lucid_addon_dir_overrides_the_sibling_default.
- The module diff is unix-only (POSIX "<ADDON>/connectors/x" paths, Linux signal exit code 137).
Covered (real bun connectors, run in a child test process with LUCID_ADDON_DIR set, root replaced by "<ADDON>"): addonDir (1), connectorStatus (33), connectorVersion (33), runConnector (33), runConnectorReply (33).

### build_flavor

Source: `desktop/build_flavor.ts` @ `71b2a0bf5cdeb7f4732bf048a7588cacd9ee0e40`

**Test mapping**

| TS test name | Rust test name |
|---|---|
| the two flavors never share an identity that would collide side by side | ts_build_flavor_the_two_flavors_never_share_an_identity_that_would_collide_side_by_side |
| the standard build keeps its shipped values (a Creator change must never move them) | ts_build_flavor_the_standard_build_keeps_its_shipped_values_a_creator_change_must_never_move_them |
| Creator runs on 5320 and claims its own scheme, never lucid:// | ts_build_flavor_creator_runs_on_5320_and_claims_its_own_scheme_never_lucid |
| only the Creator flavor carries Creator features | ts_build_flavor_only_the_creator_flavor_carries_creator_features |
| anything unrecognized is the STANDARD build (a typo can never unlock Creator) | ts_build_flavor_anything_unrecognized_is_the_standard_build_a_typo_can_never_unlock_creator |
| packaged metadata wins, then env, then standard: an inherited LUCID_BUILD_FLAVOR never flips an installed app | ts_build_flavor_packaged_metadata_wins_then_env_then_standard_an_inherited_lucid_build_flavor_never_flips_an_installed_app |
| flavorInfo round-trips the constants | ts_build_flavor_flavor_info_round_trips_the_constants |
| creator is accepted only in a Creator build; a standard build folds it to agent | ts_build_flavor_creator_is_accepted_only_in_a_creator_build_a_standard_build_folds_it_to_agent |
| ask and plan are unchanged in both builds, and garbage is agent | ts_build_flavor_ask_and_plan_are_unchanged_in_both_builds_and_garbage_is_agent |
| Creator posture is byte-identical to Agent - it is a workspace, never a permission change | ts_build_flavor_creator_posture_is_byte_identical_to_agent_it_is_a_workspace_never_a_permission_change |
| ask still forwards every tool permission and plan is still read-only | ts_build_flavor_ask_still_forwards_every_tool_permission_and_plan_is_still_read_only |
| reports the running port beside the flavor default and scopes the vault | ts_build_flavor_reports_the_running_port_beside_the_flavor_default_and_scopes_the_vault |
| carries no credential-shaped field at all (paths only) | ts_build_flavor_carries_no_credential_shaped_field_at_all_paths_only |

**Behavior notes**

- `normalizeBuildFlavor`/`normalizeUiMode` raw and `resolveBuildFlavor` packageFlavor take `&serde_json::Value` (`Option<&Value>` for the optional one); TS `undefined` and `null` are `Value::Null` / None.
- `AGENT_FLAVOR`/`CREATOR_FLAVOR` are `static` so `flavor_info` can return the same reference (`toBe` identity, checked with `std::ptr::eq`).
- "carries no credential-shaped field": TS checks JSON.stringify; Rust checks the Debug form with snake_case banned names (token, secret, api_key, vault_ref, password).
- `build_info_view` copies `runtime.capabilities` as given (not normalized), like the TS.
- JS trim removes U+FEFF, Rust `trim` does not: " \u{feff}creator" differs. Not in the fixture; noted divergence.

- `unknown` inputs are `&serde_json::Value`. `AGENT_FLAVOR` / `CREATOR_FLAVOR` are `static` so `flavor_info` returns the same item every time (TS identity).
- Kept: anything unrecognized is the standard build; `creator` as a UI mode is accepted only in a Creator build.

**Not differentially checked**

- flavorInfo: domain is the 2 flavors; both cases are in the fixture (full BuildFlavorInfo compared field for field).
- uiModePosture: domain is the 4 UI modes; all 4 are in the fixture.

### port_guard

Source: `desktop/port_guard.ts` @ `f6b1d47e5d1b8f0776f6935e3c12592389784de6`

**Test mapping**

| TS test name | Rust test name |
|---|---|
| matching nonce with ok:true is ours | ts_port_guard_matching_nonce_with_ok_true_is_ours |
| no HTTP success yet is not-ready, regardless of body | ts_port_guard_no_http_success_yet_is_not_ready_regardless_of_body |
| THE INCIDENT: ok:true with no nonce field is foreign-missing-nonce | ts_port_guard_the_incident_ok_true_with_no_nonce_field_is_foreign_missing_nonce |
| ok:true with an explicit null nonce is foreign-missing-nonce | ts_port_guard_ok_true_with_an_explicit_null_nonce_is_foreign_missing_nonce |
| ok:true with a different nonce is foreign-wrong-nonce (impersonation, not absence) | ts_port_guard_ok_true_with_a_different_nonce_is_foreign_wrong_nonce_impersonation_not_absence |
| FAIL-CLOSED: a 200 with a non-object body is foreign-missing-nonce, never ours or not-ready | ts_port_guard_fail_closed_a_200_with_a_non_object_body_is_foreign_missing_nonce_never_ours_or_not_ready |
| FAIL-CLOSED: a 200 without ok === true is foreign-missing-nonce, even with a matching nonce | ts_port_guard_fail_closed_a_200_without_ok_true_is_foreign_missing_nonce_even_with_a_matching_nonce |
| carries every forensic field the ADR-0305 user requirement names | ts_port_guard_carries_every_forensic_field_the_adr_0305_user_requirement_names |
| null observed says attribution failed EXPLICITLY instead of omitting the section | ts_port_guard_null_observed_says_attribution_failed_explicitly_instead_of_omitting_the_section |
| partial attribution renders unknown per field rather than dropping lines | ts_port_guard_partial_attribution_renders_unknown_per_field_rather_than_dropping_lines |
| win32 is a single powershell.exe -NoProfile -Command invocation, by its absolute path | ts_port_guard_win32_is_a_single_powershell_exe_no_profile_command_invocation_by_its_absolute_path |
| darwin is an sh -c lsof-to-ps pipeline | ts_port_guard_darwin_is_an_sh_c_lsof_to_ps_pipeline |
| linux is an sh -c lsof-to-ps pipeline | ts_port_guard_linux_is_an_sh_c_lsof_to_ps_pipeline |
| unknown platforms get null, not a guessed probe | ts_port_guard_unknown_platforms_get_null_not_a_guessed_probe |
| win32 bare-object ConvertTo-Json parses with the ISO StartTime verbatim | ts_port_guard_win32_bare_object_convert_to_json_parses_with_the_iso_start_time_verbatim |
| win32 carries the listener's parent pid, which tells a live instance's engine from an orphan | ts_port_guard_win32_carries_the_listener_s_parent_pid_which_tells_a_live_instance_s_engine_from_an_orphan |
| win32 prefers the full CommandLine over the bare image Path (argv identifies the squatter) | ts_port_guard_win32_prefers_the_full_command_line_over_the_bare_image_path_argv_identifies_the_squatter |
| win32 falls back to the image Path when CommandLine is unreadable or empty | ts_port_guard_win32_falls_back_to_the_image_path_when_command_line_is_unreadable_or_empty |
| win32 array form takes the first entry and normalizes /Date(ms)/ to ISO | ts_port_guard_win32_array_form_takes_the_first_entry_and_normalizes_date_ms_to_iso |
| posix ps line: pid, ppid, five-token lstart, command with spaces | ts_port_guard_posix_ps_line_pid_ppid_five_token_lstart_command_with_spaces |
| posix ps pads single-digit days with an extra space; the parse still lands | ts_port_guard_posix_ps_pads_single_digit_days_with_an_extra_space_the_parse_still_lands |
| empty stdout is null on every platform (probe found nothing) | ts_port_guard_empty_stdout_is_null_on_every_platform_probe_found_nothing |
| garbage is null, never a half-filled SquatterInfo | ts_port_guard_garbage_is_null_never_a_half_filled_squatter_info |

**Behavior notes**

- `healthVerdict(body: unknown)` takes `Option<&serde_json::Value>`; None is TS undefined.
- `ownerProbeSpec` calls `powershellExe()` with process.env in TS; Rust takes `env: &HashMap<String, String>` explicitly. The fixture records the win32 cmd as "<powershell>" so it does not depend on the generating machine's SystemRoot.
- `test.each(["darwin", "linux"])` is two Rust tests.
- pid/parentPid are `Option<i64>`. Divergence: a fractional or out-of-range JSON Id gives None in Rust (TS keeps the float); a ps pid longer than i64 likewise. Not in fixture.
- Divergence: a `/Date(ms)/` beyond the JS Date range gives `started_at` None. Not in fixture.
- The `/Date(..)/` regex is unanchored ("prefix /Date(86400000)/ suffix" normalizes); "/Date(123+0200)/" (with offset) is kept verbatim; years beyond 9999 print as "+033658-...".
- A first ps line ending in "\r" followed by more lines does NOT match (JS `.` excludes \r and `$` is end of input), so "5 1 a b c d e cmd\r\nnext" is None while "...cmd\r" alone parses (trim removes the \r).
- Command "/usr/bin/ x" gives name Some("") (basename of a path ending in "/").
- JSON duplicate keys: last wins ({"Id":1,"Id":2} -> pid 2). serde_json behaves the same.
- An array whose first element is not an object returns None even if a later element is valid.

- The health body is `Option<&Value>` (`None` = nothing parsed). The squatter probe scripts are byte-identical to the TS; the port number is substituted into a template.
- `/Date(ms)/` timestamps are rendered by a small `toISOString` (civil-from-days); the posix `ps` line is matched by hand against `^\s*(\d+)\s+(\d+)\s+((?:\S+\s+){4}\S+)\s+(\S.*)$`.
- Divergences: pids are `i64` (a fractional or out-of-range `Id` makes the result `None`); a `/Date(ms)/` beyond JS's Date range is `started_at: None`.

**Not differentially checked**

- Every public fn is in the fixture. ownerProbeSpec's win32 cmd (powershellExe() of the generating process env) is recorded as "<powershell>".

### system_profile

Source: `desktop/system_profile.ts` @ `3e23971442e054befb452c5fd04a7074a0089b32`

**Test mapping**

| TS test name | Rust test name |
|---|---|
| busyPct is the busy share of the window, clamped to 0..100 | ts_system_profile_busy_pct_is_the_busy_share_of_the_window_clamped_to_0_100 |
| an empty or regressed window is null - evidence only, never a guess | ts_system_profile_an_empty_or_regressed_window_is_null_evidence_only_never_a_guess |
| cpuTotals aggregates every core and counts everything but idle as busy | ts_system_profile_cpu_totals_aggregates_every_core_and_counts_everything_but_idle_as_busy |
| sampleSystem uses the injected io and never throws | ts_system_profile_sample_system_uses_the_injected_io_and_never_throws |
| a healthy strong machine is ok with no reasons | ts_system_profile_a_healthy_strong_machine_is_ok_with_no_reasons |
| weak CPU + high load → blocked, with human reasons | ts_system_profile_weak_cpu_high_load_blocked_with_human_reasons |
| weak CPU + low memory → blocked; the same pressure on a strong machine is only strained | ts_system_profile_weak_cpu_low_memory_blocked_the_same_pressure_on_a_strong_machine_is_only_strained |
| critical lines block even a strong machine | ts_system_profile_critical_lines_block_even_a_strong_machine |
| a slow clock counts as weak even with many cores | ts_system_profile_a_slow_clock_counts_as_weak_even_with_many_cores |
| no evidence never raises the level (unknown busy%, zeroed snapshot) | ts_system_profile_no_evidence_never_raises_the_level_unknown_busy_zeroed_snapshot |
| fmtMB renders GB with one decimal under 10 | ts_system_profile_fmt_mb_renders_gb_with_one_decimal_under_10 |
| powershell JSON parses (array and the single-object shape); torn input → [] | ts_system_profile_powershell_json_parses_array_and_the_single_object_shape_torn_input |
| unix ps parses rss/time/command (no header); torn lines contribute nothing | ts_system_profile_unix_ps_parses_rss_time_command_no_header_torn_lines_contribute_nothing |
| unix names: .app bundles (incl. helpers, spaces) map to the app name; linux plain names kept | ts_system_profile_unix_names_app_bundles_incl_helpers_spaces_map_to_the_app_name_linux_plain_names_kept |
| parseCpuTime reads [[dd-]hh:]mm:ss[.xx]; junk is null | ts_system_profile_parse_cpu_time_reads_dd_hh_mm_ss_xx_junk_is_null |
| unix names never leak argv (secrets in flags, odd bracket names) | ts_system_profile_unix_names_never_leak_argv_secrets_in_flags_odd_bracket_names |
| aggregateProcs groups by name, sums, sorts by memory and caps | ts_system_profile_aggregate_procs_groups_by_name_sums_sorts_by_memory_and_caps |
| topProcesses uses a FIXED argv per platform and fails quiet to [] | ts_system_profile_top_processes_uses_a_fixed_argv_per_platform_and_fails_quiet_to |

**Behavior notes**

- `ProfileIo` is a trait (cpus -> io::Result, totalmem, freemem, sleep synchronous); `sampleSystem` is async in TS only because sleep is. `ExecIo` is `FnMut(&[String]) -> io::Result<String>`.
- Not ported: REAL_IO (node:os cpus/totalmem/freemem; std has no per-core CPU times API) and realExec (execFileSync with timeout/maxBuffer). TS default args (platform, exec, top = 10, delayMs = 250) become explicit params.
- `top_processes` takes `env` for `powershell_exe(env)` (TS reads process.env).
- JSON.stringify leak checks use the Debug form of the rows.
- Numbers: cores/speed u32, busy% Option<u32>, MB u64, cpu seconds Option<i64>; times and totals f64 (sums must be in key order for fractional values, fixture covers 0.1+0.2).
- Kept quirk: parsePsProcesses keeps a row whose WorkingSet64 rounds to 0 MB (only ws <= 0 is skipped); parseUnixProcesses drops a row that rounds to 0 MB.
- Kept quirk: Math.round(-2.5) == -2 (half toward +infinity) for a negative CPU value; fixture covers -2.5 and -0.4 (-0 serializes as 0).
- Kept quirk: parseCpuTime accepts ASCII digits only ("٣:٤٥" is null) and does not bound minutes/seconds ("1:60" is 120).
- Kept quirk: unixProcName cuts the exe path at the first whitespace followed by "-", so "/Applications/Some -dash.app/..." names "Some".
- Kept quirk: aggregateProcs ties keep first-seen order (stable sort); cpuSec stays null only when every row's cpuSec is null.
- Divergence: TS `slice(0, top)` with a negative top drops from the end; usize cannot be negative. fmtMB of values >= 1e21 GB would print in exponent form in JS; not in fixture.

- `node:os` and `node:child_process` are injected, as the TS already does through `ProfileIo` and `ExecIo`. `REAL_IO` and `realExec` are not ported: std has no per-core CPU time API, and spawning is the caller's job (`exec` is a closure).
- JS `Math.round` is `floor(x + 0.5)`, used everywhere the TS rounds.
- Kept: unknown busy% never raises the level; a zeroed snapshot is `ok`; process names never include arguments (they can carry secrets).

**Not differentially checked**

- REAL_IO (os.cpus/totalmem/freemem) and realExec (execFileSync): machine dependent and not ported; sampleSystem and topProcesses are checked through injected io/exec in the fixture.

### common_lock

Not a port: both sides were written together (`docs/parity/common-lock.md`), and `tests/common_lock.rs` runs them against each other as real processes instead of through fixtures. It needs `bun` on the PATH and uses `node` when that can run TypeScript and has `node:sqlite`. Dependencies: `rustix` for `fcntl` locks without `unsafe` (std's `File::try_lock` is `flock` on Unix, which SQLite does not see), `getrandom` for the endpoint tokens, `windows-sys` for `LockFileEx` on a part of the file (std locks all of it, and SQLite must be able to read the start).

- The Rust side blocks and answers each connection on its own thread; the TypeScript side is asynchronous.
- `on_second` returns whether it took the arguments. False, a panic or a dropped guard means no `ok`. Dropping the guard does not wait for a running `on_second`, so the callback itself may drop it.
- A won lock always means `Primary`. When the address cannot be published, `AppGuard::unreachable` has the reason.
- `fcntl` locks belong to the process, so the Rust side keeps a list of the files it has locked. In TypeScript SQLite does that.

### model_families

Source: `desktop/renderer/model_families.ts` @ `d19c2619` (staging/rust-integration, identical on master)

**Test mapping**: `tests/ts_model_families.rs` carries all 95 `it` blocks of `model_families.test.ts`, one test each, named `ts_model_families_<TS test name in snake_case>`. Differential (`diff/cases/model_families.ts`, seeded): 900 ids through every predicate and the preference ladder, 300 special-variant names, about 1900 comparator pairs, 250 random lists through every list function, all restart hints.

- The TS regexes are hand matchers (no regex dependency). `/i` checks fold ASCII only, `toLowerCase()` sites fold Unicode, `\b`, `\w`, `\d` are ASCII.
- `DEFAULT_MODEL_PREFERENCE` entries are `Preference` values with `matches(bare_id)` (TS `RegExp.test`).
- `ModelFamily` has no `match` field; the rules live in `family_of`.
- `{ value: string }` generics (`topModel`, `preferredDefaultModel`) take any `T: ModelValue`.
- List functions return references into the input; only `pending_local_models` builds new options.
- `LocalProviderRef.models` is the list of ids (TS `{ id }[]`).
- `isUnconfiguredAmbientModel` looks the prefix up in a closed set.

**Intended differences**

- `localeCompare` is reproduced for ASCII (ICU root order, lowercase before uppercase). Non-ASCII characters sort after ASCII by code point, and control characters are not ignored.

**Other copies in `lucid-ui`**: `areas/settings/cards/sovereignty.rs` has its own `is_china_model`, which can move to this one as it is. `areas/providers/picker_families.rs` cannot yet (below).

**Not on this base**: open PR #912 (P-MODEL.13, targets master) replaces the Claude preference entries with line rules. `lucid-ui` `areas/providers/picker_families.rs` already follows #912; this module follows the TS on staging. When #912 reaches staging, `DEFAULT_MODEL_PREFERENCE` and its tests need the same change.

### ui_pref_keys

Source: `desktop/renderer/ui_pref_keys.ts` @ `d19c2619`. No TS test file: `tests/ts_ui_pref_keys.rs` ports the one assertion in `kgw_tour_model.test.ts` and adds characterization tests of each branch; the differential compares the key list, the bound and `sanitizeUiPrefs`.

- `isUiPrefKey` and `isUiPrefValue` take `&str` (a non-string is excluded by the type). `UiPrefKey` is `&'static str`.
- `sanitizeUiPrefs` returns `(key, value)` pairs in `UI_PREF_KEYS` order (the TS object's insertion order).
- The value bound counts UTF-16 units, as `String.length` does.

### image_data_url

Source: `desktop/renderer/image_data_url.ts` @ `d19c2619`. Tests: the four image-data-URL tests of `composer_attachments.test.ts` (`ts_composer_attachments_*`), characterization tests, and a differential over about 300 URLs.

- `parseImageDataUrl` returns a borrow of the payload; its `Debug` prints the length only.
- `DATA_URL_RE` is not exported: the shape is matched by hand.
- Other copies of the parser live in `lucid-ui` (`areas/chat/images.rs`, `areas/ask_lucid/image_card.rs`, `areas/fleet/model/lane_view_model.rs`); they can move to this one, with a conversion where they return their own type. `image_card.rs` also changes behavior: it trims with Rust `trim`, so it refuses a leading U+FEFF that this module accepts, and accepts a leading U+0085 that it refuses.

### net_status

Source: `desktop/renderer/net_status.ts` @ `d19c2619`. Tests: `tests/ts_net_status.rs` carries the 10 tests of `net_status.test.ts` plus characterization tests (latency text, labels, readiness, `hostOf`, `Debug` redaction); differential over 250 sample windows, 400 view and prompt states, every failure reason on a healthy and a slow link, the probe table and 20 URLs.

- `browserOnline: boolean` is the `OsNet` enum (`From<bool>`).
- `NetView::to_json` is the `/api/net-status` wire form.
- The regexes are matched by hand, folding ASCII only.
- `ProbeOpts` URLs can carry credentials, so its `Debug` hides them.
- `fmtLatency` rounds an exact tie up as `toFixed` does.
- `lucid-ui` `areas/settings/security/net_status.rs` is a second port of the same file (the UI's copy), and `lucid-api` has its own `NetView` wire struct.

### native_dialog

Source: `desktop/native_dialog.ts` @ `d19c2619`. Tests: `tests/ts_native_dialog.rs` carries the 5 tests of `native_dialog.test.ts`, then the pick flows of the three platforms with a scripted runner and `run_to_text` against a real `sh`; differential over the script text, stdout and stderr parsing, the AppleScript source and the linux argv.

- `pickFolderNative(opts)` is `pick_folder_native`; `pick_folder_native_with` takes the platform, the environment, the one-dialog flag and the runner. Both block the calling thread.
- `runToText` is `run_to_text(argv, RunOptions)`; the TS `env` entry set to `undefined` is `None` (removed). `Debug` on `RunOptions` and `RunOutput` hides the text.
- `linuxPickCommands` takes `$HOME` as a parameter.
- A bare program name is resolved on the absolute entries of the child's `PATH` (`exe_path::absolute_program`).

**Intended differences**

- A stream longer than 1 MiB kills the child and fails the run (`exit_code` -1, streams empty).
- At the timeout the child gets SIGKILL.
- Each stream is decoded whole; the TS decodes chunk by chunk, which breaks a multi-byte character split across two chunks.
- A NUL in the title on win32: the run fails, the helper is tried, and the answer is unsupported with a reason. From reading the code.
- After the child exits, its pipes are read for one second more.
- A cut through a surrogate pair stops before the character (the TS keeps a lone surrogate).

The win32 and darwin dialog flows are tested with a scripted runner.

### scanner_sidecar

Sources: `harness/security/gate.ts` and `harness/security/scanner_client.ts`; the contract is DECISIONS.md ADR-0002. Used by `lucid-cli` (`scanner_probe`, `preflight`) and meant for the skill import of the engine. The Python scanner decides what it finds (ADR-R008); `native/lucid-scanner` is not used, and the scanner that the TypeScript client can run beside it (`scanner_beside.ts`) is not ported. The gate inside omp stays TypeScript.

API: `Scanner` (`scan`, `check`, `running_pid`, `stop`), `scan_and_decide`, `GateDecision` (read only), `GatePolicy`, `choose_sidecar_dir`, `resolve_sidecar_dir`, `named_python`, `scanner_spawn_spec`. All calls block.

Deliberate differences:

- Only `scan_and_decide` makes a `GateDecision`: `decideFromFindings` is private, so a decision that lets a text through stands for an answer of the scanner. A panic of the client is a decision that blocks, `fail-closed: scan unavailable (the scanner client panicked)`.
- An answer with a finding that is not of the contract's shape (`type`, `codepoint`, `index`, `severity` of `harness/contracts.ts`) is a `malformed scan response`.
- The environment and the repo are arguments. The first request starts the sidecar; there is no `start()`, and a stopped client stays stopped.
- Nothing is reported or logged when a sidecar ends (`onExit`): the next refusal names the reason. Its stderr is discarded, where the TypeScript keeps the tail for that report.
- One request at a time. A call waits for the one before it and its time starts when it is sent; the TypeScript sends them side by side and counts from the call. A call that waited behind a hung one is refused with `scanner not running (last exit: no response within 5000ms, killed; restart pending)`.
- A sidecar that ended between two requests is noticed by the next one, or by `running_pid`; the pause before the restart counts from when its output ended.
- A scan's request has the id `s<count>-<16 hex>`, the hex from the system's random source, so a line the sidecar wrote before it had the request answers nothing; without a random id there is no scan. `Scanner::check`, which judges no text, sends `s<count>` as the TypeScript does.
- A failed write is not a reason of its own: the sidecar's end or the time gives it. A Python that cannot be started, or a thread for its pipes, gives `scanner stdin not writable`, and no process is left.
- A line over `Limits::max_answer` (64 MiB by default) is passed over like a line that is not JSON; the TypeScript has no limit. So is a line `serde_json` does not take and `JSON.parse` does (a lone surrogate escape, nesting over 128).
- `SCANNER_PYTHON` that is not an absolute path refuses, and only an absolute `LUCID_SCANNER_DIR` or repo holds a `server.py`: any other would be looked up in the working folder.
- On Windows the sidecar is started without a console window.

The sidecar ends with the engine: dropping the client kills it, and when the engine is gone without that, its input ends and `server.py` with it.

Tests: `tests/scanner_sidecar.rs` has the cases of `gate.failclosed.test.ts` and `scanner_client.test.ts` under `ts_` names, except the two of `decideFromFindings`, which are in `src/scanner_sidecar/gate.rs`. The `diff_` tests run the TypeScript gate and client through `bun` on the same sidecars: generated texts on `server.py`, and the failures on a stand-in. `lucid-cli`'s `tests/preflight.rs` runs the client against the TypeScript launcher's recorded answers.

## omp_helper

No TypeScript original. Its endpoint names, folder rule and requests are omp's (`src/daemon` and
`crates/natives/src/ipc/endpoint.rs` of oh-my-pi, read at 19.6.0 and 19.8.12). `tests/fixtures/omp_endpoint.json` holds
examples for the names; `desktop/omp_helper_endpoint.test.ts` gives the same ones to omp's own code.

- The helper tells how many users a unit has and not who they are: one whose last other user leaves during the close, or
  that somebody takes between the last look and the stop, is stopped too, and omp starts it again for its next user.
- A unit without a user when the close begins is left to omp's own times.
- Windows: the helper is not asked (`folders` gives none) until the agents have an orderly end there. A container's
  helper (`~/.omp/run/daemon-contained`) belongs on that list then.

## Test layout

- The differential test is tests/differential/main.rs, not tests/differential.rs.

## Not ported

- `desktop/mxc_runtime.ts`: out of scope for this crate (imports other crates; later wave).
- `system_profile`: `REAL_IO` (needs per-core CPU times, which std lacks) and `realExec` (spawning is the caller's job): both are injected.
- `version`: the 900 lines of release-note comments (no behavior).
- `tools/appcontainer/lucid_appcontainer.test.ts`, "--pick-folder speaks the engine's picker markers": the helper's side stays TypeScript. The differential fixtures pin `PICKED_MARK` and `CANCEL_MARK`, but nothing here compares them with the helper's constants.
- `addon_seam::run_connector_reply`: the TS is `async`; the port blocks, because this crate has no async runtime and the original only used async to keep a UI event loop free.
