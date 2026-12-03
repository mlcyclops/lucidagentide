<!-- Copyright (c) 2026 TechLead 187 LLC; SPDX-License-Identifier: BUSL-1.1 -->
# Diagram recipes

Each recipe says what to survey, which shapes and colors to use, and gives a spec skeleton to adapt. Skeletons are valid specs: drop the `nodes`, `edges` and `zones` into a diagram, rename, and run. Keep every diagram to 4 to 12 nodes.

## 1. Context diagram (C4 level 1): who and what surrounds the system
Survey: README, docs, config for external hosts, SDK imports, auth providers, webhooks. Show the system as ONE hero node; people and outside systems around it.
- People and external systems: `ellipse`, `blue` for people, `carbon` for outside systems.
- The system: `rect`, `purple` or `emerald`, `fill: "hachure"`.
- Edges: the verb or payload; `dashed` for async or optional.

```json
{
  "title": "System context",
  "nodes": [
    { "id": "user", "title": "Customer", "subtitle": "orders online", "shape": "ellipse", "color": "client" },
    { "id": "system", "title": "Shop platform", "subtitle": "the system", "color": "orchestrator", "fill": "hachure" },
    { "id": "pay", "title": "Payment provider", "subtitle": "external", "shape": "ellipse", "color": "carbon" },
    { "id": "mail", "title": "Email service", "subtitle": "external", "shape": "ellipse", "color": "carbon" }
  ],
  "edges": [
    { "from": "user", "to": "system", "label": "orders" },
    { "from": "system", "to": "pay", "label": "charges" },
    { "from": "system", "to": "mail", "label": "receipts", "style": "dashed" }
  ]
}
```

## 2. Container diagram (C4 level 2): the running pieces
Survey: `docker-compose`, process entry points, `package.json` scripts, ports, databases and queues in config. One node per deployable or datastore; zones for layers (Clients, Services, Data).
- Apps and APIs: `rect`, `blue`. Workers and services: `rect`, `emerald`. Orchestrator or LLM: `purple`. Databases: `cylinder`, `cyan`. Queues: `rect`, `amber`.
- Edges carry the protocol: `HTTP`, `gRPC`, `SQL`, `events`.

```json
{
  "title": "Containers",
  "legend": true,
  "nodes": [
    { "id": "web", "title": "Web app", "subtitle": "React SPA", "color": "client" },
    { "id": "api", "title": "API", "subtitle": "Node, REST", "color": "client" },
    { "id": "worker", "title": "Worker", "subtitle": "sends email", "color": "compute" },
    { "id": "queue", "title": "Job queue", "subtitle": "Redis streams", "color": "queue" },
    { "id": "db", "title": "Database", "subtitle": "Postgres", "shape": "database", "color": "cache" }
  ],
  "edges": [
    { "from": "web", "to": "api", "label": "HTTPS" },
    { "from": "api", "to": "db", "label": "SQL" },
    { "from": "api", "to": "queue", "label": "enqueue", "style": "dashed" },
    { "from": "queue", "to": "worker", "label": "consume", "style": "dashed" },
    { "from": "worker", "to": "db", "label": "SQL" }
  ],
  "zones": [
    { "id": "clients", "label": "Clients", "nodes": ["web"] },
    { "id": "services", "label": "Services", "nodes": ["api", "worker"] }
  ]
}
```

## 3. Component diagram (C4 level 3): inside one container
Survey: the directory tree of one service, its public interfaces, the imports between modules. Show 5 to 9 modules, not files. Use `emerald` for logic, `cyan` for data access, `blue` for the interface layer; one zone per layer.

```json
{
  "title": "API components",
  "direction": "TB",
  "nodes": [
    { "id": "routes", "title": "Routes", "subtitle": "HTTP handlers", "color": "client" },
    { "id": "auth", "title": "Auth", "subtitle": "sessions, tokens", "color": "compute" },
    { "id": "orders", "title": "Orders", "subtitle": "business rules", "color": "compute", "fill": "hachure" },
    { "id": "repo", "title": "Repository", "subtitle": "SQL access", "color": "cache" }
  ],
  "edges": [
    { "from": "routes", "to": "auth" },
    { "from": "routes", "to": "orders" },
    { "from": "orders", "to": "repo" }
  ]
}
```

