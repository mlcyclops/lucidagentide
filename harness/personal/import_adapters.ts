// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/personal/import_adapters.ts — parse third-party AI chat exports (OpenAI ChatGPT,
// Anthropic Claude) into a normalized conversation list. PURE, dependency-free, offline.
//
// The normalized output is UNTRUSTED external content. The importer (importer.ts) runs every
// USER message through the fail-closed scanner gate before anything enters the personalization
// store — a poisoned message in an old transcript is quarantined exactly like a live one
// (keystone #2). These adapters only RESHAPE; they never decide what is remembered.
//
// Formats (both export a top-level JSON array named `conversations.json`):
//   - OpenAI ChatGPT: each conversation has a `mapping` of node-id → { message:{author.role,
//     content.parts}, parent, children }. We flatten the node map (tree order isn't needed for
//     fact extraction) and sort by create_time.
//   - Anthropic Claude: each conversation has `chat_messages: [{ sender:"human"|"assistant",
//     text, content:[{type:"text",text}] }]`.
//   - Google Gemini (Takeout "My Activity"): a flat array of activity records
//     `{ header:"Gemini Apps", title:"Prompted …", time }`. Only the user's prompts are in the
//     log (no assistant turns) — which is exactly what we distil from anyway. We bundle them
//     into one synthetic conversation.
//   - xAI Grok ("Download account data" at accounts.x.ai/data, a .zip): xAI publishes no spec; the
//     observed shape is one entry named `prod-grok-backend.json` (nested under varying folders) holding
//     an OBJECT `{ conversations:[{ conversation:{id,title,create_time}, responses:[{ response:{ _id,
//     sender, message, model, create_time } }] }], projects, tasks, media_posts }`. `sender` is the only
//     authority on authorship (`model` is filled on human turns too).

export type ImportVendor = "openai" | "anthropic" | "gemini" | "grok";
export interface ImportedMessage { role: "user" | "assistant"; text: string }
export interface ImportedConversation { title: string; messages: ImportedMessage[] }
export interface ParsedExport { vendor: ImportVendor; conversations: ImportedConversation[] }

const MAX_MSG = 32_000; // bound one message's text so a giant paste can't bloat the scan
const str = (v: unknown): string => (typeof v === "string" ? v : "");
const clipMsg = (s: string): string => (s.length > MAX_MSG ? s.slice(0, MAX_MSG) : s);

// Pull readable text from a content blob that may be a string, an array of strings, or an
// array of {text}/{input_text} parts (covers ChatGPT `parts` + Claude `content` blocks).
function partsText(content: unknown): string {
  if (typeof content === "string") return content;
  if (Array.isArray(content)) {
    const out: string[] = [];
    for (const p of content) {
      if (typeof p === "string") out.push(p);
      else if (p && typeof p === "object") { const t = str((p as any).text ?? (p as any).input_text); if (t) out.push(t); }
    }
    return out.join("\n");
  }
  if (content && typeof content === "object") return str((content as any).text);
  return "";
}

function parseOpenAI(data: any[]): ImportedConversation[] {
  const convos: ImportedConversation[] = [];
  for (const c of data) {
    const mapping = c?.mapping;
    if (!mapping || typeof mapping !== "object") continue;
    const msgs: { t: number; role: "user" | "assistant"; text: string }[] = [];
    for (const node of Object.values(mapping) as any[]) {
      const m = node?.message;
      const role = m?.author?.role;
      if (role !== "user" && role !== "assistant") continue; // skip system/tool nodes
      const content = m?.content;
      const text = clipMsg((content?.parts !== undefined ? partsText(content.parts) : partsText(content)).trim());
      if (!text) continue;
      msgs.push({ t: Number(m?.create_time) || 0, role, text });
    }
    msgs.sort((a, b) => a.t - b.t);
    if (msgs.length) convos.push({ title: str(c?.title).trim() || "Untitled", messages: msgs.map((x) => ({ role: x.role, text: x.text })) });
  }
  return convos;
}

