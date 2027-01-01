# lucid-policy porting notes

Rust port of policy modules from `desktop/*.ts`. Library only, no async.

| Rust module | TS source | blob sha |
| --- | --- | --- |
| account_policy | desktop/account_policy.ts | e088ef97273592e7f98702a76ba6b2a101dd68af |
| gate_audit | desktop/gate_audit.ts | 9bae2d3dc0e19acae5e217fb96bf24a4cd76d953 |
| incident_report | desktop/incident_report.ts | 883276a7e0bb2f8627e88ebb8700742ea2a84aa9 |
| judgment_policy | desktop/judgment_policy.ts | bf455d343fd81b31afc1aca9420d13452d55f1ce |
| lockdown_route | desktop/lockdown_route.ts | 81751c9cef35ca0d374413be096f840a65d361ea |
| network_whitelist | desktop/network_whitelist.ts | 1ed74050ac18b5ac06a5bb0d1d4a8bb983914b5d |
| sandbox_control | desktop/sandbox_control.ts | 973fe5e52b723187e23f87935dd2e0710cb08ce9 |
| incident_store | desktop/incident_store.ts | d8e5ac66a09fd279b03a761bfd212687ecb34f73 |
| managed_config | desktop/managed_config.ts | 886768a58237cd7ad472fb657a953aa204ce7706 |
| egress_policy, resolved | desktop/egress_policy.ts | 07412125c37ac08b3b3543a47802bac835d704f0 |
| egress_policy (`is_local_file_target`) | desktop/local_file_target.ts | 823e8a510ae79622a5237ed411e0ccaffcaedb54 |
| egress_proxy | harness/runs/egress_proxy.ts | c59d0eaa32687e48a4143006716762c0fe23dc31 |
| address (`blockedAddress` only) | desktop/kgw_url_fetch.ts | 9899ff808c7ccf9595b47cebc7c917416c56b468 |
| store_lock (`withFileLock` as the network lists use it) | desktop/engine_vault.ts | dadd47fa8e76a865d33cb15fd58d9365b38a08ed |
| env_names | desktop/env_name_reserved.ts | 514be2530342380f01e40cc0a9329048e4df2cc6 |
| env_names | desktop/env_name_policy.ts | 5465aefcb3ace46b11224c652e093f4b0c8274c0 |
| exec_policy | desktop/exec_policy.ts | 74e11a5c12593d1c4165f6eefb07ebe1824870c9 |
| exec_policy (`starts`; `diff/starts.ts` records the original) | desktop/exec_policy.ts (`classifyStart`) | 20fc7278b708308e0431e297dc6b0073300a5855 |
| exec_policy (`starts_a_program`) | harness/omp/web_targets.ts (`isRuled`) | 19d7a890fbe56272a787e356501dea1ba675f585 |
| command_words | desktop/command_words.ts | 7de16bd36b1af6edcedfa1ca89b67e5848cf739b |
| egress_proxy (`ensure_egress_proxy`, `decision-error`, `decide_for_child`), this branch | harness/runs/egress_proxy.ts | 57fc481d49c208474145e8867400b59778d87888 |
| egress_proxy (`decide_for_child`), this branch | desktop/egress_policy.ts | 746ff56581efa61f82ddb7b6532ca0a9b76e2f44 |
| egress_proxy (`audit_sink`), this branch | desktop/egress_audit.ts | 5a6b0b92f60ce4a1e308e91976382dc097c10d56 |

`network_whitelist`, `egress_policy`, `resolved`, `egress_proxy`, `address` and `store_lock` follow commit e41333d41 (the network rules of ADR-0843 at c3bc990c8, and ADR-0857 on top), not the copies under `desktop/` and `harness/` on this branch. Their differential fixtures are generated from that commit: put its `network_whitelist.ts`, `egress_policy.ts`, `kgw_url_fetch.ts`, `local_file_target.ts` and `managed_config.ts` in place under `desktop/`, run `bun native/crates/lucid-policy/diff/gen_addresses.ts` and `bun native/crates/lucid-policy/diff/gen.ts` (which also needs the `exec_policy` sources below; its `exec_policy` section is kept as it is), then restore them. The rules as data are in `native/fixtures/policy_cases/`.

