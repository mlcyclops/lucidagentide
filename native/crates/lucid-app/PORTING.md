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
  where it is; the old app counts the message box only. Pictures and files count with the text.
- The recovery notice wraps as the old `.recovery-note` does.
- macOS: winit's menu stays (Hide, Hide Others, Show All); its Quit item, which ends the app without asking, is
  pointed at a close instead (`mac_menu.rs`, type check only, not run). Cmd+M minimizes: that menu has no item for it.
  The Dock's Quit and a logout still end the app without a question.
- The end of a session closes without a question (`session_end.rs`, unix). Windows: winit passes no session message
  on, so a log off there is reported as an unclean run by the next start.
- The notifier ignores the feed's `viewing`: no view of this app shows the engine's promoted agent.
- A restart the user asked for closes without a question, as `app.relaunch()` does.
- The incident of an unclean run has no line about the engine port: the port is picked after the recovery.