function parseAnthropic(data: any[]): ImportedConversation[] {
  const convos: ImportedConversation[] = [];
  for (const c of data) {
    const cm = c?.chat_messages;
    if (!Array.isArray(cm)) continue;
    const messages: ImportedMessage[] = [];
    for (const m of cm) {
      const role = m?.sender === "human" ? "user" : m?.sender === "assistant" ? "assistant" : null;
      if (!role) continue;
      const text = clipMsg((str(m?.text).trim() || partsText(m?.content).trim()));
      if (!text) continue;
      messages.push({ role, text });
    }
    if (messages.length) convos.push({ title: str(c?.name).trim() || "Untitled", messages });
  }
  return convos;
}

// Google Takeout "My Activity" for Gemini Apps (a.k.a. the older "Bard"). Each record's `title`
// is the user's prompt, usually with a leading verb ("Prompted …"). Only Gemini-headed records
// are kept; all become user messages in one synthetic conversation.
const GEMINI_HEADER = /gemini|bard/i;
const GEMINI_PREFIX = /^(prompted|asked|said|talked to gemini|talked to bard)\b[:\s-]*/i;
function parseGemini(data: any[]): ImportedConversation[] {
  const messages: ImportedMessage[] = [];
  for (const rec of data) {
    if (!rec || typeof rec !== "object" || !GEMINI_HEADER.test(str(rec.header))) continue;
    const text = clipMsg(str(rec.title).replace(GEMINI_PREFIX, "").trim());
    if (text.length < 2) continue; // skip bare "Used Gemini Apps" style records
    messages.push({ role: "user", text });
  }
  return messages.length ? [{ title: "Gemini activity", messages }] : [];
}

// xAI Grok (`prod-grok-backend.json`). Timestamps arrive as Mongo extended JSON
// (`{ $date: { $numberLong: "<ms>" } }`), `{ $date: "<iso>" }`, a plain ISO string, or a number.
/** Read one property of an unknown value (undefined when it is not an object or lacks the key). */
function field(v: unknown, key: string): unknown {
  return v && typeof v === "object" && key in v ? (v as Record<string, unknown>)[key] : undefined;
}

/** Exported for tests: a Grok timestamp in epoch ms, 0 when unreadable. */
export function grokTimeMs(v: unknown): number {
  if (typeof v === "number") return Number.isFinite(v) ? v : 0;
  if (typeof v === "string") {
    const t = v.trim();
    if (/^\d+$/.test(t)) return Number(t);
    const n = Date.parse(t);
    return Number.isFinite(n) ? n : 0;
  }
  const d = field(v, "$date");
  if (d !== undefined) return grokTimeMs(d);
  const nl = field(v, "$numberLong");
  if (nl !== undefined) return grokTimeMs(String(nl));
  return 0;
}

/** Exported for tests: drop Grok's `<grok:render ...>...</grok:render>` UI cards (citations, image
 *  cards) and unwrap `<xaiArtifact ...>body</xaiArtifact>` to its body. */
export function cleanGrokText(s: string): string {
  return s
    .replace(/<grok:render\b[^>]*\/>/gi, "")
    .replace(/<grok:render\b[^>]*>[\s\S]*?<\/grok:render>/gi, "")
    .replace(/<xaiArtifact\b[^>]*>([\s\S]*?)<\/xaiArtifact>/gi, "$1")
    .replace(/<\/?xaiArtifact\b[^>]*>/gi, "")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}

function grokRole(sender: unknown): "user" | "assistant" | null {
  const s = str(sender).toLowerCase();
  return s === "human" || s === "user" ? "user" : s === "assistant" ? "assistant" : null;
}

