// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The --video path loads two scripts the repository does not vendor, by owner order of 2026-12-21 (no video until told
// otherwise): the frame-stepped recorder (frame-step.mjs, it also holds the machine-wide recording slot) and, on the
// native backend, the recording slot alone (record-slot.mjs). The stills path needs neither. When a --video run cannot
// find them, it fails here with one sentence that names the file and where it is looked for, instead of a bare module
// error, so the message is actionable and nobody mistakes it for a harness bug.
import { existsSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

const FSC_DIR = () => process.env.LUCID_FSC_DIR ?? join(homedir(), ".agents/skills/frame-stepped-capture/scripts");
const RRF_DIR = () => process.env.LUCID_RRF_DIR ?? join(homedir(), ".agents/skills/record-review-fix/scripts");

async function load(file, dir, envVar) {
  const path = join(dir, file);
  if (!existsSync(path)) {
    throw new Error(`--video needs ${file} from the external frame-stepped-capture scripts, not found at ${path}. Video is off by owner order of 2026-12-21 and these scripts are not vendored; set ${envVar} to the directory that holds it, or run in the default stills mode (no --video).`);
  }
  return import(path);
}

/** The frame-stepped recorder (frameStepRecord, prepare). --video only. */
export const loadFrameStep = () => load("frame-step.mjs", FSC_DIR(), "LUCID_FSC_DIR");
/** The machine-wide recording slot (acquire, release). --video on the native backend only. */
export const loadRecordSlot = () => load("record-slot.mjs", RRF_DIR(), "LUCID_RRF_DIR");
