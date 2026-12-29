# Porting notes: lucid-workspace

Ports of `desktop/*.ts` modules: a first batch of seven, then six more under "Second batch". This file records the Rust API, the test mapping, preserved quirks and deliberate deviations.

Layout is location independent: `diff/gen.ts` finds the repo root by walking up to `desktop/git_broker.ts` and writes next to
itself; Rust tests use `env!("CARGO_MANIFEST_DIR")`.

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in (for `repo_activity.ts` and `repo_collect.ts`, the one
it was brought up to date from).

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/code_graph.ts` | `39a041539ab8ba984aa30377959dae5801513fe6` | `128b049947` |
| `desktop/design_doc.ts` | `3207ebb2b63e849cda666fbb407c8cf7f843172e` | `128b049947` |
| `desktop/git_broker.ts` | `e4d8c8fe15a6962ede8e11af523560c0b81743ca` | checked against `c7fbd4fe5` |
| `desktop/repo_collect.ts` | `f6119b9ed90f356e856160f084f6a20565e036d0` | `c7fbd4fe5` |
| `desktop/symbol_graph.ts` | `250198f8e08ff6e7b3458018fe8cd49998834518` | `128b049947` |
| `desktop/update_progress.ts` | `f9e315d1d9a8f6b7150347b7af183cf9ec696773` | `128b049947` |
| `desktop/update_schedule.ts` | `9e52d285057235a16e991645a60eb3224c6ee0f1` | `128b049947` |
| `desktop/workspace_setup.ts` | `3bea925880900d8d6f5e70f3144247e29e6f8f52` | `128b049947` |
| `desktop/host_git.ts` | `d409aa2042eba7c9b4f4ee4e3d1b37262ef5705b` | `c7fbd4fe5` |
| `desktop/child_env.ts` | `28794202ca3cbd4b6a4bab59f41c1f9001600a1c` | `c7fbd4fe5` |
| `desktop/repo_fs.ts` | `f453b5545d5de1bb368228c229a7d2ff71d9b8fa` | `c7fbd4fe5` |
| `desktop/report_copy.ts` | `6a950f588968bbc7e46e3fedfc7e0eb059ca6ebf` | `c7fbd4fe5` |
| `harness/brief/repo_activity.ts` | `d012073eb0b5aeb766af0cbe9405b5dfe8164838` | `c7fbd4fe54` |

## Dependencies

| crate | reason |
| --- | --- |
| serde (derive) | graph and plan types serialize to the same JSON shape as the TS objects (persisted `.omp/*.json`, differential compare) |
| serde_json (`float_roundtrip`) | read/write those files; `float_roundtrip` so f64 values in the fixture round-trip bit-exactly |
| serde_json `preserve_order` | `workspace_setup` lists `package.json` scripts in file order (`Object.keys`); without it serde_json sorts keys. Pulls in `indexmap` |
| regex | `git_broker` config allowlist, `code_graph` specifier scan: regex patterns |

Dev: none (temp dirs are hand-rolled in `tests/common/mod.rs`).

## Conventions across modules

- Clocks are injected: `now_ms: u64` (code_graph, symbol_graph), a `Fn() -> i64` (update_schedule), `now_ms: f64` args (update_progress), `today: &str` (workspace_setup). The TS reads `Date.now()` / `new Date()`.
- Directory walks visit entries sorted by name (TS uses OS order). The differential test sorts nodes by id and edges by (from, to), byte order, on both sides.
- Time numbers: update_progress takes f64 (TS numbers); update_schedule takes i64 ms.
- Windows path semantics in git_broker are `path.win32` on any host: hand-written string logic (join, normalize, resolve, relative, dirname, basename, isAbsolute), no `std::path`.
- JS string semantics that the Rust port must reproduce, each covered by tests or differential cases where noted (`Number` parsing is covered by fixture cases, not exhaustively): `trim()` (strips U+FEFF, keeps U+0085), `slice(0, n)` / `length` in UTF-16 units, `Number(s)` parsing in `compare_versions` (`"5e1"` is 50, `"0x10"` is 16, junk is 0), `Math.round`, falsy `""` for `gitDir`/`workTree`/`proxyUrl`.

## Public API (signatures are the contract the tests compile against)

See `src/*.rs`. Summary:

design_doc
- `design_doc_path(&str) -> String`, `is_design_doc_path(&str) -> bool`, `design_invariants_block(Option<&str>) -> String`, `DESIGN_DOC_NAME`, `MAX_DESIGN_CHARS`

code_graph
- `list_source_files(&Path) -> Vec<String>`, `resolve_import(&str, &str, &HashSet<String>) -> Option<String>`
- `build_code_graph(&Path, now_ms) -> CodeGraph`, `ingest_code_graph(&Path, now_ms)`, `load_code_graph(&Path) -> Option<CodeGraph>`, `code_graph_status(&Path) -> CodeGraphStatus`

symbol_graph
- `build_symbol_graph(&Path, Option<Parser>, now_ms) -> SymbolGraph`, `ingest_symbol_graph(...)`, `load_symbol_graph(&Path) -> Option<SymbolGraph>`
- `Parser = &dyn Fn(&str rel, &str content) -> Option<ParsedFile>`; `None` parser means "compiler unavailable" (empty graph)

update_progress
- `UpdateProgress::new(Weights, start_ms)`, `.report(phase, done, total, now_ms, cpu_busy) -> ProgressView`, `eta_text(f64) -> String`, `cpu_busy(&[CpuTimes], &[CpuTimes]) -> f64`

update_schedule
- `compare_versions(&str, &str) -> i32`, `UpdateSchedule::new(impl Fn() -> i64)` with `should_check, note_checked, next_check_in_ms, offer_pending, pending, can_prompt(manual), prompt_opened, prompt_closed(choice), download_started, download_ended`

workspace_setup
- `profile_workspace(&Path) -> WorkspaceProfile`, `scaffold_agents_framework(&Path, ScaffoldOpts, today) -> AgentsInitResult`

git_broker
- `BROKERED_SUBCOMMANDS`, `refused_config_key(&[&str]) -> Option<&str>`, `arg_path(value, cwd) -> Option<String>`, `plan_git_call(&[&str], cwd, workspace) -> Result<GitPlan, String>`
- `forced_config(hooks_dir, Option<proxy>) -> Vec<String>`, `broker_env(&BTreeMap, BrokerEnvOpts) -> BTreeMap`, `push_upstream_calls(&PushUpstream, Option<&str>) -> Vec<Vec<String>>`
- `worktree_record`, `is_engine_worktree(&serde_json::Value)`, `find_repo(cwd, workspace, &dyn RepoIo, Option<&EngineWorktree>) -> FindRepo`, `broker_scope(BrokerCall, &dyn Fn(&str) -> Option<LaneGitScope>, main) -> Result<BrokerScope, String>`, `refused_git_call`

## Test counts and mapping

Rust `ts_<module>_<snake_case_title>` per TS test (a `test.each` row is its own test, as in `bun test`). Counts by `bun test` at the base: code_graph 3, design_doc 6, git_broker 59, update_progress 27, update_schedule 19, workspace_setup 8, symbol_graph 7 (the brief listed other numbers; these are the real ones).

| module | TS file | TS sha | `ts_` tests | `char_` tests |
| --- | --- | --- | --- | --- |
| code_graph | desktop/code_graph.ts | 6b01fede | 3 | 7 |
| design_doc | desktop/design_doc.ts | 99bb0cb2 | 6 | 6 |
| git_broker | desktop/git_broker.ts | aefdafb2 | 59 | 16 |
| update_progress | desktop/update_progress.ts | bd740ed2 | 27 | 8 |
| update_schedule | desktop/update_schedule.ts | bd740ed2 | 19 | 7 |
| workspace_setup | desktop/workspace_setup.ts | 908f5110 | 8 | 9 |
| symbol_graph | desktop/symbol_graph.ts | 5ef9e0a5 | 7 (1 `#[ignore]`) | 4 |

Test-to-test mapping is by title: each Rust name is the TS `test(...)` title in snake case, prefixed `ts_<module>_` (test.each rows are named from the row). Deviations:

- design_doc `does not match other files`: the TS row `isDesignDocPath(undefined)` has no Rust port (a `&str` cannot be undefined).
- symbol_graph: the TS tests parse with the TypeScript compiler; the Rust ports feed a hand-written `ParsedFile` for the same fixture. `the real loadTs() resolves the compiler` is `#[ignore]` (Rust has no compiler).
- workspace_setup / code_graph / symbol_graph: `updatedAt` and the scaffold date come from the injected clock.

## Differential test

`bun native/crates/lucid-workspace/diff/gen.ts` runs the original modules (Date frozen to 1_700_000_000_000) and writes `tests/fixtures/differential.json` (deterministic, no temp paths: roots print as `<ROOT>`, em/en dashes as JSON escapes). `tests/differential.rs` replays every input through the Rust port, numbers compared numerically.

| function | cases |
| --- | --- |
| design_doc: design_doc_path / is_design_doc_path / design_invariants_block | 15 / 17 / 18 |
| code_graph: resolve_import | 24 |
| code_graph: list_source_files, build, ingest, load, status | 15 layouts, each run through all five (also loads the bytes TS wrote) |
| symbol_graph: build, ingest, load | 14 layouts (incl. compiler unavailable) |
| workspace_setup: profile_workspace | 22 layouts |
| workspace_setup: scaffold_agents_framework | 22 layouts x 4 purposes x scan on/off x 2 runs = 176 |
| update_progress: report / eta_text / cpu_busy | 18 sequences / 22 / 15 |
| update_schedule: compare_versions | 45 |
| update_schedule: should_check, note_checked, next_check_in_ms, offer_pending, pending, can_prompt, prompt_*, download_* | 16 op scripts (clock injected), 111 ops |
| git_broker: plan_git_call / arg_path / refused_config_key / forced_config / broker_env | 125 / 51 / 34 / 11 / 24 |
| git_broker: push_upstream_calls / worktree_record / is_engine_worktree / find_repo / broker_scope / refused_git_call | 20 / 13 / 21 / 33 / 22 / 11 |

How the less direct ones work:

- symbol_graph: the Rust side gets a parsed-file table, produced in gen.ts by a COPY of `parseFile`/`refsOf` (those are not exported from the TS module) using the real compiler. The expected graph is the original `buildSymbolGraph` output with the real compiler. If the copy drifted from the TS in a way the fixture inputs exercise, the graphs would differ and the test would fail; drift outside those inputs goes unnoticed. `gen.ts` emits the imports table as Map entries, so an import aliased `__proto__` keeps its binding (fixture `proto_import_binding`).
- Sorting: node and edge lists are compared sorted (byte order), because directory order is OS defined in TS.
- workspace_setup `error` text of a failed scaffold is an OS message that differs per runtime: only `ok:false` is compared.

Not differentially checkable:

| item | reason |
| --- | --- |
| `list_source_files` 3000-file cap | which files survive the cap depends on OS directory order; pinned by `char_code_graph_file_cap_is_3000` (count only) |
| symbol_graph unparseable file (`parser` returns None) | the TS compiler never fails to produce a tree; pinned by `char_symbol_graph_unparseable_files_are_skipped_and_counts_follow_parsed_files` |
| code_graph / symbol_graph persist write failure | best-effort catch; needs an unwritable dir, not portable in a temp-dir test |
| scaffold OS error text | see above |
| `load_code_graph` on a corrupt file | covered by `char_code_graph_persisted_json_is_camel_case_and_loads_ts_shape` and the `preexisting_bad_store` layout |

## Not ported

- git_broker: `kernel32`, `wide`, `pathKind`, `realish` (realpath of the host), `run` (process spawn with output caps and a timeout), `serialize` (promise queue), `runBrokeredGit` and `BrokerDeps`. `runBrokeredGit` interleaves them with the pure policy at every step (held file handles, spawn, platform check), so there is no separable pure part beyond what is ported (`plan_git_call`, `find_repo`, `broker_scope`, `forced_config`, `broker_env`, `push_upstream_calls`, `refused_git_call`). `hold` and `emptyHooksDir` are in `host_git`.
- **Requirement for the git_broker runner**: `plan_git_call` decides on text alone. A Rust runner confines the resolved real paths of the repo and of every path argument to the workspace, holds git's configuration and hooks unchanged from the check to the end of the run, and sweeps the repo afterwards, as `runBrokeredGit` does. It takes config values through `refused_config_value` and lets git read borrowed objects only from inside, as `host_git` does.
- symbol_graph: `loadTs`, `parseFile`, `refsOf` (the npm `typescript` compiler has no Rust equivalent). Ported: graph assembly from a parsed table, ingest/load persistence, the empty-graph fallback.

## Preserved quirks (tests pin them; keep them)

- code_graph: the edge de-dup key is `rel + to` without a separator; `resolve_import` tries the bare path, then 6 extensions, then `/index.ts|tsx|js`; `from "x"` matches inside strings and template literals (regex, not a parser).
- update_schedule: `compare_versions` parses core parts with JS `Number(...) || 0`.
- design_doc: clip counts UTF-16 units, trim follows JS whitespace.

## Deliberate deviations

- git_broker: `plan_git_call` takes the subcommands of its table and refuses every other word (`char_git_broker_only_the_listed_subcommands_are_taken`).

- `Number(string)` (`js::js_number`): a second sign (`--2`, `-+1`) is NaN as in JS. Hex/octal/binary literals accumulate exactly in u128 and round once; beyond u128 (~38 hex digits) per-digit f64 accumulation can differ from JS by an ulp.
- update_schedule: `Math.sign` keeps NaN. TS `compareVersions` can return NaN (digit-only prerelease ids overflowing to Infinity); `compare_versions` maps that to 0 (its `i32` cannot hold NaN) while `offer_pending` sees the raw NaN, so `NaN <= 0` is false and the pending version is replaced, as in TS.
- update_progress: `eta_text` formats the minute count like JS `String(n)` (`Infinity`, `NaN`, `1.6666666666666667e+22`).
- `load_code_graph` / symbol_graph load: TS ingests any parsed JSON (`{}` gives `ingested: true`); Rust returns `None` / `ingested: false` for JSON that is not the graph shape. Saner, kept on purpose.
- workspace_setup: `today` must be the UTC date `YYYY-MM-DD` (TS `toISOString`). A failed scaffold's `error` text is Rust io text, not Node's `EACCES: ...`; consumers must not match on it.

## Behavior notes

- symbol_graph `refsOf`: class member names count as references to same-named imports; default imports resolve by local name.
- git_broker `within()` refuses a relative path that starts with `..`, whatever follows.
- Shared JS semantics live in `src/js.rs` (crate private): `trim` whitespace set, `Number(string)`, NaN-propagating `Math.max/min`, `Math.round` (ties up), `Math.sign`, POSIX `normalize/join/dirname`.
- design_doc: `design_doc_path` joins with the host's rules, as node:path does: win32 (the git_broker port) on Windows, POSIX elsewhere. The POSIX fixture and normalization tests run off Windows only.
- design_doc: `is_design_doc_path` is hand-matched on UTF-16 units: the `.` matches any unit except `\n \r U+2028 U+2029`. Case folding is ASCII only (JS `/i` without `u`). The clip may cut a surrogate pair; the Rust string gets U+FFFD there (a JS string would hold a lone surrogate).
- code_graph: `\s` and `\b` in the import regexes are rebuilt as the JS classes (ECMAScript whitespace incl. U+FEFF, ASCII `\b`). Files are read lossily as UTF-8. Symlinks are neither dirs nor followed (Dirent semantics). Entries are visited sorted, so the 3000 cap keeps a stable subset.
- symbol_graph: graph assembly follows the TS loop order (files in walk order, declarations in order, refs in first-seen order). `None` parser gives the empty graph with `fileCount` 0.
- update_progress: all arithmetic is f64 with the JS NaN behavior of `Math.max/min`; `cpu_busy` zips `next` with `prev` (a CPU missing from `prev` adds 0 but still divides).
- update_schedule: version parts use `Number(x) || 0` (hex, octal, binary, exponent, `Infinity` forms; `d` of NaN counts as equal); prerelease strings compare by UTF-16 unit order.
- workspace_setup: `package.json` that is a JSON array is accepted with no deps or scripts (TS `typeof [] === "object"`); a BOM makes it unreadable (JSON.parse rejects it). `scripts` keep JS own-key order (integer-like keys first). Directory entries are sorted by name, so the "first 200 entries of src/lib/app" cut is deterministic. The 6 scaffold files use `create_new`; the first non-EEXIST error wins, `ok` false keeps `created`/`skipped`.

## Second batch

Modules ported after the first seven. Each has `tests/ts_<module>.rs` (one `ts_` test per TS test, plus `char_` tests) and, where the module has pure functions, `diff/cases_<module>.ts` writing `tests/fixtures/diff_<module>.json`, replayed by `tests/diff_<module>.rs`. Regenerate with `bun native/crates/lucid-workspace/diff/cases_<module>.ts` (no `node_modules` needed). Added dependency: `lucid-base` (workspace crate), for `git_url` and the other `desktop/*.ts` helpers already ported there.

### repo_identity (desktop/repo_identity.ts)

- 15 of 15 TS tests. `char_` tests: 6.
- API: `parse_git_config_z`, `push_target`, `web_url_for`, `push_from`, `push_slug`, `push_label`, `repo_chip`, `hosted_repo`, `repo_tooltip` (returns `RepoTooltip`), `clean_tool_path`, `command_dir`, `tool_call_touches(&serde_json::Value)`, `PUSH_CONFIG_REGEXP`; records `RepoPush`, `RepoView`, `RepoContext`, `PushConfig` serialize to the TS JSON shape.
- The label functions also exist in `lucid-ui/src/repo_chip.rs` (the UI crate this one may not depend on, nor the reverse).
- A remote is named by its URL when that has a path, else by its own name (`char_repo_identity_a_url_without_a_path_is_named_by_the_remote`). `clean_tool_path` returns "" for a `file://` URL with a broken percent escape. `PushConfig` and its sections print no URL in `Debug`. Config maps are `BTreeMap` (order is not observable in TS).

### repo_fs (desktop/repo_fs.ts)

- 23 of 23 TS tests. `char_` tests: 6, and 7 in `tests/ts_repo_fs_origin.rs` for `gitDirOf`, `aliasRule`, `readRepoOrigin` and `branchTips`, which the TS tests do not cover. Differential: views from a fixture, and in `tests/diff_repo_fs_origin.rs` (runs `bun` live) origins and branch tips of repositories made with real git, and alias rules.
- Added dependency: `libc` on unix, for `O_NONBLOCK`; `host_git` uses its `kill`.
- API: `key_of`, `find_repo_root(&Path)`, `parse_git_config`, `push_config_z`, `push_url_of`, `global_config_paths(env)`, `read_repo_view(root, global_configs)`, `git_dir_of(root)`, `alias_rule` / `alias_url(url, entries, Alias)`, `read_repo_origin(root, global_configs)`, `branch_tips(common)` (`Result<Vec<String>, UnreadRefs>`). Synchronous; callers run it off the UI thread. `GitConfigEntry` prints neither subsection nor value in `Debug`; `AliasRule` and `RepoOrigin` print no URL.
- Differences: a git file is read only when it is a regular file of at most 64 MiB, and opened without blocking (`char_` tests). `find_repo_root` returns a lexically normalized absolute path, as `path.resolve` does. `AliasRule::len` counts bytes. `branch_tips` gives the ids in the order of the branch names (TS: the order the files were read), lists a linked folder once however many links lead to it (`char_repo_fs_branch_tips_follow_a_linked_folder_once`).
- `branch_tips` gives no tips, only `UnreadRefs` ("the branches could not be read"), when a ref folder lies outside the git dir or a part of the refs cannot be read; the TS answers with what it could read (`char_repo_fs_branch_tips_are_not_given_when_a_ref_folder_lies_outside_the_git_dir`; a difference the differential test states, `diff_repo_fs_origin_a_ref_folder_outside_the_git_dir_is_a_difference`). A linked file that is not a packed branch is left unread too (`char_repo_fs_branch_tips_are_not_given_for_a_linked_branch_file`, `diff_repo_fs_origin_a_linked_branch_file_is_a_difference`). The collector asks twice, since a ref git is writing can be unreadable for a moment (see repo_collect).
- Kept: home is `HOME`, else `USERPROFILE`, on Windows too. This is git's own rule for `~/.gitconfig`, pinned by the TS test. `key_of` folds case on Windows.

### host_git (desktop/host_git.ts, `scrubChildEnv` of desktop/child_env.ts, `hold` and `emptyHooksDir` of desktop/git_broker.ts)

- 16 of 16 TS tests of `host_git.test.ts` (each `test.each` is one Rust test), and the refusal test of `host_git_sites.test.ts` in `tests/ts_git_broker.rs`. `char_` tests: 14 in `tests/ts_host_git.rs`, 3 in the module (one runs on Windows only).
- Differential (`tests/diff_host_git.rs`, unix, runs `bun` live with `native/fixtures/lucid-workspace/host_git_ts.ts`, no `node_modules` needed): hostile and damaged configs, worktrees, submodules, gitfiles, links, hooks and the environment they get, stdin and caps, `own_git`, on two equal sets of repositories made with real git; 6000 seeded key lists, 3000 ssh commands and 500 environments. `ok`, `code`, output, refusal, refused key and the markers hooks left are compared.
- API: `HostGit { git, env, provider_names, data_root }` with `repo_paths(dir, timeout)`, `run(dir, args, &HostGitOptions)` and `own_git(git_dir, args, &OwnGitOptions)`; `host_refused_config_key(keys, Hooks)`, `batch_ssh`, `scrub_child_env(env, provider_names, keep)`, `empty_hooks_dir(data_root)`, and on Windows `hold(path, Hold)`. All calls block. `HostGit` prints no environment in `Debug`, `HostGitResult` no output.
- **Whoever builds a `HostGit`**: `git` is what `hostGitPath` finds (a relative path is not started); `env` is the engine's environment at this call; `provider_names` is `liveProviderNames()` (`provider_config_envs()` and the saved keys' names), or the error that stopped reading them, which refuses every call; `data_root` is what `engine_data_root` gives.
- Rust refuses more than the TypeScript. None of these is in a differential case.

| Refused | Test (`char_host_git_`) |
| --- | --- |
| `extensions.refStorage` with a value other than `files` or `reftable` | `a_ref_format_other_than_gits_two_names_is_refused` |
| a repository that borrows objects (`objects/info/alternates`) from outside its work tree and its own folder, as a `git clone --reference` or `--shared` one does, or from a folder that cannot be resolved; on Windows also a list that names a network share or a device | `objects_borrowed_from_outside_the_repository_are_refused`, `a_share_or_device_path_is_known_by_its_text` |
| the same for the objects folder `own_git` is given: it may borrow only from its own repository | `own_git_reads_no_objects_borrowed_from_outside` |
| a work tree whose own `.git` folder has a `commondir` file (git writes none there), or for which git found another common folder than that `.git` folder; linked worktrees and submodules are not affected | `a_git_folder_that_names_another_common_folder_is_refused`, `the_common_folder_git_found_must_be_the_git_folder` |
| a password prompt while a missing object is downloaded (`lazy_fetch`): `SSH_ASKPASS` is dropped and `credential.interactive` is off | `a_lazy_fetch_asks_for_no_password` |
| a `rev-parse` answer that is not three lines of UTF-8 (paths are taken as git prints them) | `a_folder_name_is_taken_as_git_prints_it` |
| a git that is not given by its absolute path | `only_an_absolute_git_is_started` |

- The config check reads the file it is given whatever lies around the folder git starts in (`char_host_git_the_config_check_does_not_depend_on_the_temporary_folder`).
- Differences: `liveProviderNames` and its 5 s cache are the caller's. `hooks: Hooks::Repository` is the TS `repoHooks`. `hold` uses `std`'s share modes, not FFI. A hooks folder made beside the data folder or in the temp folder is not removed at the engine's end (it is empty). Git's pipes are read on threads; SIGKILL follows SIGTERM as soon as git has ended, at the latest after 1 s.
- Untested on Windows: everything under `cfg(windows)` is type-checked only until the Windows CI row runs.

### report_copy (desktop/report_copy.ts)

- 27 of the 45 TS tests of `report_copy.test.ts`, in `tests/ts_report_copy.rs` (unix, real git, `bun` live with `native/fixtures/lucid-workspace/report_copy_server.ts` for https; needs `openssl`). Where the TS test asks the collector for a report, the Rust test does the collector's part with the copy and reads the copy and git's answer. `char_` tests: 12 there (a lock path that is a link, the second look at a copy a holder left, the user's `.git` after a fetch, a `shallow` file that is no list, a partial clone, a failed and a late fetch, the repository's own settings, a copy in use here, in another process and in the old folder, a pipe under a copy's name, the copy's name), 3 in the module.
- The other 18 are about code outside this module. Those of the collector and the picker are `ts_report_copy_` tests in `tests/ts_report_git.rs` and `tests/ts_repo_collect.rs` (see repo_collect): `one branch's log`, `the only branch`, `the diff`, `gh's answer`, `a repository with no commit yet`, `a file named HEAD`, `applies the user's own insteadOf`, `names a setting without its middle part`, `carries the shown address`, `is what ssh said`, `a pipe in one repository keeps neither the picker`, `an insteadOf that adds a login` and the `loginForOtherHost` table. The two `remoteAddress` tables and `an IPv6 host` are in `tests/ts_repo_activity.rs`. `host git's hooks folder on Windows` is host git's (`char_host_git_a_made_hooks_folder_is_in_the_data_folder_and_stays_empty` covers the folder on Linux). `the brief and its script` waits for the unit of the routes: only the folded record is checked (`ts_report_copy_the_brief_names_a_repository_whose_settings_are_not_read`), since `renderEngineeringBrief`, `buildPodcastScript` and `renderScript` are not ported.
- Differential (`tests/diff_report_copy.rs`, unix, `bun` live with `native/fixtures/lucid-workspace/report_copy_ts.ts`, no `node_modules` needed): copy names, the user settings taken, then fetches (full, shallow, SHA-256, a second one with prune), the empty repository, cleaning, removing the old copies, a refused fetch and pruning on two equal sets of repositories. After each step the two folder trees (paths, kinds, modes) and every file's bytes outside `objects/pack` and the lock files are equal, the config, `tips` and `shallow` that git saw during a fetch included.
- API: `ReportCopies::new(data_root, personal_base)` with `dir`, `with_copy(name, wait, work)`, `fetch_copy(&HostGit, &Fetch)`, `clean_copies(busy)` (true when a young or held copy is left), `remove_old_copies`, `empty_repo`, `prune_copies(keep, now)`; `user_settings(&HostGit, repo, timeout)`, `copy_name(repo, ObjectFormat)`, `COPY_MAX_IDLE`, `CLEAN_BUSY`, `COPY_WAIT`. All calls block. Clones of a `ReportCopies` share the queue of each copy.
- **Whoever builds a `ReportCopies`**: one per engine, and only for a `reports` group the engine owns (the TS asks `owns` and `mustOwn` in the module). `data_root` is what `engine_data_root` gives, `personal_base` is `LUCID_PERSONAL_DIR` or `~/.omp`. At the start it calls `clean_copies(CLEAN_BUSY)` and `remove_old_copies`, and `clean_copies` again after that time for as long as it says so and the group is still its own. A fetch and everything that reads the copy after it run inside one `with_copy(name, COPY_WAIT, ...)`; its error is a fetch reason like the others (`LUCID could not keep its copy: another LUCID is using it`).
- Differences: `clean_copies` sets no timer for the young copies (TS does): the caller asks again, so that each look can ask who owns the group. One copy has one user at a time among the Rust processes on a folder: beside the queue in the process, `lucid_base::common_lock::group_lock` in the copies' folder, `locks/<the copy's 64 hex digits>.lock`, never deleted. `prune_copies` and the two clean-ups leave a copy whose lock is not free, and `clean_copies` says so, as for a young one. A `locks` folder or lock file that is a link is refused (`group_lock_no_link`). The TypeScript takes no lock, so a TypeScript engine on the same folder is not held off. `remove_old_copies` compares the two folders by their real paths, and an old folder that holds `locks` stays. A new copy's `HEAD` is renamed into place: the empty repository is made without a lock, and another process's git never finds it half written. A file system error reads as Rust words it; the refusal of a link is the TS text. Users who wait for one copy are not promised their turn in the order they came.

### leftover_reaper (desktop/leftover_reaper.ts)

Ported here first, now in `lucid-base` together with `child.rs`. See its `PORTING.md`.

### fleet_resources (desktop/fleet_resources.ts)

- 13 of 13 TS tests; differential cases for `push_sample` + `lane_admission` and `mem_pct_of`.
- API: `mem_pct_of`, `pressure_of`, `push_sample(&mut Vec, sample)`, `hot_ms(history, metric)`, `lane_admission(history)`. Snapshots are `lucid_base::system_profile::SystemSnapshot`.
- Differences: the optional window, line and sustain parameters are not exposed (every TS caller passes the constants). `push_sample` trims the caller's buffer instead of returning a copy. Times are `i64` ms. Free memory above the total reads as 0% used, where TS gives a negative percent; both admit the lane.

### fleet_boards (desktop/fleet_boards.ts)

- 19 of 19 TS tests. `char_` tests: 5. Differential cases: 50 operation scripts of 30 steps, stored files, request bodies and the written bytes (identical).
- API: pure `create_board`, `rename_board`, `remove_board`, `move_board`, `add_agents`, `drop_agents`, `set_layout`, `prune_boards` returning `Result<Boards, BoardsError>` (`Display` is the TS refusal text); `parse_agents_body`, `parse_prune_body`, `parse_boards`, `is_agent_key`; `BoardsStore::{open, read, update}`. `Boards::default()` stands in for `emptyBoards()`. `isBoardLayout` has no public counterpart: no TS caller outside the module uses it, and `parse_boards` checks layouts itself.
- Writes use `lucid_base::atomic_file` (temp file, fsync, rename, 0600).
- The wire types of the same data for clients are in `lucid-api/src/fleet.rs`; the renderer rules in `lucid-ui/src/areas/fleet/model/boards.rs`. Neither is the engine store.
- Differences: one update runs at a time in the process, across all stores (TS relies on its single thread), so `change` must not call `update`. Read and write failures are `BoardsError::Io` where TS throws. The file is read non-blocking, regular files only, at most 16 MiB. A lone surrogate in the file becomes U+FFFD (TS keeps it).

### lane_runtime (desktop/lane_runtime.ts)

- 9 of 11 TS tests (one of them runs on Windows only). Not ported: `without the overlay omp would pick no LUCID interpreter at all` (asserts omp's own settings loader, a TypeScript library) and `one holder record that cannot be read...` (`HolderPool` of `desktop/lane_holder.ts`, not ported). Tests that loaded omp's settings check the overlay text and the interpreter it names. `char_` tests: 6.
- Added dependency: `sha2` (already in the workspace through `lucid-relay-client`), for the build key.
- API: `LaneRuntime::{new, for_engine, key, dir, prepare, map_path, map, holder_in, cleanup}`, `install_resources`, `python_overlay_yaml`, `PYTHON_OVERLAY`. All calls block. The log sink is required (a library does not print).
- The build key, the file list, the overlay and the mapping match the TS on the differential cases, so both engines share copies.
- **Whoever ports `HolderPool`**: `cleanup` must not be called when any holder record cannot be read (TS `cleanupRuntimes` returns null).
- Differences: on Windows `/` separates as `\` does when a path is matched against the install folder (`char_lane_runtime_a_doubled_separator_stays_inside_the_copy`). An environment value that is not Unicode is passed through unmapped. `LaneCommand`'s `Debug` prints no argument or environment. The `icacls` failure message quotes stdout, not stderr, and the call is bounded at 5 minutes. After a failed copy each caller already waiting in `prepare` tries the copy again, one after the other; TS callers share one promise and get its failure.
- The Windows CI row runs the mapping tests and the `icacls` grant test.

## Third batch

Same layout as the second batch: `tests/ts_<module>.rs`, `diff/cases_<module>.ts`, `tests/diff_<module>.rs`. No new dependency.

### write_claims (desktop/write_claims.ts)

- 9 of 9 TS tests. On Linux the TS suite passes 8: `Windows paths compare case-insensitively with either separator` fails there, because `path.resolve` is POSIX even when the constructor gets platform `win32`. Here the path rules (`PathRules`) follow the constructor, so the test runs on every host; on the host's own rules, the production case, nothing differs.
- `char_` tests: 8. Differential: 420 `normalizeCheckoutPath` inputs, 60 scripts of 20 zero-wait acquires and turn ends, 24 refusal texts.
- API: `WriteClaims::{new, with_rules, set_is_running, acquire, end_turn}`, `write_refusal`, `normalize_checkout_path`, `WRITE_WAIT_MAX`, `Claimant`, `WaitView`, `Held`, `HeldWhy`, `WriteVerdict` (serializes to the TS `{ held, on, file, why }`).
- `acquire` blocks the calling thread (the TS returns a promise). Callers run it off the UI thread.
- `normalize_checkout_path` belongs to `desktop/checkout_owners.ts`, which is not ported; whoever ports it should move the function there.
- A caller whose own turn ends at any moment of `acquire` claims nothing and is not let through. The verdict is `ended`, without `on` when nobody holds the file (`Held::on` is an `Option`; `char_write_claims_a_turn_that_ended_is_not_told_to_write_when_nobody_holds_the_file`).
- Differences, all from real threads where the TS has one:
  - `on_wait` and the running probe are called outside the lock, so either may call back into the claims.
  - When several waiters wake on one `end_turn`, which gets the file first is unspecified (TS: in the order they started waiting).
  - `set_is_running` keeps the first probe (TS: an assignable property).
- Untested: `cfg(windows)` as the host (`PathRules::HOST`); the Windows rules themselves are tested on Linux.

### git_sweep (desktop/git_sweep.ts)

- 18 of 18 TS tests. `char_` tests: 7. Differential: 4000 generated command lines through `gitSweeps` (none with a continued line), 300 `sweepDecision` inputs.
- The module runs no git and deletes nothing: it parses a command line and words a refusal.
- API: `git_sweeps(&str) -> Vec<GitSweep>`, `sweep_decision(&[GitSweep], &Owner, &[DirtyFile]) -> Option<String>` (`None` allows, `Some` is the reason; TS `{ block, reason }`), `SweepKind`, `Owner`, `DirtyFile`.
- `Owner` belongs to `desktop/checkout_owners.ts`, which is not ported; whoever ports it should move the type there.
- Command lines:
  - Redirections (`2>&1`, `>f`, `&>f`), comments and a backslash at the end of a line are read as the shell reads them (`char_git_sweep_a_redirection_is_no_path_and_no_argument`, `..._a_comment_is_not_read`, `..._a_continued_line_is_one_line`).
  - `sweep_decision` quotes the refused command only when it is plain words, flags and paths, else it names the kind of sweep (`char_git_sweep_the_refusal_quotes_only_plain_commands`). `GitSweep`'s `Debug` prints no part of the command line (`char_git_sweep_debug_does_not_print_the_command_line`).
- A command word that is a JavaScript `Object` member (`constructor`, `toString`, `__proto__`) is an ordinary program name.
- `tests/ts_git_sweep.rs` pins which command lines count as a sweep.

### agent_folder (desktop/agent_folder.ts)

- 42 of 45 TS tests. The other three test `rekeySessions` (`desktop/sessions.ts`) and `relocateLaneLedger` (`desktop/timeline.ts`), which are not ported yet; the host trait takes both. On Linux the TS suite passes 43 of 45: two tests expect backslash spellings of a POSIX folder, which only a Windows folder gets. Their Rust ports expect them on Windows only.
- `char_` tests: 22, and 47 in `tests/agent_folder_steps.rs`. Differential: `samePathKey`, `within`, `rebase`, `pathSpellings`, `repointText` (700 texts), `isAgentFile`, `treeDiff`, `repointState`, `unsafeFolder`. Its generator imports the TS module, so it needs `bun install` at the root and in `desktop/`.
- API: `FolderChanges::{run, progress, cancel}`, `recover_folder_change`, the `FolderHost` and `FolderJob` traits (everything outside the folder: lanes, Main, settings, jobs, sessions, ledger, journal, audit), `check_folder_change`, `unsafe_folder` with `Places`, the path helpers, `agent_files`, `rewrite_agent_files`, `tree_diff`, the journal functions. `CLONE_ROOT` is a constant here (`desktop/workspace.ts` is not ported).
- `run` blocks its thread; `progress` and `cancel` are called from another one. A stop that `cancel` accepts always stops the change.
- **Whoever implements `FolderHost`**:
  - `update_state` must change the settings and the jobs in one step against every other writer of either file, and store both or neither.
  - `lock` is `lock_folder_changes(&folder_lock_path(data_root))`: one file beside the journal.
  - The journal is `folder_journal_path(data_root)`. `old_journal_notice(home)` says where an earlier version left one; it is shown and never acted on.
  - What `recover_folder_change` answers (`Recovered::done`) must be shown to the user, not only logged: it names every folder, worktree and file that was left behind or could not be changed. Then call `recovery_shown`: until then the answer comes again at every start, and no copy or move runs. When recovery waits for a drive, it says so at every start until the drive is back.
  - `worktrees_left`, `stage_left`, `leftover` and `unchanged` of a finished change must be shown too; no UI knows the first two yet.
- The module doc of `agent_folder` lists every step, what is on disk after it and what the next start does there. `steps_a_stop_anywhere_leaves_a_whole_folder_that_lucid_points_at` stops a change before and after each call it makes, then also stops the recovery.
- Another engine with the same data root may read the journal, so its fields are fixed: `ts_agent_folder_the_journal_round_trips_through_its_file` lists them. The copy lies one level down in the stage folder, beside the marker; a stage laid out in another way is named and left alone.

What decides whether a folder may be used, each refusing when it cannot be answered: the mode; a full path for both folders; the machine's home and system folders (`Places`); `unsafe_folder`; what is at the new folder and whether it is empty; what `.git` is, for a copy; the lanes and their folders and statuses; Main's folder, the saved folder and whether Main is busy; the stop of Main's agents; the journal write; the stage folder.

Refusals:

| Rust does | Tests (`char_agent_folder_`) |
| --- | --- |
| folders are also judged with links resolved; one that cannot be resolved is refused | `a_link_into_an_owned_folder_is_judged_by_where_it_leads`, `the_same_or_a_nested_folder_reached_through_a_link_is_refused`, `a_home_that_resolves_into_a_system_folder_keeps_its_children` |
| a lane or Main reaching the folder through a link counts; so does a lane status or folder it cannot read | `a_lane_or_main_working_through_a_link_counts`, `lanes_that_cannot_be_listed_or_read_refuse` |
| unknown home or system folders refuse every change; a temp folder exempts only when it is a full path, not a root, and does not hold the home folder; `..` is normalized before judging | `unknown_home_or_system_folders_refuse_every_change`, `a_protected_folder_variable_that_is_not_text_is_unknown`, `a_temp_folder_that_is_not_one_gives_no_exemption` |
| a folder that cannot be looked at or listed refuses; recovery keeps its journal | `a_folder_that_cannot_be_looked_at_is_refused`, `recovery_keeps_the_journal_when_it_cannot_tell` |
| a `.git` that is neither folder nor file is not copied | `a_copy_is_refused_when_what_git_is_there_cannot_be_told` |
| copied folders keep their mode (unix) | `a_copy_keeps_a_private_folder_private` |
| a move by copy keeps an old folder in which anything changed, or a lane started, after the copy; it is renamed aside, checked there, then deleted | `a_move_by_copy_keeps_an_old_folder_that_changed_after_the_check`, `steps_the_old_folder_is_kept_when_anything_in_it_changed`, `steps_the_old_folder_is_kept_when_a_lane_starts_in_it_during_the_copy` |
| before the old folder goes the new one is compared with what was copied, and each old entry is deleted only while its copy is there; what is not in the list stays. While the new folder is not whole, no message asks for the old one to be deleted | `steps_the_old_folder_stays_while_the_new_one_is_not_whole`, `steps_a_file_written_into_the_old_folder_after_its_check_is_kept`, `steps_a_stopped_recovery_asks_for_no_folder_to_be_deleted` |
| recovery leaves a stage folder beside a protected folder alone | `recovery_leaves_a_stage_beside_an_owned_folder_alone` |
| one change at a time for one data root: a lock of the operating system covers the whole change and the whole recovery; a copy or move waits until an unfinished one is recovered | `steps_the_lock_is_held_from_the_first_step_to_the_last_and_during_recovery`, `steps_an_engine_that_starts_during_a_change_leaves_it_alone`, `steps_recoveries_that_race_a_move_lose_no_file`, `steps_a_second_change_of_other_folders_waits_its_turn`, `steps_a_change_waits_for_the_recovery_of_an_earlier_one` |
| the journal names the process that makes the change and when it started; the change of one that still runs, or of which that cannot be told, is left alone, and a journal of another change is not overwritten | `steps_the_change_of_a_process_that_still_runs_is_left_alone`, `steps_a_journal_of_another_change_is_not_overwritten` |
| recovery can be stopped at any point and run again, and its answer comes until it was shown | `steps_recovery_can_run_again_until_its_answer_was_shown` |
| when both folders are there after an interrupted rename, both are named | `steps_a_move_that_may_have_happened_names_both_folders` |
| the stage folder carries the change's id in a marker file that is deleted last, and only a stage with it is deleted; one without it is named. Of its content only what still is a copy goes | `steps_recovery_keeps_a_stage_folder_lucid_did_not_make`, `steps_a_stage_without_its_mark_is_named_whatever_the_step`, `steps_a_stage_folder_that_cannot_be_removed_is_named`, `steps_recovery_deletes_nothing_the_user_put_beside_or_into_the_copy` |
| temp files of a rewrite carry the change's id, and recovery removes one that a stop left | `steps_recovery_removes_the_temp_files_of_a_stopped_rewrite` |
| after a failed state write LUCID stays on the original; the copy is taken back into the stage before it is deleted, and named if it stays | `steps_a_failed_state_write_after_a_copy_leaves_lucid_on_the_original`, `steps_a_copy_that_cannot_be_taken_back_is_named_and_not_used` |
| recovery finishes a move by copy only while the copy still matches the original (times may differ by 2 s, the step some drives store them in); it names what is left and what it could not change | `steps_a_copy_that_no_longer_matches_is_not_what_lucid_points_at`, `steps_a_drive_with_coarse_times_still_holds_the_same_copy`, `steps_recovery_names_the_worktrees_and_files_it_could_not_change`, `steps_a_stop_anywhere_...` |
| a folder recovery needs and does not find may be on a drive that is not connected: nothing is changed, the journal stays and the user is told | `steps_recovery_waits_for_a_folder_that_may_be_on_a_drive_that_is_away`, `steps_a_folder_that_is_gone_for_good_does_not_block_changes_forever`, `steps_an_interrupted_undo_does_not_wait_for_folders_it_removed` |
| a journal that cannot be read, or that this version does not know, stops a copy or a move and is told; it is not forgotten | `char_agent_folder_a_journal_that_cannot_be_read_blocks_a_move_and_is_told` |
| a folder that is itself a link is not moved, and a link is not taken as the new folder | `steps_a_link_is_not_moved_in_place_of_its_folder`, `steps_a_link_is_not_taken_as_the_new_folder` |
| after a move git's worktrees are tied to their new places without running git: those of the folder and of every repository in it, submodules' and bare ones included, and only where the worktree and its record name each other. The folders of the others are in `worktrees_left`, one that is not there now included | `steps_a_worktree_record_that_names_another_folder_writes_nothing_there`, `steps_a_moved_worktree_changes_only_a_record_that_names_it`, `steps_worktrees_with_relative_paths_or_inside_the_folder_are_repaired`, `steps_worktrees_deeper_in_a_moved_folder_are_repaired`, `steps_a_worktree_with_an_odd_name_is_repaired`, `steps_a_worktree_that_is_away_during_a_move_is_named` |
| a submodule is not moved out of its repository alone | `steps_a_submodule_moves_and_copies_with_its_repository_but_not_alone` |
| a folder that holds a worktree or submodule a copy would share with the original is not copied | `steps_a_copy_that_would_share_a_worktree_is_refused` |
| a repository whose settings name its work folder (`core.worktree`) by a full path or outside the folder is not copied | `steps_a_copy_whose_git_would_work_elsewhere_is_refused` |
| the original's worktree records are taken out of a copy before it lands, so nothing in the new folder is deleted | `steps_a_worktree_made_in_the_new_folder_survives_recovery` |
| the stage folder is private while the copy runs | `steps_the_folder_a_copy_is_built_in_is_private` |
| read-only folders in a copy, or in the old folder of a move, do not stop their removal | `steps_a_copy_that_cannot_land_is_removed_read_only_folders_included`, `steps_a_move_by_copy_removes_read_only_folders_too` |
| in a move by copy every file and folder is synced to disk before the old folder goes | none: a lost write cannot be staged here |

Other differences:

- Files are copied one at a time (TS: 32 at once).
- The worktree repair needs no git, so a move with no git installed goes through with it.
- The answer to a second change is `Another folder change is running. Wait for it to finish.` whatever its folder.
- A copy does not touch the settings or the jobs (TS reads both and writes neither).
- A name that is a JavaScript `Object` member (`constructor`) is neither an instruction file nor a skipped folder.
- An entry whose name is not Unicode refuses the copy with its own message.
- A move to another volume and a copy make new files: hard links between files become separate files, and extended attributes and access lists are not carried over. After any move a link that names the old folder by a full path leads nowhere.
- A folder that may not be moved for want of rights says so; the message about a program that has it open is for Windows (`steps_a_folder_that_may_not_be_moved_says_which_rights_are_missing`).

Untested: on Windows, what `tests/agent_folder_steps.rs` covers (it is for unix; the Windows CI row runs `tests/ts_agent_folder.rs`); the macOS case folding, a real second volume (the tests make the rename fail with `CrossesDevices`), a real drive with coarse times (the tests change the times of the copy).

### repo_activity (harness/brief/repo_activity.ts)

- 30 of 30 TS tests (the `test.each` rows are one Rust test), and the tests of `desktop/report_copy.test.ts` about `remoteAddress`, `plainReason` and unread parts, fed by hand where the TS collects from a repository. Assertions on `renderEngineeringBrief` belong to `engineering_update.ts`, which is not ported; the Rust tests check the folded records instead. `char_` tests: 6. Differential: `parseRemoteUrl`, `remoteAddress`, `plainReason`, `clean`, `cleanCode`, `parseCommits`, `parsePrJson`, `buildRepoActivity`, the annex and `foldActivity`.
- API: `parse_remote_url`, `remote_address`, `plain_reason`, `without_user_info`, `parse_commits`, `parse_pr_json`, `build_repo_activity`, `clean`, `clean_code`, `render_repo_activity_annex`, `fold_activity`, with their records. `EngineeringUpdate`, `UpdateItem` and `ActivityLine` are the records of `engineering_update.ts`; `parseGitChanges` of `change_graph.ts` is a private function here. Whoever ports those modules should take them over.
- `RemoteAddress::address` borrows from the input, and its `Debug` does not print it.
- Differences: `build_repo_activity` also drops user info, query and fragment from the URL it is given, where the TS leaves that to its caller (`char_repo_activity_a_remote_url_is_kept_without_user_info_or_query`). `plain_reason` puts `shown` in literally, a `$` in it included (`char_repo_activity_a_reason_takes_the_shown_address_as_it_is`). A PR number that is not a whole number drops the entry; line counts past `u64` saturate; a string cut inside a surrogate pair ends in U+FFFD. `remote_address` neither shows nor fetches an address with an `@` after its host, or an ssh one with a `?` or `#` there, so `shown` never holds any of the three (`char_repo_collect_an_address_with_a_login_after_its_host_is_not_shown_or_fetched`; `tests/diff_repo_activity.rs` states which recorded cases this changes).

### repo_collect (desktop/repo_collect.ts; "Git in reports", ADR-0851)

- 13 of 13 TS tests of `repo_collect.test.ts` (`ts_repo_collect_`, `tests/ts_repo_collect.rs`), 12 of 12 of `report_host_git.test.ts` (`ts_report_host_git_`, `tests/ts_report_git.rs`), and those of `report_copy.test.ts` about the collector and the picker (see report_copy). `char_` tests: 29 there, 1 in the module (a copy another process holds). The https cases run `report_copy_server.ts` and need `bun` and `openssl`.
- Differential (`tests/diff_repo_collect.rs`, unix, `bun` live with `native/fixtures/lucid-workspace/repo_collect_ts.ts`, no `node_modules` needed): 22 generated folders (repositories, and some that are none) and one path that is gone, with a fake `ssh` as their remote and a stand-in `gh`; four reports, new commits after the first. Each repository's `RepoActivity` JSON, the audit events, the picker, and the folder and arguments of every `gh` run are equal.
- API: `ReportCollector::{collect_repo_activity, gh_available}`, `list_report_repos`, `report_repo_paths`, `add_report_repo`, `window_diff`, `reachout_audit_events`, `login_for_other_host`, `drop_git_vars`, `report_period`, `period_start`, and the `ReportHost` trait. All calls block.
- When `branch_tips` cannot read the ref files, after one retry, the report has the gap `could not read its branches` beside what git listed, so no repository is reported as having no branches for that reason, and the picker gives no date (0, unknown) where the TS dates what it could read (`char_repo_collect_refs_that_cannot_be_read_are_said`, `ts_report_copy_a_pipe_in_one_repository_keeps_neither_picker_nor_other_entries`).
- Git on the user's repository goes through `host_git`; the origin is fetched into the copy `report_copy` keeps, and the fetch and every read of the copy run inside one `with_copy`. A report first removes the copies of repositories that are neither listed nor picked.
- **Whoever implements `ReportHost`**: `copies` is the engine's one `ReportCopies` (see report_copy for who builds it and what it calls at the start); `data_root` is what `engine_data_root` gives; `provider_names` is every env name Settings > Providers configures and every saved key, or the error that stopped reading them, and then no git runs; `update_report_repos` is one step against every other writer of the settings; `clone_repo` is `cloneRepo` of `desktop/workspace.ts` (not ported). The collector writes no audit record: each event goes to `emit`.

Refusals:

| Rust does | Tests (`char_repo_collect_`) |
| --- | --- |
| an address with a login after its host is neither shown nor fetched (see repo_activity) | `an_address_with_a_login_after_its_host_is_not_shown_or_fetched` |
| reading the user's repository opens no transport | `no_git_fetches_missing_objects_on_its_own` |
| `gh` keeps an inherited `GIT_*` variable only when it says how to reach a remote or where the user's settings are | `inherited_git_variables_do_not_reach_git` |

Other differences:

- With no git, an entry's `notRead` is `git is not installed` (TS: the sentence of `gitExe`).
- Log gaps of several branches come in the order of the branches (TS: as the calls end).
- A copy another LUCID uses for 60 s is a fetch reason (`LUCID could not keep its copy: another LUCID is using it`) and, as with any copy that cannot be kept, the fetch is audited as failed.
- `gh` output is cut off at 16 MiB.
- The default `ReportHost::git` searches PATH only. Git for Windows outside PATH (`gitExe` of `harness/runs/sandbox_exec.ts`) is ported in `lucid-engine` (`src/usage/git_exe.rs`), whose host of the report routes takes it from there.

Untested: every `cfg(windows)` path. The tests with a fake `gh` or `ssh` run on unix only.
