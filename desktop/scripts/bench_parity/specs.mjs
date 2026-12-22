// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { spawnSync } from "node:child_process";
import { readFileSync, readdirSync, readlinkSync } from "node:fs";
import os from "node:os";

const UNKNOWN = "unknown";
const run = (cmd, args) => {
  try {
    const r = spawnSync(cmd, args, { encoding: "utf8", timeout: 5000 });
    return r.status === 0 ? r.stdout.trim() : "";
  } catch {
    return "";
  }
};
const read = (p) => {
  try {
    return readFileSync(p, "utf8");
  } catch {
    return "";
  }
};

export function loadAvg() {
  return os.loadavg();
}

export function hostSpecs() {
  const cpu = /^model name\s*:\s*(.+)$/m.exec(read("/proc/cpuinfo"));
  const osName = /^PRETTY_NAME="?([^"\n]+)"?/m.exec(read("/etc/os-release"));
  const gpuLine = run("lspci", []).split("\n").find((l) => /VGA|3D controller|Display controller/.test(l));
  let gpuDriver = "";
  try {
    for (const c of readdirSync("/sys/class/drm").filter((n) => /^card\d+$/.test(n))) {
      gpuDriver = readlinkSync("/sys/class/drm/" + c + "/device/driver").split("/").pop();
      if (gpuDriver) break;
    }
  } catch {}
  const hypr = !!process.env.HYPRLAND_INSTANCE_SIGNATURE;
  let resolution = UNKNOWN, refreshHz = 0;
  if (hypr) {
    try {
      const m = JSON.parse(run("hyprctl", ["monitors", "-j"]))[0];
      resolution = m.width + "x" + m.height;
      refreshHz = Math.round(m.refreshRate * 100) / 100;
    } catch {}
  }
  const profile = run("powerprofilesctl", ["get"]) || read("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor").trim();
  return {
    hostname: os.hostname() || UNKNOWN,
    cpuModel: cpu ? cpu[1].trim() : UNKNOWN,
    cores: os.cpus().length,
    ramBytes: os.totalmem(),
    gpu: gpuLine ? gpuLine.replace(/^\S+\s+[^:]+:\s*/, "") : UNKNOWN,
    gpuDriver: gpuDriver || UNKNOWN,
    kernel: os.release(),
    os: osName ? osName[1] : os.type(),
    displayServer: process.env.XDG_SESSION_TYPE || (process.env.WAYLAND_DISPLAY ? "wayland" : process.env.DISPLAY ? "x11" : UNKNOWN),
    compositor: hypr ? "Hyprland" : process.env.XDG_CURRENT_DESKTOP || UNKNOWN,
    resolution,
    refreshHz,
    powerProfile: profile || UNKNOWN,
  };
}
