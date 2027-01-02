// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Where the desktop app keeps its data, for a program the app did not start (Rust: lucid-cli/src/data_root.rs).
// Apart from herd_cli.ts because the security gate needs it too, and a package of the Rust app has no launcher.

import { existsSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

/** The Rust app's data folder: a release's is `<name>`, a preview's `<name>-<port>`. */
export const RUST_USER_DATA = "LucidAgentIDE";
/** The folders of the installed Rust app, a release's first, then a preview's (lucid-app/src/packaged.rs PORT). */
const RUST_INSTALLED = [RUST_USER_DATA, "LucidAgentIDE-5329"] as const;
/** The file in such a folder that says the app is in use: it took over the old app's data (old_data.rs DONE). */
const RUST_IN_USE = "old-data-copied";

type Env = Readonly<Record<string, string | undefined>>;

/** Electron's userData folder for the packaged IDE (named after desktop/package.json's name). */
export const IDE_USER_DATA = "lucidagentide-desktop";

/** The IDE's data root: where it installs plugins, and the folder its engine is known by (the engine's token files lie
 *  in ~/.lucid-engine under this folder's key, ADR-R014). LUCID_DATA_ROOT when
 *  the IDE started this process (it sets it for its children); else the installed Rust app's folder once that app is
 *  in use; else the installed IDE's own userData
 *  folder when it exists; else ~/.omp (a standalone dev engine). A plain terminal has no
 *  LUCID_DATA_ROOT, so `lucid herd` used to look in ~/.omp and call an installed Herd missing (found on
 *  the Mac, 2026-11-11; the same on Windows outside the IDE). */
export function herdDataRoot(env: Env, platform: string = process.platform, home: string = homedir(), exists: (p: string) => boolean = existsSync): string {
  if (env.LUCID_DATA_ROOT) return env.LUCID_DATA_ROOT;
  const base = platform === "win32" ? env.APPDATA || join(home, "AppData", "Roaming")
    : platform === "darwin" ? join(home, "Library", "Application Support")
    : env.XDG_CONFIG_HOME || join(home, ".config");
  const rust = RUST_INSTALLED.find((folder) => exists(join(base, folder, RUST_IN_USE)));
  if (rust) return join(base, rust);
  const ide = join(base, IDE_USER_DATA);
  return exists(ide) ? ide : join(home, ".omp");
}