`managed_config` follows commit fe31dcd8554ae877f1af1c09e25d1e9183830ea5 (the policy file rules of ADR-0844); its differential fixtures are generated from that commit in the same way. `exec_policy` and `command_words` follow commit 24028bb3fa9ac756c7721e32b38cf9b67844a9b4 (the command ratings of ADR-0841).

Extra non-TS modules: `fsread` (private bounded file read), `json` (public, JSON.parse-compatible reader; the tests use it) and `jsutil` (private JS-semantics helpers: `\s`/trim set, UTF-16 slicing, Number() and toString, JSON.stringify quoting, ordered pretty printer, Math.random).

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column.

| TypeScript source | blob | as of |
|---|---|---|
| `harness/export/safe_export.ts` | `ecb9398635543e409e23bacf717831e33f5b33c5` | `205fee12fc` |
| `harness/memory/promotion_gate.ts` | `e297696e1a6631f001d615977cf04829494bd3f5` | `205fee12fc` |
| `harness/security/trust_propagation.ts` | `07868e8dc58a7e23d0ed6a81f2d5bb9b5322e326` | `205fee12fc` |

## Naming and types

TS `fooBar` is `foo_bar`; interfaces keep their name with snake_case fields; string unions are enums with `as_str()` and `FromStr`. Inline unions got names: `AccountKind`, `IncidentProcessAction`, `IncidentLog`, `SwitchTarget`, `ActiveRow`, `KeepIdentity`, `MxcView`, `SkippedEntry`. TS `number` is `f64` except incident times and pids (`i64`) and the whitelist `version` (`u32`). Defaulted TS parameters (`Date.now`, `Math.random`, `homedir()`, env) are explicit, except `HomeArg` homes in incident_store (None means the OS home). `unknown` inputs become `&str`/`Option<&str>`, or `json::Value` for the sanitizers.

## Dependencies

- `regex`: the 12 redaction rules and a few JS regexes; keeps the rules as patterns instead of hand-written scanners.
- `lucid-attach` (`ATTACH_LIMITS`), `lucid-base` (`mcp_catalog`, `exe_path`, `atomic_file`): the TS imports of the same modules.
- `windows-sys` (Windows only, already in the lock file): owner and access list of the machine policy file.
- `serde_json` (already a workspace dependency): `lucid_base::mcp_catalog::normalize_org_catalog` takes its `Value`; managed_config converts the `mcpCatalog` subtree.
- JSON, URL host parsing, IPv4/IPv6 and ISO dates are std-only code.

## Behavior notes

- account_policy: string lengths count UTF-16 units and use the JS whitespace set (U+FEFF yes, U+0085 no).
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

`load_policy` takes the three sources (`PolicySources`) and answers with a `Policy`: `Unmanaged`, `Managed(config)` or `Unusable { source, reason }`. `Policy::config` gives the settings that apply, which for `Unusable` are the strictest ones, so a gate that reads settings needs no check of its own; a reader that has to tell the user why matches on `Policy`. `managed_config()` is the live value, `LoadedPolicy::fips_by` is `managedRequireFipsBy`, and `attachment_retention_days` takes the `Policy`. TS defaults that read the live policy are explicit `mc` parameters.

A `ManagedConfig` is only made by loading or parsing, which gives every known setting its type or its strictest value (`rules.rs`, the TS `RULES`); null is absent and unknown keys are kept. The helpers therefore read types they can rely on. `From<ManagedConfig> for Value` gives the whole object. `group_policy.rs` reads `reg query` text, and `query.rs` asks for it (`reg.exe`, then Windows PowerShell).

The rules as data are in `native/fixtures/policy_cases/policy_file.json`; `policy_file.rs` holds the other TS tests and `query.rs` those of `policy_registry.test.ts`. `__resetManagedCache` and `__setWindowsFoldersForTest` have no port: tests pass the sources.

What the Rust code does (ADR-R009):

