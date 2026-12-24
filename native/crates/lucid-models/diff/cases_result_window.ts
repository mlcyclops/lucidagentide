// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/result_window.ts.
import {
  chatModelContextWindow, humanBytes, parseResultWindowSetting, resolveResultWindow, resultWindowOverlayYaml,
  spillFromRawOutput, thresholdKbForContext, windowForThreshold, type ResultWindowSetting,
} from "../../../../desktop/result_window.ts";

const TOKENS = [0, -1, 1, 2048, 4096, 8191, 8192, 12288, 16384, 24576, 32768, 65536, 100000, 131072, 200000, 204799, 204800, 524288, 1e9];
const KBS = [1, 1.25, 2, 2.5, 3, 4, 5, 7.3, 8, 10, 12, 12.5, 16, 31.25, 32, 48.5, 49.99, 50];
const SETTINGS: ResultWindowSetting[] = ["auto", "omp", 1, 4, 49.5, 50];
const VALUES: unknown[] = [null, "omp", "auto", "OMP", "8", 0, 0.99, 1, 2.5, 8, 50, 50.01, -3, true, [], {}];
const BYTES = [0, 0.4, 0.5, 1, 812, 1023, 1023.6, 1024, 1075.2, 1280, 1792, 2304, 2816, 3769, 40000, 60000, 1048575, 1048576, 1310720, 2068889, 2359296, 1e12, -1];
const PROVIDERS = [
  { ompProvider: "a", enabled: true, models: [{ id: "m", contextWindow: 9000 }, { id: "none" }, { id: "zero", contextWindow: 0 }, { id: "x/y:z", contextWindow: 5 }] },
  { ompProvider: "off", enabled: false, models: [{ id: "m", contextWindow: 1 }] },
  { ompProvider: "a", enabled: true, models: [{ id: "later", contextWindow: 7 }, { id: "m", contextWindow: 1 }] },
];
const MODELS = ["a/m", "a/none", "a/zero", "a/x/y:z", "a/later", "a/missing", "off/m", "", "a", "/m", "a/", "é🦀/m"];
const trunc = (o: unknown) => ({ details: { meta: { truncation: o } } });
const RAWS: unknown[] = [
  null, 1, "s", [], {}, { details: null }, { details: [] }, trunc(null), trunc([]), trunc({}),
  ...[0, 1, 100, "100", null, -1].flatMap((totalBytes) => [0, 1, 100, 101, "1", -1].map((outputBytes) => trunc({ totalBytes, outputBytes }))),
  ...["0", "007", "", "1a", " 1", 1, null, "../1", "١"].map((artifactId) => trunc({ totalBytes: 10, outputBytes: 1, artifactId })),
];

export function cases(): Record<string, { in: unknown; out: unknown }[]> {
  const at = <T>(xs: T[], out: (x: T) => unknown) => xs.map((x) => ({ in: x, out: out(x) }));
  return {
    threshold_kb_for_context: at(TOKENS, thresholdKbForContext),
    window_for_threshold: at(KBS, (kb) => ({ ...windowForThreshold(kb), yaml: resultWindowOverlayYaml(windowForThreshold(kb)) })),
    resolve_result_window: SETTINGS.flatMap((setting) => [null, ...TOKENS].map((tokens) => ({ in: { setting, tokens }, out: resolveResultWindow(setting, tokens) }))),
    parse_result_window_setting: at(VALUES, parseResultWindowSetting),
    human_bytes: at(BYTES, humanBytes),
    chat_model_context_window: at(MODELS, (m) => chatModelContextWindow(m, PROVIDERS)),
    providers: [{ in: null, out: PROVIDERS }],
    spill_from_raw_output: at(RAWS, spillFromRawOutput),
  };
}
