// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { gateDenyReason } from "../../../../desktop/gate_audit.ts";

type Case = { input: unknown; output: unknown };

export default function cases(): Record<string, Case[]> {
  const inputs: { optionId: string | null; timedOut: boolean }[] = [
    { optionId: "exec:deny", timedOut: false },
    { optionId: "egress:deny", timedOut: false },
    { optionId: null, timedOut: false },
    { optionId: "", timedOut: false },
    { optionId: null, timedOut: true },
    { optionId: "exec:deny", timedOut: true },
    { optionId: "", timedOut: true },
    { optionId: "exec:allow", timedOut: false },
    { optionId: "ñ/é\\ü:拒否", timedOut: false },
    { optionId: " ", timedOut: false },
    { optionId: "x".repeat(10000), timedOut: false },
  ];
  return {
    gateDenyReason: inputs.map((input) => ({ input, output: gateDenyReason(input.optionId, input.timedOut) })),
  };
}
