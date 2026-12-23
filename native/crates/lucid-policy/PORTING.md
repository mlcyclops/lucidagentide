# lucid-policy porting notes

Rust port of policy modules from `desktop/*.ts`. Library only, no async.

| Rust module | TS source | blob sha |
| --- | --- | --- |
| account_policy | desktop/account_policy.ts | e088ef97273592e7f98702a76ba6b2a101dd68af |
| gate_audit | desktop/gate_audit.ts | 9bae2d3dc0e19acae5e217fb96bf24a4cd76d953 |
| incident_report | desktop/incident_report.ts | 883276a7e0bb2f8627e88ebb8700742ea2a84aa9 |
| judgment_policy | desktop/judgment_policy.ts | bf455d343fd81b31afc1aca9420d13452d55f1ce |
| lockdown_route | desktop/lockdown_route.ts | 81751c9cef35ca0d374413be096f840a65d361ea |
| network_whitelist | desktop/network_whitelist.ts | 7069aa69abeba6b885c2c86914908be54573dd5f |
| sandbox_control | desktop/sandbox_control.ts | 973fe5e52b723187e23f87935dd2e0710cb08ce9 |
| incident_store | desktop/incident_store.ts | d8e5ac66a09fd279b03a761bfd212687ecb34f73 |
| managed_config | desktop/managed_config.ts | 3e98a3412a004fa0be8e363a017eafd86246c579 |
| egress_policy | desktop/egress_policy.ts | 955e8e9aa020ae7a11414f845ea85a63b7a4577f |
| exec_policy | desktop/exec_policy.ts | f7fc136533e7ecd46a41437510b5921722ff91b3 |

`network_whitelist` and `egress_policy` follow commit d107cf160c80ba38b1988cea72b0b92f2c2368c7 (the network rules of ADR-0843), not the copies under `desktop/` on this branch. Their differential fixtures are generated from that commit: put its two files in place of `desktop/network_whitelist.ts` and `desktop/egress_policy.ts`, run `bun native/crates/lucid-policy/diff/gen.ts`, then restore them. The rules as data are in `native/fixtures/policy_cases/`.

Extra non-TS modules: `fsread` (private bounded file read), `json` (public, JSON.parse-compatible reader; the tests use it) and `jsutil` (private JS-semantics helpers: `\s`/trim set, UTF-16 slicing, Number() and toString, JSON.stringify quoting, ordered pretty printer, Math.random).

## Naming and types

TS `fooBar` is `foo_bar`; interfaces keep their name with snake_case fields; string unions are enums with `as_str()` and `FromStr`. Inline unions got names: `AccountKind`, `IncidentProcessAction`, `IncidentLog`, `SwitchTarget`, `ActiveRow`, `KeepIdentity`, `MxcView`, `SkippedEntry`. TS `number` is `f64` except incident times and pids (`i64`) and the whitelist `version` (`u32`). Defaulted TS parameters (`Date.now`, `Math.random`, `homedir()`, env) are explicit, except `HomeArg` homes in incident_store (None means the OS home). `unknown` inputs become `&str`/`Option<&str>`, or `json::Value` for the sanitizers.

## Dependencies

- `regex`: the 12 redaction rules and a few JS regexes; keeps the rules as patterns instead of hand-written scanners.
- `lucid-attach` (`ATTACH_LIMITS`), `lucid-base` (`mcp_catalog`, `exe_path`, `atomic_file`): the TS imports of the same modules.
- `serde_json` (already a workspace dependency): `lucid_base::mcp_catalog::normalize_org_catalog` takes its `Value`; managed_config converts the `mcpCatalog` subtree.
- JSON, URL host parsing, IPv4/IPv6 and ISO dates are std-only code.

## Kept quirks (TS behavior reproduced)

