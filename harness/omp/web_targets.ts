// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/web_targets.ts - P-EGRESS.3 (ADR-0864): the web addresses a tool call will open.
//
// omp's `read`, `grep` and `ast_grep` take a web address wherever they take a path, alone or in a list, and never ask
// about it. An MCP tool takes one as `url`. PURE and import-free: it runs in omp's process for every tool call.

/** The tools LUCID has its own rule for in every mode: a command, a website, a folder grant. `acp_config.yml` makes
 *  omp ask about each of them (`tools.approval`); a test keeps the two lists equal. Any other tool omp asks about
 *  only changes something, and there the mode decides (Ask asks, Agent goes on). */
export const RULED_TOOLS: ReadonlySet<string> = new Set(["bash", "eval", "browser", "web_search", "web", "fetch", "browser_open", "sandbox_grant_dir"]);

export interface WebTarget {
  /** The address without omp's line selector. Not checked: one that is no valid URL is for the rule to refuse. */
  readonly url: string;
  /** Only this address is contacted. omp's reader otherwise hands the address of a page it can make nothing of to a
   *  public reader service, one on this machine too; `:raw` turns that off. */
  readonly direct: boolean;
  /** omp's reader opens it, and follows it wherever it leads (web_hops.ts). */
  readonly reader: boolean;
}

/** The arguments that name what a tool opens. Text a tool only writes or searches for is not looked at. */
const NAMING = ["path", "paths", "url", "urls", "uri"] as const;
/** omp's tools that read a web address through its reader. */
const READER: ReadonlySet<string> = new Set(["read", "grep", "ast_grep", "ast_edit", "glob"]);
/** Where an address starts in a list. One inside a path or in another address's query is part of that. */
const START = String.raw`(?<![\w/\\.:=+-])`;
const REST = String.raw`[^\s;,"'\x60<>{}|]*`;
const ADDRESS = new RegExp(String.raw`${START}(?:https?:\/\/?|www\.)${REST}`, "gi");
/** omp's own addresses for a code host: `pr://7`, `issue://owner/repo`, `mr://code.example.com/group/project/3`. */
const FORGE = new RegExp(String.raw`${START}(issue|pr|mr):\/\/(${REST})`, "gi");
/** One of omp's selectors at the end of an address: `:raw`, `:conflicts`, `:img`, `:50`, `:50-100`, `:-20`, `:50+10`. */
const SELECTOR = /:(?:raw|conflicts|img|-?\d+(?:[-+]\d*)?)$/i;

function webAddress(token: string): string {
  let url = token.replace(/^(https?):\/(?!\/)/i, "$1://");
  if (!/^https?:/i.test(url)) url = `https://${url}`;
  // As omp does: what looks like a selector is one while an address is left without it.
  while (SELECTOR.test(url) && URL.canParse(url.replace(SELECTOR, ""))) url = url.replace(SELECTOR, "");
  return url;
}

/** omp takes a whole argument as one address, also with a character that ends an address in a list. When such a character
 *  stands before an `@`, all up to the `@` is a user name and the host comes after it: `https://a.example'@b.example/`
 *  opens b.example. `token` is what was found at `at` in `text`; the address behind the `@`, or null. */
function behindUserName(text: string, at: number, token: string): string | null {
  const start = at + /^(?:https?:[\\/]*)?/i.exec(token)![0].length;
  const authority = /^[^\\/?#]*/.exec(text.slice(start))![0];
  if (start + authority.length <= at + token.length || !authority.includes("@")) return null;
  const host = start + authority.lastIndexOf("@") + 1;
  const rest = new RegExp(`^${REST}`).exec(text.slice(host))![0];
  return webAddress(`${/^http:/i.test(token) ? "http" : "https"}://${rest}`);
}

function forgeAddress(scheme: string, rest: string): string {
  const [first = "", ...more] = rest.split("/");
  const named = first.includes(".");
  const host = named ? first : scheme.toLowerCase() === "mr" ? "gitlab.com" : "github.com";
  return `https://${host}/${(named ? more : [first, ...more]).join("/")}`;
}

/** Every web address the call will open, in order, each once. */
export function webTargets(tool: string, input: unknown): WebTarget[] {
  if (!input || typeof input !== "object") return [];
  const args = input as Record<string, unknown>;
  const out = new Map<string, WebTarget>();
  const add = (url: string, direct: boolean, reader: boolean) => { if (!out.has(url) || !direct) out.set(url, { url, direct, reader }); };
  // A command has rules of its own, but omp's shell opens a code host's addresses like files (`cat pr://7`).
  const named = tool === "bash" ? [args.command] : RULED_TOOLS.has(tool) ? [] : NAMING.flatMap((k) => args[k]);
  for (const text of named) {
    if (typeof text !== "string") continue;
    // A URL parser drops tabs and line breaks, so the host may only be whole without them.
    const forms = /[\t\r\n]/.test(text) ? [text, text.replace(/[\t\r\n]/g, "")] : [text];
    for (const form of forms) {
      for (const [, scheme, rest] of form.matchAll(FORGE)) add(forgeAddress(scheme!, rest!), true, false);
      if (tool === "bash") continue;
      const matches = [...form.matchAll(ADDRESS)];
      const found = matches.map((m) => m[0]);
      // `:raw` counts at the end of the whole argument only: a list omp does not split is one address to it.
      const direct = !READER.has(tool) || (found.length === 1 && form.trim() === found[0] && /:raw$/i.test(found[0]));
      for (const token of found) add(webAddress(token), direct, READER.has(tool));
      for (const m of matches) { const url = behindUserName(form, m.index, m[0]); if (url) add(url, false, READER.has(tool)); }
    }
  }
  return [...out.values()];
}
