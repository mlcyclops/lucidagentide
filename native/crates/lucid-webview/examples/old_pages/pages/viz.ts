// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Old-pages trial: Visualize alone, on its own demo feed (?vizDemo=1), without app.ts. Everything that lives in the
// chat, the fleet panel or the settings of app.ts is only an ask to the host here.

import { bridge } from "../../../../../../desktop/renderer/bridge.ts";
import { initViz, openViz } from "../../../../../../desktop/renderer/viz_view.ts";
import { askHost, boot, perf } from "./common.ts";

boot();
initViz({
  fleetStatus: bridge.fleetStatus, fleetWatch: bridge.fleetWatch, fleetCancel: bridge.fleetCancel, fleetStop: bridge.fleetStop,
  fleetRemove: bridge.fleetRemove, subagents: bridge.subagents, perf, stopMain: () => askHost("stopMain"), mainBusy: () => false,
  fleetTranscript: bridge.fleetTranscript, fleetPrompt: bridge.fleetPrompt, fleetQueueAdd: bridge.fleetQueueAdd, attach: bridge,
  fleetQueuePeek: bridge.fleetQueuePeek, fleetQueueRemove: bridge.fleetQueueRemove, fleetQueueMove: bridge.fleetQueueMove,
  fleetQueueTake: bridge.fleetQueueTake, interject: bridge.interject, fleetDrain: bridge.fleetDrain, fleetDrains: () => true,
  mainRecent: () => [],
  sendMain: () => { askHost("sendMain"); return null; },
  openFleet: () => askHost("openFleet"), focusMain: () => askHost("focusMain"), openStore: () => askHost("openStore"),
  worldUpdates: { pending: () => [], busy: () => false, update: async () => { askHost("worldUpdate"); }, reconcile: async () => {}, onChange: () => {} } as never,
  fleetAnswer: bridge.fleetAnswer, fleetAuto: bridge.fleetAuto, autoRiskModal: () => askHost("autoRiskModal"),
  respondMain: (id, oid) => void bridge.respondPermission(id, oid),
  preview: { open: () => askHost("preview"), close: () => {}, isOver: () => false, viewClosed: () => {} },
  attachBuddies: () => () => {}, attachSpinup: () => () => {},
  openVoiceSettings: () => askHost("openVoiceSettings"),
});
openViz();
