// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Old-pages trial: the Knowledge World alone, on its own sample grove (?kgwDemo=1), without app.ts.

import { bridge } from "../../../../../../desktop/renderer/bridge.ts";
import { initKgw, openKgw } from "../../../../../../desktop/renderer/kgw_view.ts";
import { askHost, boot, perf } from "./common.ts";

boot();
initKgw({
  perf,
  graph: () => ({ data: null, source: "personal graph" }), // unused with kgwDemo=1
  openStore: () => askHost("openStore"),
  openGraph: () => askHost("openGraph"),
  asks: {
    fleetStatus: () => bridge.fleetStatus(),
    fleetAnswer: (laneId, allow, scope) => bridge.fleetAnswer(laneId, allow, scope),
    respondMain: (id, oid) => void bridge.respondPermission(id, oid),
    explainCommand: (command) => bridge.explainCommand(command),
    mainPending: () => [],
  },
});
openKgw();
