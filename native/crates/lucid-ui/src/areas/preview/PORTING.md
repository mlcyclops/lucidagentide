# Preview panel port (`areas/preview`)

Sources: `desktop/renderer/app.ts` (preview panel), `desktop/preview_file.ts`, `desktop/preview_inline.ts`,
`desktop/preview_resolve.ts`, `desktop/renderer/preview_zoom.ts`.

Ported: the path field and Open (and Enter), markdown, text and raster images from
`GET /api/preview/file`, the engine's refusal reasons, the 1 MB text cut, the zoom group and
Ctrl/Meta+wheel.

Intended differences:

- The panel draws the file itself from `/api/preview/file`; there is no served document, so
  `/api/preview/serve` and its CSP are not used. Every Open asks the engine again.
- The 1 MB text cut happens here: `/api/preview/file` returns the whole file.
- As in the original, a document is a dark page and a picture a white one in every theme.
- Markdown links only act for `http(s)` (`AreaCtx::open_external`).
- Quoted paths are unquoted before the request (backticks too).
- The empty-state message no longer mentions the agent or egress gating.

Not ported:

- HTML, SVG and PDF show "needs the web view". AVIF shows that it can't be decoded.
- Markdown images show their alt text.
- Animated GIF and WebP show the first frame.
- Remote URLs, the Yours/Agent/lane tabs (and their kind icons), Browse, Reload, device viewports,
  pan, pick and screenshot.
- "Fit" has nothing oversized to shrink: text wraps and pictures are at most the panel's width, as
  in the original's image page. Pages that report their own size need the web view.
- Zooming does not keep the view's centre in place.
