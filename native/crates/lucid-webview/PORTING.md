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

`host` is the `wry` host for web pages; the Preview mounts it. On Linux it is built only with `--cfg lucid_webkitgtk` (CI has no WebKitGTK).
Its content sits in a sandboxed iframe inside `frame.html`, so it has an origin of its own there. `examples/host` is the
earlier spike, a standalone Cargo project. Rebuild it: `podman build -t spikeweb examples/host/env && cd examples/host && env/run.sh cargo build --release && ./runall.sh`.

The whole old window in a web view, opened on demand beside the Rust window: `examples/old_pages`, with its numbers and
open points in `docs/parity/evidence/OLD-WINDOW.md`.

## The agent's browser

A top-level window beside LUCID's (`views::Source::Agent`), not a child view of it. ADR-R002 item 1 speaks of views placed
in a panel; this window is placed by the desktop, so its reason (z-order, no position on Wayland) does not apply. The
panel queue `Views` carries it, so the Linux library needed no new function.

| | Linux, `WebKitGTK` 2.40 | Windows, `WebView2` | macOS 11, `WKWebView` |
| --- | --- | --- | --- |
| Input the page takes for the user's | GDK events through GDK's queue | DevTools `Input.*` | `NSEvent` given to the view |
| Script world of our own | `call_async_javascript_function` | `Page.createIsolatedWorld` | `callAsyncJavaScript` in a `WKContentWorld` |
| Picture | `snapshot` | `Page.captureScreenshot` | `takeSnapshot` |
| No request reaches the engine's port | content filter | host rule of the browser, proved before the first page | content rule list |
| Storage of its own | folder | folder | data store by name, from macOS 14; in memory before |
| Run | yes | **not run**, compiled only | **not run**, compiled only |

- The gate (`agent::Gate`) decides every navigation, frames and redirects included: http(s) only, no password in the
  address, never the engine's port. This computer, its network, cloud metadata addresses and hosts the organization's
  lists stop need a `browser_open` that names them, so the user is asked.
- The title names the site and is set by us, because a page chooses its own title.
- Downloads, permissions, full screen and second windows are refused; the address of a second window loads in this one.
- `WebKit` forgets a named script world with its last holder. The window holds it, or nothing in `globalThis` lasts from
  one script to the next.
- `WebKit` tells no end for a load to a `#place` on the same page, and does not say which page an end is of. `Told` in
  `host/agent.rs` answers the first at once and asks a second time when another page came between.
- A script sent to a page that is being replaced is never answered.
- `WebKitGTK` takes a key only after the page has answered the last one. A text of more than 32 characters (200 with line
  breaks in it) goes in as one; the line breaks at its end stay the Enter key.
- An event of a page wakes the app in the library too: `lucid_web_wait` ends and says so.
- macOS: wry names no reason for a failed load, a page's own `window.close()` does nothing, Cmd+Q, H, M and W are refused.

With a real web view, by hand, in an environment that has `WebKitGTK` and a screen:
`RUSTFLAGS="--cfg lucid_webkitgtk" xvfb-run cargo test -p lucid-webview --test agent_window -- --ignored` and
`... cargo test -p lucid-app a_goal_is_worked -- --ignored`.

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
