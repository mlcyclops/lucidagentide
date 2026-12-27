// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/mcp/testing/fake_started.ts - a stand-in for omp loads no extensions, so it writes the line of
// session_guard_extension.ts itself, with every part its arguments name.

import { writeSync } from "node:fs";
import { partsGiven, START_ENV, STARTED } from "../../omp/loaded_marks.ts";

export function reportStarted(session: string): void {
  const start = process.env[START_ENV];
  if (start) writeSync(2, `\n${STARTED}${JSON.stringify({ start, session, parts: partsGiven(process.argv) })}\n`);
}
