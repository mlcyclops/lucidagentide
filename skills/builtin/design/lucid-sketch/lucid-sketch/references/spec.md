<!-- Copyright (c) 2026 TechLead 187 LLC; SPDX-License-Identifier: BUSL-1.1 -->
# LUCID Sketch spec

The file you give the script is JSON, in one of two shapes. The engine is forgiving about names (see aliases) but strict about limits, and it never throws: problems become `warning:` lines on stderr.

## 1. One diagram

```json
{
  "title": "Checkout flow",
  "subtitle": "What a shopper does",
  "direction": "auto",
  "legend": true,
  "nodes": [ ... ],
  "edges": [ ... ],
  "zones": [ ... ]
}
```

| Field | Type | Meaning |
| --- | --- | --- |
| `title` | string | Shown big at the top of the SVG (and as the page title). Max 120 chars. |
| `subtitle` | string | One line under the title. Alias `description`. |
| `direction` | `"auto"` \| `"LR"` \| `"TB"` | `auto` picks left-to-right or top-to-bottom to best fit a 16:10 frame. Aliases for the key: `layout`, `rankdir`, `orientation`; values `horizontal`, `vertical`, `TD` also work. |
| `legend` | `true` \| array | `true` lists the palette roles in use. An array is taken as given: `[{ "color": "rose", "label": "Risk" }]` (max 8). |
| `seed` | integer | Changes only the hand-drawn wobble, never the layout. Default 0. |
| `nodes` | array | Required. At most 200 (aim for 4 to 12). |
| `edges` | array | At most 400. Aliases for the key: `links`, `connections`. |
| `zones` | array | At most 40. |

## 2. A document of several diagrams

```json
{
  "title": "How this repository works",
  "subtitle": "Three views, outside in",
  "diagrams": [
    { "id": "context", "heading": "System context", "description": "Who talks to the system.", "spec": { "nodes": [ ... ], "edges": [ ... ] } }
  ]
}
```

One HTML page holds every diagram as a section with its `heading` and `description`; each diagram also gets its own `.svg` and `.excalidraw`. At most 24 diagrams. `id` is sanitized and made unique; `heading` is the section title (and the SVG title when the spec has none); `description` is one or two sentences (max 600 chars). If an item has no `spec` key, the item itself is read as the spec.

## Nodes

```json
{ "id": "api", "title": "API gateway", "subtitle": "auth and rate limits", "shape": "rect", "color": "blue", "fill": "soft", "step": 2, "zone": "backend" }
```

| Field | Meaning |
| --- | --- |
| `id` | Letters, digits, `_` and `-`; other characters become `_`; at most 40; duplicates are renamed. Optional (derived from the title). Edges may refer to a node by id or by exact title. |
| `title` | The first line, bold. Aliases `label`, `text`, `name`. Clipped to 80 characters; wraps to at most 2 lines in the box. |
| `subtitle` | The second line, muted. Aliases `sub`, `description`, `detail`, `caption`. Clipped to 80. A title containing a newline (`"API\nrate limits"`) is split into title and subtitle. |
| `shape` | `rect` (services, steps; default), `ellipse` (entry points, actors, external things), `diamond` (routers, decisions), `cylinder` (databases, stores), `note` (a sticky-note callout). |
| `color` | A palette name or role word, a CSS color name (mapped to the nearest palette color) or `#rrggbb` (kept as given). Default by shape: ellipse blue, diamond purple, rect emerald, cylinder cyan, note amber. |
| `fill` | `soft` (default), `hachure` or `cross` (pencil hatching). Only the first 2 non-soft nodes keep it. `"hero": true` is shorthand for `hachure`. |
| `step` | 1 to 99: draws a numbered badge on the node (user-journey order). Aliases `n`, `order`, `badge`. |
| `zone` | Id or label of a zone to join (a missing zone is created). The same as listing the node in the zone's `nodes`. |

### Shape aliases
`box`, `rectangle`, `service`, `process`, `component` mean `rect`. `circle`, `oval`, `actor`, `entry`, `start`, `end`, `user`, `store` mean `ellipse`. `decision`, `router`, `gateway`, `choice`, `condition`, `rhombus` mean `diamond`. `database`, `db`, `datastore`, `storage` mean `cylinder`. `sticky`, `comment`, `annotation`, `text` mean `note`.

