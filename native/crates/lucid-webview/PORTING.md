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
| iframe layout in the DOM | `geom::visible_bounds` + egui `EmbeddedView` | A native view cannot sit under egui paint; it hides instead. |

`frame.html` also draws the outline of Pick element and hands the mute to the page; the host mutes the view
(`preview_mute.ts`). `sandbox::LOCAL_SERVER_SANDBOX` is for a developer's server on this computer only.

`host` is the `wry` host for web pages; the Preview mounts it. On Linux it is built only with `--cfg lucid_webkitgtk` (CI has no WebKitGTK).
Its content sits in a sandboxed iframe inside `frame.html`, so it has an origin of its own there. `examples/host` is the
earlier spike, a standalone Cargo project. Rebuild it: `podman build -t spikeweb examples/host/env && cd examples/host && env/run.sh cargo build --release && ./runall.sh`.

The whole old window in a web view, opened on demand beside the Rust window: `examples/old_pages`, with its numbers and
open points in `docs/parity/evidence/OLD-WINDOW.md`.

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/navigation_policy.ts` | `c7cf4dad3b7c832dc8c56bc948427b0302cdd2eb` | `72b8c7a3f7` |
| `desktop/plugins/ports.ts` | `ebb4e18e398dbd933e259c5c2e952f86c6a36288` | `72b8c7a3f7` |
| `desktop/preview_resolve.ts` | `37d41999ed3f9bbf4f640ba41293db5716f07fb5` | `72b8c7a3f7` |
| `desktop/renderer/app.ts` | `7d0a8c5473e169a95b33b977cb4687b8280a4bac` | `72b8c7a3f7` |
| `desktop/renderer/viz_artifact_popup.ts` | `bba921e383fda3b0206cdf7653f71da33bd9acb9` | `72b8c7a3f7` |
