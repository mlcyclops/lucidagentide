// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Compositor signal for the parity bench. Hyprland only; other compositors report unsupported.

import { spawnSync } from "node:child_process";
import net from "node:net";

export function hyprAvailable() {
  return !!process.env.HYPRLAND_INSTANCE_SIGNATURE && !!process.env.XDG_RUNTIME_DIR;
}

function hyprJson(what) {
  const r = spawnSync("hyprctl", [what, "-j"], { encoding: "utf8" });
  if (r.status !== 0) throw new Error("hyprctl " + what + " failed: " + (r.stderr || r.error));
  return JSON.parse(r.stdout);
}
export const clients = () => hyprJson("clients");
export const monitors = () => hyprJson("monitors");

function dispatch(...args) {
  const r = spawnSync("hyprctl", ["dispatch", ...args], { encoding: "utf8" });
  if (r.status !== 0 || !/ok/.test(r.stdout)) throw new Error("hyprctl dispatch " + args.join(" ") + ": " + r.stdout + r.stderr);
}

/** First mapped client whose pid is in the tree (getPids is re-read at every check). */
function findWindow(getPids) {
  const pids = new Set(getPids());
  return clients().find((c) => c.mapped && !c.hidden && pids.has(c.pid)) ?? null;
}

/**
 * Opens the compositor event socket now (call BEFORE spawning the app) and notes when each `openwindow` event
 * arrives. wait(getPids) resolves { epochMs, window } for the first window of the pid tree mapped by the compositor;
 * the time is the arrival of that window's own `openwindow` event, so neither the hyprctl round trip nor the poll
 * interval is in it (a 250 ms poll is only a fallback when the event was missed).
 */
export async function watchWindows() {
  const opened = new Map(); // address -> arrival epoch ms of its openwindow event
  const sock = net.createConnection(`${process.env.XDG_RUNTIME_DIR}/hypr/${process.env.HYPRLAND_INSTANCE_SIGNATURE}/.socket2.sock`);
  let pending = "";
  const listeners = new Set();
  sock.on("data", (buf) => {
    const at = Date.now();
    pending += buf.toString();
    const lines = pending.split("\n");
    pending = lines.pop();
    let sawOpen = false;
    for (const l of lines) {
      const m = /^openwindow>>(?:0x)?([0-9a-f]+),/.exec(l); // the event carries the address without 0x
      if (m) { sawOpen = true; if (!opened.has("0x" + m[1])) opened.set("0x" + m[1], at); }
    }
    if (sawOpen) for (const f of listeners) f(at); // hyprctl runs for openwindow events only
  });
  await new Promise((res, rej) => {
    sock.once("connect", res);
    sock.once("error", rej);
  }).catch((e) => { sock.destroy(); throw e; });
  sock.on("error", () => {});
  return {
    close: () => sock.destroy(),
    wait(getPids, timeoutMs = 30000) {
      return new Promise((resolve, reject) => {
        const finish = (err, v) => {
          clearInterval(poll);
          clearTimeout(timer);
          listeners.delete(check);
          err ? reject(err) : resolve(v);
        };
        let busy = false;
        const check = (at) => {
          if (busy) return;
          busy = true;
          try {
            const w = findWindow(getPids);
            if (w) finish(null, { epochMs: opened.get(w.address) ?? at, window: w });
          } catch (e) {
            finish(e);
          } finally {
            busy = false;
          }
        };
        listeners.add(check);
        const poll = setInterval(() => check(Date.now()), 250);
        const timer = setTimeout(() => finish(new Error("no window mapped for the pid tree within " + timeoutMs + " ms")), timeoutMs);
        check(Date.now());
      });
    },
  };
}

/** Float the window, resize it exactly, park it on the visible workspace, verify. Throws unless it is width x height. */
export async function floatAndResize(address, width, height) {
  if (!/^0x[0-9a-f]+$/.test(address)) throw new Error("bad window address " + address);
  if (!Number.isInteger(width) || !Number.isInteger(height) || width < 1 || height < 1) throw new Error("bad window size " + width + "x" + height);
  const find = () => clients().find((c) => c.address === address);
  let c = find();
  if (!c) throw new Error("window " + address + " is gone");
  const win = `window = "address:${address}"`;
  if (!c.floating) dispatch(`hl.dsp.window.float({ action = "enable", ${win} })`);
  // Some clients land 1 px off the requested size (Chromium: width +1); ask again with the observed error removed.
  let ask = [width, height];
  const resize = () => dispatch(`hl.dsp.window.resize({ x = ${ask[0]}, y = ${ask[1]}, exact = true, ${win} })`);
  resize();
  dispatch(`hl.dsp.window.move({ x = 100, y = 60, ${win} })`);
  const deadline = Date.now() + 3000;
  let lastTry = Date.now();
  for (;;) {
    c = find();
    if (c && c.floating && c.size[0] === width && c.size[1] === height) break;
    if (c && Date.now() - lastTry > 300) {
      ask = [ask[0] + width - c.size[0], ask[1] + height - c.size[1]];
      resize();
      lastTry = Date.now();
    }
    if (Date.now() > deadline) throw new Error("window is " + (c ? c.size.join("x") + (c.floating ? "" : " (tiled)") : "gone") + ", wanted " + width + "x" + height);
    await new Promise((r) => setTimeout(r, 50));
  }
  const mon = monitors().find((m) => m.id === c.monitor) ?? monitors()[0];
  if (c.workspace.id !== mon.activeWorkspace.id) throw new Error("window is on workspace " + c.workspace.name + ", not the visible " + mon.activeWorkspace.name);
  return { width: c.size[0], height: c.size[1], verified: true, xwayland: !!c.xwayland, refreshHz: mon.refreshRate || 0 };
}
