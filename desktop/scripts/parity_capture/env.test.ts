// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The environment of the processes a capture run starts is built from an allow list: nothing the recorder's own shell
// holds (provider keys, tokens) reaches the filmed app or a helper. Only variable names are compared and printed.
import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
// @ts-ignore .mjs without types
import { childEnv } from "./env.mjs";
// @ts-ignore .mjs without types
import { portHolder } from "./lifecycle.mjs";
// @ts-ignore .mjs without types
import * as post from "./post.mjs";
// @ts-ignore .ts helper next to the tests
import { testNeeding } from "./test_needs.ts";

export const SECRETS = ["ANTHROPIC_API_KEY", "OPENAI_API_KEY", "AWS_SECRET_ACCESS_KEY", "GH_TOKEN", "FOO_SECRET"];
const OTHER = ["LUCID_DATA_ROOT", "PI_HOME", "OMP_CONFIG", "FAKE_ACP_MODE", "DISPLAY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS", "XDG_RUNTIME_DIR", "SSH_AUTH_SOCK", "NODE_OPTIONS", "LD_PRELOAD"];
const dirty = (): Record<string, string> => ({
  PATH: "/usr/bin", HOME: "/home/someone", LANG: "en_US.UTF-8", LC_ALL: "C", LC_TIME: "de_DE.UTF-8", TZ: "UTC", TERM: "xterm",
  ...Object.fromEntries([...SECRETS, ...OTHER].map((k) => [k, "value-that-must-not-travel"])),
});

let dir: string;
beforeAll(() => { dir = mkdtempSync(join(tmpdir(), "parity-env-")); });
afterAll(() => rmSync(dir, { recursive: true, force: true }));

describe("childEnv", () => {
  test("keeps the allow list and drops every other variable of the caller", () => {
    expect(Object.keys(childEnv({}, dirty())).sort()).toEqual(["HOME", "LANG", "LC_ALL", "LC_TIME", "PATH", "TERM", "TZ"]);
  });
  test("what the harness sets on purpose is added, and overrides the caller's value", () => {
    const env = childEnv({ DISPLAY: ":93", HOME: "/work/home", LUCID_ENGINE_URL: "http://127.0.0.1:7841/", TERM: undefined }, dirty());
    expect(Object.keys(env).sort()).toEqual(["DISPLAY", "HOME", "LANG", "LC_ALL", "LC_TIME", "LUCID_ENGINE_URL", "PATH", "TZ"]);
    expect(env.DISPLAY).toBe(":93");
    expect(env.HOME).toBe("/work/home");
  });
  test("a process started with it sees none of the caller's secrets", () => {
    const r = spawnSync(process.execPath, ["-e", "console.log(Object.keys(process.env).join('\\n'))"], { env: childEnv({}, { ...process.env, ...dirty(), PATH: process.env.PATH }), encoding: "utf8" });
    const names = r.stdout.trim().split("\n");
    expect(names).toContain("PATH");
    expect(names.filter((n) => SECRETS.includes(n) || OTHER.includes(n))).toEqual([]);
  });
});

describe("helper processes", () => {
  // Stand-ins for the tools the harness shells out to: each appends the names of its environment variables to <tool>.names.
  testNeeding(["posix"], "ffmpeg, ffprobe, fc-match and ss are started without the caller's secrets", async () => {
    const bin = join(dir, "bin");
    const saved = { ...process.env };
    try {
      mkdirSync(bin, { recursive: true });
      for (const tool of ["ffmpeg", "ffprobe", "fc-match", "ss"]) {
        writeFileSync(join(bin, tool), `#!${process.execPath}\nrequire("node:fs").appendFileSync(${JSON.stringify(join(dir, tool + ".names"))}, Object.keys(process.env).join("\\n") + "\\n");\n`);
        chmodSync(join(bin, tool), 0o755);
      }
      Object.assign(process.env, dirty(), { PATH: `${bin}${delimiter}${saved.PATH}` });
      await post.annotateStill(join(dir, "in.png"), join(dir, "out.png"), { box: { x: 0, y: 0, w: 1, h: 1 }, caption: "c", id: "X-1" }).catch(() => {}); // the stand-ins print nothing useful: the calls fail after starting them
      await post.isBlank(join(dir, "in.png")).catch(() => {});
      await portHolder(1);
    } finally {
      for (const k of Object.keys(process.env)) if (!(k in saved)) delete process.env[k];
      Object.assign(process.env, saved);
    }
    for (const tool of ["ffmpeg", "ffprobe", "ss"]) {
      expect(existsSync(join(dir, tool + ".names"))).toBe(true); // it did run
      const names = readFileSync(join(dir, tool + ".names"), "utf8").trim().split("\n");
      expect(names).toContain("PATH");
      expect(names.filter((n) => SECRETS.includes(n) || OTHER.includes(n))).toEqual([]);
    }
  });
});