function parseGrok(data: unknown): ImportedConversation[] {
  const list = field(data, "conversations");
  if (!Array.isArray(list)) return [];
  const convos: ImportedConversation[] = [];
  for (const c of list) {
    const responses = field(c, "responses");
    if (!Array.isArray(responses)) continue;
    const msgs: { t: number; role: "user" | "assistant"; id: string; text: string }[] = [];
    for (const r of responses) {
      const m = field(r, "response") ?? r;
      const role = grokRole(field(m, "sender")); // sender is the ONLY authority (model is set on human turns too)
      if (!role) continue;
      const text = clipMsg(cleanGrokText(str(field(m, "message"))));
      if (!text) continue;
      msgs.push({ t: grokTimeMs(field(m, "create_time")), role, id: str(field(m, "_id")) || str(field(m, "id")), text });
    }
    // Time first, then the human turn before the reply it prompted (same-ms ties happen), then id.
    msgs.sort((a, b) => a.t - b.t || (a.role === b.role ? 0 : a.role === "user" ? -1 : 1) || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
    if (!msgs.length) continue;
    const title = str(field(field(c, "conversation"), "title")).trim() || "Untitled";
    convos.push({ title, messages: msgs.map((x) => ({ role: x.role, text: x.text })) });
  }
  return convos;
}

function looksLikeGrok(data: unknown): boolean {
  if (!data || typeof data !== "object" || Array.isArray(data)) return false;
  const list = field(data, "conversations");
  if (!Array.isArray(list)) return false;
  if (!list.length) return "projects" in data || "tasks" in data || "media_posts" in data;
  return list.slice(0, 25).some((c) => Array.isArray(field(c, "responses")));
}

// ── modern (sharded) ChatGPT export ─────────────────────────────────────────
// Since ~2025 OpenAI splits a large account's history across `conversations.json` AND/OR
// `conversations-000.json`, `conversations-001.json`, … (no single combined file). Each shard
// is an independent JSON array of conversation objects in the SAME shape parseOpenAI reads.
// These two helpers let the loader gather every shard and concatenate them into the one array
// the rest of the pipeline (detectVendor → parseExport → importConversations) already expects.

/** True for a ChatGPT conversations shard filename: `conversations.json` or `conversations-NNN.json`
 *  (case-insensitive; basename only — strip any folder prefix before calling). */
export function isConversationShard(basename: string): boolean {
  return /^conversations(-\d+)?\.json$/i.test(basename.split(/[\\/]/).pop() ?? "");
}

/** Concatenate the conversation arrays from multiple shards into one array, preserving shard
 *  order. Non-array shards (a failed parse, an unexpected shape) are skipped, never thrown — one
 *  bad shard must not abort an otherwise-good import. */
export function mergeConversationShards(shards: unknown[]): unknown[] {
  const out: unknown[] = [];
  for (const s of shards) if (Array.isArray(s)) out.push(...s);
  return out;
}

/** Sniff the vendor from the export's shape. null = unrecognized. */
export function detectVendor(data: unknown): ImportVendor | null {
  if (looksLikeGrok(data)) return "grok"; // the only vendor whose root is an object, not an array
  if (!Array.isArray(data)) return null;
  for (const item of data.slice(0, 25)) {
    if (!item || typeof item !== "object") continue;
    if ("mapping" in item && (item as any).mapping && typeof (item as any).mapping === "object") return "openai";
    if (Array.isArray((item as any).chat_messages)) return "anthropic";
    if (GEMINI_HEADER.test(str((item as any).header)) && typeof (item as any).title === "string") return "gemini";
  }
  return null;
}

/** Parse a decoded export (the JSON value of conversations.json) into normalized conversations.
 *  THROWS with a user-facing message when the shape is unrecognized. */
export function parseExport(data: unknown, vendorHint?: ImportVendor): ParsedExport {
  const vendor = vendorHint ?? detectVendor(data);
  if (!vendor) throw new Error("Unrecognized export - point to the conversations.json (ChatGPT / Claude), MyActivity.json (Gemini Takeout) or prod-grok-backend.json (Grok) from a data export.");
  if (vendor === "grok") {
    if (!looksLikeGrok(data)) throw new Error("A Grok export root must be an object with a conversations list.");
    return { vendor, conversations: parseGrok(data) };
  }
  if (!Array.isArray(data)) throw new Error("Export root must be a JSON array.");
  const conversations = vendor === "openai" ? parseOpenAI(data) : vendor === "anthropic" ? parseAnthropic(data) : parseGemini(data);
  return { vendor, conversations };
}
