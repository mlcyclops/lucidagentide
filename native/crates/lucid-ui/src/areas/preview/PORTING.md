# Preview panel port (`areas/preview`)

Sources: `desktop/renderer/app.ts` (preview panel, pan, Browse, the overflow menu, the markup canvas), `desktop/preview_file.ts`, `desktop/preview_inline.ts`,
`desktop/preview_resolve.ts`, `desktop/renderer/preview_zoom.ts`, `desktop/renderer/preview_tabs.ts`,
`desktop/renderer/preview_session.ts`, `desktop/renderer/preview_curtain.ts`.

Ported: the path field and Open (and Enter), markdown, text and raster images from
`GET /api/preview/file`, the engine's refusal reasons, the 1 MB text cut, the zoom group and
Ctrl/Meta+wheel; the Yours, Agent and Ask Lucid tabs (badge, close, Copy path menu, the tab picked on
open, the Agent tab dropped with a new conversation); the Device menu and its phone and tablet frames, on
every tab; pan mode (drag, arrow keys, Escape, window blur) and the overflow menu with Browse; the markup layer (pen, rectangle, text, five colours, cursor, clear); the curtain in front of the agent's files, with its retries and "Preview unavailable".

## Web pages

HTML, SVG, PDF and approved https sites go to the system web view through `lucid_webview::views`; `web.rs` lays them out,
`relay.rs` answers the agent's inspect, click and type tools, `notice.rs` explains a page that stayed blank. A view starts
when its tab first shows and closes with the panel. `lucid-app` hosts the views. On Linux that needs a build with
`RUSTFLAGS="--cfg lucid_webkitgtk"`; any other Linux build says that the web view is missing.

Open: no web view has been watched running in the app yet, on any system. Photographs of a page (Screenshot to chat, markup
on a page, the agent's `preview_screenshot`) exist on Linux only; elsewhere the panel says that it failed. The stills are
from before this panel. Later sections that say "needs the web view", "not wired" or "no Show in folder", Reload or
screenshot describe the build without one.

Files arrive as events: the chat raises `Offer::Agent` and `Activity`, and `Offer::Open` for a file link pressed in an
answer (`openPreviewFile`, the user's tab), Ask Lucid raises `Offer::AskLucid`, and the panel raises `Screenshot` for
the thread.

Intended differences:

- The panel draws the file itself from `/api/preview/file`; there is no served document, so
  `/api/preview/serve` and its CSP are not used. Every Open asks the engine again.
- The 1 MB text cut happens here: `/api/preview/file` returns the whole file.
- As in the original, a document is a dark page and a picture a white one in every theme.
- Markdown links only act for `http(s)` (`AreaCtx::open_external`).
- Quoted paths are unquoted before the request (backticks too).
- The empty-state message no longer mentions the agent or egress gating.
- Tabs have no kind icon; the Ask Lucid tab's kind is in its tooltip. Its tooltip does not promise "save it
  somewhere else": only Copy path is ported.
- Copy path is on the Ask Lucid tab's right-click menu, not on the image and not as a header button.
- The Device button and its menu rows have no device glyphs and no chevron. A frame wraps the markdown,
  text and images this build draws; HTML pages wait for the web view. An empty tab shows no frame.
- The overflow menu holds what this build has: Browse. It drops under the button but is not right-aligned
  to it. A failed file picker says why; there is no "Desktop app only" toast, this build is the desktop app.
- Pan mode: the wheel scrolls natively. Under a device frame it moves the frame's view, not the page inside.
- Dragging a page scrolls it only on a touch screen or in pan mode.
- Show in folder (`#prevReveal`) is absent, as in the original where the shell cannot reveal. It needs
  `AreaCtx::show_in_folder` over the shell's `Reveal` (`shell/mounts.rs`).
- A web address or a non-path is no longer kept as the tab's file (`showEmpty`), so Pan stays off for it.
- Markup is kept as shapes, not pixels: shrinking the panel keeps what fell outside, where the canvas
  dropped it. The swatches are named Red to White instead of their hex values, and Clear reads "Clear
  markup". The text is the app's regular face, not semibold. Without Screenshot to chat the drawing stays
  in the panel.
- The layer covers a loaded page only; an empty tab or a message takes no drawing.
- The curtain asks `/api/preview/probe` and nothing else: there is no probe frame and no paint look, so
  HTML, SVG and PDF are turned away ("it needs the web view"), and a web address is turned away without
  the egress check. No chip, thumbnail or swing-out: an unrequested file that gets through lands on the
  Agent tab with its dot. Verdict reasons are not logged. A retry's repaint comes from
  `titlebar_chip_ui`, which draws nothing.
- One document per tab is drawn; there is no hidden frame to keep loaded, so switching tabs does not keep
  the scroll position of the tab left.

Not ported:

- HTML, SVG and PDF show "needs the web view". AVIF shows that it can't be decoded.
- Markdown images show their alt text.
- Animated GIF and WebP show the first frame.
- Remote URLs, fleet lane and plugin tabs, Save image as and Show in folder on the Ask Lucid image, the
  rail badge, Show in folder, Reload, pick and screenshot. A lane tab only opens for HTML,
  SVG and PDF, none of which this build can draw.
- "Fit" has nothing oversized to shrink: text wraps and pictures are at most the panel's width, as
  in the original's image page. Pages that report their own size need the web view.
- Zooming does not keep the view's centre in place.