## 4. Request lifecycle: one request, end to end
Survey: trace a single route from the router to the response. Number the stops; put branches (`cache hit?`, `authorized?`) in diamonds with `yes`/`no` labels; show the failure path `dashed` in `rose`.

```json
{
  "title": "GET /orders/42",
  "direction": "LR",
  "nodes": [
    { "id": "client", "title": "Client", "subtitle": "browser", "shape": "ellipse", "color": "client", "step": 1 },
    { "id": "auth", "title": "Authorized?", "shape": "diamond", "color": "orchestrator", "step": 2 },
    { "id": "handler", "title": "Order handler", "subtitle": "loads the order", "color": "compute", "step": 3 },
    { "id": "db", "title": "Orders table", "subtitle": "Postgres", "shape": "database", "color": "cache" },
    { "id": "deny", "title": "401 response", "subtitle": "stop here", "color": "alert" }
  ],
  "edges": [
    { "from": "client", "to": "auth", "label": "request" },
    { "from": "auth", "to": "handler", "label": "yes" },
    { "from": "auth", "to": "deny", "label": "no", "style": "dashed", "color": "rose" },
    { "from": "handler", "to": "db", "label": "query" },
    { "from": "handler", "to": "client", "label": "200 JSON", "style": "dashed" }
  ]
}
```

## 5. Data pipeline: sources to serving
Survey: ingestion jobs, schedulers, transforms, warehouses, dashboards. Left to right: sources, ingest, process, store, serve. Zones name the stages; `amber` for queues and quality gates; `cyan` for every store.

```json
{
  "title": "Event pipeline",
  "direction": "LR",
  "legend": true,
  "nodes": [
    { "id": "app", "title": "App events", "subtitle": "clickstream", "shape": "ellipse", "color": "client" },
    { "id": "queue", "title": "Event queue", "subtitle": "Kafka", "color": "queue" },
    { "id": "clean", "title": "Clean and join", "subtitle": "Spark job", "color": "compute", "fill": "hachure" },
    { "id": "check", "title": "Quality gate", "subtitle": "schema checks", "shape": "diamond", "color": "queue" },
    { "id": "lake", "title": "Warehouse", "subtitle": "columnar tables", "shape": "database", "color": "cache" },
    { "id": "bi", "title": "Dashboards", "subtitle": "read only", "shape": "ellipse", "color": "client" }
  ],
  "edges": [
    { "from": "app", "to": "queue", "label": "events", "style": "dashed" },
    { "from": "queue", "to": "clean" },
    { "from": "clean", "to": "check" },
    { "from": "check", "to": "lake", "label": "pass" },
    { "from": "check", "to": "queue", "label": "reject", "style": "dotted", "color": "rose" },
    { "from": "lake", "to": "bi", "label": "SQL" }
  ],
  "zones": [{ "id": "stream", "label": "Streaming", "nodes": ["queue", "clean", "check"] }]
}
```

## 6. User intent loop: how an agent or a person iterates
Survey: the prompt, the plan, tool calls, verification and the retry path. Show the loop explicitly: the feedback edge is drawn as an arc around the nodes, so keep it `dashed` and label it (`retry`, `refine`). Steps on the nodes number the first lap.

```json
{
  "title": "Intent loop",
  "nodes": [
    { "id": "goal", "title": "Goal", "subtitle": "what the user wants", "shape": "ellipse", "color": "client", "step": 1 },
    { "id": "plan", "title": "Plan", "subtitle": "small, checkable steps", "color": "orchestrator", "step": 2 },
    { "id": "act", "title": "Act", "subtitle": "tools and edits", "color": "compute", "step": 3 },
    { "id": "check", "title": "Verify", "subtitle": "tests, review", "shape": "diamond", "color": "queue", "step": 4 },
    { "id": "done", "title": "Result", "subtitle": "shown to the user", "shape": "ellipse", "color": "client", "fill": "hachure" }
  ],
  "edges": [
    { "from": "goal", "to": "plan" },
    { "from": "plan", "to": "act" },
    { "from": "act", "to": "check" },
    { "from": "check", "to": "done", "label": "pass" },
    { "from": "check", "to": "plan", "label": "retry", "style": "dashed" }
  ]
}
```

