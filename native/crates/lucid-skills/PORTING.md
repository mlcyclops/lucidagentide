# Porting notes: lucid-skills

Rust port of modules from `desktop/` and `harness/`, the `skills` routes among them. Library only, no async runtime,
no UI types.

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/guides_manifest.ts` | `3d1353b3b17b0ba3e54b950933da22ea6ac3e866` | recorded above |
| `desktop/kgw_url_fetch.ts` | `9899ff808c7ccf9595b47cebc7c917416c56b468` | e41333d41 |
| `desktop/plugins/mcp.ts` | `1b5540b09f351fa40e79c4b509ad20cdf9eac2e8` | with the port |
| `desktop/plugins/install.ts` | `464ce51ccca109693271dfd5674b2a5b43a3a2ab` | with the port |
| `desktop/plugins/installed.ts` | `5ba9a020e36a6a3fcf8fa694bb57d7cedb31428b` | with the port |
| `desktop/plugins/restore.ts` | `65a6bebcc539282bfff3cce6e5e0a61d5d79c790` | with the port |
| `desktop/plugins/ledger.ts` | `d566059b92e8b5f418d0a2d5062ec3d4f2d037c8` | with the port |
| `desktop/plugins/authenticode.ts` | `0dd1959e04f386104c3d1f2368efe0990c32fab2` | with the port |
| `harness/plugins/package.ts` | `3644d776a614616a82bfd77d7e44294a1e678b4e` | with the port |
| `harness/plugins/publisher_key.ts` | `dd670c799c17859e5dcb008731991dbf2cc48888` | with the port |
| `desktop/renderer/plugin_catalog.ts` (`PREMIUM_PLUGINS`, the ids) | `934dcc3327647011445eda93d9b526e3778fc36a` | with the port |
| `desktop/dev.ts` | `5fb01384c0d24c1e6666a501659524c8b92f6e40` | the handlers of the `skills` routes only |
| `desktop/kgw_assets.ts` | `c0dcb2db03bbf16ea6b844d9cdbde32497ca7a07` | recorded above |
| `desktop/skill_publish.ts` | `69b4196f5e7e8cd4e676c9d2629beacc13dc94b5` | recorded above |
| `desktop/skills_registry.ts` | `9e0e8feab1f6bcfc6814ad06aa6425e3b4927403` | recorded above |
| `desktop/skills_data.ts` | `6fdb27dd453b71f8c5b9845df1ef7e986796c3da` | recorded above |
| `desktop/skills_gov.ts` | `1a831c734602e1e9d914390fd2723e6a83ca6111` | recorded above |
| `desktop/skills_import.ts` | `991573988c67c384c90c9e236b8e7a3e6709f85f` | recorded above |
| `desktop/skills_scan_log.ts` | `0510dac4810fb6f0195dc2248ee9e2ea40b45cea` | recorded above |
| `desktop/shopping_skills.ts` | `cab73532445e52e4569b94fc76c98734380499c9` | recorded above |
| `desktop/skill_studio.ts` | `dd82f55eb932ae7c38058581685b46d65ce346fe` | `buildSkillMd`, `codifyCandidate`, `buildWorkDigest` and `parseCandidates`; the work is gathered in TypeScript |
| `desktop/user_commands.ts` | `7d9d8e62dd40f78ab964e07d51ec85205c02d9b1` | recorded above |
| `harness/commands/spec.ts` | `fd8e7cf8184c61f51ff48c22c5ca241eae76aaf9` | recorded above |
| `harness/commands/file_store.ts` | `440ba43b1deebde9024fae6a8f599ec8fd52e690` | recorded above |
| `harness/commands/builtins.ts` | `cca72ef693690db520907250540267237dec1019` | recorded above |

## The installed plugins (`plugins`)

`lucid_skills::plugins` is the package side of `desktop/plugins/`: the manifest and signature checks, install from a
URL or a file, the install ledger, its self-heal and Agent Worlds. The engine around it is
`install::InstallHost`. `tests/plugins_diff.rs` runs the TypeScript modules and compares replies, scanner calls,
recorded blocks, log lines and the files left behind.

Where it differs:

- A `files` list is asked only for its own names; the TypeScript `in` also finds what every object inherits, so it
  accepts an entry named `constructor` that the package does not carry.
- One plugin's changes take a lock of that plugin, then of the ledger. TypeScript takes none.
- A switch whose last rename fails puts the version of before back.
- `current.json` is checked for the shape of a version before it is joined to a path.
- Text for the scanner is never cut inside a character.
- Damaged data, a redirect and an error of the file system are worded differently.

## Dependencies

- `url`: WHATWG URL parsing, the same algorithm as the JS `URL` the TS code uses (host normalization, default ports, relative redirect resolution, origin).
- `regex`: the TS `htmlToText` is a chain of regular expressions. The crate has no backreferences, so each `<(tag)...</\1>` pair is expanded per tag name. Case-insensitivity is written as ASCII classes (`[sS]`) because JS `/i` without the `u` flag folds ASCII here, while Rust `(?i)` folds Unicode (the Kelvin sign would match `k`). `\s` is spelled out as the ECMAScript whitespace set (it includes U+FEFF, and excludes U+0085, unlike Rust's).
- `encoding_rs`: `TextDecoder(charset)` labels (latin1 and friends). Unknown labels fall back to UTF-8 as in TS; a leading BOM is removed as `TextDecoder` does.
- `lucid-session` (`util`): the JS string helpers and `os.homedir()`; what it does not export is in `src/js.rs`.
- `rustix` (Unix only, already in the lock file): opening below an open folder without following a link.
- `lucid-base` (`path_guard`, `atomic_file`), `lucid-policy` (`json`: `JSON.parse` that keeps an unpaired surrogate as U+FFFD and reads an endless number), `serde` and `serde_json` (writing the files), `sha2` (already in the lock file) and `getrandom` (upload names).
- `ring` (already in the lock file): Ed25519 and ECDSA P-256 signature checks, which std has not.
- `base64` (already in the lock file): signatures and public keys.
- `icu_normalizer` (already in the lock file): NFKC, to see two paths one file system may store as one file.

## desktop/guides_manifest.ts

TS blob `3d1353b3b17b0ba3e54b950933da22ea6ac3e866`.

- `GUIDE_FILES` is an ordered slice of 19 pairs (TS `Record` order is insertion order); `guide_file(id)` is the lookup, `None` for unknown ids.
- No TS tests. Characterization tests in `tests/characterization.rs` (guides_*), differential cases in the `guides` group.

## desktop/plugins/ports.ts

TS blob `ebb4e18e398dbd933e259c5c2e952f86c6a36288`.

Ported once, as `lucid_base::url_policy::plugin_origin` with `PLUGIN_PORT_MIN` / `PLUGIN_PORT_MAX`, shared with the shell and the webview. The characterization and differential tests for it stay in this crate (dev-dependency on `lucid-base`).

## desktop/plugins/mcp.ts

TS blob `6290f7ee317324e3298c77f4eb3d2f75dcd85b63`.

- The module-global `Map` becomes `PluginMcpRegistry` (an owned value, `Default`); callers hold one. `set`, `remove` (returns whether anything was registered), `servers`.
- Ordering divergence, kept on purpose: TS sorts ids with `localeCompare`, Rust uses byte order (`BTreeMap`). They agree on ASCII ids that are all one case, digits, and prefixes. They differ for mixed case (locale: `a` before `B`; bytes: `B` before `a`) and for non-ASCII. `tests/characterization.rs::mcp_uppercase_sorts_before_lowercase_unlike_ts_locale_compare` pins the Rust behavior. The differential fixture uses the cases where both agree; no mixed-case case is in it. Plugin ids are lowercase slugs in practice. Matching ICU collation would need a new dependency; not done.
- No TS tests.

## desktop/kgw_url_fetch.ts

TS blob `9899ff808c7ccf9595b47cebc7c917416c56b468`.

Ported: `html_to_text`, `URL_FETCH_DEFAULTS`, `safe_fetch_text`. `blockedAddress` is `lucid_policy::address::blocked_address`, which the egress judgement of resolved addresses uses too. Reason strings are byte-identical to TS.

### Injected I/O

`safe_fetch_text(url, &SafeFetchOptions, &dyn Resolver, &dyn Transport)`. TS takes `resolve` and `fetch` options defaulting to `node:dns` and Bun `fetch`; Rust has no defaults for either.

### Not ported

- The real network transport: Bun `fetch` with `redirect: "manual"`, TLS `serverName` and `checkServerIdentity` pinning, and the `node:dns` `lookup` resolver. std has no HTTP or TLS client. `Request::tls_server_name` carries the name a transport must verify the certificate against; a transport that pins to the checked IP must honor it. Adding an HTTP client is a separate decision. A real transport must also never follow redirects, never use a proxy, and use `Request::deadline` as its socket timeout.
- `node:tls checkServerIdentity` itself: that belongs to the transport.

### Deadline

TS uses an `AbortController` timer that cancels everything. Rust cannot cancel a blocking call, so the deadline is an `Instant` passed in `Request`; the transport must give up by then. The core checks it after the resolver returns, after a transport error, and between body chunks. A resolver or transport that overruns is reported as `The page did not answer within N s.` once it returns. Behavior difference: a blocking resolver that never returns also never returns here. `N` is `Math.round(ms / 1000)` (half up).

### Behavior notes

- The Host header is `URL.host` (port included when not the scheme default). Header names are lowercase.
- `Number(content-length)`: empty or missing is 0; a value that is not a decimal number is ignored. JS `Number` also accepts hex (`0x10`) and `Infinity`; Rust parses decimal and exponent forms only.
- Error messages from a failed transport are whitespace-collapsed and cut to 160 UTF-16 units; the cut never splits a scalar value.
- Chunked bodies are capped as they arrive; once over the cap the rest is dropped unread.
- `trim()` and whitespace collapsing use the ECMAScript whitespace set (see `regex` above).

### Test mapping (20 TS tests, 20 Rust tests)

| TS test | Rust test |
|---|---|
| only http and https | `ts_kgw_url_fetch_only_http_and_https` |
| no credentials in the URL | `ts_kgw_url_fetch_no_credentials_in_the_url` |
| ports 80 and 443 only | `ts_kgw_url_fetch_ports_80_and_443_only` |
| every loopback, private, link-local, CGNAT, multicast, unspecified and reserved address is refused | `ts_kgw_url_fetch_every_loopback_private_link_local_cgnat_multicast_unspecified_and_reserved_address_is_refused` |
| public addresses pass | `ts_kgw_url_fetch_public_addresses_pass` |
| anything that is not an address is refused | `ts_kgw_url_fetch_anything_that_is_not_an_address_is_refused` |
| a host is refused when ANY of its addresses is private | `ts_kgw_url_fetch_a_host_is_refused_when_any_of_its_addresses_is_private` |
| an IP literal is checked without asking the resolver | `ts_kgw_url_fetch_an_ip_literal_is_checked_without_asking_the_resolver` |
| the request goes to the checked address, with the real host name in the Host header | `ts_kgw_url_fetch_the_request_goes_to_the_checked_address_with_the_real_host_name_in_the_host_header` |
| a redirect is re-validated from scratch: one to an internal host is refused | `ts_kgw_url_fetch_a_redirect_is_re_validated_from_scratch_one_to_an_internal_host_is_refused` |
| relative and cross-host redirects are followed, up to 3 | `ts_kgw_url_fetch_relative_and_cross_host_redirects_are_followed_up_to_3` |
| a fourth redirect is refused, and so is a redirect without a location | `ts_kgw_url_fetch_a_fourth_redirect_is_refused_and_so_is_a_redirect_without_a_location` |
| a body over the size cap is refused, whether declared or streamed | `ts_kgw_url_fetch_a_body_over_the_size_cap_is_refused_whether_declared_or_streamed` |
| only HTML, plain text, Markdown and JSON are read | `ts_kgw_url_fetch_only_html_plain_text_markdown_and_json_are_read` |
| a plain-text page is titled by its host and path | `ts_kgw_url_fetch_a_plain_text_page_is_titled_by_its_host_and_path` |
| an error status is refused | `ts_kgw_url_fetch_an_error_status_is_refused` |
| the whole fetch has one deadline, the resolver included | `ts_kgw_url_fetch_the_whole_fetch_has_one_deadline_the_resolver_included` |
| a fetch that throws is a one-line reason, never a throw | `ts_kgw_url_fetch_a_fetch_that_throws_is_a_one_line_reason_never_a_throw` |
| strips scripts, styles, comments and tags, decodes entities and collapses whitespace | `ts_kgw_url_fetch_strips_scripts_styles_comments_and_tags_decodes_entities_and_collapses_whitespace` |
| bad numeric entities become a replacement character; unknown names stay | `ts_kgw_url_fetch_bad_numeric_entities_become_a_replacement_character_unknown_names_stay` |

Rust tests use scripted `Resolver` and `Transport` in `tests/common/mod.rs`. Two tests change shape because Rust cannot abort: the deadline test uses a transport that sleeps until `req.deadline` and a resolver that answers late, and the size-cap test declares `content-length` explicitly (Bun does it for a string body).

## desktop/kgw_assets.ts

TS blob `c0dcb2db03bbf16ea6b844d9cdbde32497ca7a07`.

- Files, in the TS formats byte for byte: `<root>/<24 hex>.<ext>` (the bytes), `<root>/assets.json` (`JSON.stringify({ assets }, null, 1)`, each entry `id, kind, name, mime, bytes, createdAt, origin?`), both by temp file and rename (`lucid_base::atomic_file`, mode 0600); `~/.omp/kgw/imports/<24 hex>.zip|json` (the upload, created exclusively, 0600). A size written by hand above 2^53, or a fraction below 1e-5, is spelled differently; it reads back equal.
- `sanitizeAttachName` of `attachments.ts` (not ported) has a private copy here; a half of a surrogate pair at the 120 cut is dropped, where TS keeps it. `lucid-attach` would be its home.
- Only a regular file that is not a link is read (opened without following a link, then checked); an asset is served only up to its kind's cap and only when its bytes have the hash and the type its id names, and storing the same bytes again rewrites a file that differs.
- The total limit counts the size of every asset file in the folder, listed or not. The index is read and written up to 8 MiB, and takes no new entry past 20,000; a longer one still lists and removes.
- An index that is not a regular file or not a list of assets is renamed `assets.json.unreadable-<ms>-<hex>` by the next store, never overwritten as empty. A list leaves it. One that cannot be opened just now refuses the store and stays.
- A store and a removal hold the common lock (`<root>/locks/kgw-assets.lock`), waiting up to 3 seconds.
- An upload past 10 minutes is refused and its file removed. The time is checked after each read, so the caller's reader has its own read timeout.
- `keep_unstored_asset` keeps bytes a store refused (composed music) under `~/.omp/kgw/unsaved`; the caller retries the store once first.
- A `.zip` upload may start with a byte order mark.
- `store_asset` takes the time; `save_chat_upload` takes a blocking `Read`.
- `lucid_policy::json` keeps an unpaired surrogate as U+FFFD, so such a name is rewritten as U+FFFD by the next store (TS keeps the escape).

Tests: 11 of the 12 in `kgw_assets.test.ts` (`tests/ts_kgw_assets.rs`); the twelfth reads the source of `dev.ts`'s routes. Added: the index bytes, the total and index limits, linked, replaced and oversized files, unreadable indexes, the lock, the upload time limit and permissions, concurrent reads and writes. On Windows the folder link in the tests is a junction.

## desktop/skill_publish.ts

TS blob `69b4196f5e7e8cd4e676c9d2629beacc13dc94b5`.

- Files: `<root>/<name>/<version>/SKILL.md`, `res/<path>`, and `artifact.json` (`JSON.stringify(.., null, 2)` of `name, version, digest, signature, manifestSignature, keyId, resources, files, publishedAt`). `files` lists each resource's `path`, `size` and `sha256`.
- `publish` is a blocking call. A panic stands for the TS throw ("publisher threw: .."). `publishers_for` takes the managed `skillRegistry` settings (`managed_config.ts` is not ported here), and the registered remotes are a `RemotePublishers` value in place of the module global. With no home folder and no `localRoot` there is no local publisher.
- Stricter than the original: `manifestSignature`, made with the same key, signs `manifest_signing_text`: name, version, `SKILL.md`'s size and hash, and every resource's path, size and hash (`desktop/fixtures/skill_manifest_v1.json`, one Ed25519 and one ECDSA P-256 example).
- Every resource path is a plain path under `res` that names no registry file, and no two may be one file; otherwise the whole publish is refused. So are files over 2 MiB (`SKILL.md`, `artifact.json`), 32 MiB (a resource) or 128 MiB (all resources), before anything is written.
- The registry root and every folder below it are real folders; a version is built beside the published one and swapped in under the write lock of the root ("Write locks"); files are the user's only (0600, folders 0700).
- The organization's policy (`publish_refusal`) is asked at each publish, for every publisher.
- A load gives the whole artifact or `None`: each listed file is a regular file under `res` whose size and hash match; a field of the wrong type means `None`. A manifest without `files` and `manifestSignature` gives the file names with no content.
- On Windows: a name, version or resource path that Windows cannot keep as written is refused.
- A relative `localRoot` resolves once against the working directory.
- `RegistrySkillArtifact` of `skills_registry.ts` is declared here. `Debug` leaves bodies, signatures and endpoints out.

Tests: the 11 of `skill_publish.test.ts` (`tests/ts_skill_publish.rs`), plus the manifest bytes, paths, limits, folders, permissions, policy and a load during publishes.

## desktop/skills_registry.ts

TS blob `9e0e8feab1f6bcfc6814ad06aa6425e3b4927403`.

- Trusted keys are loaded by whoever serves the routes (`lucid-engine`): `LUCID_SKILL_REGISTRY_KEYS`, else the file `LUCID_SKILL_REGISTRY_KEYS_PATH` names, else `~/.omp/lucid-registry-keys.json`; Ed25519 or uncompressed ECDSA P-256 `SubjectPublicKeyInfo`. Keys of other kinds are not used, and the refusal says how many.
- Stricter than the original: extra files are installed only under a `manifestSignature` of the same trusted key that matches them; a wrong one installs nothing. Without one, `SKILL.md` alone is installed and the card says how many files were left out.
- Stricter than the original: `.omp`, `.omp/skills` and `.omp/skills-replaced` are real folders; the skill's folder is built beside the old one and swapped in under the write lock of the workspace's `.omp` ("Write locks"). The marker adds `files` (path to SHA-256), `filesLeftOut` and `replacedFolder`. An old folder that holds anything but unchanged files of a registry install is moved to `.omp/skills-replaced/<name>.<hex>` and the card says where.

Tests: `tests/registry_install.rs` (the shared vector, both key kinds, every refusal, the kept folders, links) and the race of two engines in `tests/routes.rs`.

## The `skills` routes

`desktop/skills_data.ts`, `skills_gov.ts`, `skills_import.ts`, `skills_scan_log.ts`, `shopping_skills.ts` (the switches), `user_commands.ts`, `skill_studio.ts` (`studio.rs`), `harness/commands/{spec,file_store,builtins}.ts`, and the handlers of `desktop/dev.ts`.

- One function per route in `routes.rs`: body in, status and JSON out. The caller's checks (token, origin) are the server's.
- `skills_overrides` takes whether the engine is a companion (`LUCID_COMPANION=1`) and gives `None`, "no such route", when it is not.
- `SkillsHost` gives the routes what is not theirs: the gate (`harness/security`, not ported; a dead scanner is a blocking decision), omp's skill discovery (`discoverRaw` of `skills_data.ts`: omp stays the authority on which skills exist), the block log, telemetry, the running turn and the restart. The routes cannot be served before the engine has them.
- The secret detectors of `harness/agent/secret_guard.ts` have a copy in `commands.rs`; `lucid-features` owns that folder.
- `builtin_commands.json` is `BUILTIN_COMMANDS` of `builtins.ts`, written out.
- Stricter than the original: a `SKILL.md` that cannot be read whole is recorded quarantined by a re-scan; imports and saved commands go into real folders only, through a temp file and a rename; each write holds the write lock of its folder ("Write locks"); command files are read up to 1 MiB.
- Write locks (`lock.rs`): `~/.omp/locks/skills-write-<16 hex>.lock`, one per folder written to, from the SHA-256 of its real path (`docs/parity/common-lock.md`). Never beside the files. Its name is not the group's (`skills`), which an engine that owns the group holds for its run. An agent can write there too, so deleting a skill goes on without its lock when that cannot be had, as inspecting does; the user can always delete a planted skill.
- A `trusted` verdict that does not hold for a skill (it names no content, as those of the TypeScript engine, or other content than is there) gives the row and the inspect answer `scanAgain: true`, which the TypeScript has not.
- A verdict this program recorded counts until the ledger has a later one of the skill. One that restricts gives way only to a later line that restricts or to a scan here, whatever content a line names. So a clean scan in a second LUCID shows here after a scan here or a restart, as between two engines of the TypeScript.
- A request whose body is not JSON, or `null`, answers 500, where the TS handler throws.
- The reserved-command message has a comma where the TS has a long dash (the repository's writing rule).

Tests: `tests/routes.rs`, and `tests/skill_routes_diff.rs` over `tests/fixtures/skill_routes.json`: `bun native/crates/lucid-skills/diff/gen_skill_routes.ts [folders] [out]` builds skill folders, answers each call with the TypeScript modules, omp's real discovery and the real scanner, and the Rust routes replay them. The overrides and draft routes are answered by a booted `desktop/dev.ts`. 100 folders are committed; 1,000 folders (3,182 calls) gave the expected answers on Linux (`LUCID_SKILL_ROUTES_CASES`). `tests/studio.rs` covers what a draft refuses (a link, a file, two at once, the name in another folder) and which content a verdict stands for.

## Differences

- `POST /api/skill-studio/draft` writes to the current workspace's `.omp/skills`. The TypeScript passes `""` as the workspace, so its file lands below the engine's own folder (`.omp/skills/.omp/skills/<slug>/`), where the user's directory does not look.
- A draft only makes a new skill. It is refused, with a text that names the skill and nothing written, when omp has a skill of that name in any root, hidden ones included (a collision's `<namespace>/` and `~N` aside), when omp cannot be asked for those names, or when anything is at `.omp/skills/<slug>` (making the folder under the lock of the write is the check). The TypeScript writes over the `SKILL.md` it finds in its folder.
- A draft's frontmatter `name` is the slug, the folder's name, so omp reads the name that was checked. The TypeScript writes the name as sent. A candidate with an empty name is saved as `skill`; the TypeScript takes the next line for its name.
- A `trusted` verdict holds only for the `SKILL.md` it was given to: the ledger line carries its `sha256`, and the directory asks the file again. A line without one, as the TypeScript writes it, gives no trust, so such a skill shows `untrusted` until this engine scans it. `suspicious` and `quarantined` stay with the name, whatever the file says now. The TypeScript reads a ledger with the extra field as before.
- A draft name with a line break (`\n`, `\r`, U+0085, U+2028, U+2029) is an invalid candidate.
- A publish sends the whole `SKILL.md` (up to 2 MiB, a larger one is refused). The TypeScript sends what an inspection
  shows, the first 20,000 characters.

## Differential check

`bun native/crates/lucid-skills/diff/gen.ts` imports the TS modules and writes `tests/fixtures/differential.json`; `tests/differential.rs` runs the Rust port on every input. Fetch cases script identical responses on both sides. Cases: guides 33, ports 26, mcp 17, blocked_address 85, html_to_text 57, safe_fetch_text 69 (287 total); `diff/cases_kgw_assets.ts` 500 headers, 32 names and 200 index files with a store and a remove each (compared as bytes; for one that is not a list of assets, the Rust test asserts the set-aside described above instead); `diff/cases_skill_publish.ts` 25 publishes and load-backs, compared without `manifestSignature` and `files`, and refusals for paths that are not plain. All others equal. Regeneration leaves `git diff` clean.

Not differentially checkable: wall-clock deadline behavior (timing), covered by the ported unit test instead.

Characterization tests for the three modules without TS tests: 15 in `tests/characterization.rs`.
