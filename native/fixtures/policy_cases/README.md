# Shared policy cases

Byte-identical copies of files under `desktop/fixtures/policy_cases/`, kept until those files are on this branch, and
files written here.
`cargo test -p lucid-policy` fails when a copy and its original both exist and differ; remove the copy once the shared
file is here and point the test at it.

| File | Source commit | Blob | Test in `crates/lucid-policy/tests` |
| --- | --- | --- | --- |
| `network.json` | e41333d41 | 05e63c0639331a1f33e5a6e488b6c4019010967f | `network_cases.rs` |
| `resolved.json` | e41333d41 | d316420a273bb7b30ad7e99b92767276fa99b655 | `resolved_cases.rs` |
| `policy_file.json` | fe31dcd8554ae877f1af1c09e25d1e9183830ea5 | 92ae10fd8d7b2f58e91714bc6760f2115b8d2b0e | `policy_file_cases.rs` |
| `commands.json` | 24028bb3fa9ac756c7721e32b38cf9b67844a9b4 | e1cf9fd1c88f2d216f508e20587b1fa03b81c70b | `command_cases.rs` |
| `commands_more.json` | 24028bb3fa9ac756c7721e32b38cf9b67844a9b4 | 994be8ffcf1d3d7db4cd023639980e55fb6faaa1 | `command_cases.rs` |
| `quoted_line_breaks.json` | 24028bb3fa9ac756c7721e32b38cf9b67844a9b4 | bec32d68e7335d134f952dd3d6e962f7dc6c4b0e | `command_cases.rs` |
| `always_prompt_forms.json` | 24028bb3fa9ac756c7721e32b38cf9b67844a9b4 | d7bdb26c1f80c37bdc53c094c7ce1623e2df182a | `command_cases.rs` |
| `ordinary_commands.json` | 24028bb3fa9ac756c7721e32b38cf9b67844a9b4 | 81fee6d779a7a4cc8f30f85fb47898419f17ead3 | `command_cases.rs` |
| `program_lists.json` | written here | | `command_cases.rs` |
| `git_folder_changes.json` | written here | | `command_rules.rs` |
| `machine_file_owner.json` | written here | | `policy_file.rs`, and `src/managed_config/machine_file.rs` |
| `repeated_keys.json` | written here | | `policy_file_cases.rs` |
| `env_names.json` | 9325143b93ed702bd07c9339c4e32e7d42ad21ba | e40a9b29684ce0f755643ab9d38672c6da6e185d | `env_name_cases.rs` |

## env_names.json

One entry per name: its `group` (`reserved`, `credential`, or `ask`: the user confirms the name once), and whether the
slot of one `workspace` and the `global` slot may hold it at all.

## commands.json, commands_more.json, quoted_line_breaks.json

One entry per command line: `risk`, `tier` (T0 reads, T4 always asks), `key` (what a standing allow is stored under; null:
nothing, absent: not part of the case), `alwaysPrompt`, and `shell` when the rating belongs to one kind of shell. `asks`
holds permission asks: `floor` is true when the ask reaches a person even after a grant for the session, `class` says
whether it is rated as a command, as code (`eval`) or not at all (`none`).

## always_prompt_forms.json, ordinary_commands.json

Every entry of `commands` in place of the `{}` of every entry of `frames` always asks. The everyday commands run without
asking when they did `before`, unless the entry has a `reason`.

## network.json

- `cases`: one decision each (url, whitelist, egress store, managed lists, context; verdict and layer).
- `hosts`: target to host, or null for no host.
- `stored_files`: the text of a store file (null: missing), what loading it gives, and whether
  `https://example.org/` asks when the other store file is `other`.
- `quiet`: everyday targets that do not ask with the default settings.

## resolved.json

`cases`: a target, the addresses its name resolves to, the lists (`whitelist`, `egress`, `managed`) and the decision
(`verdict`). An empty `addresses` list means no lookup was made. `question`: the sentence shown when the name is at an
address on the local network. `public_addresses`: addresses a resolver gives for the quiet targets, which still do not
ask.

## policy_file.json

One entry per set of policy sources. `machine`, `variable` and `registry` are null (absent), `{text}`, `{base64}` or
`{state}`; registry text is `reg query <key> /s` output. `expect` is null (unmanaged), `"strictest"`, or the settings
the case is about, where null means the setting is absent. `path` is the source the policy is reported from, and
`ignoredVariable` is true when an administrator's source replaces the file the variable names.

## repeated_keys.json

The fields of `policy_file.json`. A key written twice in one object, at any level and compared after its escapes are
decoded, makes the source unusable.

## program_lists.json

- `denylist`: one entry of the organization's list or of the user's own file, a command line, and whether the entry
  denies it. An entry names its program without a path, in lower case and without a Windows suffix; every suffix at the
  end goes, so `build.exe.cmd` names `build`, as the command `build.exe` does.
- `commands`: the fields of `commands.json`. On Windows a name of one or two letters between two `%` counts as a
  variable of cmd when the line holds a quote: cmd replaces it when it is set, and what it puts there can end the quote.
  Without a quote such a name is the text of a format (`+%Y%m%d`).

## git_folder_changes.json

The fields of `commands.json`, for changes at or below `.git`, a folder or a file. `os`: only on this system. Windows
and macOS do not tell letters of different case apart in a path.

## machine_file_owner.json

One entry per machine policy file: `path`, and `entries`, which says for each path on the way its `owner` (a user id, 0
is root), its `mode` (octal) and its `link` target. A path that is not in `entries` cannot be looked at. `expect` is
`used` or `unusable`.

With `system` `windows`, `/` is the drive, `owner` is a SID, and `access` is the access list: each entry has its `kind` (0
allows, 1 denies), its `flags` (0x8: only there to be inherited), its `mask` of rights and its `sid`. Without `access`
there is no list. `reparsePoint` marks a link or a junction, `noRights` a file system that keeps no rights. `names` holds
words that the reason has to contain.
