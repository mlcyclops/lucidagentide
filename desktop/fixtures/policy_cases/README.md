# Policy cases

Plain data that states how commands and permission asks are rated. The TypeScript tests read it, and a port in another language can read the same files. No command here is ever run.

## commands.json

`commands` holds one entry per command line:

| Field | Meaning |
| --- | --- |
| `id` | Stable name of the case. |
| `command` | The command line, exactly as the agent sends it. |
| `shell` | `posix` or `windows`: the kind of shell that reads the line. Absent: the rating is the same for both. |
| `risk` | `safe` runs without asking. `risky` goes through the approval rules. |
| `tier` | `T0` reads, `T1` changes local files, `T2` reaches another machine, `T3` can destroy or is not known, `T4` always asks. |
| `key` | The program a standing allow is stored under. `null`: nothing can be stored. Absent: this case says nothing about the key. |
| `alwaysPrompt` | True when a standing allow does not answer the ask. |

How a tier is chosen when a program has options: an option that starts another program or changes the machine is `T3`, an option that writes a file is `T1` (`find` is `T3` for both), and git commands that work with a remote are `T2`.

`asks` holds one entry per permission ask:

| Field | Meaning |
| --- | --- |
| `toolCall` | The tool call of the ask, as the agent sends it. |
| `requestTools` | Tool names sent beside the tool call. Absent: none. |
| `store` | The saved approval settings: `dangerMode`, `allowPrograms`, `denyPrograms`. |
| `floor` | True when the ask reaches a person even after a grant for the session. |
| `class` | `command`: rated by its command text. `eval`: rated as code, or as code and command together when the ask of a code tool carries both. `none`: not an ask to run something. |

## commands_more.json

The same two lists. `commands` covers home folders, variables, globs, harmless settings, devices, git remotes, redirects, comments, escapes, addresses, omp's own addresses and code given to an interpreter. `asks` holds asks that carry code, alone or beside a command, or more than one command: `floor` is true when any of them always asks.

## quoted_line_breaks.json

The same fields as `commands`, for line breaks inside quoted text. `shell` is always given.

## always_prompt_forms.json

Every entry of `commands`, put in place of the first `{}` of every entry of `frames`, is `T4` with `alwaysPrompt`.

## ordinary_commands.json

Everyday commands from this repository, each with its `source` file. `before` is the rating at commit bfaeb6506. A command that ran without asking there still does, unless the entry has a `reason`, which says why it asks.
