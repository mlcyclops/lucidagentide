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

- A command is given up when the engine no longer waits for it (20 s to open, 10 s else). A page that never finishes
  held up every later command.
- Input is waited for until the page has it, at most half a second and a tenth of a second a key. A step after it
  then finds it done, and a text of which the page took only a part is reported as failed.
- A drag rests on its target for 150 ms before the button comes up: the X11 drag and drop needs the target's answer.
- A page that was not let go somewhere is named in the title of the next picture, the one text the agent reads of it.
- When the engine goes down the window closes: the agent that drove it is gone.
- Scroll runs in our own script world, where a page cannot have replaced `scrollBy`.
