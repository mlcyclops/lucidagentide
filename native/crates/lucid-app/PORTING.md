# lucid-app porting notes

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/main.ts` | `778aeabae491d4e08bb18afbb33eb42abfa06c3f` | `614cfcd3eb` |
| `desktop/splash.ts` | `f868087ef38e71e8c5c360b05bec7398ede3b992` | `614cfcd3eb` |
| `desktop/update_loop.ts` | `fc2ebc8dabe83532f4d5de0dda8f7b4e07d302b9` | `9ec6726ba8` |

## Closing, notifications, the end of a run

Deliberate differences from `main.ts` and `confirmWindowClose` (`app.ts`):

- The close question is a dialog that waits, not a toast that leaves after 8 s. It is asked on every way to close (the
  old app asks only its own button and the palette), and also over a working Fleet agent, which the end of the app
  cuts off. Unsent text counts in the message box, in a Fleet card's box and in Ask Lucid, and the question names
  where it is; the old app counts the message box only. Pictures and files count with the text, and so does a prompt
  that waits (staged, or in the hold-or-push choice). The splash and the engine's failure screen ask too.
- The close is decided in `App::logic`: eframe draws nothing for a minimized or covered window.
- The recovery notice wraps as the old `.recovery-note` does.
- macOS: winit's menu stays (Hide, Hide Others, Show All); its Quit item, which ends the app without asking, is
  pointed at a close instead (`mac_menu.rs`, type check only, not run). Cmd+M minimizes: that menu has no item for it.
  The Dock's Quit, a logout and a shutdown still end the app without a question; the run is ended and marked clean on
  `NSApplicationWillTerminateNotification` (not run). An engine that would not stop then leaves the run unclean, so the next
  start looks for it.
- The end of a session closes without a question (`session_end.rs`). Unix: a signal; more of them within the quit
  budget change nothing. Windows: the window is subclassed for `WM_ENDSESSION` (not run).
- A run that dies of a panic is not marked clean.
- The notifier holds nothing back for the agent looked at: no view of this app shows one.
- Windows toasts register the flavor's product name under `HKCU\Software\Classes\AppUserModelId`. Nothing removes the
  key: the native package is a folder, with no uninstaller.
- A restart the user asked for closes without a question, as `app.relaunch()` does.
- The incident of an unclean run has no line about the engine port: the port is picked after the recovery.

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
