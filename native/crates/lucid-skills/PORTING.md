# Porting notes: lucid-skills

Rust port of five modules from `desktop/`. Library only, no async runtime, no UI types.

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/guides_manifest.ts` | `3d1353b3b17b0ba3e54b950933da22ea6ac3e866` | recorded above |
| `desktop/kgw_url_fetch.ts` | `9899ff808c7ccf9595b47cebc7c917416c56b468` | e41333d41 |
| `desktop/plugins/mcp.ts` | `6290f7ee317324e3298c77f4eb3d2f75dcd85b63` | recorded above |

## Dependencies

- `url`: WHATWG URL parsing, the same algorithm as the JS `URL` the TS code uses (host normalization, default ports, relative redirect resolution, origin).
- `regex`: the TS `htmlToText` is a chain of regular expressions. The crate has no backreferences, so each `<(tag)...</\1>` pair is expanded per tag name. Case-insensitivity is written as ASCII classes (`[sS]`) because JS `/i` without the `u` flag folds ASCII here, while Rust `(?i)` folds Unicode (the Kelvin sign would match `k`). `\s` is spelled out as the ECMAScript whitespace set (it includes U+FEFF, and excludes U+0085, unlike Rust's).
- `encoding_rs`: `TextDecoder(charset)` labels (latin1 and friends). Unknown labels fall back to UTF-8 as in TS; a leading BOM is removed as `TextDecoder` does.
- `lucid-session` (`util`): the JS string helpers and `os.homedir()`; what it does not export is in `src/js.rs`.
- `rustix` (Unix only, already in the lock file): opening below an open folder without following a link.
- `lucid-base` (`path_guard`, `atomic_file`), `lucid-policy` (`json`: `JSON.parse` that keeps an unpaired surrogate as U+FFFD and reads an endless number), `serde` and `serde_json` (writing the files), `sha2` (already in the lock file) and `getrandom` (upload names).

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
- Chunked bodies are capped as they arrive; once over the cap the rest is dropped unread. The TS size check is the same.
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
- Stricter than the original: only a regular file that is not a link is read (opened without following a link, then checked); an asset is served only up to its kind's cap and only when its bytes have the hash and the type its id names, and storing the same bytes again rewrites a file that differs; the index is read and written up to 2 MiB (some ten thousand assets).
- Stricter than the original: an index that exists and cannot be read (not a regular file, over 2 MiB, not JSON, nested over the parser's 512, an empty file included) is never overwritten. `store_asset`, `list_assets` and `remove_asset` return an error, and nothing is stored or deleted until the file is repaired or removed. `list_assets` and `remove_asset` therefore return a `Result`.
- A list, a store and a removal each hold one lock, as if single-threaded.
- A `.zip` upload may start with a byte order mark, as in the original.
- `store_asset` takes the time; `save_chat_upload` takes a blocking `Read`.
- `lucid_policy::json` keeps an unpaired surrogate as U+FFFD, so such a name is rewritten as U+FFFD by the next store (TS keeps the escape).

Tests: 11 of the 12 in `kgw_assets.test.ts` (`tests/ts_kgw_assets.rs`); the twelfth reads the source of `dev.ts`'s routes. Added: the index bytes, the total cap, oversize, linked and replaced files, unreadable indexes, upload permissions, concurrent reads and writes. On Windows the folder link in the tests is a junction.

## desktop/skill_publish.ts

TS blob `69b4196f5e7e8cd4e676c9d2629beacc13dc94b5`.

- Files: `<root>/<name>/<version>/SKILL.md`, `res/<path>`, and `artifact.json` (`JSON.stringify(.., null, 2)` of `name, version, digest, signature, keyId, resources, publishedAt`), written in that order, each by temp file (a short name beside it) and rename. A new file gets the permissions a plain write gives it; on Unix a replaced file keeps its own, as in the original.
- `publish` is a blocking call. A panic stands for the TS throw ("publisher threw: ..").
- `publishers_for` takes the managed `skillRegistry` settings (`managed_config.ts` is not ported), and the registered remotes are a `RemotePublishers` value in place of the module global. With no home folder and no `localRoot` there is no local publisher.
- A relative `localRoot` resolves once against the working directory (TS joins it to itself).
- Stricter than the original: a resource is written and read only under `res`; every folder below the registry root must be a real folder (the root itself may be a link); a file read back must be a regular file.
- Stricter than the original: reads are bounded (16 MiB a file, 1 MiB the manifest, 64 MiB of resources), and `publish` refuses, before writing anything, a skill that is over a bound.
- Stricter than the original: a load gives the whole artifact or `None`. A listed resource that is missing, cannot be read, or does not lead to a file under `res` is not skipped.
- Stricter than the original, on Windows: `publish` refuses, before writing anything, a name, version or resource path that Windows cannot keep as written (a refused character, a `:`, a dot or space at the end, a device name, a part over 255 UTF-16 units), and a load refuses a listed resource of that kind.
- Publishes and loads take turns, as if single-threaded.
- `RegistrySkillArtifact` of `skills_registry.ts` (not ported) is declared here.
- `Debug` leaves bodies, signatures and endpoints out.

Tests: all 11 of `skill_publish.test.ts` (`tests/ts_skill_publish.rs`), plus the manifest bytes, a write error, a hand-edited registry, the folders, bounds, permissions and a load during publishes.

## Differential check

`bun native/crates/lucid-skills/diff/gen.ts` imports the TS modules and writes `tests/fixtures/differential.json`; `tests/differential.rs` runs the Rust port on every input. Fetch cases script identical responses on both sides. Cases: guides 33, ports 26, mcp 17, blocked_address 85, html_to_text 57, safe_fetch_text 69 (287 total); `diff/cases_kgw_assets.ts` 500 headers, 32 names and 200 index files with a store and a remove each (compared as bytes; for one that does not parse, the Rust test asserts the refusal described above instead); `diff/cases_skill_publish.ts` 25 publishes and load-backs. All equal. Regeneration leaves `git diff` clean.

Not differentially checkable: wall-clock deadline behavior (timing), covered by the ported unit test instead.

Characterization tests for the three modules without TS tests: 15 in `tests/characterization.rs`.
