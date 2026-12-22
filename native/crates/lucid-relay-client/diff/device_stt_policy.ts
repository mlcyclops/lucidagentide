// Differential cases for device_stt_policy: imports the original TS and records inputs plus outputs.
import { decideSttMode, isStrict, type HostPosture, type SttCapability } from "../../../../desktop/collab/device_stt_policy.ts";

const POSTURES: HostPosture[] = [
  { cui: true, lockdown: true },
  { cui: false, lockdown: false },
  { cui: true, lockdown: false },
  { cui: false, lockdown: true },
];
const STATUSES = ["available", "downloadable", "downloading", "unavailable", "unknown"] as const;
// Reasons that are Object.prototype keys ("toString", "constructor") are left out: the TS record lookup
// returns an inherited function there (a TS bug, see MAPPING_device_stt_policy.md).
const REASONS: (string | undefined)[] = [
  undefined, "", "   ", "installed-pwa-ios", "ios-webkit", "no-api", "probe-failed", "some-future-token",
  "the microphone permission was denied", "  padded prose reason  ", "tab\tseparated", "\u00fcnicode reason \u{1F600}",
  "NO-API", "a b",
];

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [];
  for (const p of POSTURES) out.push({ fn: "isStrict", input: p, output: isStrict(p) });
  for (const posture of POSTURES) {
    for (const supported of [true, false]) {
      for (const localProvable of [true, false]) {
        for (const localStatus of STATUSES) {
          for (const reason of supported ? [undefined, "no-api"] : REASONS) {
            const cap: SttCapability = { supported, localProvable, localStatus };
            if (reason !== undefined) cap.reason = reason;
            out.push({ fn: "decideSttMode", input: { cap, posture }, output: decideSttMode(cap, posture) });
          }
        }
      }
    }
  }
  return out;
}
