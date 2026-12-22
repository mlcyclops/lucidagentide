// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Parity capture manifest: load, default and validate. One manifest runs unchanged on both backends.
import { existsSync, readFileSync, realpathSync } from "node:fs";
import { dirname, isAbsolute, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

export const DEFAULT_MANIFEST = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "..", "docs", "parity", "captures", "manifest.json");
export const BUILTIN_DEFAULTS = { width: 1440, height: 900, fps: 30, theme: "dark", fixed_time: "2026-01-15T10:00:00Z" };
export const STEP_KINDS = ["navigate", "click", "hover", "drag", "type", "scroll", "wheel", "upload", "drop", "paste", "resize", "key", "key_down", "key_up", "wait_for", "settle"];
export const ID_RE = /^[A-Z]+-[A-Z0-9]+(-[A-Z0-9]+)*$/;
const ROW_RE = /^[A-Z]+-\d{3,4}$/; // three or four digits, as tools/parity_inventory_check.ts on parity/inventory (WORLDS, VIZ and PLAY rows have four)
const TARGET_STEPS = new Set(["click", "hover", "drag", "type", "wait_for", "wheel", "upload", "drop", "paste"]);
const AT_STEPS = new Set(["click", "hover", "drag", "wheel"]);
const DRAG_BUTTONS = new Set(["left", "middle", "right"]);

// A fixture is named relative to the manifest's own folder and must resolve inside it, so fixtures travel with the
// entries and no host path is ever hard-coded. The name is checked statically here, then resolved to an absolute path
// (and its existence checked) at run time with resolveFixture.
const isFixtureName = (s) => typeof s === "string" && s !== "" && s !== "." && !isAbsolute(s) && !s.split(/[\\/]/).includes("..");
// A `type` value is either literal text or { fixture: "name" } (the fixture's absolute path is typed).
const isFixtureRef = (v) => isObj(v) && typeof v.fixture === "string";

/** The absolute path of a fixture named relative to the manifest folder. Throws when it is absolute, escapes the folder
 *  with "..", or does not exist. Never resolves outside fixtureDir. */
export function resolveFixture(fixtureDir, name) {
  if (typeof name !== "string" || name === "") throw new Error(`fixture name must be a non-empty string (got ${JSON.stringify(name)})`);
  if (isAbsolute(name)) throw new Error(`fixture "${name}" must be relative to the manifest folder, not an absolute path`);
  const abs = join(fixtureDir, name);
  const rel = relative(fixtureDir, abs);
  if (rel === "" || rel === ".." || rel.startsWith("../") || rel.startsWith("..\\") || isAbsolute(rel)) throw new Error(`fixture "${name}" escapes the manifest folder ${fixtureDir}`);
  if (!existsSync(abs)) throw new Error(`fixture "${name}" not found at ${abs}`);
  // Follow links: a symlink inside the folder pointing out would otherwise read an arbitrary host file into a public still.
  const real = realpathSync(abs), realRoot = realpathSync(fixtureDir), realRel = relative(realRoot, real);
  if (realRel === ".." || realRel.startsWith("../") || realRel.startsWith("..\\") || isAbsolute(realRel)) throw new Error(`fixture "${name}" resolves through a link to outside the manifest folder`);
  return real;
}
/** Parses and validates; throws one Error listing every problem. */
export function loadManifest(file = DEFAULT_MANIFEST) {
  const m = JSON.parse(readFileSync(file, "utf8"));
  const { errors } = validateManifest(m);
  if (errors.length) throw new Error(`${file}: ${errors.length} problem(s)\n` + errors.map((p) => `  - ${p}`).join("\n"));
  return m;
}

export function manifestDefaults(m) {
  return { ...BUILTIN_DEFAULTS, ...(m?.defaults ?? {}) };
}

const isObj = (v) => v !== null && typeof v === "object" && !Array.isArray(v);
const isTarget = (t) => isObj(t) && typeof t.role === "string" && t.role !== "" && typeof t.name === "string" && t.name !== "";
const isPoint = (p) => isObj(p) && [p.x, p.y].every((v) => Number.isFinite(v) && v >= 0 && v <= 1);

function checkTarget(t, where, out) {
  if (!isTarget(t)) { out.push(`${where}: target needs a non-empty role and name`); return; }
  if (t.nth !== undefined && !(Number.isInteger(t.nth) && t.nth >= 0)) out.push(`${where}: target.nth must be a non-negative integer`);
  if (t.selector !== undefined && typeof t.selector !== "string") out.push(`${where}: target.selector must be a string`);
}

