// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// AT-SPI access over D-Bus via busctl/gdbus (no npm deps), plus a private session + a11y bus launcher.
// Rects are window-relative (coord type 2): GTK4 on X reports garbage for screen coords without a WM.
// Linux only. ARIA role names (manifest) map to AT-SPI role names here and nowhere else.
import { spawn, execFile } from "node:child_process";
import { mkdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { promisify } from "node:util";
import { childEnv } from "./env.mjs";
import { spawnGroup, stopStarted } from "./lifecycle.mjs";

const exec = promisify(execFile);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// ARIA role -> AT-SPI role names (Accessible.GetRoleName), first match wins in any order.
export const ROLE_MAP = {
  button: ["push button", "button", "toggle button"],
  textbox: ["text box", "entry", "text", "password text", "terminal"],
  searchbox: ["text box", "entry", "text"],
  checkbox: ["check box"],
  radio: ["radio button"],
  link: ["link"],
  menuitem: ["menu item", "check menu item", "radio menu item"],
  menu: ["menu"],
  menubar: ["menu bar"],
  tab: ["page tab"],
  tablist: ["page tab list"],
  dialog: ["dialog", "alert", "file chooser"],
  alertdialog: ["alert", "dialog"],
  combobox: ["combo box"],
  heading: ["heading"],
  listitem: ["list item", "list box item"],
  list: ["list", "list box"],
  listbox: ["list box", "list"],
  option: ["list item", "list box item"],
  slider: ["slider"],
  spinbutton: ["spin button"],
  switch: ["toggle button", "check box"],
  tree: ["tree", "tree table"],
  treeitem: ["tree item"],
  row: ["table row"],
  cell: ["table cell"],
  img: ["image"],
  separator: ["separator"],
  toolbar: ["tool bar"],
  window: ["frame", "window", "dialog"],
  text: ["label", "static"],
  label: ["label"],
};

export function atspiRoles(aria) {
  return ROLE_MAP[aria] ?? [String(aria).toLowerCase()];
}

// Own session bus, a11y bus and registry. Returns { env, a11y, stop }.
export async function startSession(workDir, display) {
  const run = path.join(workDir, "run");
  mkdirSync(run, { recursive: true, mode: 0o700 });
  // DISPLAY must be the private X server: at-spi-bus-launcher writes AT_SPI_BUS on the root window of whatever it finds.
  const env = childEnv({ DISPLAY: display, HOME: path.join(workDir, "home"), XDG_RUNTIME_DIR: run }); // allow list only: no WAYLAND_DISPLAY, no bus of the caller, no keys
  for (const d of ["home", "home/.config", "home/.local/share", "home/.cache"]) mkdirSync(path.join(workDir, d), { recursive: true });
  Object.assign(env, { XDG_CONFIG_HOME: path.join(workDir, "home/.config"), XDG_DATA_HOME: path.join(workDir, "home/.local/share"), XDG_CACHE_HOME: path.join(workDir, "home/.cache") });
  // Each daemon leads its own tracked process group, so what it starts (the accessibility bus, activated services) goes
  // down with it, at stop() and when the run is killed.
  const procs = [];
  const stop = () => Promise.all(procs.map((p) => stopStarted(p, 500)));
  try {
    return await start();
  } catch (e) {
    await stop(); // a failed start must not leave the private bus daemons behind
    throw e;
  }
  async function start() {
    const bus = spawnGroup("dbus-daemon", ["--session", "--nofork", "--print-address=1"], { env, stdio: ["ignore", "pipe", "ignore"] });
    procs.push(bus);
    env.DBUS_SESSION_BUS_ADDRESS = await new Promise((res, rej) => {
      bus.once("error", rej);
      bus.stdout.once("data", (d) => res(String(d).trim()));
      setTimeout(() => rej(new Error("dbus-daemon gave no address")), 10000);
    });
    procs.push(spawnGroup("/usr/lib/at-spi-bus-launcher", ["--launch-immediately"], { env, stdio: "ignore" }));
    let a11y = "";
    for (let i = 0; i < 50 && !a11y; i++) {
      try {
        const { stdout } = await exec("gdbus", ["call", "--session", "--dest", "org.a11y.Bus", "--object-path", "/org/a11y/bus", "--method", "org.a11y.Bus.GetAddress"], { env });
        a11y = /'([^']+)'/.exec(stdout)?.[1] ?? "";
      } catch { await sleep(200); }
    }
    if (!a11y) throw new Error("AT-SPI bus did not start");
    procs.push(spawnGroup("/usr/lib/at-spi2-registryd", ["--use-gnome-session"], { env, stdio: "ignore" }));
    // The app must not start before the registry owns its name: GTK then asks the bus to activate it, which fails
    // ("Could not activate remote peer 'org.a11y.atspi.Registry'") and the app stays out of the tree.
    let owned = false;
    for (let i = 0; i < 50 && !owned; i++) {
      owned = await exec("busctl", [`--address=${a11y}`, "--json=short", "call", "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "NameHasOwner", "s", "org.a11y.atspi.Registry"], { env })
        .then(({ stdout }) => JSON.parse(stdout).data[0] === true, () => false);
      if (!owned) await sleep(200);
    }
    if (!owned) throw new Error("AT-SPI registry did not start");
    return { env, a11y, stop };
  }
}

export function createAtspi(addr) {
  const call = async (dest, p, iface, method, sig = "", ...args) => {
    const { stdout } = await exec("busctl", [`--address=${addr}`, "--json=short", "call", dest, p, iface, method, sig, ...args], { env: childEnv() });
    return JSON.parse(stdout).data;
  };
  const getProp = async (dest, p, iface, prop) => {
    const { stdout } = await exec("busctl", [`--address=${addr}`, "--json=short", "get-property", dest, p, iface, prop], { env: childEnv() });
    return JSON.parse(stdout).data;
  };
  const A = "org.a11y.atspi.Accessible";
  const children = async ([d, p]) => (await call(d, p, A, "GetChildren"))[0];
  const info = async ([d, p]) => {
    const [role, name, st, ext, ext0] = await Promise.all([
      call(d, p, A, "GetRoleName").then((x) => x[0]),
      getProp(d, p, A, "Name").catch(() => ""),
      call(d, p, A, "GetState").then((x) => x[0]),
      call(d, p, "org.a11y.atspi.Component", "GetExtents", "u", "2").then((x) => x[0]).catch(() => null),
      call(d, p, "org.a11y.atspi.Component", "GetExtents", "u", "0").then((x) => x[0]).catch(() => null),
    ]);
    const showing = ((st[0] >>> 25) & 1) === 1;
    const rect = ext && ext[2] > 0 && ext[3] > 0 ? { x: ext[0], y: ext[1], w: ext[2], h: ext[3] } : null;
    const rect0 = ext0 && (ext0[0] || ext0[1]) && ext0[2] > 0 && ext0[3] > 0 ? { x: ext0[0], y: ext0[1], w: ext0[2], h: ext0[3] } : null;
    return { ref: [d, p], role, name: name ?? "", showing, rect, rect0 };
  };
  const roots = async () => children(["org.a11y.atspi.Registry", "/org/a11y/atspi/accessible/root"]);

  // All visible nodes matching target {role,name,exact,nth}; DFS, document order. Skips non-showing subtrees unless hidden is set.
  async function findAll(target, { limit = 2000, hidden = false } = {}) {
    const want = atspiRoles(target.role);
    const needle = String(target.name ?? "").toLowerCase();
    const hits = [];
    let seen = 0;
    const walk = async (ref, depth, acc) => {
      if (seen++ > limit || depth > 40) return;
      let n;
      try { n = await info(ref); } catch { return; }
      if (!hidden && depth > 0 && !n.showing && n.role !== "application") return;
      // Toolkits that report real screen coords (rect0) win. GTK4 reports (0,0) there and parent-relative window extents: sum the chain.
      const abs = n.rect ? { x: acc.x + n.rect.x, y: acc.y + n.rect.y, w: n.rect.w, h: n.rect.h } : null;
      n.trusted = !!n.rect0;
      n.rect = n.rect0 ?? abs;
      const next = n.rect0 ? { x: 0, y: 0 } : abs ?? acc;
      if ((hidden || n.showing) && want.includes(n.role)) {
        const nm = n.name.toLowerCase();
        if (target.exact ? n.name === target.name : nm.includes(needle)) hits.push(n);
      }
      let kids = [];
      try { kids = await children(ref); } catch {}
      for (const k of kids) await walk(k, depth + 1, next);
    };
    for (const app of await roots().catch(() => [])) {
      await walk(app, 0, { x: 0, y: 0 });
    }
    return hits;
  }

  // An exact (case-insensitive) name match wins over substring matches, as on the electron backend.
  async function find(target, opts) {
    const hits = await findAll(target, opts);
    const needle = String(target.name ?? "").toLowerCase();
    const exact = hits.filter((h) => h.name.toLowerCase() === needle);
    return (exact.length ? exact : hits)[target.nth ?? 0] ?? null;
  }

  async function dump() {
    const lines = [];
    const walk = async (ref, depth) => {
      let n;
      try { n = await info(ref); } catch { return; }
      lines.push(`${"  ".repeat(depth)}${n.role} "${n.name}" ${n.showing ? "showing" : "hidden"} ${n.rect ? JSON.stringify(n.rect) : ""}`);
      for (const k of await children(ref).catch(() => [])) await walk(k, depth + 1);
    };
    for (const app of await roots().catch(() => [])) await walk(app, 0);
    return lines.join("\n");
  }
  const doAction = async ([d, p], i = 0) => (await call(d, p, "org.a11y.atspi.Action", "DoAction", "i", String(i)))[0];
  // GTK4 4.2 rejects GrabFocus; its Action 0 on a text box focuses it. Best effort: returns false when neither works.
  const grabFocus = async (ref) => {
    const [d, p] = ref;
    try { return (await call(d, p, "org.a11y.atspi.Component", "GrabFocus"))[0]; } catch {}
    try { return await doAction(ref, 0); } catch { return false; }
  };
  // Component.ScrollTo(ATSPI_SCROLL_ANYWHERE = 6). False when the toolkit does not implement it or refuses.
  const scrollTo = async ([d, p]) => {
    try { return (await call(d, p, "org.a11y.atspi.Component", "ScrollTo", "u", "6"))[0] === true; } catch { return false; }
  };
  return { addr, findAll, find, dump, info, children, roots, doAction, grabFocus, scrollTo };
}
