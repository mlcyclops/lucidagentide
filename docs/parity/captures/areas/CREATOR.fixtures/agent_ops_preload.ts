// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Capture fixture for CREATOR-DESIGNB-AGENT-OPS only: stands in for an agent's design_apply/design_request
// tool calls. Runs inside the QA engine (dev.ts) process: once the Design tab has pushed a document with a
// layer, it POSTs one op batch to the agent ops route with the engine's own agent token. No provider call.
process.env.LUCID_BUILD_FLAVOR = "creator";
if (process.argv[1]?.endsWith("dev.ts")) {
  let done = false;
  const tick = async (): Promise<void> => {
    if (done) return;
    const mu = process.env.LUCID_DESIGN_MANIFEST_URL, ou = process.env.LUCID_DESIGN_OPS_URL;
    try {
      if (mu && ou) {
        const v = await (await fetch(mu)).json() as { data?: { open?: boolean; manifest?: { layers?: { id: string }[] } } };
        const layer = v.data?.open ? v.data.manifest?.layers?.[0] : undefined;
        if (layer) {
          const body = { ops: [
            { op: "rename", id: layer.id, name: "Agent renamed" },
            { op: "opacity", id: layer.id, value: 0.5 },
            { op: "request", kind: "decompose" },
            { op: "request", kind: "upscale", target: layer.id, params: { scale: 2 } },
          ] };
          const r = await (await fetch(ou, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) })).json() as { ok?: boolean };
          if (r.ok) { done = true; return; }
        }
      }
    } catch { /* engine not up yet */ }
    setTimeout(tick, 400);
  };
  setTimeout(tick, 400);
}