- The machine file counts only when nobody but an administrator can write or replace it: `owner_problem` on POSIX (`every_machine_file_owner_case`), owner and access list of the file and every folder up to the drive on Windows (`every_windows_owner_case`). `load_policy_with` takes another check, for tests whose files are the user's.
- A setting written twice, at any level, makes its source unusable (`every_repeated_key_case`).
- Group Policy: only values of the policy key itself count, and a line under it that cannot be read makes it unusable (`values_below_a_subkey_are_not_the_policy`, `a_line_under_the_key_that_cannot_be_read_makes_group_policy_unusable`).
- A policy file that cannot be opened for another reason than a missing one or a missing permission is reported with the system's text instead of node's error code.

On Windows only: `machine_policy_path`, `query::read`, `is_absolute` for drive paths. CI compares the PowerShell query with `reg.exe` on a real key there (`the_powershell_query_prints_a_key_as_reg_exe_does`).

## network_whitelist, egress_policy, resolved

`egressDecide` with `addresses` is `decide_resolved`, `addressVerdict` is `address_verdict` (an `Err` holds why), `egressDecisionResolved` is `decide_looked_up` over lists handed in and `egress_decision_resolved` over the live ones, `checkedAddress` is `checked_address`. Lookups are a `Resolver` handed in; `system_resolver` is tokio's. `updateWhitelist` is `update_whitelist` for work nobody asked for and `edit_whitelist` for a change the user makes; `recordEgress` answers `io::Result`.

What the Rust code does:

- **`NO_PROXY`** is read by the matcher of the HTTP client the Rust app uses (reqwest, through `hyper-util`), built the way reqwest builds it, so what is judged by name is what the client hands to the proxy (`the_proxy_variables_are_read_as_the_http_client_reads_them`). That client reads the variables differently from Bun's `fetch`: an entry with a port matches no host, and a trailing dot counts.
- `ProxyEnv::carries` treats `ws` and `wss` as `http` and `https`.
- **A request LUCID sends itself** gets the checked addresses (`Checked::Pinned`); pinning them in the client (`resolve_to_addrs` with no proxy) belongs to the callers, none of which is wired yet.
- An IPv6 address reads the same with a dotted or a hex tail (`an_ipv6_address_reads_the_same_with_a_dotted_tail_and_a_hex_one`). Bun's URL parser refuses a dotted tail after four groups and `::`, a spelling no resolver writes, so the 10,000 generated addresses write those in hex.
- The list lock is the one the TypeScript engine takes (`<file>.lock`, its body and its limits), so both engines keep each other out. Within one process writers also wait for one another before they take it.

With no home folder and no explicit path, the live functions read both stores as unreadable: every host asks and both toggles are off. `engine_data_root` gives no root when neither an explicit home nor a home folder exists.

`managed` is the typed `ManagedEgressPolicy`; `egressDecide` without addresses is `decide_egress` and the live `egressDecisionDetailed` is `egress_decision_detailed`. The load and save functions take the path, `writeStoreFile` is private behind `edit_whitelist`, `save_whitelist` and `record_egress` (`record_egress_at` for explicit paths), and `extract_host` is `normalize_host`. A store's `unreadable` mark is a `bool`. `managedHostProblem` returns `Option<ManagedHostProblem>`.

What the Rust code does:

- A store file is read only if it is a regular file within size and depth limits (`store_files_over_the_size_or_depth_limit_are_marked_and_a_group_must_be_hex`, `a_fifo_is_marked_without_waiting_for_a_writer`), and an egress list holds only strings (`char_egress_policy_the_store_file_round_trips_and_an_unusable_one_prompts`).
- `ipv6_groups` puts a group that is not wholly hex in no address range (first test above).
- The egress file is written from outside the crate only by recording a choice on the store as loaded (the `compile_fail` example on `record_egress_at`).
- `save_whitelist` over a file that cannot be read writes both toggles off unless the store was loaded from it (`a_store_not_loaded_from_a_file_that_cannot_be_read_is_saved_with_both_toggles_off`).

## egress_proxy

`EgressProxy::start` binds both listeners and serves them as tasks on the caller's tokio runtime; the value is the running proxy, and `stop` or dropping it ends them. `decideEgress` is `judge_target`, `normalizeHost` is `target_host`, `defaultDecide` is `live_decide` (`decide_for_child` over lists handed in), `egressBlockAudit` is `block_audit`, and `egress_proxy::dns` holds the wire format. A decision that panics is the TypeScript's decision that throws: refused with `decision-error`.

