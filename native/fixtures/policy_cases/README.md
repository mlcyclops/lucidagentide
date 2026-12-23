# Shared policy cases

Byte-identical copies of files under `desktop/fixtures/policy_cases/`, kept until those files are on this branch.
`cargo test -p lucid-policy` fails when a copy and its original both exist and differ; remove the copy once the shared
file is here and point the test at it.

| File | Source commit | Blob | Test in `crates/lucid-policy/tests` |
| --- | --- | --- | --- |
| `network.json` | d107cf160c80ba38b1988cea72b0b92f2c2368c7 | 5ab0a6ee0329fb2f5237f31dba83d48f76d1a12c | `network_cases.rs` |
| `policy_file.json` | fe31dcd8554ae877f1af1c09e25d1e9183830ea5 | 92ae10fd8d7b2f58e91714bc6760f2115b8d2b0e | `policy_file_cases.rs` |

## network.json

- `cases`: one decision each (url, whitelist, egress store, managed lists, context; verdict and layer).
- `hosts`: target to host, or null for no host.
- `stored_files`: the text of a store file (null: missing), what loading it gives, and whether
  `https://example.org/` asks when the other store file is `other`.
- `quiet`: everyday targets that do not ask with the default settings.

## policy_file.json

One entry per set of policy sources. `machine`, `variable` and `registry` are null (absent), `{text}`, `{base64}` or
`{state}`; registry text is `reg query <key> /s` output. `expect` is null (unmanaged), `"strictest"`, or the settings
the case is about, where null means the setting is absent. `path` is the source the policy is reported from, and
`ignoredVariable` is true when an administrator's source replaces the file the variable names.
