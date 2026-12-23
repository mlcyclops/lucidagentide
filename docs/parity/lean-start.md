# omp and whisper-server start when they are needed

In the released app omp and whisper-server run from the first second. With the Rust app they run while they are in use. The TypeScript engine still starts both; `lucid-engine-rs` asks for this in the engine's start line ([engine-start-line.md](engine-start-line.md)). An engine without the two fields works as before.

Code: `desktop/lean_start.ts`, the part of `desktop/acp_backend.ts` that starts at `startLean`, `native/crates/lucid-ui/src/areas/chat/omp_needed.rs`. Tests: `desktop/lean_start.test.ts`, with a stand-in for omp that runs as a real process.

## The setting

`IDLE_STOP_MS` in `native/crates/lucid-engine/src/engine.rs`, 10 minutes. It goes into the line as `ompIdleMs` and `whisperIdleMs`.

## omp

**Start.** The message box sends `POST /api/needed` when it gets the focus, and at most once a minute while somebody types or prompts wait in the queue. The answer comes when omp has the session open. Opening or starting a session, a prompt, a scheduled job, a goal loop and a change of model or mode start omp as well. A prompt that is sent while omp starts waits for it. Stop in that time means that the prompt is not sent.

**Lists.** Models, modes and commands are shown from `omp-catalog.json` in the data folder until omp has given them in this run. The file belongs to one app version and one workspace. After a change that restarts omp (a key, an MCP server, the workspace) omp is asked again. A turn never uses the file: the model rules are applied to what omp itself says after its start.

**Stop.** After the idle time, if none of these holds:

- a turn, a goal loop or an automation in the chat runs, or a request to omp has no answer yet
- a question or approval is open
- a share is on whose guests may drive, or a guest's prompt waits
- a program runs that omp started after its first prompt; the interpreter behind the eval tool is one, and it keeps the variables of the session
- a sub-agent has no result yet
- the session file was written to within the idle time, or its last message does not end a turn
- the processes or the session file cannot be read

The last check and letting go of the process are one step, so nothing can begin in between. The next start waits until the old process has ended.

**Going on.** The new omp opens the same session before anybody else can use it, then mode, model and thinking are set if they differ. What was allowed for one turn ends with the turn, as always. If the session cannot be opened, the prompt fails with the reason, nothing is sent, and the next prompt tries again. If omp no longer has the session, an incident is recorded and the prompt goes to a new one.

The security extension is loaded at every start by the same code as before. If it is missing, omp does not start.

Side completions (Ask Lucid, summaries) have an omp of their own. It stops after the same time. Fleet lanes and scheduled agents have their own processes and are not touched.

## whisper-server

The first clip starts it, from the microphone or from a phone. The model is still fetched at the first start of the app. A server that somebody else started on the port is used and never stopped. If the user stops the server in the settings, no clip starts it again.
