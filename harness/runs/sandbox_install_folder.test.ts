// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/runs/sandbox_install_folder.test.ts - P-GATE.2 (ADR-0853): a contained session reads all of the folder LUCID
// runs from and writes none of it, wherever it lies. The bwrap rows run a real bwrap where there is one.

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { ProfileCaps } from "./profiles.ts";
import { BwrapBackend, installFolders, seatbeltProfile, type SandboxCtx } from "./sandbox_exec.ts";

const CAPS: ProfileCaps = { canWrite: true, canExec: true, canNetwork: false, isolation: "none" };
let root = "";
const at = (...p: string[]): string => join(root, ...p);
const folder = (...p: string[]): string => { mkdirSync(at(...p), { recursive: true }); return at(...p); };

describe.skipIf(process.platform === "win32")("LUCID's own folder in a sandbox", () => {
  beforeAll(() => {
    // Not in the temp folder: bwrap gives the session an empty /tmp.
    root = realpathSync(mkdtempSync(join(process.env.LUCID_TEST_BWRAP_DIR ?? tmpdir(), "lucid-install-")));
    folder("home/ws"); folder("shared/node_modules");
    folder("home/src/lucid/harness"); symlinkSync(at("shared/node_modules"), at("home/src/lucid/node_modules"));
    folder("home/apps/Lucid/resources/repo"); folder("home/apps/Lucid/resources/runtimes");
    folder("home/data/lane-runtime/k1/repo"); folder("home/data/lane-runtime/k1/runtimes");
    folder("opt/lucid/harness");
    symlinkSync(at("home"), at("home-link")); symlinkSync(at("home/src"), at("src-link"));
  });
  afterAll(() => rmSync(root, { recursive: true, force: true }));

  /** As the engine names them: an installed app and a lane's copy have a Bun beside the repo. */
  const folders = (repo: string): string[] => installFolders(at(repo), at(repo, "../runtimes/bun"), repo.includes("lane-runtime") ? at(repo, "..") : undefined);

  test("is the checkout with its linked packages, the installed app's repo and runtimes, or the whole copy of a lane", () => {
    expect(installFolders(at("home/src/lucid"), undefined)).toEqual([at("home/src/lucid"), at("shared/node_modules")]);
    expect(folders("home/apps/Lucid/resources/repo")).toEqual([at("home/apps/Lucid/resources/repo"), at("home/apps/Lucid/resources/runtimes")]);
    expect(folders("home/data/lane-runtime/k1/repo")).toEqual([at("home/data/lane-runtime/k1")]);
  });

  /** [name, home, workspace, repo, a folder of LUCID's by the path the session uses, may it be written] */
  const rows: [string, string, string, string, string, boolean][] = [
    ["a checkout inside home", "home", "home/ws", "home/src/lucid", "home/src/lucid/harness", false],
    ["its linked packages", "home", "home/ws", "home/src/lucid", "shared/node_modules", false],
    ["a checkout outside home", "home", "home/ws", "opt/lucid", "opt/lucid/harness", false],
    ["an installed app inside home", "home", "home/ws", "home/apps/Lucid/resources/repo", "home/apps/Lucid/resources/runtimes", false],
    ["a lane's copy", "home", "home/ws", "home/data/lane-runtime/k1/repo", "home/data/lane-runtime/k1/runtimes", false],
    ["a workspace that holds it", "home", "home/src", "home/src/lucid", "home/src/lucid/harness", false],
    ["home as the workspace", "home", "home", "home/src/lucid", "home/src/lucid/harness", false],
    ["a linked home", "home-link", "home/ws", "home/src/lucid", "home-link/src/lucid/harness", false],
    ["a linked workspace that holds it", "home", "src-link", "home/src/lucid", "src-link/lucid/harness", false],
    ["the checkout as the workspace", "home", "home/src/lucid", "home/src/lucid", "home/src/lucid/harness", true],
    ["a workspace inside it", "home", "home/src/lucid/harness", "home/src/lucid", "home/src/lucid/harness", true],
  ];
  const ctx = (home: string, ws: string, repo: string): SandboxCtx => ({ home: at(home), workspace: at(ws), installRoots: repo.endsWith("/repo") ? folders(repo) : installFolders(at(repo), undefined) });

  test.each(rows)("the mounts: %s", (_name, home, workspace, repo, dir, writable) => {
    const { args } = new BwrapBackend(() => true, () => true).wrap(["/usr/bin/true"], CAPS, ctx(home, workspace, repo));
    // The last mount that holds the folder decides.
    const last = args.flatMap((a, i) => (/^--(ro-)?bind(-try)?$/.test(a) && `${at(dir)}/`.startsWith(`${args[i + 2]}/`) ? [a] : [])).at(-1);
    expect(last).toBe(writable ? "--bind" : "--ro-bind");
  });

  test("the folders above it keep their name: mounts of their own, and a rule on macOS", () => {
    const c = ctx("home", "home/ws", "home/apps/Lucid/resources/repo");
    const { args } = new BwrapBackend(() => true, () => true).wrap(["/usr/bin/true"], CAPS, c);
    expect(args.join(" ")).toContain(["home/apps", "home/apps/Lucid", "home/apps/Lucid/resources"].map((d) => `--bind ${at(d)} ${at(d)}`).join(" "));
    expect(seatbeltProfile(CAPS, c)).toContain(`(deny file-write-unlink (literal "${at("home/apps")}"))`);
  });

  test.each(rows)("the macOS rules: %s", (_name, home, workspace, repo, dir, writable) => {
    const real = `${realpathSync(at(dir))}/`;
    const last = seatbeltProfile(CAPS, ctx(home, workspace, repo)).split("\n").filter((l) => { const p = /file-write\* \(subpath (".*")\)/.exec(l); return p && real.startsWith(`${JSON.parse(p[1]!)}/`); }).at(-1);
    expect(last).toStartWith(writable ? "(allow" : "(deny");
  });

  describe.skipIf(!Bun.which("bwrap") || !process.env.LUCID_TEST_BWRAP_DIR)("with the real bwrap", () => {
    test.each(rows)("%s", (_name, home, workspace, repo, dir, writable) => {
      const mark = join(at(dir), "written"), plain = join(at(workspace), "plain");
      const plan = new BwrapBackend(() => true, () => true).wrap(["/bin/sh", "-c", `ls "${at(dir)}" && : > "${plain}"; : > "${mark}"`], CAPS, ctx(home, workspace, repo));
      const r = Bun.spawnSync([plan.cmd, ...plan.args], { stdout: "pipe", stderr: "pipe" });
      const o = { plain: existsSync(plain), written: existsSync(mark) };
      rmSync(plain, { force: true }); rmSync(mark, { force: true });
      expect({ ...o, err: writable ? r.stderr.toString() : "" }).toEqual({ plain: true, written: writable, err: "" });
    });
    test.each([["home/ws", "home/apps"], ["home", "home/apps"], ["home/apps", "home/apps/Lucid"], ["home/ws", "home/data/lane-runtime"]])("workspace %s: %s keeps its name and stays writable", (workspace, dir) => {
      const c = ctx("home", workspace, dir.includes("lane-runtime") ? "home/data/lane-runtime/k1/repo" : "home/apps/Lucid/resources/repo");
      const plan = new BwrapBackend(() => true, () => true).wrap(["/bin/sh", "-c", `mv "${at(dir)}" "${at(dir)}2"; : > "${at(dir)}/new"`], CAPS, c);
      Bun.spawnSync([plan.cmd, ...plan.args], { stdout: "ignore", stderr: "ignore" });
      const o = { there: existsSync(at(dir)), moved: existsSync(`${at(dir)}2`), written: existsSync(join(at(dir), "new")) };
      rmSync(join(at(dir), "new"), { force: true });
      expect(o).toEqual({ there: true, moved: false, written: true });
    });
    test.each([["home/ws"], ["home"], ["home/apps"]])("workspace %s: other files and folders beside LUCID's are made, renamed, moved and deleted", (workspace) => {
      const c = ctx("home", workspace, "home/apps/Lucid/resources/repo");
      const apps = at("home/apps"), res = at("home/apps/Lucid/resources"), ws = at(workspace);
      const script = `set -e
        mkdir "${apps}/a"; echo 1 > "${apps}/a/f"; mv "${apps}/a/f" "${apps}/a/g"; mv "${apps}/a" "${apps}/b"; ln "${apps}/b/g" "${apps}/b/h"
        echo 2 > "${res}/x"; mv "${res}/x" "${res}/y"
        mv "${apps}/b" "${ws}/c"; cat "${ws}/c/g" "${res}/y"; rm -r "${ws}/c" "${res}/y"`;
      const plan = new BwrapBackend(() => true, () => true).wrap(["/bin/sh", "-c", script], CAPS, c);
      const r = Bun.spawnSync([plan.cmd, ...plan.args], { stdout: "pipe", stderr: "pipe" });
      expect({ out: r.stdout.toString(), err: r.stderr.toString() }).toEqual({ out: "1\n2\n", err: "" });
    });
    test("a folder of LUCID's that is gone ends the start", () => {
      const plan = new BwrapBackend(() => true, () => true).wrap(["/usr/bin/true"], CAPS, { home: at("home"), workspace: at("home/ws"), installRoots: [at("gone")] });
      expect(Bun.spawnSync([plan.cmd, ...plan.args], { stdout: "ignore", stderr: "ignore" }).exitCode).not.toBe(0);
    });
  });
});