`ensureEgressProxy` is `ensure_egress_proxy(on_event, bind)`: the one proxy of the process, started once, starts one at a time, the first caller's observer kept. It decides by the live rules (`Options::live`) and takes no others (a `compile_fail` example on it); `EgressProxy::start` takes any rules, for a proxy of the caller's own. It answers the `Endpoint` (HTTP port, DNS port, `resolv.conf`) or `None`, and then nothing stays bound. `Endpoint::resolv_conf_to_bind` gives the file only when the DNS listener has port 53, the rule of `lucid_acp.ts`. `audit_sink(emit)` is the `on_event` of `desktop/egress_audit.ts`: `emit` gets a `BlockAudit` for the first refusal of each host and nothing for repeats or allowed requests; the caller writes its audit event and panel row from it. `runningEgressProxyUrl` and `stopEgressProxy` are `running_egress_proxy_url` and `stop_egress_proxy`. A proxy whose runtime ended counts as not running and is replaced by the next call.

What the Rust code does:

- **Limits** (`Limits`): 512 connections, then 503 (`one_connection_over_the_limit_is_answered_503`); 256 DNS queries waiting upstream, then REFUSED (`one_query_over_the_limit_is_refused`); 30 s for a request head (`a_client_that_does_not_send_its_head_in_time_is_closed`), 64 KiB of it, 8 KiB of a CONNECT line; 5 s to look a name up and to dial each address; 4 s for the upstream.
- **A CONNECT head is read whole** before the tunnel opens, and only what follows it goes to the destination.
- **The upstream** is the first nameserver of `/etc/resolv.conf`; with none an allowed query is refused. On Windows there is no such file: the DNS listener matters only where its `resolv.conf` is bound over a child's, which is Linux.

Nothing in the Rust app starts the proxy yet; `lucid-cli` will. The writers behind the audit sink (`emitSecurityEvent`, `recordEgressBlockView`) are not ported: the caller supplies the callback.

### This branch's TypeScript and the Rust proxy, rule by rule

The rules of this crate follow commit e41333d41 (above); the session a launcher starts is gated by the TypeScript of this branch. `tests/diff_egress_branch.rs` runs the same decisions through both, from `tests/fixtures/egress_branch.json`, which `bun native/crates/lucid-policy/diff/gen_egress_branch.ts` writes from the TypeScript as checked out:

- the grid: 83,538 decisions (153 pairs of store files, among them files with a byte order mark and with a byte that is not UTF-8; 6 policies; 91 targets). It fails when one target is allowed here and refused there (0), and it pins the decisions that are the same (78,769) and those refused only here (4,308, of the 22 kinds in its `STRICTER` list);
- the same grid with the rules of this crate alone, without `tools_gate_allows`: it pins 48 targets allowed here and refused there (`0.0.0.0` and `::` while the organization denies an address), so the test above is known to be able to fail;
- `FALLS_THROUGH`: with Allow all websites on, a whitelist entry that names the target only when read loosely (a port, a URL, another address notation) is passed over and the next rule decides: Allow all websites, the organization's lists. There the entry itself allows the target;
- 66 policy file cases (22 files, 3 pairs of store files, 6,006 decisions): the file is read by each side's own reader (`managedConfig` through `LUCID_MANAGED_CONFIG`, `load_policy` here) and decided by the proxy's default decision. 0 allowed only here, 5,882 the same, 124 refused only here; one kind shows only there, a setting written twice, which makes the file unusable here.

`tests/ts_egress_proxy.rs` is `harness/runs/egress_proxy.test.ts` one test for one (21, and 1 for a runtime that ended) apart from its tests of denied addresses, whose Rust rows are in `tests/listed_hosts.rs`, `tests/egress_unattended.rs` the refusal and audit cases of `harness/launcher/tui_unattended.test.ts` at the proxy.

