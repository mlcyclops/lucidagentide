# knowledge_flat: porting notes

Ports the flat view of `desktop/renderer/app.ts` (`renderKnowledge`), `graph.ts`, `kg_header.ts`,
`kg_packs.ts` and `kb_graph_data.ts`. Tests: `tests/knowledge_flat.rs`, `tests/leaf_kg_ops.rs`,
`tests/leaf2_kg_picker.rs`.

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/renderer/graph.ts` | `6484576c0288b62c75cee703f6f3133e5674f12d` | `912a26fbb0` |

## Differs on purpose
- The bundled fonts have no U+2713, U+2192 or U+25BE: the active menu row has a painted check
  mark, relationships read "to X" / "from X", and the menu buttons carry no caret.
- A read-only KG says "Read-only" instead of showing a lock icon.
- A search fits the camera to the matches; the ranked dropdown (`kg_search.ts`) is not ported.
- Forgetting and relating run off screen then repaint; the camera stays where it was.

## Not here yet
- Calm mode comes from `lucid.perfMode`, the core count and the animation setting. The app reads
  neither battery state nor the OS reduced-motion setting, and has no paused state for the
  minimal tier.
- In-view Personalization setup and unlock (the view sends the user to Settings), New KG, rename,
  KG import and export, pack import, the Flat/Orbit switch, the Kind/Trust lens, the re-center
  button, panel resizing and reading a KB page's body.
- The pack sign-in toasts and resume (`pack_cta.ts`): they need a market provider and the
  `lucid://auth` link, which this app has neither of. Without one, "Get pack" opens the product
  page, as the public build does.
