// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential fixture generator. Run from repo root: bun native/crates/lucid-base/diff/gen.ts
import { cases as c_atomic_file } from "./cases/atomic_file.ts";
import { cases as c_build_capabilities } from "./cases/build_capabilities.ts";
import { cases as c_crash_dumps } from "./cases/crash_dumps.ts";
import { cases as c_exe_path } from "./cases/exe_path.ts";
import { cases as c_git_url } from "./cases/git_url.ts";
import { cases as c_health_watch } from "./cases/health_watch.ts";
import { cases as c_origin_guard } from "./cases/origin_guard.ts";
import { cases as c_parent_watch } from "./cases/parent_watch.ts";
import { cases as c_path_guard } from "./cases/path_guard.ts";
import { cases as c_process_view } from "./cases/process_view.ts";
import { cases as c_repo_root } from "./cases/repo_root.ts";
import { cases as c_run_ledger } from "./cases/run_ledger.ts";
import { cases as c_step_text } from "./cases/step_text.ts";
import { cases as c_synced_path } from "./cases/synced_path.ts";
import { cases as c_util_conn } from "./cases/util_conn.ts";
import { cases as c_version } from "./cases/version.ts";
import { cases as c_addon_seam } from "./cases/addon_seam.ts";
import { cases as c_build_flavor } from "./cases/build_flavor.ts";
import { cases as c_port_guard } from "./cases/port_guard.ts";
import { cases as c_system_profile } from "./cases/system_profile.ts";
import { cases as c_model_families } from "./cases/model_families.ts";
const out: Record<string, unknown> = {};
out["atomic_file"] = await c_atomic_file();
out["build_capabilities"] = await c_build_capabilities();
out["crash_dumps"] = await c_crash_dumps();
out["exe_path"] = await c_exe_path();
out["git_url"] = await c_git_url();
out["health_watch"] = await c_health_watch();
out["origin_guard"] = await c_origin_guard();
out["parent_watch"] = await c_parent_watch();
out["path_guard"] = await c_path_guard();
out["process_view"] = await c_process_view();
out["repo_root"] = await c_repo_root();
out["run_ledger"] = await c_run_ledger();
out["step_text"] = await c_step_text();
out["synced_path"] = await c_synced_path();
out["util_conn"] = await c_util_conn();
out["version"] = await c_version();
out["addon_seam"] = await c_addon_seam();
out["build_flavor"] = await c_build_flavor();
out["port_guard"] = await c_port_guard();
out["system_profile"] = await c_system_profile();
out["model_families"] = c_model_families();
const path = new URL("../tests/fixtures/differential.json", import.meta.url).pathname;
await Bun.write(path, JSON.stringify(out, null, 1) + "\n");