### The semantic palette

| Name | Hex | Use for | Role words accepted |
| --- | --- | --- | --- |
| `blue` | `#0070f3` | client, API, UI | client, api, web, ui, frontend, user, browser |
| `purple` | `#7928ca` | orchestrator, LLM | orchestrator, llm, ai, agent, model, brain |
| `emerald` | `#10b981` | compute, services | compute, service, worker, backend, server, engine |
| `cyan` | `#06b6d4` | cache, data | cache, data, database, db, store, storage, teal |
| `amber` | `#f59e0b` | queue, evaluation | queue, eval, evaluation, event, stream, async |
| `rose` | `#ef4444` | alert, risk | alert, error, risk, danger, security, warning |
| `carbon` | `#171717` | neutral, external | carbon, neutral, default, external, gray, black |

CSS names like `green`, `red`, `orange`, `yellow`, `pink`, `violet` snap to the nearest of these.

## Edges

```json
{ "from": "api", "to": "db", "label": "reads", "style": "solid", "route": "curved", "arrow": "end", "step": 3, "color": "rose" }
```

A bare array also works: `["api", "db", "reads"]`.

| Field | Meaning |
| --- | --- |
| `from`, `to` | Node ids or titles. Aliases `source`/`src`/`a` and `target`/`dst`/`b`. Unknown nodes, self loops and exact duplicates are dropped with a warning. |
| `label` | A short caption drawn in a pill on the edge. Aliases `text`, `title`, `name`. Clipped to 32 characters; keep it to 1 to 3 words. |
| `style` | `solid` (sync calls, data flow), `dashed` (async, events, optional; alias `async`), `dotted` (weak or planned; alias `optional`). Booleans `"async": true`, `"dashed": true`, `"dotted": true` also work. |
| `route` | `curved` (smooth S-curve; default), `elbow` (right angles, rounded), `straight`. Aliases `curve`, `bezier`, `orthogonal`, `step`, `line`. `style` and `route` words are understood in either field. |
| `arrow` | `end` (default), `both` (alias `"bidirectional": true`), `none`. |
| `step` | 1 to 99: a numbered badge on the edge, also the order its flow particle fires. |
| `color` | Overrides the neutral edge color and the particle color. |

Layout notes: cycles are fine (the back edge is drawn as a feedback arc around the nodes); edges that skip a layer are routed between nodes; flow particles run in causal order, earliest layer first.

## Zones

```json
{ "id": "backend", "label": "Backend", "nodes": ["api", "db"], "color": "emerald" }
```

A translucent labeled backdrop around its members. Aliases: `title`/`name` for `label`; `members`/`contains`/`children` for `nodes`. `color` defaults to the most common color among the members. A node is in at most one zone (the first one wins); zones never overlap each other and never contain non-members. Unknown members and empty zones are dropped with a warning.

## Limits and safety
- 200 nodes, 400 edges, 40 zones, 24 diagrams. Extra items are dropped with a warning.
- Labels are clipped to 80 characters (edge labels 32, title and heading 120, description 600).
- Control and bidirectional-override characters are stripped from all text. Output escapes every label; nothing from a spec is ever placed in a script.

## A complete small example

```json
{
  "title": "Search request",
  "legend": true,
  "nodes": [
    { "id": "user", "title": "Shopper", "subtitle": "types a query", "shape": "ellipse", "color": "client", "step": 1 },
    { "id": "api", "title": "Search API", "subtitle": "REST", "color": "client", "step": 2 },
    { "id": "cache", "title": "Result cache", "subtitle": "Redis, 60 s", "shape": "database", "color": "cache" },
    { "id": "index", "title": "Search index", "subtitle": "ranks results", "color": "compute", "fill": "hachure", "step": 3 }
  ],
  "edges": [
    { "from": "user", "to": "api", "label": "query" },
    { "from": "api", "to": "cache", "label": "lookup" },
    { "from": "api", "to": "index", "label": "miss", "style": "dashed" },
    { "from": "index", "to": "cache", "label": "fill", "style": "dotted" }
  ]
}
```
