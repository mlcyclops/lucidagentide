# lucid-app porting notes

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/main.ts` | `778aeabae491d4e08bb18afbb33eb42abfa06c3f` | `614cfcd3eb` |
| `desktop/splash.ts` | `f868087ef38e71e8c5c360b05bec7398ede3b992` | `614cfcd3eb` |

## The agent's browser (`agent_browser.rs`)

`agentBrowserTick` and the `agentBrowser*` functions of `main.ts`, as a thread beside the engine's watchers. The window is
`lucid_webview::agent`; its notes are in that crate's `PORTING.md`. The scripts of the page are
`lucid_features::browser_snapshot`, the key names `lucid_relay_client::browser_keys`. Error texts are the old app's.

Different on purpose:

- A command as a whole has a second less than the engine waits for it (`limit`). After that it does nothing more to the
  page, and the commands behind it run.
- "Close tab" and "Stop agent" close the window directly, besides the engine's route, and a window the engine counts as
  closed is closed at the next look. The engine can drop a close it has waited for too long.
- The engine has 50 s to hand over its commands, because it keeps none it has answered with. The window's X and the chat's
  buttons work meanwhile. Commands that come after one of them were for the window that is gone and fail.
- Input is waited for until the page has it, at most half a second and a tenth of a second a key. A step after it
  then finds it done, and a text of which the page took only a part is reported as failed.
- A drag rests on its target for 150 ms before the button comes up: the X11 drag and drop needs the target's answer.
- What a page wanted to open and did not is named in the title of the next picture, the one text the agent reads of it.
- `Control+A` is the key A with Control; Shift is held only when it is named.
- `browser_open` refuses on Windows and macOS until a test by hand (ADR-R016).
- When the engine goes down the window closes: the agent that drove it is gone.
- Scroll runs in our own script world, where a page cannot have replaced `scrollBy`.
