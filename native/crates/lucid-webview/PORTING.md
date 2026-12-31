# lucid-webview porting notes

Spec (TypeScript, read-only): `desktop/navigation_policy.ts`, `desktop/plugins/ports.ts`,
`desktop/preview_resolve.ts:33`, `desktop/renderer/app.ts` (`:840`, `:19066`, `__lucid` messages
around `:11618` and `:12194`), `desktop/renderer/viz_artifact_popup.ts:13`.

| TypeScript | Rust | Notes |
| --- | --- | --- |
| `externalHttpUrl` | `lucid_base::url_policy::external_http_url` | Golden fixtures in `native/fixtures/webview/` (regenerate with `bun native/fixtures/webview/gen.ts`). |
| `pluginOrigin`, `PLUGIN_PORT_MIN/MAX` | `lucid_base::url_policy::plugin_origin`, constants | Same fixtures. |
| `pluginSelfNavigation` | `lucid_base::url_policy::plugin_self_navigation` | Same fixtures. |
| `installAppNavigation` frame rules | `nav::NavGate` | wry routes host loads through the same handler as page navigations, so the host announces each load with `host_load`; Electron told them apart by `event.initiator`. |
| iframe `sandbox` tokens | `sandbox::Sandbox` | See `docs/parity/evidence/WEBVIEW-ADR.md`. |
| `parent.postMessage({__lucid})` | `message::{BRIDGE_SCRIPT, parse, to_page_script}` | |
| `agentWin` in `main.ts` | `agent`, `host/agent*.rs` | A window of its own, see "The agent's browser". |
| iframe layout in the DOM | `geom::visible_bounds` + egui `EmbeddedView` | A native view cannot sit under egui paint; it hides instead. |

`frame.html` also draws the outline of Pick element and hands the mute to the page; the host mutes the view
(`preview_mute.ts`). `sandbox::LOCAL_SERVER_SANDBOX` is for a developer's server on this computer only.

On Linux the host destroys the GTK window `wry` put around a child view before the view goes (`Drop for Open` in
`host.rs`, `wry` 0.58.2): left behind, it ends the process with `BadWindow` when an accessibility client asks where it
is. `tests/page_window.rs` opens and closes views and asks. Drop it when `wry` destroys that window itself.

`host` is the `wry` host for web pages; the Preview mounts it. On Linux it is built only with `--cfg lucid_webkitgtk` (CI has no WebKitGTK).
Its content sits in a sandboxed iframe inside `frame.html`, so it has an origin of its own there. `examples/host` is the
earlier spike, a standalone Cargo project. Rebuild it: `podman build -t spikeweb examples/host/env && cd examples/host && env/run.sh cargo build --release && ./runall.sh`.

The whole old window in a web view, opened on demand beside the Rust window: `examples/old_pages`, with its numbers and
open points in `docs/parity/evidence/OLD-WINDOW.md`.

## The agent's browser

A top-level window beside LUCID's (`views::Source::Agent`), not a child view of it (ADR-R016). The panel queue `Views`
carries it, so the Linux library needed no new function.

| | Linux, `WebKitGTK` 2.40 | Windows, `WebView2` | macOS 11, `WKWebView` |
| --- | --- | --- | --- |
| Input the page takes for the user's | GDK events through GDK's queue | DevTools `Input.*` | `NSEvent` given to the view |
| Script world of our own | `call_async_javascript_function` | `Page.createIsolatedWorld` | `callAsyncJavaScript` in a `WKContentWorld` |
| Picture | `snapshot` | `Page.captureScreenshot` | `takeSnapshot` |
| No request reaches the engine's port | content filter | host rule of the browser, proved before the first page | content rule list |
| Storage of its own | folder, for the user alone | folder | WebKit's own store under a name, from macOS 14; in memory before |
| Page processes in a sandbox | bubblewrap, asked for by us | the browser's own | the system's |
| Run | yes | by the window test; the list below **not tried** | **not run**, compiled only |

- The gate (`agent::Gate`) decides every navigation, frames and redirects included: http(s) only, no password in the
  address, never the engine's port. This computer, its network, cloud metadata addresses and hosts the organization's
  lists stop need a `browser_open` that names them; whether the user is asked then is the engine's rule. The gate goes by
  the address as written, and what a page fetches inside itself is not its matter, apart from the engine's port.
- A page that wanted something this window does not open is told in the next picture's title and in the pill, without
  advice: the words of a page must not lead the agent anywhere.
- The title names the site and is set by us, because a page chooses its own title.
- Downloads, permissions, full screen and second windows are refused; the address of a second window loads in this one
  when it is http(s). An empty window or a document of the page's own does not replace the page.
- Linux: file chooser, print and sign-in dialogs are canceled, since they are outside the page. This window uploads no
  files. Script dialogs (`alert`) are shown in the page and wait for the user.
- Linux: `WebKit` starts page processes in bubblewrap only when asked before the first one, and ends the whole app when
  that fails. So it is tried first, and without it the browser does not open and says why. wry has no call for a context
  of ours; it takes one through `with_related_view`.
- `WebKit` forgets a named script world with its last holder. The window holds it, or nothing in `globalThis` lasts from
  one script to the next.