| Rule | TypeScript (this branch) | Rust before | Rust now |
| --- | --- | --- | --- |
| A decision that fails | refused, `decision-error`, via `fail-closed` | a panic ended the connection, and for a DNS query the DNS listener | refused, `decision-error`, via `fail-closed` |
| An observer that fails | caught, mediation goes on | a panic ended the connection or the DNS listener | caught, mediation goes on |
| Process-wide proxy | `ensureEgressProxy`, one at a time, `null` on failure | none | `ensure_egress_proxy`, the same |
| `resolv.conf` handed to the sandbox | only with DNS port 53 (`lucid_acp.ts`) | the caller's business | `Endpoint::resolv_conf_to_bind` |
| Audit of refusals | first refusal per host, by a sink | `block_audit` only | `audit_sink` with the caller's callback |
| `allowHosts` entry | opens the host it spells out (`includes`) | also `*.name`, a port, a URL, capitals, spaces, an IPv4 block | for a child: the host it spells out |
| Whitelist entry | IPv4 address or block for a dotted address, every number decimal; name or `*.name`; an entry that does not match goes on to the next rule | also a URL or port in a name, other address notations, an IPv4 entry for an IPv6 address that carries it | for a child: as the TypeScript, an entry read loosely is passed over |
| Policy file with a setting written twice | the last one counts | the file is unusable, the strictest policy applies | unchanged |
| Organization's `allowedHosts` | holds the host itself (trimmed, lower case) | also `*.name` and blocks | for a child: the host itself |
| Target of a child | regex: lower case, port and brackets and one trailing dot dropped; refuses spaces, slashes, control characters | must be its own parsed host, at most 253 characters; refuses user info, `#`, `?`, other address notations, a port out of range | unchanged |
| Egress file that cannot be read (not JSON, not an object, lists that are not lists of strings, an always-ask entry that cannot be read) | the empty store | every host refused | unchanged |
| Whitelist file that cannot be read, or a posture that is not a boolean | the default store, Allow all websites on | every host refused | unchanged |
| `dangerMode` | any truthy value | the literal `true` | unchanged |
| Cloud metadata hosts | as any other host | only the user's exact entry opens one | unchanged |
| IP address under Allow all websites | IPv4 private ranges allowed, public IPv4 refused, IPv6 allowed | private IPv4 and IPv6 ranges allowed, every other address refused | unchanged |
| Internationalized top-level name (`xn--`) under Allow all websites | allowed | refused | unchanged |
| Always-ask and organization deny entries | the host itself | the host and its subdomains, any spelling, blocks | unchanged |
| Whitelist entry with a scope or call budget that cannot be read | scope `always`, no budget | left out | unchanged |
| Reason of a refusal | `prompt-not-auto-allowed` | the same, with the question after a colon when an address asks; `refused: ...`; `lookup-failed` | unchanged |
| Name allowed by itself | dialed by name; while the organization's denied list holds an address, looked up once, checked against it, those dialed | looked up once, decided again with its addresses, those dialed; a failed lookup is 403 | the same; a name of `allowHosts` is judged by the organization's denied addresses only (below) |
| Allowed DNS query | sent on and answered as received; while the organization's denied list holds an address, denied addresses, SVCB and HTTPS records left out | rebuilt; the answer must be to that query; addresses that would be refused are left out; SVCB, HTTPS and ANY answered empty | the same; of an `allowHosts` name only the organization's denied addresses are left out |
| DNS query that is not one plain question | name read from the first question | refused | unchanged |
| Upstream DNS server | first system server, else `1.1.1.1` | first of `/etc/resolv.conf`, else allowed queries are refused | unchanged |
| Limits | 64 KiB head | also 512 connections, 256 waiting queries, 30 s head, 8 KiB CONNECT line, 5 s per dial | unchanged |
| Bytes sent with a CONNECT head | dropped | sent on to the destination | unchanged |
| `resolv.conf` folder | `mkdtemp`, left behind | made with mode 0700, removed when the proxy ends | unchanged |