- account_policy: an OAuth identity literally named `unknown` collapses to the null identity. `""` is falsy for `legacyKey`, `activeId`, `identityKey`. `keyLast4` slices UTF-16 units. `validAccountName` counts UTF-16 units and uses the JS whitespace set (U+FEFF yes, U+0085 no).
- gate_audit: `Some("")` option id means "turn ended".
- judgment_policy: any non-string or unknown value parses to `none` (`parse_judgment_provider(Some("none"))` is also `none`).
- lockdown_route: `http_host` follows `new URL()` (userinfo, ports, `\`, IPv4 number forms, IPv6 compression, punycode).
- incident_report: `incident_id` for an unrepresentable date is `unknown time-xxxx`. Log tails and the issue body clip by UTF-16 units. `issue_url` uses URLSearchParams encoding.
- incident_store: ids must match `^[0-9TZ]+-[0-9a-z]{4}$`; every field is validated on read and the report is rebuilt, never read from the `.md`.

## Deliberate divergences

- Lone surrogates cannot exist in Rust strings: a clip that cuts a surrogate pair gives U+FFFD (TS gives a lone surrogate); a `\ud800` JSON escape reads as U+FFFD (TS keeps it).
- Dates past +-8.64e15 ms: TS `toISOString` throws RangeError; Rust returns `unknown time`.
- `set_posture`: a `None` patch field means "key absent"; TS `{allowAll: undefined}` would reset to the default.
- `SandboxControlView.folders_locked` is `bool` (TS `!!`); the input keeps `Option<bool>`.
- Case-insensitive redaction uses ASCII folding for the keyword rules (as JS `/i` without `u`); the home-path rule uses Unicode folding (regex crate).
- `list_incidents` reads names sorted (node uses OS order) before the stable newest-first sort.
- URL hosts are mapped to ASCII with UTS46 by the `idna` crate (see Hardening below).
- incident_store paths use `std::path` lexical resolve; Windows-specific `path.resolve` rules are not reproduced.
- `default_whitelist_path()` replaces the `~/.omp` constant; `load_whitelist`/`save_whitelist` take the path.

## managed_config

The policy stays the parsed JSON (`ManagedConfig`, an object or an array, as `fileConfig` adopts both) and each helper reads it with the TS rules: truthiness for `lock`, `disableDangerMode`, `requireIsolation`, `asksageOnly`; literal comparison for `requireFips`, `allowServe`, `enabled`. TS defaults that read the live policy are explicit `mc` parameters; `managed_config()` is the live value. `__resetManagedCache` has no port: tests use `load_managed_config`, `policy_damaged` and `require_fips_by` with explicit `PolicyPaths` and `RegistryPolicy`.

Kept quirks:

- `LUCID_MANAGED_CONFIG` (which a non-admin can set) is read before the machine file and replaces it; only `requireFips` is OR-ed over every source (ADR-0473).
- A policy file with a UTF-8 byte order mark is malformed (`JSON.parse` rejects it), so the machine runs unmanaged; `managed_policy_damaged` names it.
- A malformed, unreadable or non-admin-writable file runs unmanaged and is reported only by `managed_policy_damaged`.
- An array policy counts as managed (a LAN relay bind is refused) and sets nothing.
- `managedWorkspaceRoots([""])` is `Some([])`.
- `deniedHosts`/`denylist` entries that are not strings never match.

Deliberate differences (all refuse, none allow more):

- Where the TS throws on a value of the wrong type (`models.denied`/`allowed`, `allowedEmailDomains`, a relay allowlist entry), the helper returns the refusal. `PolicyList::Malformed` marks such a list for egress and exec.
- A policy file over 64 MiB, or a policy file or GPO `Json` value nested deeper than 512, is not evaluated (TS reads it). If it passes the trust check, the strictest policy stands in for it: allow-all off, isolation and FIPS required, and the host, command and model lists refuse. It is reported as damaged. `require_fips_by`, which has no trust check, counts such a file as requiring FIPS.
- The policy file is opened once (`O_NONBLOCK`, then `fstat` on the handle), so a FIFO cannot hang the start and the trust check and the read see the same file.
- `reg.exe` output is capped at 1 MiB (node's default `maxBuffer`) and 4 s.

Windows only and untested here: `machine_policy_path` (`ProgramData`), the `reg.exe` read, `is_absolute` for drive paths, and the lack of a mode check.

## network_whitelist and egress_policy

With no home folder and no explicit path, the live functions read both stores as unreadable: every host asks and both toggles are off. `engine_data_root` gives no root when neither an explicit home nor a home folder exists.

`managed` is the typed `ManagedEgressPolicy`; `egressDecide` is `decide_egress` and the live `egressDecisionDetailed` is `egress_decision_detailed`. The load and save functions take the path, `writeStoreFile` is private behind `save_whitelist` and `save_egress`, and `extract_host` is `normalize_host`. A store's `unreadable` mark is a `bool`. `managedHostProblem` returns `Option<ManagedHostProblem>`.

Stricter than the TS:

- An egress file with a list entry that is not a string, or over 1 MiB, is unreadable.
- A store file that is not a regular file is unreadable, and a FIFO does not block the read.
- A store file nested deeper than 512 is unreadable, as is a whitelist file over 64 MiB.
- `ipv6_groups` puts a group that is not wholly hex in no address range.

## exec_policy

The regexes are the TS ones with JS classes spelled out; the `regex` crate has no lookahead, so the `rm -rf` pattern is split (`rm_force_delete`, each segment tested once). The base64 decoder for `powershell -enc` is std only. `ExecStore` fields are plain lists (TS optional keys); `denyPrograms` is written only when non-empty. `ExecClass`'s `Debug` omits key and reason, which quote the command.

Deliberate differences (all gate more):

- A managed `denylist` that is not a string list sets `ExecStore::managed_unreadable`: every call, safe ones included, prompts or blocks.
- A store file that is not an object, has a program list that is not an array of strings, is not a regular file or is over 1 MiB is the empty store.
- The store file is written by temp file and rename, mode 0600.
- A command over 64 KiB is not analysed: T4, always prompts, keyed by its program so the denylist still applies.
- Past 64 pipes into an interpreter, a command is no longer checked for passing data only and is treated as passing code. Each such check reads on into the rest of the text, so this and the size bound keep the time linear.

Other differences:

- With an unreadable denylist a person can approve an attended ask; in TS the ask fails.
- `officecli constructor`, `toString` and `__proto__` are rated T3, like any unknown subcommand.

`managed_denied` is the check a caller of `loop_verdict` makes first.

Some classifications are kept as in the original, each with a test (`char_exec_policy_kept_as_in_the_original`).

## Not ported

- `auth_vault` appliers tested next to account_policy (bun:sqlite).
- `LUCID_DATA_ROOT`/`homedir()` argument defaults (see above).

## Test map

Test's TESTMAP.md and `tests/notes_*.md` hold the per-test mapping (account 13+3 ignored, gate_audit 3, incident_report 10, judgment 12, lockdown 28, network 25, network_cases 5 (the shared case file), network_store 15, sandbox 14, incident_store 16 characterization, plus `differential.rs` over `tests/fixtures/differential.json`, regenerated by `bun native/crates/lucid-policy/diff/gen.ts`).

## Hardening and review follow-ups

- Incident files are created with mode 0600 at open time (`OpenOptionsExt`, unix). The incident tmp file is 0600 and removed when the rename fails. TS wrote then chmod-ed.
- `os_home` and `default_whitelist_path` use `std::env::home_dir()` (HOME with passwd fallback on unix, USERPROFILE on Windows), as node `os.homedir()`; not deprecated on this toolchain (1.100).
- `redact`: the key=value rule counts its 8-character minimum in UTF-16 units like JS (done in a closure, the class matches with `+`).
- `http_host` delegates domain to ASCII to the `idna` crate (WHATWG config: non-transitional UTS46, CheckBidi, CheckJoiners, no STD3); errors return None (callers deny). Percent-decoding, forbidden code points, IPv4 and IPv6 stay local.
- `whitelist_match`: a project that is empty after normalizing (`/`, spaces) is no project.
- `expand_policy_path` returns None when the result is empty after trimming (TS `!path`).
- Not differentially checkable (real fs): `load_whitelist`, `save_whitelist`, `write_judgment_overlay`, `atomic_write` and the incident_store file functions are covered by temp-dir tests only; the differential fixture cannot see key order or null-vs-absent, so file bytes are asserted in those tests.
- The fs functions above are not differentially checkable via `differential.json`; their bytes are pinned by `tests/files.rs` against `fixtures/files.json`, generated from `diff/files.ts`.
- Documented, not fixed: incident times and pids truncate to `i64` (a fractional `at` loses its fraction and can reorder; pid 1e20 saturates); incident dir `""` means the cwd where TS `!dir` means no folder; `report_path` is not normalized; `judgment_policy` overlay is written in place (not atomic), a crash can leave a truncated file, which the loader treats as empty (fail closed); `json` parser copies input to `Vec<char>`, caps depth at 512 and finds a repeated key by index; `url_scheme_host` accepts `file:` hosts differently from TS (`file://C:/x`), and voice engine names `constructor`/`__proto__` hit Object.prototype in TS (refusal text differs, allowed is false in both).
- The `UTF-16` quirks of account_policy (`validAccountName` units, U+FEFF/U+0085, `keyLast4`) are implemented but only ASCII is in the differential fixture.
- Dependency `idna = "1.1"`: the UTS46 mapping and validation tables are Unicode data; a hand-written approximation fell open three times in the security boundary `http_host`.
