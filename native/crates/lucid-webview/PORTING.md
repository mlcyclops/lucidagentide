# lucid-webview porting notes

Spec (TypeScript, read-only): `desktop/navigation_policy.ts`, `desktop/plugins/ports.ts`,
`desktop/preview_resolve.ts:33`, `desktop/renderer/app.ts` (`:840`, `:19066`, `__lucid` messages
around `:11618` and `:12194`), `desktop/renderer/viz_artifact_popup.ts:13`.

| TypeScript | Rust | Notes |
| --- | --- | --- |
| `externalHttpUrl` | `lucid_base::url_policy::external_http_url` | Golden fixtures in `native/fixtures/webview/` (regenerate with `bun native/fixtures/webview/gen.ts`). Quirk kept: `http:///x` becomes `http://x/` and passes. |
| `pluginOrigin`, `PLUGIN_PORT_MIN/MAX` | `lucid_base::url_policy::plugin_origin`, constants | Same fixtures. |
| `pluginSelfNavigation` | `lucid_base::url_policy::plugin_self_navigation` | Same fixtures. |
| `installAppNavigation` frame rules | `nav::NavGate` | wry routes host loads through the same handler as page navigations, so the host announces each load with `host_load`; Electron told them apart by `event.initiator`. |
| iframe `sandbox` tokens | `sandbox::Sandbox` | No opaque origin and no engine switch for forms and modals: see the flagged differences in `docs/parity/evidence/WEBVIEW-ADR.md`. |
| `parent.postMessage({__lucid})` | `message::{BRIDGE_SCRIPT, parse, to_page_script}` | |
| iframe layout in the DOM | `geom::visible_bounds` + egui `EmbeddedView` | A native view cannot sit under egui paint; it hides instead. |

The `wry` host is `examples/host`, a standalone Cargo project (CI has no WebKitGTK). Rebuild the
spike: `podman build -t spikeweb examples/host/env && cd examples/host && env/run.sh cargo build --release && ./runall.sh`.
