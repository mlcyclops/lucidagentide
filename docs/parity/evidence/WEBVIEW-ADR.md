# ADR-R00? (proposed as ADR-R002): web views in the Rust app are `wry` child views over egui `EmbeddedView` rects, X11 only on Linux, hidden while egui paints over them

Status: proposed by spike `spike/lucid-webview` (2026-12-21). The integration lead assigns the number.

## Context

The Electron app shows untrusted web content in iframes inside the renderer: the app preview
(`PREVIEW_SANDBOX = "allow-scripts allow-forms allow-modals"`, `desktop/preview_resolve.ts:33`),
plugin tabs (`PLUGIN_FRAME_SANDBOX`, `desktop/renderer/app.ts:19066`), the Trainer
(`allow-scripts allow-same-origin`, `app.ts:840`) and viz artifacts (`allow-scripts`,
`viz_artifact_popup.ts:13`), plus a separate agent browser window (`desktop/main.ts:1117-1300`).
`desktop/navigation_policy.ts` blocks every navigation the content starts, except a plugin page
moving within its own loopback origin, and denies every `window.open`. Frames talk to the app with
`parent.postMessage({__lucid: kind, ...})`.

ADR-R001 picked eframe 0.38 and `wry` for the Rust port. The open question: can a `wry` 0.58
child view live inside the eframe window, follow an egui panel, and keep these rules?

## What was measured

Host: `native/crates/lucid-webview/examples/host` (eframe 0.38.1 glow, wry 0.58.2, WebKitGTK
2.54.5, Arch container on r630, Xvfb + openbox, software GL). Six views at once, one per sandbox.
Logs and PNGs: `docs/parity/evidence/WEBVIEW-*`.

