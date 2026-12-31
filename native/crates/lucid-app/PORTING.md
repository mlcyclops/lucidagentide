# lucid-app porting notes

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/main.ts` | `778aeabae491d4e08bb18afbb33eb42abfa06c3f` | `614cfcd3eb` |
| `desktop/splash.ts` | `f868087ef38e71e8c5c360b05bec7398ede3b992` | `614cfcd3eb` |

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
