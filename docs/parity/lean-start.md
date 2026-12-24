# omp and whisper-server start when they are needed

In the released app omp and whisper-server run from the first second. With the Rust app they run while they are in use. The TypeScript engine still starts both; `lucid-engine-rs` asks for this in the engine's start line ([engine-start-line.md](engine-start-line.md)). An engine without the two fields works as before.

Code: `desktop/lean_start.ts`, the part of `desktop/acp_backend.ts` that starts at `startLean`, `native/crates/lucid-ui/src/shell/omp_needed.rs` and `native/crates/lucid-ui/src/areas/chat/omp_needed.rs`. Tests: `desktop/lean_start.test.ts`, with a stand-in for omp that runs as a real process, and `the_window_in_front_has_omp_started` in `native/crates/lucid-ui/tests/chat_area.rs`.

## The setting

`IDLE_STOP_MS` in `native/crates/lucid-engine/src/start_line.rs`, 10 minutes. It goes into the line as `ompIdleMs` and `whisperIdleMs`.

## omp

**Start.** The window sends `POST /api/needed` when it comes to the front: at the start of the app after it has been drawn, and when the user returns from another program. After that it sends it on input, such as a click into the message box or a key. It never sends more than one a minute, so switching between windows does not repeat the start. A window behind others or a minimized one sends nothing, and a window in front that nobody touches lets omp stop. The answer comes when omp has the session open.

While prompts wait in the queue the message box sends `{"keep":true}` once a minute. That keeps a running omp and starts none.

Opening or starting a session, a prompt, a scheduled job, a goal loop and a change of model or mode start omp as well. A prompt that is sent while omp starts waits for it. Stop in that time means that the prompt is not sent.

**Lists.** Models, modes and commands are shown from `omp-catalog.json` in the data folder until omp has given them in this run. Modes and commands belong to one app version and one workspace; after a change that restarts omp (a key, an MCP server, the workspace) omp is asked for them again.

`GET /api/config` never waits for omp. It gives the last known models, also those of another workspace or from before a restart, and `asOf` with the time omp gave them (0: none are known) until omp has given its list in this run. `GET /api/config?fresh=1` answers when omp has given it. The New agent form, the model picker and the cards in Settings show the first answer and take the second when it comes. The title bar reads the first one again and again and so starts nothing. With no models known the form offers the engine's default, and the picker shows that it is loading.

A turn never uses the file: the model rules are applied to what omp itself says after its start.

**Stop.** After the idle time, if none of these holds:

- a turn, a goal loop or an automation in the chat runs, or a request to omp has no answer yet
- a question or approval is open
- a share is on whose guests may drive, or a guest's prompt waits
- a program runs that omp started after its first prompt; the interpreter behind the eval tool is one, and it keeps the variables of the session
- a sub-agent has no result yet
- the session file was written to within the idle time, or its last message does not end a turn
- the processes or the session file cannot be read

The last check and letting go of the process are one step, so nothing can begin in between. The next start waits until the old process has ended.

**Going on.** The new omp opens the same session before anybody else can use it, then mode, model and thinking are set if they differ. If the session cannot be opened, the prompt fails with the reason, nothing is sent, and the next prompt tries again. If omp no longer has the session, an incident is recorded and the prompt goes to a new one.

Side completions (Ask Lucid, summaries) have an omp of their own. It stops after the same time. Fleet lanes and scheduled agents have their own processes and are not touched.

## whisper-server

The first clip starts it, from the microphone or from a phone. The model is still fetched at the first start of the app. A server that somebody else started on the port is used and never stopped. On Linux the engine ends the servers of engines that have crashed when it starts: a server holds the process id of its engine in its environment, and it is such a leftover once its parent is another process. If the user stops the server in the settings, no clip starts it again.
