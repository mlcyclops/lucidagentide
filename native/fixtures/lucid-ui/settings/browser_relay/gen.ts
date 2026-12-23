// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Fixtures and golden values for the Chrome browser relay card. Writes the engine replies and, by running the
// TypeScript card builders over them, golden.json (lines, header sub, button label). Read by
// native/crates/lucid-ui/src/areas/settings/cards/browser_relay.rs and tests/settings_browser_relay.rs.
//   bun native/fixtures/lucid-ui/settings/browser_relay/gen.ts

import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { brhButtonLabel, brhLines, browserRelaySectionHtml } from "../../../../../desktop/renderer/browser_relay_settings.ts";

const here = dirname(new URL(import.meta.url).pathname);
const write = (name: string, v: unknown) => writeFileSync(join(here, name), JSON.stringify(v, null, 1) + "\n");

const id = "abcdefghijklmnopabcdefghijklmnop";
const dir = "/home/ada/.omp/browser-relay/extension";
const ready = {
  supported: true, platform: "linux", hostName: "sh.omp.browser", registered: true,
  manifestPath: "/home/ada/.config/google-chrome/NativeMessagingHosts/sh.omp.browser.json",
  launcherTarget: ["/opt/lucid/bun", "/opt/lucid/lucid_acp.ts"], launcherGated: true,
  allowedExtensionIds: [id], extensionDir: dir, extensionId: id, extensionIdAllowed: true, extensionInstalled: true,
  endpoints: ["http://127.0.0.1:41873"], policy: { mode: "user", extensionDir: null, managed: false },
  state: "ready", problems: [] as string[],
};
const unregistered = {
  ...ready, registered: false, manifestPath: null, launcherTarget: null, launcherGated: null, allowedExtensionIds: [],
  extensionIdAllowed: false, extensionInstalled: false, endpoints: [] as string[], state: "unregistered",
};
const statuses = {
  running: ready,
  idle: { ...ready, endpoints: [] },
  unregistered,
  needs_repair: {
    ...ready, launcherTarget: ["/usr/bin/omp"], launcherGated: false, allowedExtensionIds: ["p".repeat(32), "o".repeat(32)],
    extensionIdAllowed: false, endpoints: [], state: "needs-repair",
    problems: [
      "The host launcher does not run LUCID's gated launcher, so side-panel sessions would skip the security gate.",
      "The host does not admit the extension in the extension folder.",
    ],
  },
  unsupported: { ...unregistered, supported: false, platform: "freebsd", state: "unsupported", problems: ["The Chrome browser relay is not available on freebsd."] },
  policy_off: { ...unregistered, policy: { mode: "off", extensionDir: null, managed: true } },
  policy_auto: { ...ready, extensionDir: "/opt/acme/relay", policy: { mode: "auto", extensionDir: "/opt/acme/relay", managed: true } },
} as const;

const golden: Record<string, unknown> = {};
for (const [name, s] of Object.entries(statuses)) {
  write(`${name}.json`, { ok: true, data: s });
  const view = s as unknown as Parameters<typeof brhLines>[0];
  golden[name] = {
    lines: brhLines(view).map((l) => [l.tone, l.text]),
    sub: /<span class="set-sub">(.*?)<\/span>/.exec(browserRelaySectionHtml(view, true))![1],
    button: brhButtonLabel(view),
  };
}
write("golden.json", golden);

const install = { ok: true, how: "omp", message: "The Chrome browser relay is installed.", extensionDir: dir, extensionId: id, status: ready };
write("install_ok.json", { ok: true, data: install });
const failed = { ...install, ok: false, how: null, message: "omp could not install the browser relay (exit 1).", status: unregistered };
write("install_failed.json", { ok: false, data: failed, error: failed.message });
