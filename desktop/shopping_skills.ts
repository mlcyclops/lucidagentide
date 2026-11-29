// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { dirname, join, resolve } from "node:path";
import { homedir } from "node:os";
import type { SkillsSettings } from "@oh-my-pi/pi-coding-agent";
import { repoAsset } from "./repo_root.ts";

export const SHOPPING_SKILLS = ["comparison-report", "cross-retailer-compare", "amazon-cart-recovery", "price-watch-schedule"] as const;
export const builtinSkillsDir = (): string => repoAsset("skills", "builtin");
export const shoppingSkillsDir = (): string => join(builtinSkillsDir(), "comparison-shopping");
const stateDir = (): string => dirname(process.env.LUCID_GUI_SETTINGS_FILE || join(homedir(), ".omp", "lucid-gui.json"));
const enabledFile = (): string => join(stateDir(), "lucid-skill-enabled.json");

export function builtinSkillOverrides(): Record<string, boolean> {
  try { return normalizeBuiltinSkillOverrides(JSON.parse(readFileSync(enabledFile(), "utf8"))); }
  catch (e) { if ((e as NodeJS.ErrnoException).code === "ENOENT") return {}; throw e; }
}
export function normalizeBuiltinSkillOverrides(value: unknown): Record<string, boolean> {
  if (!value || typeof value !== "object" || Array.isArray(value)) throw new Error("skill overrides must be an object");
  const out: Record<string, boolean> = {};
  for (const name of SHOPPING_SKILLS) {
    const key = `builtin:${name}`;
    const v = (value as Record<string, unknown>)[key];
    if (v !== undefined && typeof v !== "boolean") throw new Error(`invalid override: ${key}`);
    if (v === false) out[key] = false;
  }
  return out;
}
export function setBuiltinSkillOverrides(value: unknown): boolean {
  const next = normalizeBuiltinSkillOverrides(value);
  if (JSON.stringify(next) === JSON.stringify(builtinSkillOverrides())) return false;
  mkdirSync(stateDir(), { recursive: true });
  writeFileSync(enabledFile(), JSON.stringify(next) + "\n", "utf8");
  return true;
}

/** Use omp's supported read-only settings API, including project providers such as settings.json.
 * Preserve global, merged-project and effective arrays before adding independently selectable roots.
 * Static imports cannot serve this optional runtime dependency: absent packaged SDK assets must not
 * brick engine boot (ADR-0177). A missing module instead refuses discovery or the affected spawn. */
export async function shoppingSkillSettings(workspace: string, includeDisabled = false, options: { agentDir?: string } = {}): Promise<SkillsSettings> {
  const [{ Settings }, { cfgSkills }] = await Promise.all([
    import("@oh-my-pi/pi-coding-agent/config/settings"),
    import("@oh-my-pi/pi-coding-agent/extensibility/settings"),
  ]);
  const settings = await Settings.loadReadOnly({ cwd: workspace, ...options });
  const effective = cfgSkills.get(settings);
  const layers = [settings.getGlobalSettings(), settings.getProjectSettings()];
  const arrays = (key: "customDirectories" | "ignoredSkills"): string[] => {
    const values = layers.flatMap(layer => {
      const value = (layer.skills as Record<string, unknown> | undefined)?.[key];
      if (value === undefined) return [];
      if (!Array.isArray(value) || !value.every(v => typeof v === "string")) throw new Error(`invalid skills.${key}`);
      return value as string[];
    });
    return [...new Set([...values, ...(effective[key] ?? [])])];
  };
  const overrides: Record<string, boolean> = includeDisabled ? {} : builtinSkillOverrides();
  const enabledRoots = SHOPPING_SKILLS.filter(name => overrides[`builtin:${name}`] !== false).map(name => join(shoppingSkillsDir(), name));
  return {
    ...effective,
    customDirectories: [...new Set([...arrays("customDirectories").map(p => p.startsWith("~") ? p : resolve(workspace, p)), ...enabledRoots])],
    // Never ignore a disabled built-in's raw name: a same-name user skill must remain usable.
    ignoredSkills: arrays("ignoredSkills"),
  };
}
export async function writeShoppingSkillsOverlay(workspace: string): Promise<string> {
  const skills = await shoppingSkillSettings(workspace);
  const file = join(stateDir(), `lucid-shopping-${createHash("sha256").update(resolve(workspace)).digest("hex").slice(0, 16)}.json`);
  mkdirSync(stateDir(), { recursive: true });
  // JSON is valid YAML. Keep per-workspace overlays separate for concurrent fleet spawns.
  writeFileSync(file, JSON.stringify({ skills }) + "\n", "utf8");
  return file;
}