- `WebKit` tells no end for a load to a `#place` on the same page, and does not say which page an end is of. `Told` in
  `host/agent.rs` answers the first at once and asks a second time when another page came between. The same page is
  the one at the view's present address, which a page can change without a load.
- Windows: `WebView2` numbers the navigations, and wry passes no number on. So `host/agent_windows.rs` hears of them
  itself: the end of another navigation is no answer to a load, and a load whose place another took is asked for again.
- A page's `window.close()` ends the window as its X does. On Linux wry destroys the view then, and that is what is heard.
- `lucid-app/src/agent_browser.rs` gives no input when the page does not answer first: it would go to the page that
  comes next. The Electron app sends it.
- A script sent to a page that is being replaced is never answered.
- `WebKitGTK` takes a key only after the page has answered the last one. A text of more than 32 characters (200 with line
  breaks in it) goes in as one; the line breaks at its end stay the Enter key.
- An event of a page wakes the app in the library too: `lucid_web_wait` ends and says so.
- macOS: wry names no reason for a failed load; Cmd+Q, H, M and W are refused. A press on a `select` or a file field is
  answered with why, as are Space and the arrows on a focused `select`; `browser_run` chooses options. Drag and drop is not
  done, sliders and canvases are dragged. The page is asked first, and a frame of another site cannot be.
  It has 2 s to answer (`host/in_turn.rs`). After that, or when another page comes, that input and all behind it fail, and
  nothing of it is done later.
- macOS: a picture is `takeSnapshot`'s, which leaves out WebGL and video. Typed keys go through the user's input source,
  which may compose them; `Do::Fill` does not. Storage is in WebKit's own store under a name made from the folder.
- Windows: a file chooser is taken over by `Page.setInterceptFileChooserDialog`, `window.print()` does nothing. wry waits
  without a time limit for WebView2 to start, on the app's window thread, as for the panels' pages.
- A page that asks for a sign-in shows the server's own 401 page; no dialog asks for a name and password.

### Switched off on Windows and macOS until this list has passed (ADR-R016)

`browser_open` refuses there. `LUCID_AGENT_BROWSER=1` in LUCID's environment switches it on for a tester. Use the packaged
app. When all points hold on a system, take it out of `not_yet` (`lucid-app/src/agent_browser.rs`) and note who, when and
which version here.

1. The window test passes: `tests/agent_window.rs`, commands below.
2. An https page and an `http://` page open.
3. macOS: the cursor in LUCID's message box, then the agent presses Enter and letters on a page without a field. Nothing
   reaches LUCID. Again with an approval card open.
4. A picture of a long page, then a click on a small target at its far right and at its bottom. Again at 150 % (Windows)
   and on Retina.
5. `aB7/ ü€😀`, `Control+A`, a field filled. macOS: again with an input source that is not US.
6. The X during a load and at rest, `window.close()` of a page, open again, quit LUCID with the window open.
7. `page#place` twice, a host that is not there, a bad certificate, a download, a link to a local address.
8. A `<select>`, a file field, `alert()` and a sign-in dialog: LUCID stays usable.
9. A slider, then a draggable element, with the real mouse over another program.
10. LUCID minimized, the agent's window covered: clicks and pictures. Also a page with WebGL.
11. Camera, location, clipboard and screen sharing asked for by a page.
12. Signed in, closed, opened again: kept on Windows and from macOS 14.

### The window tests

`tests/agent_window.rs` goes through one window on a real web view: loading, aiming, typing, drag and drop, redirects, the
engine's port, dialogs, permissions, the X. It names each step, and a step a system cannot do is skipped by name. It does
nothing without `--ignored`. From `native/`:

| System | Command | Needs |
| --- | --- | --- |
| Linux | `RUSTFLAGS="--cfg lucid_webkitgtk" xvfb-run -a cargo test --locked -p lucid-webview --test agent_window -- --ignored` | WebKitGTK 4.1, bubblewrap, xdg-dbus-proxy, a screen |
| Windows | `cargo test --locked -p lucid-webview --test agent_window -- --ignored` | WebView2 runtime, a user logged in at the desktop (no service session) |
| macOS | the same as Windows | a user logged in at the desktop; nobody at the keyboard, one step needs the front window |

`cargo test --locked -p lucid-app --bin lucid-app a_goal_is_worked -- --ignored` works a goal on a real page through the
app's own steps, on Linux with the same flags. The Linux job of `package-rust.yml` runs both.

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/main.ts` | `97a7ea63025de7062b6379ef00982f5a76343092` | `358a8457f8` |
| `desktop/navigation_policy.ts` | `c7cf4dad3b7c832dc8c56bc948427b0302cdd2eb` | `72b8c7a3f7` |
| `desktop/plugins/ports.ts` | `ebb4e18e398dbd933e259c5c2e952f86c6a36288` | `72b8c7a3f7` |
| `desktop/preview_resolve.ts` | `37d41999ed3f9bbf4f640ba41293db5716f07fb5` | `72b8c7a3f7` |
| `desktop/renderer/app.ts` | `7d0a8c5473e169a95b33b977cb4687b8280a4bac` | `72b8c7a3f7` |
| `desktop/renderer/viz_artifact_popup.ts` | `bba921e383fda3b0206cdf7653f71da33bd9acb9` | `72b8c7a3f7` |