function checkSteps(steps, where, out) {
  if (!Array.isArray(steps)) { out.push(`${where}: must be an array`); return; }
  steps.forEach((s, i) => {
    const w = `${where}[${i}]`;
    if (!isObj(s) || typeof s.do !== "string") { out.push(`${w}: step needs a "do" string`); return; }
    if (!STEP_KINDS.includes(s.do)) { out.push(`${w}: unknown step kind "${s.do}" (known: ${STEP_KINDS.join(", ")})`); return; }
    if (s.optional !== undefined && typeof s.optional !== "boolean") out.push(`${w}: optional must be a boolean`);
    if (TARGET_STEPS.has(s.do)) checkTarget(s.target, w, out);
    if (s.do === "type" && !(typeof s.text === "string" || isFixtureRef(s.text))) out.push(`${w}: type needs a text string or { fixture: "name" }`);
    if (s.do === "type" && isFixtureRef(s.text) && !isFixtureName(s.text.fixture)) out.push(`${w}: type fixture "${s.text.fixture}" must be relative to the manifest folder, with no ".."`);
    if ((s.do === "key" || s.do === "key_down" || s.do === "key_up") && (typeof s.keys !== "string" || !s.keys)) out.push(`${w}: ${s.do} needs a keys string`);
    if (s.at !== undefined && AT_STEPS.has(s.do) && !isPoint(s.at)) out.push(`${w}: at must be {x, y}, fractions from 0 to 1 of the target's box`);
    if (s.do === "drag") { // from `at` (default: the center) to `to`, both inside the target's box
      if (!isPoint(s.to)) out.push(`${w}: drag needs to: {x, y}, fractions from 0 to 1 of the target's box`);
      if (s.seconds !== undefined && !(Number.isFinite(s.seconds) && s.seconds > 0)) out.push(`${w}: drag seconds must be > 0`);
      if (s.button !== undefined && !DRAG_BUTTONS.has(s.button)) out.push(`${w}: drag button must be left, middle or right`);
    }
    if (s.do === "navigate" && (typeof s.to !== "string" || !s.to)) out.push(`${w}: navigate needs a "to" string`);
    if (s.do === "settle" && !(Number.isFinite(s.seconds) && s.seconds > 0)) out.push(`${w}: settle needs seconds > 0`);
    if (s.do === "scroll") { // { target }: bring it into view; { dy, container? }: scroll that container (or the page) by dy CSS px, positive down
      if (s.target !== undefined && (s.dy !== undefined || s.container !== undefined)) out.push(`${w}: scroll takes a target, or a dy with an optional container, not both`);
      else if (s.target !== undefined) checkTarget(s.target, w, out);
      else if (!(Number.isFinite(s.dy) && s.dy !== 0)) out.push(`${w}: scroll needs a target, or a non-zero dy (CSS px, positive scrolls down)`);
      else if (s.container !== undefined) checkTarget(s.container, `${w}.container`, out);
      if (s.seconds !== undefined && !(Number.isFinite(s.seconds) && s.seconds > 0)) out.push(`${w}: scroll seconds must be > 0`);
    }
    if (s.do === "wait_for") {
      if (s.state !== undefined && s.state !== "visible" && s.state !== "gone") out.push(`${w}: wait_for state must be "visible" or "gone"`);
      if (s.timeout_s !== undefined && !(typeof s.timeout_s === "number" && s.timeout_s > 0)) out.push(`${w}: wait_for timeout_s must be > 0`);
    }
    if (s.do === "wheel") { // mouse wheel over the target: dy (required), optional dx, optional at
      if (!Number.isFinite(s.dy)) out.push(`${w}: wheel needs a numeric dy (CSS px, positive scrolls down)`);
      if (s.dx !== undefined && !Number.isFinite(s.dx)) out.push(`${w}: wheel dx must be a number`);
    }
    if (s.do === "upload") { // set a file input from one or more fixtures
      if (!(Array.isArray(s.files) && s.files.length > 0)) out.push(`${w}: upload needs a non-empty files array of fixture names`);
      else s.files.forEach((f, k) => { if (!isFixtureName(f)) out.push(`${w}: upload files[${k}] "${f}" must be relative to the manifest folder, with no ".."`); });
    }
    if (s.do === "drop" && !isFixtureName(s.file)) out.push(`${w}: drop needs a file fixture name relative to the manifest folder, with no ".."`);
    if (s.do === "paste") { // text, or an image from a fixture; exactly one
      const hasText = typeof s.text === "string", hasFile = s.file !== undefined;
      if (hasText === hasFile) out.push(`${w}: paste needs either text or a file fixture, not both or neither`);
      else if (hasFile && !isFixtureName(s.file)) out.push(`${w}: paste file "${s.file}" must be relative to the manifest folder, with no ".."`);
    }
    if (s.do === "resize") { // set the window size for the rest of the entry, restored to the default at its end
      for (const k of ["width", "height"]) if (!(Number.isInteger(s[k]) && s[k] > 0)) out.push(`${w}: resize needs a positive integer ${k}`);
    }
  });
}

