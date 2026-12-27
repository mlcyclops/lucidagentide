// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Gate probe only, loaded in place of security_extension.ts by `--gate-off`: a hook that sees every call
// and allows it. The probe must then fail, which shows its cases can fail.

export default function gateOff(pi: { on(event: "tool_call", hook: () => undefined): void }): void {
  pi.on("tool_call", () => undefined);
}
