# omp and whisper-server start when they are needed

In the released app omp and whisper-server run from the first second. With the Rust app they run while they are in use. The TypeScript engine still starts both; `lucid-engine-rs` asks for this in the engine's start line ([engine-start-line.md](engine-start-line.md)). An engine without the two fields works as before.

Code: `desktop/lean_start.ts`, the part of `desktop/acp_backend.ts` that starts at `startLean`, `harness/omp/open_work_extension.ts` (LUCID's part inside omp), `native/crates/lucid-ui/src/shell/omp_needed.rs` and `native/crates/lucid-ui/src/areas/chat/omp_needed.rs`. Tests: `desktop/lean_start.test.ts`, with a stand-in for omp that runs as a real process; `harness/omp/open_work_extension.test.ts`; `the_window_in_front_has_omp_started` in `native/crates/lucid-ui/tests/chat_area.rs`; and `desktop/scripts/demo_lean_work.ts`, which runs the real engine with the real omp and an offline model, one case per kind of open work.

## The setting

`IDLE_STOP_MS` in `native/crates/lucid-engine/src/start_line.rs`, 10 minutes. It goes into the line as `ompIdleMs`, and as `whisperIdleMs` while the TypeScript engine owns the group `voice`. While `lucid-engine-rs` owns that group, `whisperIdleMs` is left out: that program starts and stops whisper-server itself, after the same time.

## omp

**Start.** The window sends `POST /api/needed` when it comes to the front: at the start of the app after it has been drawn, and when the user returns from another program. After that it sends it on input, such as a click into the message box or a key. It never sends more than one a minute, so switching between windows does not repeat the start. A window behind others or a minimized one sends nothing, and a window in front that nobody touches lets omp stop. The answer comes when omp has the session open.

While prompts wait in the queue the message box sends `{"keep":true}` once a minute. That keeps a running omp and starts none.

Opening or starting a session, a prompt, a scheduled job, a goal loop and a change of model or mode start omp as well. A prompt that is sent while omp starts waits for it. Stop in that time means that the prompt is not sent.

**Lists.** Models, modes and commands are shown from `omp-catalog.json` in the data folder until omp has given them in this run. Modes and commands belong to one app version and one workspace; after a change that restarts omp (a key, an MCP server, the workspace) omp is asked for them again.

`GET /api/config` never waits for omp. It gives the last known models, also those of another workspace or from before a restart, and `asOf` with the time omp gave them (0: none are known) until omp has given its list in this run. `GET /api/config?fresh=1` answers when omp has given it. The New agent form, the model picker and the cards in Settings show the first answer and take the second when it comes. The title bar reads the first one again and again and so starts nothing. With no models known the form offers the engine's default, and the picker shows that it is loading.

A turn never uses the file: the model rules are applied to what omp itself says after its start.

**Stop.** After the idle time, and only when omp says itself that nothing is open. First the engine looks at what it can see from outside. omp stays if one of these holds:

- a turn, a goal loop or an automation in the chat runs, or a request to omp has no answer yet
- a question or approval is open
- a share is on whose guests may drive, or a guest's prompt waits
- a program runs that omp started after its first prompt; the interpreter behind the eval tool is one, and it keeps the variables of the session
- the session file was written to within the idle time, or its last message does not end a turn
- the processes or the session file cannot be read

Then it waits for omp's own word. Much of what omp does has no process: a background job of its shell (`cmd &`, a loop, `sleep`), a sub-agent, a job whose result is not delivered yet. `open_work_extension.ts` runs inside the chat's omp and posts every two seconds (more often with a shorter idle time) what the session has open: a turn, a waiting message, running jobs by kind and number, an undelivered result. It reads `ctx.getAsyncJobSnapshot()`, `ctx.isIdle()` and `ctx.hasPendingMessages()`, which omp 19.6.0 and 19.8.12 both have. The engine stops omp only after an answer with nothing in it that came after the engine asked itself the question, from the omp that runs now and for the chat's session, and only if no other session of that omp named open work in that time. No answer within three reports, an omp that lacks the calls, an error or an answer from another process: omp stays, and the engine's log says why (`[lean] omp stays: ...`). When the work has ended, the next look lets omp stop.

What counts as omp's word: only the chat's session and sessions that were the chat's while this omp ran speak; an answer that names open work is not taken back by a later empty one inside the time the engine looks back; a word is at most 8 KB with at most 16 entries, and at most 64 sessions are kept. The extension reads where to post once and empties those two values in the environment, so a command the agent runs does not get them. The report every two seconds stays: measured, it costs under 0.1 % of one core, and asking only on demand would need a second channel from the engine into omp.

Two things this does not change. A new chat ends a background job of the chat that was left, with or without the idle stop; that is omp's behaviour when the session changes. Work inside a stdio MCP server that omp started before its first prompt (a timer, a thread) is seen by neither look and ends with omp; the engine's own settings add only http and sse servers.

The last check and letting go of the process are one step, so nothing can begin in between. The next start waits until the old process has ended.

**Going on.** The new omp opens the same session before anybody else can use it, then mode, model and thinking are set if they differ. If the session cannot be opened, the prompt fails with the reason, nothing is sent, and the next prompt tries again. If omp no longer has the session, an incident is recorded, the prompt goes to a new one, and the chat shows a note that the earlier conversation could not be opened again.

**What the stopped process held is gone, and the agent is told.** Shell variables, functions and activated environments, variables of eval cells and the state an MCP server keeps per connection lived in the old process. The first prompt that is really sent to the new process of the same session begins with one line that says so (in front of the notes that `carriedNotes` adds), and the chat of the Rust app shows the same sentence as a note (`{"type":"note","text":...}` in the stream, `ChatEvent::Note`; the Electron window does not read this event). It is said once. omp stores the line inside the user's turn, so everything that reads a conversation back takes it out of the user's words (`shownUserText` in `desktop/sessions.ts`): the history page gives it as `note` on that message, which the Rust app shows as a note again, and the title, the search text and an export do not have it. The rule is the same for every way a process is replaced under a session that goes on: the idle stop, omp dying, a recovery of a stuck turn. A change that begins a new session (a key saved, an MCP server changed, another folder) tells the agent nothing, since a new session holds nothing; the chat shows a note that this message starts a new session. A model change keeps the process, so nothing is lost.

Side completions (Ask Lucid, summaries) have an omp of their own. It stops after the same time. Fleet lanes and scheduled agents have their own processes and are not touched.

## whisper-server

The first clip starts it, from the microphone or from a phone. The model is still fetched at the first start of the app. A server that somebody else started on the port is used and never stopped. On Linux the engine ends the servers of engines that have crashed when it starts: a server holds the process id of its engine in its environment, and it is such a leftover once its parent is another process. If the user stops the server in the settings, no clip starts it again.

While `lucid-engine-rs` owns `voice` (`native/crates/lucid-engine/src/voice/`), as the built-in table says, it is the one that does this. It starts the server before it passes a clip of the microphone (`POST /api/transcribe`) on to the engine, and the server counts as used until the answer is through. A phone's clip reaches the engine over the relay and not through that program, so there the server starts with a share that guests may drive and stays up while the share is on. The same program fetches Whistle's files where no folder has them, since the engine then cannot.
