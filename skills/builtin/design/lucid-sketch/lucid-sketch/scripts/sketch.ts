// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Thin wrapper: loads the LUCID Sketch engine from the repo's tools/sketch/ (found relative to this file, six
// folders up from scripts/) and forwards argv to its CLI. Usage: bun sketch.ts <spec.json> [--out dir] [options].

import { runCli } from "../../../../../../tools/sketch/index.ts";

process.exitCode = runCli(process.argv.slice(2));
