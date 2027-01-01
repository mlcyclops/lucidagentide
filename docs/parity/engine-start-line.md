# The engine's start line

While the TypeScript engine and the Rust engine run side by side, a program in front (`lucid-engine-rs`) listens on the port the app knows, starts the TypeScript engine and passes requests on. What the engine has to be told at its start comes as one line on its standard input. TypeScript: `desktop/engine_handoff.ts`. Rust: `hand_over` in `native/crates/lucid-engine/src/engine.rs`. `desktop/engine_handoff_cases.json` holds lines with the expected result, for the tests of both.

The starter sets `LUCID_ENGINE_HANDOFF=stdin` and writes the line right after the start. Without that variable an engine does not read standard input.

The app starts `lucid-engine-rs` in the same way and tells it `mainToken`, `vaultToken`, `settingsToken` and `credentials`; the crate's `src/start_line.rs` reads that line by the rules below. It adds the fields about itself (`publicPort`, `engineSocket`, `engineSecret`) and writes the line for the engine. That line always has a `settingsToken`: the app's, or one made for this run of `lucid-engine-rs` when the app told none, and the same for every engine of the run. With it the engine is started with `LUCID_SETTINGS_ROLE=owner`: it writes the settings file and takes the changes of the others ([settings-path.md](settings-path.md)). No token is in the environment or on the command line of either program. A `lucid-engine-rs` with a line belongs to the app: when the engine does not come up at the first try it ends with code 1 and `[front-door] cannot start: <reason>`, and with code 48 when the port is taken. While it waits for another LUCID or an earlier engine to end it prints `[front-door] waiting: <reason>`, which the app shows.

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
| `engineSecret` | token | what the engine proves itself with to the program in front, new for every start. Only with `publicPort` |
| `internalToken` | token | the token for the calls of the Rust engine ([internal-calls.md](internal-calls.md)). Only with `engineSocket`, and none of the other tokens. Without it the engine takes no such calls |
| `chat` | object | what the Rust engine's chat left to this one when the group `chat` changed its owner: `mode`, what the composer was set to, and `session`, whether there was a conversation. The engine starts in that mode also without a session, and tells the user when there was one and it cannot go on with it |
| `owners` | object | group name to `typescript` or `rust`: who owns each group of the table in this run ([README.md](README.md), "Engine owners"). Without it the engine owns every group and takes no locks, and does not start while a `lucid-engine-rs` runs on its data folder or somebody holds a group there |
| `personalKey` | 64 lowercase hexadecimal digits | while `owners` gives `personal` to `rust`: the key of the personal door, new for every run of `lucid-engine-rs`, a channel key of `harness/omp/engine_channel.ts` ([personal-door-cases.json](personal-door-cases.json)). Only with `personalUrl` |
| `personalUrl` | `http://127.0.0.1:<publicPort>/internal/personal` | the address of that door. Only with `personalKey` |
| `ompIdleMs` | whole number, 1 to 2147483647 | omp starts when it is needed and stops after this many milliseconds without use ([lean-start.md](lean-start.md)); without it omp runs all the time |
| `whisperIdleMs` | whole number, 1 to 2147483647 | the same for whisper-server |

With `owners` the engine reads the table, takes its lock for `publicPort` and makes sure that nobody holds one of its groups before it does anything else. It stops with the same kind of message when a group of the table is missing in `owners`, a name there is not in the table, the table cannot be read, the group `center` is not its own, `owners` and `LUCID_SETTINGS_ROLE` disagree on who writes the settings, or another process still holds its lock or one of its groups after 5 seconds.

A token is 32 to 512 printable ASCII characters without spaces. Unknown fields are ignored. A known field of the wrong kind, no line in time, or a line that is not such an object stops the engine with code 1 and `[engine] error: not started: <reason>`; the reason never holds any part of the line. Tokens named in the environment do not count when a line was announced.

With `publicPort` and no `engineSocket` the engine listens on the port that `PORT` names, which must differ from the public one.

## The proof

A question `GET /api/health` with the header `x-lucid-challenge: <64 hexadecimal digits>` gets the field `proof` in its answer: the HMAC-SHA256 of these digits with `engineSecret` as the key, in hexadecimal. `lucid-engine-rs` asks a new question at the start of every connection and passes requests on only after the right answer, on the same connection. It keeps up to 16 connections open for the next requests. Without an answer within 30 seconds the request gets 503. A client cannot ask through it: the header is not passed on. An engine without a secret leaves the field out. One that was given `owners` adds `owns` to the same answer, the names of its groups.

## The socket file

Measured with Bun 1.4.4, the version the app ships, on Linux, macOS and Windows:

- `Bun.serve({ unix: path })` takes a socket file on all three. Streamed answers, uploads, clients that leave and web sockets work as on a port. A named pipe (`\\.\pipe\...`) does not work on Windows.
- Each system tells a client which process listens on the file. `lucid-engine-rs` compares that with the engine it started, on every connection and before it sends anything.
- An answer may take as long as it needs, on a socket file as on a port.
- The file stays when the engine ends, and Bun does not listen on a file that is there. Every start gets a new name.
- A path has room for about 100 bytes.