## 7. Deployment and trust boundaries
Survey: Dockerfiles, Helm or Terraform, CI deploy jobs, network policies, where secrets live. Zones are the boundaries (Public internet, VPC, Your machine); put every box inside the boundary where it runs. Edges that cross a boundary are the ones worth labeling (`TLS`, `mTLS`, `VPN`); risky paths are `rose`.

```json
{
  "title": "Deployment",
  "legend": true,
  "nodes": [
    { "id": "user", "title": "Users", "subtitle": "public internet", "shape": "ellipse", "color": "carbon" },
    { "id": "cdn", "title": "CDN and WAF", "subtitle": "edge", "color": "client" },
    { "id": "app", "title": "App servers", "subtitle": "autoscaled", "color": "compute" },
    { "id": "db", "title": "Database", "subtitle": "private subnet", "shape": "database", "color": "cache" },
    { "id": "vault", "title": "Secrets vault", "subtitle": "short-lived tokens", "color": "alert" }
  ],
  "edges": [
    { "from": "user", "to": "cdn", "label": "HTTPS" },
    { "from": "cdn", "to": "app", "label": "mTLS" },
    { "from": "app", "to": "db", "label": "SQL" },
    { "from": "app", "to": "vault", "label": "fetch", "style": "dashed", "color": "rose" }
  ],
  "zones": [
    { "id": "vpc", "label": "Private network", "nodes": ["app", "db", "vault"], "color": "emerald" }
  ]
}
```

## 8. Air-gapped and offline variants
Use when the repo or the user's environment forbids network access: local models, offline docs, no telemetry. Draw the machine or enclave as one zone containing everything that works offline, put the outside world (internet, cloud) outside the zone as a `rose` ellipse, and show the only path out as a `dashed` edge through an approval diamond. State plainly what is blocked by default.

```json
{
  "title": "Air-gapped setup",
  "subtitle": "Nothing leaves unless a person approves it",
  "nodes": [
    { "id": "ide", "title": "IDE", "subtitle": "offline", "color": "client" },
    { "id": "engine", "title": "Engine", "subtitle": "local only", "color": "orchestrator" },
    { "id": "model", "title": "Local model", "subtitle": "runs on this GPU", "color": "compute" },
    { "id": "docs", "title": "Offline docs", "subtitle": "mirrored", "shape": "database", "color": "cache" },
    { "id": "gate", "title": "Allow?", "subtitle": "user approves", "shape": "diamond", "color": "queue" },
    { "id": "net", "title": "Internet", "subtitle": "blocked", "shape": "ellipse", "color": "alert" }
  ],
  "edges": [
    { "from": "ide", "to": "engine" },
    { "from": "engine", "to": "model", "label": "tokens" },
    { "from": "engine", "to": "docs", "label": "search" },
    { "from": "engine", "to": "gate", "label": "needs egress", "style": "dashed" },
    { "from": "gate", "to": "net", "label": "if yes", "style": "dashed" }
  ],
  "zones": [{ "id": "box", "label": "Air-gapped machine", "nodes": ["ide", "engine", "model", "docs", "gate"] }]
}
```

## 9. Drawing what you saw (screenshot, video, web page)
Describe, then structure. List every distinct screen or region you can see, the control the user acts on, and what appears next. Screens become `rect` nodes (`blue`), the user is an `ellipse`, a branch is a `diamond`, a backend you can infer (not see) gets `"subtitle": "inferred"` and a `dashed` edge. Number the nodes in the order the user moves through them. Quote visible text sparingly and never copy personal data from a screenshot into a label.

## Common mistakes
- Too many nodes: split by level instead of shrinking labels.
- A zone around nodes that are not adjacent in the flow: zones group one layer or one boundary.
- Colors with no meaning: pick the role first, then the color.
- Every edge labeled: label only the ones that carry information.
- Forgetting the feedback edge: loops and retries are half the story; draw them `dashed`.
