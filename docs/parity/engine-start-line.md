# The engine's start line

While the TypeScript engine and the Rust engine run side by side, a program in front (`lucid-engine-rs`) listens on the port the app knows, starts the TypeScript engine and passes requests on. What the engine has to be told at its start comes as one line on its standard input. TypeScript: `desktop/engine_handoff.ts`. Rust: `hand_over` in `native/crates/lucid-engine/src/engine.rs`. `desktop/engine_handoff_cases.json` holds lines with the expected result, for the tests of both.

The starter sets `LUCID_ENGINE_HANDOFF=stdin` and writes the line right after the start. Without that variable an engine does not read standard input.

## The line

One JSON object in UTF-8, ended by a newline, at most 1 MiB. The starter may close the pipe after it. What follows the line is not read. The engine takes it before it starts anything and before it listens, and waits 10 seconds for it.

| Field | Kind | Meaning |
|---|---|---|
| `v` | number, required | the version, `1` |
| `mainToken` | token, required | the UI token of this start |
| `vaultToken` | token | the key of the main-only vault routes; without it they stay closed |
| `credentials` | object | variable name (`LUCID_` and capital letters, digits, `_`) to value; an entry that does not fit is left out |
| `publicPort` | whole number, 1 to 65535 | the port the program in front listens on. The engine gives this one out and expects it in `Host` and `Origin` |
| `settingsToken` | token | the token for settings changes between programs ([settings-path.md](settings-path.md)) |
| `engineSocket` | full path | the socket file the engine listens on instead of a port. Only with `publicPort` |
| `internalToken` | token | the token for the calls of the Rust engine ([internal-calls.md](internal-calls.md)). Only with `engineSocket`, and none of the other tokens. Without it the engine takes no such calls |
| `owners` | object | group name to `typescript` or `rust`: who owns each group of the table in this run ([README.md](README.md), "Engine owners"). Without it the engine owns every group and takes no locks |

With `owners` the engine reads the table and takes the locks of its groups before it does anything else. It stops with the same kind of message when a group of the table is missing in `owners`, a name there is not in the table, the table cannot be read, the group `center` is not its own, `owners` and `LUCID_SETTINGS_ROLE` disagree on who writes the settings, or another process still holds one of its locks after 5 seconds.

A token is 32 to 512 printable ASCII characters without spaces. Unknown fields are ignored. A known field of the wrong kind, no line in time, or a line that is not such an object stops the engine with code 1 and `[engine] error: not started: <reason>`; the reason never holds any part of the line. Tokens named in the environment do not count when a line was announced.

With `publicPort` and no `engineSocket` the engine listens on the port that `PORT` names, which must differ from the public one.

## The socket file

Measured with Bun 1.4.4, the version the app ships, on Linux, macOS and Windows:

- `Bun.serve({ unix: path })` takes a socket file on all three. Streamed answers, uploads, clients that leave and web sockets work as on a port. A named pipe (`\\.\pipe\...`) does not work on Windows.
- Each system tells a client which process listens on the file. `lucid-engine-rs` compares that with the engine it started, on every connection and before it sends anything.
- `server.timeout(request, seconds)` has no effect on a socket file in Bun 1.4.4 (it has in 1.5.0). The engine therefore sets `idleTimeout: 0` there, or an answer that takes longer than the limit would be cut.
- The file stays when the engine ends, and Bun does not listen on a file that is there. Every start gets a new name.
- A path has room for about 100 bytes.