| Question | Result on Linux |
| --- | --- |
| Child view from eframe's window handle, X11 | Works. `build_as_child(frame)`; needs `gtk::init()` and `gtk::main_iteration_do(false)` pumped each egui frame. |
| Same, native Wayland | Fails: `create-failed A the window handle kind is not supported` (wry only takes an Xlib handle). wry's own advice (`build_gtk` in a `gtk::Fixed`) needs a GTK host window, which winit is not. |
| Wayland desktop through XWayland | Works: unset `WAYLAND_DISPLAY`, `GDK_BACKEND=x11`; all six views created and painted under weston + XWayland. |
| Placement, scroll, resize | egui 0.38 `EmbeddedView` reports each view's visible rect after the pass (`PlatformOutput::embedded_views`); `App::output_hook` calls `set_bounds`. Scroll and a window resize to 700x380 clip and move the views in the same frame. |
| Z-order against egui popups | A child X window is always above the GL surface: an egui window drawn over views A to C is hidden behind them. GTK `shape_combine_region` on wry's GTK toplevel had no visible effect (wry's own X container window is not reachable through its API). Hiding the view while `egui_paint_areas` is non-empty works. |
| Focus and keyboard | Click into a view, type: page gets `abc`. Click the egui text field, type: egui gets `xyz`. Needs a window manager; under bare Xvfb neither got keys. |
| Navigation outside the allowlist | Blocked by `NavGate` in `with_navigation_handler`. Views C to F logged `location.href`, form posts and `about:blank` iframe loads as `-> Block`; the page stays put. Views A and B (`allow-modals`) reached only the `about:blank` iframe load: the test page's `alert` holds them before the other two steps, so those two paths are not measured there. |
| Server redirects | Not measured (the test server sends none). `NavGate` lets an announced host load redirect within its own origin until the view commits (`committed()` from `PageLoadEvent::Started`); a cross-origin redirect is blocked. Electron's `will-redirect` lets a host-initiated frame load redirect anywhere. |
| New-window requests | `with_new_window_req_handler` sees every `window.open` and returns `Deny`. |
| Storage isolation | `with_incognito(true)` gives each view its own ephemeral store (B never sees A's write). Views without incognito share storage only when handed the same `WebContext`; with wry's default each view got a separate context (D saw C's write only with the shared context). |
| Sandbox features | Dialogs blocked by an all-frames init script (also inside a child iframe the page creates); `form.submit()` and `requestSubmit()` stubbed. With `allow-modals`, `alert` shows a real dialog drawn inside the view. Not measured: JS off (all six sandboxes allow scripts, so `Sandbox` turning JavaScript off never ran) and download refusal (the test page starts no download; `with_download_started_handler` is wired but logged nothing). |
| Messages, both ways | Page `parent.postMessage` reaches the host through `BRIDGE_SCRIPT` and `window.ipc`; host to page through `evaluate_script` with a JSON payload; round trip under 10 ms. |
| Memory | PSS of the host plus all WebKit processes: 389 MB with 1 view, 647 MB with 3, 965 MB with 6, so about 110 to 130 MB per extra view; each view is its own `WebKitWebProcess` (RSS about 280 MB each, mostly shared pages). Host before any view: 136 MB PSS. |
| First paint | Cold, view created to the page's second `requestAnimationFrame`: 1.0 to 1.2 s on Xvfb, 1.4 to 1.6 s on XWayland (the page itself reports 0.67 to 0.97 s). A reload in a live view: 19 ms. |

The fallback, a borderless GTK popup window kept over the panel rect, behaves the same on X11
(placement, clipping, z-order problem and all) and adds a second top-level window to manage. On
native Wayland it creates and loads, but GTK cannot place a top-level window at absolute
coordinates there, so it cannot follow the panel [INFERENCE: no screenshot under headless weston].
It solves nothing the child view does not.

## Decision

1. Web content is a `wry` child view (`build_as_child`) whose rect comes from an egui
   `EmbeddedView::above()` widget and is applied in `App::output_hook`. No separate-window fallback.
2. Linux runs the app on X11. On a Wayland session the launcher sets `GDK_BACKEND=x11` and clears
   `WAYLAND_DISPLAY` so eframe and GTK both use XWayland. Native Wayland web views wait for wry
   support.
3. Z-order rule for the UI: **while any egui window, popup, menu, tooltip or modal intersects a web
   view (`EmbeddedViewOutput::egui_paint_areas` is non-empty), the view is hidden.** UI that must
   sit over web content (menus on the preview, toasts) opens beside it or in its own egui layer
   outside the view rect. The panel shows a placeholder (or a last-frame snapshot) while hidden.
4. Security policy lives in `lucid-webview` (toolkit-free, tested against golden fixtures from the
   TypeScript): `NavGate` allows only URLs the host announced with `host_load`, plus plugin
   self-navigation (plus same-origin redirects of an announced load), and denies every new window;
   only a new-window request may go to the OS browser, never a page-initiated navigation; `Sandbox` maps a `sandbox` attribute to engine
   settings and an all-frames init script. The init script is a second line, never the boundary.
5. Each untrusted view without `allow-same-origin` is incognito. Views with it share one
   `WebContext` per trust group (plugins, Trainer), as one Electron partition does.
6. wry and WebKitGTK stay out of the CI workspace build until the CI image has
   `libwebkit2gtk-4.1-dev`; the host lives in a standalone Cargo project under the crate's examples.

## Kept and flagged differences from Electron

- No opaque origin: a view without `allow-same-origin` still runs with its real origin
  (ephemeral storage, same-origin `fetch`, `event.origin` not `"null"`). Closing it needs a unique
  per-view origin (custom scheme) for those views.
- `allow-forms` and `allow-modals` have no engine switch in WebKitGTK; they are JavaScript shims.
  The navigation gate still blocks where a form would go.
- A `WebContext` made before eframe opens its window crashed winit (`XMapRaised` GLXBadWindow);
  create it after the first frame.

## Windows and macOS (untested here)

wry 0.58 docs promise `build_as_child` on both: a child HWND hosting a WebView2 controller on
Windows, an `NSView` subview of the content view on macOS. Incognito needs WebView2 runtime
101.0.1210.39 or later; macOS uses the non-persistent data store. On Windows, init scripts always
reach subframes. The z-order rule applies to both (the view is a native child above the GL
surface) [INFERENCE from the same structure, not run]. The Mac and Windows teams must run
`examples/host` and check:

1. Six views appear in the six red-bordered rects, retina or 150 % scaling included
   (`pixels_per_point` other than 1).
2. The egui popup at 8 to 12 s is visible (hide rule) and hidden behind the views with
   `COVER=ignore`.
3. Scroll at 12.5 s and resize at 15 s move and clip the views in the same frame; no lag or
   flicker on window drag.
4. Typing after clicking a view reaches the page (`ipc A input`); typing after clicking the
   egui field reaches egui (`egui-text`); Tab and Escape do not get stuck in the view.
5. Log lines: every `https://example.com/*` navigation `-> Block`, every `new-window ... Block`,
   B and E never see stored values, D sees `C` only with `SHARED=1`, C to F `alert-returned`
   and `child-alert` are `undefined`.
6. PSS or private working set per extra view, and first-paint time.
7. macOS: the view does not steal first responder from egui after the click test; Windows:
   DPI change when moving between monitors keeps the rect aligned.