/** { ok, errors }: every problem as a string. */
export function validateManifest(m) {
  const errors = collect(m);
  return { ok: errors.length === 0, errors };
}

const STILL_NAME_RE = /^[a-z0-9]+(-[a-z0-9]+)*$/;

function checkAnnotate(a, w, out) {
  if (!isObj(a)) { out.push(`${w}: missing annotate {target|box, caption}`); return; }
  if (typeof a.caption !== "string" || !a.caption.trim()) out.push(`${w}: annotate.caption missing`);
  else if (a.caption.length > 90 || /[\r\n]/.test(a.caption)) out.push(`${w}: annotate.caption must be one line of 90 chars max`);
  if (a.box !== undefined) {
    if (!(Array.isArray(a.box) && a.box.length === 4 && a.box.every((x) => typeof x === "number" && x >= 0))) out.push(`${w}: annotate.box must be [x,y,w,h]`);
  } else if (a.target === undefined) out.push(`${w}: annotate needs a target or a box`);
  else checkTarget(a.target, `${w}.annotate`, out);
}

function collect(m) {
  const out = [];
  if (!isObj(m)) return ["manifest must be a JSON object"];
  if (m.version !== 1) out.push(`version must be 1 (got ${JSON.stringify(m.version)})`);
  if (m.defaults?.setup !== undefined) checkSteps(m.defaults.setup, "defaults.setup", out);
  if (!Array.isArray(m.entries)) { out.push("entries must be an array"); return out; }
  const seen = new Set();
  m.entries.forEach((e, i) => {
    const w = `entries[${i}]${isObj(e) && typeof e.id === "string" ? ` (${e.id})` : ""}`;
    if (!isObj(e)) { out.push(`${w}: must be an object`); return; }
    if (typeof e.id !== "string" || !e.id) out.push(`${w}: missing id`);
    else {
      if (!ID_RE.test(e.id)) out.push(`${w}: id must match ${ID_RE}`);
      if (seen.has(e.id)) out.push(`${w}: duplicate id ${e.id}`);
      seen.add(e.id);
    }
    if (e.prerequisite !== undefined && typeof e.prerequisite !== "string") out.push(`${w}: prerequisite must be a string`);
    if (typeof e.title !== "string" || !e.title) out.push(`${w}: missing title`);
    if (e.rows !== undefined) {
      if (!Array.isArray(e.rows)) out.push(`${w}: rows must be an array`);
      else e.rows.forEach((r) => { if (!ROW_RE.test(String(r))) out.push(`${w}: row id "${r}" must match ${ROW_RE}`); });
      if (Array.isArray(e.rows) && e.rows.length === 0 && !(typeof e.rows_pending === "string" && e.rows_pending)) out.push(`${w}: rows: [] needs a rows_pending reason`);
    }
    if (e.setup !== undefined) checkSteps(e.setup, `${w}.setup`, out);
    if (!Array.isArray(e.steps) || e.steps.length === 0) out.push(`${w}: steps must be a non-empty array`);
    else checkSteps(e.steps, `${w}.steps`, out);
    const n = Array.isArray(e.steps) ? e.steps.length : 0;
    if (e.still_at !== undefined && e.still_at !== "end" && !(Number.isInteger(e.still_at) && e.still_at >= 0 && e.still_at < n)) {
      out.push(`${w}: still_at must be "end" or an index 0..${n - 1}`);
    }
    checkAnnotate(e.annotate, w, out);
    if (e.stills !== undefined) { // extra stills of the same walk: <ID>-<side>-<name>.png, taken after step after_step
      if (!Array.isArray(e.stills)) out.push(`${w}: stills must be an array`);
      else {
        const names = new Set();
        e.stills.forEach((s, j) => {
          const ws = `${w}.stills[${j}]`;
          if (!isObj(s)) { out.push(`${ws}: must be an object {after_step, name, annotate?}`); return; }
          if (!(Number.isInteger(s.after_step) && s.after_step >= 0 && s.after_step < n)) out.push(`${ws}: after_step must be a step index 0..${n - 1}`);
          if (typeof s.name !== "string" || !STILL_NAME_RE.test(s.name)) out.push(`${ws}: name must match ${STILL_NAME_RE} (it becomes part of the file name)`);
          else if (names.has(s.name)) out.push(`${ws}: duplicate still name ${s.name}`);
          else names.add(s.name);
          if (s.annotate !== undefined) checkAnnotate(s.annotate, ws, out); // without it the entry's own annotate is used
        });
      }
    }
    if (e.live !== undefined && (typeof e.live !== "string" || !e.live)) out.push(`${w}: live must be a reason string`);
    if (e.skip !== undefined && !(isObj(e.skip) && Object.values(e.skip).every((v) => typeof v === "string" && v))) out.push(`${w}: skip must map a backend to a reason`);
  });
  return out;
}
