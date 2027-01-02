// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Golden fixtures for the Preview panel: `bun native/fixtures/preview/gen.ts "$PWD"` at the repository root.
const root = process.argv[2];
const P = await import(root + "/desktop/preview_pick.ts");
const C = await import(root + "/harness/creator/frame_capture.ts");
const D = await import(root + "/desktop/renderer/capture_driver.ts");
const out = root + "/native/fixtures/preview/";
// pick: [frame detail, ctx] -> parsed + document
const base = { selector: "#go", unique: true, tag: "button", label: "button#go.cta", text: "Run", html: "<button id=\"go\">Run</button>", htmlChars: 29, htmlTruncated: false,
  styles: { layout: { display: "inline-block" }, colors: { color: "rgb(0, 0, 0)", "BAD KEY": "x", n: 3 }, box: {} }, rect: { x: 10.4, y: 20.6, w: 120, h: 32 }, scroll: { x: 0, y: 40 }, viewport: { w: 800, h: 600 }, hash: "#a" };
const many: Record<string,string> = {}; for (let i = 0; i < 45; i++) many["p-" + String.fromCharCode(97 + (i % 26)) + "-".repeat(Math.floor(i/26)+1) + "x"] = "v".repeat(i === 0 ? 300 : 2);
const raws: unknown[] = [
  base,
  { ...base, unique: false, label: "", text: "", hash: "", styles: {}, html: "a ``` b ```` c", htmlChars: 1234567, htmlTruncated: true },
  { ...base, selector: "s".repeat(2100), tag: "t".repeat(100), label: "l".repeat(100), text: "x".repeat(400), html: "<p>" + "y".repeat(5000), hash: "h".repeat(300), styles: { typography: many }, rect: { x: -3.5, y: "4", w: -2, h: null } },
  { selector: "  a  " },
  { selector: "   " }, { selector: 5 }, { selector: "a", error: "boom" }, null, "x", [],
];
const pick = raws.map((raw) => {
  const p = P.parsePickResult(raw);
  return { raw, doc: p ? P.pickContextDoc(p, { page: "/home/n/a.html", note: "  make it blue \n", shot: "attached as an image (picked-element-1.png)" }) : null,
    bare: p ? P.pickContextDoc(p, { page: "", note: "  ", shot: "not captured (the capture failed)" }) : null,
    selector: p?.selector ?? null, unique: p?.unique ?? null, hover: p ? P.pickHoverText(p.label, p.rect) : null };
});
await Bun.write(out + "pick.json", JSON.stringify(pick, null, 1) + "\n");
// capture: plan, fingerprints, signatures, reports, driver verdicts
const plan = C.framePlan({ durationMs: 2000, fps: 30 });
const img = (w: number, h: number, seed: number) => { const a = new Uint8Array(w*h*4); for (let i=0;i<a.length;i++) a[i] = (i*7 + seed*13 + (i%4===3?255:0)) & 255; return a; };
const b64 = (a: Uint8Array) => Buffer.from(a).toString("base64");
const images = [[5,3,1],[64,40,2],[33,19,3],[1,1,0]].map(([w,h,s]) => ({ w, h, seed: s, fingerprint: C.frameFingerprint(img(w!,h!,s!), w!, h!), signature: b64(C.frameSignature(img(w!,h!,s!), w!, h!)) }));
// driver: a fake platform: frame "data:image/png;base64,<seed>[:jitter]"
const FRAME_W = 64, FRAME_H = 36;
const enc = (seed: number, jitter: number) => "data:image/png;base64," + Buffer.from([seed, jitter]).toString("base64");
const decode = async (url: string) => { const [s, j] = Buffer.from(url.split(",")[1]!, "base64"); const a = img(FRAME_W, FRAME_H, s!); if (j) for (let i = 0; i < j! * 4; i += 4) a[i] = a[i]! ^ 64; return { width: FRAME_W, height: FRAME_H, rgba: a }; };
const smallPlan = C.framePlan({ durationMs: 200, fps: 30 });
const scenarios = [
  { name: "driven-first", driven: true, seeds: "distinct", jitter: false, baseline: null },
  { name: "sampled-first", driven: false, seeds: "distinct", jitter: false, baseline: null },
  { name: "stuck", driven: true, seeds: "same", jitter: false, baseline: null },
  { name: "matches-exact", driven: true, seeds: "distinct", jitter: false, baseline: "distinct" },
  { name: "differs-exact", driven: true, seeds: "distinct", jitter: false, baseline: "shifted" },
  { name: "matches-signature", driven: true, seeds: "distinct", jitter: true, baseline: "distinct" },
  { name: "differs-signature", driven: true, seeds: "distinct", jitter: true, baseline: "shifted" },
];
const runs = [] as unknown[];
for (const s of scenarios) {
  let calls = 0;
  const send = async (cmd: { plan: readonly { index: number; tMs: number }[] }) => ({ ok: true, driven: s.driven, width: FRAME_W, height: FRAME_H,
    frames: cmd.plan.map((f) => ({ index: f.index, tMs: f.tMs, dataUrl: enc(s.seeds === "same" ? 9 : Math.round(f.tMs / 33) + 1, s.jitter ? (calls++ % 2) : 0) })) });
  let baseline: any, baselineSignatures: any;
  if (s.baseline) {
    const shift = s.baseline === "shifted" ? 40 : 0;
    const frames = await Promise.all(smallPlan.frames!.map(async (f) => decode(enc(Math.round(f.tMs / 33) + 1 + shift, 0))));
    baseline = frames.map((d) => C.frameFingerprint(d.rgba, d.width, d.height));
    baselineSignatures = frames.map((d) => C.frameSignature(d.rgba, d.width, d.height));
  }
  const v = await D.runCapture({ plan: smallPlan.frames!, send: send as any, decode: decode as any, baseline, baselineSignatures });
  runs.push({ ...s, verdict: { ok: v.ok, error: v.error, driven: v.driven, width: v.width, height: v.height, frames: v.fingerprints.length, inconclusive: v.inconclusive, method: v.regression?.method ?? null, changedPixels: v.noiseFloor?.changedPixels ?? null, note: v.note } });
}
await Bun.write(out + "capture.json", JSON.stringify({ plan: plan.frames, images, runs }, null, 1) + "\n");