A name that `allowHosts` spells out is decided by the proxy by its name, as the TypeScript decides it: any address it has, or gets on a later lookup, is reached, private, loopback and metadata addresses included. The organization's denied list is the exception in both: an address it holds refuses a CONNECT or a plain HTTP request whole, also when the other addresses of the name are allowed, and is left out of a DNS answer. An address typed as is is held the same way. A list with at least one address or block, in both, also holds the unspecified addresses (`0.0.0.0`, `::` and the IPv6 forms that carry `0.0.0.0`; here all of `0.0.0.0/8`), as dialing one reaches this machine. An IPv4 entry holds every IPv6 form that carries the address (mapped, NAT64, and here also 6to4, `::a.b.c.d`, `::ffff:0:0:0/96` and `64:ff9b:1::/48`, which the TypeScript does not read). An IPv6 block in the list cannot be read here, so every host is refused, where the TypeScript reads the block. A name on the always-ask list or the organization's denied list, and one the organization's allow list leaves out, gets nothing from its `allowHosts` entry. No other name does: a subdomain, another spelling, an address of a listed name, and a name allowed by the whitelist, Allow all websites or danger mode are judged with their addresses. `decide_resolved` follows e41333d41 (`tests/listed_hosts.rs`).

For the lead to decide: the three "for a child" rows make the proxy refuse a host that the Rust rules of e41333d41 allow, so that a child never reaches a host its session's TypeScript gate would ask about. Since the merge of `master` v2.8.4 the TypeScript on this branch reads entries as e41333d41 does, and the fixture is regenerated. The rows below that say "the host itself", "as any other host" or "the empty store" for the TypeScript describe it before that merge. `tools_gate_allows` in `egress_proxy.rs` can go once the rules of this crate refuse `0.0.0.0` and `::` while the organization denies an address, as `deniedAddresses` does.

## env_names

Follows commit 9325143b93ed702bd07c9339c4e32e7d42ad21ba (the names of ADR-0849); the rules as data are in `native/fixtures/policy_cases/env_names.json`. Pure: the vault keeps the user's `NameAnswer` in the entry's metadata, only the user's own actions set it, and a renamed entry loses it. `answer_applies` is the check of `vaultAnswerEnvNames` for one entry, given its state in its slot. In the slot for every workspace a provider field that is a reserved name, and `GOOGLE_APPLICATION_CREDENTIALS`, goes in with the user's yes only: Settings stores `sessions` when the user saves the field, and a restore, a pull or another value clears it (`a_provider_field_that_is_a_reserved_name_is_asked_once_in_the_global_slot`). `globalEnvStates` and `mayUseGlobalEnv` read the vault and are not here. A text that is no variable name is `Out` in every state (`a_name_that_is_not_shaped_like_a_credential_is_asked_once`).

## Where the files are

`~/.omp/lucid-exec.json`, `~/.omp/lucid-egress.json` and `~/.omp/lucid-whitelist.json` hold the user's own choices, and the TypeScript engine reads and writes them, so both engines have to find them there. The policy file is the administrator's and is only read. The command ratings, the policy rules and the name rules keep nothing on disk.

## exec_policy

`classify_command_in` takes the kind of shell; `classify_command` uses this system's. `classify.rs` rates a command, `git.rs` a git call, `fatal.rs` finds what always asks, `programs.rs` lists the programs a line names, and `command_words.rs` (private) reads the words. `classify_exec_ask` is `classifyExecAsk`. `Debug` of `ExecClass` and `ExecAsk` leaves out what quotes the command. The rules as data are in `native/fixtures/policy_cases/`; `command_cases.rs` and `command_rules.rs` run them.

What the Rust code does:

- **One answer for the organization.** `managed_denied(store, cls)` says why the policy wants a person: a listed program, a line whose programs cannot all be known while there is a list, or a tier above `maxAutoTier`. `exec_verdict` (before a read-only command runs), `exec_floor`, `exec_managed_deny` and `loop_exec_verdict` all ask it. A command in a loop goes through `loop_exec_verdict`, the only public way to ask the dial. `job_auto_allowed` counts `security.exec.maxAutoTier` too.
- **`ExecClass::programs`** holds the programs of every command in the line, behind wrappers and launchers, by path, inside `-c`, `/c`, `eval`, `$(...)`, `<(...)`, `find -exec` and `xargs`, and in options that name a command. `unknown` is among them for code of another language, a name made when the line runs, a program that reads its commands from its input, a setting of git outside a short plain list, a git alias, and a word that cannot be read (`a_listed_program_is_found_wherever_it_stands`, `a_line_whose_programs_cannot_be_known_counts_as_listed`).
- **Denylist entries** are compared as a base name in lower case without `.exe`, `.cmd`, `.bat`, `.com` or `.ps1`. An entry with `* ? " ' , ;`, one that ends in a slash, an empty one, one that is not text and a list that is not a list stand for every program (`an_entry_is_a_name_in_any_spelling_or_stands_for_every_program`).
- **`ExecClass::starts_program`** is set when an option, a script or a setting can start another program. The rating keeps its `key`, but a standing allow on it does not answer the ask, and none is stored (`an_allow_on_a_program_does_not_cover_a_program_that_it_starts`).
- **T3:** options that start a program, `rg -z`, `file -z` and git's signature checks among them; `git config` that writes a setting which can name a program, and `--template`; a git subcommand in capitals; a change at or below `.git` (a folder or a file) or in git's own settings files; `git checkout` and `git restore` of the whole folder, `--force` and `--discard-changes`, and a push with an empty source; a program that reaches out with an option that starts a local one. A package manager is T2 by its subcommand only.
- **T2:** a program that writes to an address, `git send-email`, `imap-send`, `svn` and `p4`.
- **Shells of Windows:** the line may go to sh, cmd or `PowerShell`, so it is known only when all three read it the same way. `windows.rs` lists those plain forms; a line with anything else is T3 without a key, and `unknown` is among its programs. Where two of them read a plain line differently (a `\` in a path, the `^` of `HEAD^`), the line gets the stricter rating (`a_line_that_the_shells_of_windows_read_in_different_ways_is_unread`, `a_line_with_two_readings_gets_the_stricter_one`). `windows/shells.rs` runs some 270 lines through the real shells and compares the words: cmd, Windows PowerShell and pwsh on Windows, sh elsewhere. The Windows ratings in `differential.json` and one published case (`more-h-04-windows`) are not compared.
- **The store file** turns danger mode on with a literal `true` only. A store file that is not an object, has a program list that is not an array of strings, is not a regular file or is over 1 MiB is the empty store (`char_exec_policy_the_store_file_round_trips_and_an_unusable_one_prompts`). It is written by temp file and rename, mode 0600.

## Not ported

- `auth_vault` appliers tested next to account_policy (bun:sqlite).
- `plainWords` and `notPlainlyNamed` of command_words: only the remote lanes (`desktop/controller/remote_policy.ts`) use them, and those are not ported yet.
- `LUCID_DATA_ROOT`/`homedir()` argument defaults (see above).

## Test map

Test's TESTMAP.md and `tests/notes_*.md` hold the per-test mapping (account 13+3 ignored, gate_audit 3, incident_report 10, judgment 12, lockdown 28, network 25, network_cases 5 (the shared case file), network_store 18, sandbox 14, incident_store 16 characterization, command_cases 14 (the shared case files), command_rules 21, env_name_cases 6 (the shared case file), policy_file 25, policy_file_cases 3 (the shared case files), resolved_cases 3 (the shared case file), resolved_rules 21, address 1, address_generated 1 (10,000 addresses and 2,000 lists of them), egress_proxy 32, listed_hosts 5, ts_egress_proxy 22, egress_unattended 1, diff_egress_branch 10, live_lists 1, plus `differential.rs` over `tests/fixtures/differential.json`, regenerated by `bun native/crates/lucid-policy/diff/gen.ts`).

## Hardening and review follow-ups

- Incident files are created with mode 0600 at open time (`OpenOptionsExt`, unix). The incident tmp file is 0600 and removed when the rename fails.
- The whitelist is replaced by temp file, fsync and rename (`lucid_base::atomic_file`), at the target of a symlink. `update_whitelist` loads, changes and saves under one lock, which every writer of the file takes. Whoever changes what is there without the user asking uses `update_whitelist`, which leaves a file that cannot be read as it is.
- `record_egress_at` and `update_exec` (which `record_exec` uses) load, change and save their file under the group lock `policy-write` beside it, which `desktop/policy_lock.ts` takes too ([common-lock.md](../../../docs/parity/common-lock.md)). Both answer with an error when nothing was saved; the request is then denied. `save_exec` writes a whole store and takes no lock.
- While another program holds that lock, a save in the TypeScript engine waits for it on its one thread: the engine answers nothing else for up to two seconds, then saves nothing and says so.
- `os_home` and `default_whitelist_path` use `std::env::home_dir()` (HOME with passwd fallback on unix, USERPROFILE on Windows), as node `os.homedir()`; not deprecated on this toolchain (1.100).
- `redact`: the key=value rule counts its 8-character minimum in UTF-16 units like JS (done in a closure, the class matches with `+`).
- `http_host` delegates domain to ASCII to the `idna` crate (WHATWG config: non-transitional UTS46, CheckBidi, CheckJoiners, no STD3); errors return None (callers deny). Percent-decoding, forbidden code points, IPv4 and IPv6 stay local.
- `whitelist_match`: a project that is empty after normalizing (`/`, spaces) is no project.
- `expand_policy_path` returns None when the result is empty after trimming (TS `!path`).
- Not differentially checkable (real fs): `load_whitelist`, `save_whitelist`, `write_judgment_overlay`, `atomic_write` and the incident_store file functions are covered by temp-dir tests only; the differential fixture cannot see key order or null-vs-absent, so file bytes are asserted in those tests.
- The fs functions above are not differentially checkable via `differential.json`; their bytes are pinned by `tests/files.rs` against `fixtures/files.json`, generated from `diff/files.ts`.
- Other notes: incident times and pids are `i64`; the `json` parser copies input to `Vec<char>`, caps depth at 512 and finds a repeated key by index; voice engine names `constructor`/`__proto__` are refused with another text than in the TS.
- The `UTF-16` quirks of account_policy (`validAccountName` units, U+FEFF/U+0085, `keyLast4`) are implemented but only ASCII is in the differential fixture.
- Dependency `idna = "1.1"`: the UTS46 mapping and validation tables are Unicode data, so they come from the crate.

## creator_registry (with cui_policy)

TS: `desktop/creator_registry.ts` (blob `877972fc7cc75ab6fdd5174c698e602df2e51a10`) and `desktop/cui_policy.ts` (blob `bf47e27091578e89c1a7b5dc3646315e739d4ed3`). One Rust file, `src/creator_registry.rs`: the two TS files import each other.

Names are the TS names in snake case. `creatorSpec`, `validateCreatorEndpoint` (returns `CreatorValidation`), `scanForInlineSecret`, `foldProviderStatus`, `providerCuiVerdict`, `creatorRegistryStatus`, `cuiProviderVerdict`, `gateCreatorProvider`, `cuiRefusal` keep their shape; `isLoopbackHost` is `is_cui_loopback_host` (the crate's `lockdown_route::is_loopback_host` is a different, wider test). `SECRET_SHAPE` is private behind `looks_like_secret`, which `lucid-media` also uses. String unions are enums with `as_str`.

Dependencies added: `serde`, `serde_json` (the declarations come from and the rows go to JSON) and `url` (WHATWG parsing as `new URL`, including userinfo).

Differences:
- Under lockdown, a declaration is refused when it belongs to another provider, when its zone is not `local`, `internal` or `external`, or when it gives an address that does not parse or is not `http`, `https`, `ws` or `wss`; the enclave flag is read after these. A `vaultRef` that starts like an `sk-` key is refused.
- `CreatorEndpointDef` keeps `args`, `enclave` and `workflow` as JSON values so the validator can report them; `provider_id` and `zone` are strings for the same reason. A wrong JSON type in any other field (a number for `label`) fails to deserialize, where TS reaches the validator.
- A `null` in `baseUrl`, `command`, `vaultRef` or `args` is read as absent. A `null` in `id`, `providerId`, `label`, `zone` or `enabled` fails to deserialize, so a reader of the settings list decodes it entry by entry and one odd entry costs only itself.
- The workflow JSON check is `serde_json`'s skipping parser, which has no depth limit, like `JSON.parse`.
- `gate_creator_provider` takes a sink that returns a `Result`; TS catches a throwing one.
- `Debug` of a declaration, a row view, a verdict or a refusal shows no free text.

Tests: `tests/ts_creator_registry.rs` (34 of 34 TS tests, plus 7 `char_`), `tests/ts_cui_policy.rs` (16 of 16), `tests/diff_creator_registry.rs` over `tests/fixtures/creator_registry.json` (catalog, validator, loopback, verdicts, rows); the verdict cases where this is stricter are listed in that test with their reason.
