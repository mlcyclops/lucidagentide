// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/launcher/launch_env.ts - the first import of the `lucid` launcher (P-SEC.STARTFOLDER1, ADR-0858). The launcher
// starts in the user's project and its other imports load omp's packages, which read the `.env` of the folder they load in.
// They load in LUCID's start folder; lucid_acp.ts goes back right after its imports. So which omp, scanner, omp folder and
// proxy it uses comes from the environment it was started with and the user's own files.

import { startFolder } from "../../desktop/start_folder.ts";

/** The folder the launcher was started in. */
export const launchDir = process.cwd();
process.chdir(startFolder());
