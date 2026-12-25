// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/managed_models.ts - for a session whose models the organization or the AskSage lock decides (Rust engine,
// native_session.ts). omp asks its model registry before every request, whoever named the model: a role, an agent file,
// a call. Here the registry offers the permitted models only and gives no credential for another one, or for a
// permitted one at an address that is neither in omp's catalog nor from LUCID. Without a credential omp sends nothing.
//
//   LUCID_PERMITTED_MODELS={"models":["provider/id"],"addresses":{"provider":"https://..."}}

import { getBundledModels } from "@oh-my-pi/pi-catalog";

interface Model {
  provider: string; id: string; baseUrl?: string;
  remoteCompaction?: { endpoint?: string; v2Endpoint?: string; streamingEndpoint?: string };
}
type Method = (this: unknown, ...args: any[]) => unknown;
interface Rule { models: Set<string>; providers: Set<string>; stated: Map<string, string>; addresses: Map<string, Set<string>> }

// omp evaluates LUCID's files again for each session; the rule is that of the start.
const RULE = Symbol.for("lucid.native.permittedModels");
const held = globalThis as { [RULE]?: Rule };

const plain = (url: string): string => url.replace(/\/+$/, "");

/** Whether `url` is `stated` or an address below it that a client asks for as it is written. */
function at(stated: string, url: string): boolean {
  if (url === stated) return true;
  const asked = URL.parse(url);
  return asked !== null && asked.origin + asked.pathname === url && url.startsWith(`${stated}/`) && !url.includes("%", stated.length);
}

/** Read the rule. Null when it is none. */
export function readRule(text: string): Rule | null {
  try {
    const { models, addresses } = JSON.parse(text) as { models: string[]; addresses: Record<string, string> };
    if (!Array.isArray(models) || models.length === 0 || !models.every((m) => /^[^/]+\/./.test(m))) return null;
    const stated = new Map(Object.entries(addresses).map(([provider, url]) => [provider, plain(url)]));
    return { models: new Set(models), providers: new Set(models.map((m) => m.slice(0, m.indexOf("/")))), stated, addresses: new Map() };
  } catch { return null; }
}

const endpoints = (m: Model): string[] => [m.remoteCompaction?.endpoint, m.remoteCompaction?.v2Endpoint, m.remoteCompaction?.streamingEndpoint].filter((u) => u !== undefined);

/** The addresses omp's catalog has for this provider, and those a part of LUCID registered. */
function known(rule: Rule, provider: string): Set<string> {
  let all = rule.addresses.get(provider);
  if (!all) {
    const bundled = getBundledModels(provider as Parameters<typeof getBundledModels>[0]) as Model[];
    rule.addresses.set(provider, all = new Set(bundled.flatMap((m) => [m.baseUrl ?? "", ...endpoints(m)]).map(plain)));
  }
  return all;
}

/** Why `model` gets no request, or null. */
export function refusal(rule: Rule, model: Model): string | null {
  const name = `${model.provider}/${model.id}`;
  if (!rule.models.has(name)) return `${name} is not a model your organization or your AskSage lock permits here`;
  const stated = rule.stated.get(model.provider);
  const fits = (url: string): boolean => stated === undefined ? known(rule, model.provider).has(url) : at(stated, url);
  const other = [model.baseUrl ?? "", ...endpoints(model)].map(plain).find((url) => !fits(url));
  return other === undefined ? null : `the address ${other} of ${name} does not come from LUCID or omp's catalog`;
}

/** A part of LUCID registers a provider at `url`. */
export function registeredAt(provider: string, url: unknown): void {
  if (held[RULE] && typeof url === "string") known(held[RULE], provider).add(plain(url));
}

/** Keep `registry` (omp's ModelRegistry class) to the rule. Returns why that is not possible, or null. */
export function keepToPermitted(registry: unknown, text: string): string | null {
  if (held[RULE]) return null;
  const rule = readRule(text);
  if (!rule) return "the permitted models could not be read";
  const proto = (registry as { prototype?: Record<string, Method> } | undefined)?.prototype;
  const wrap: Record<string, (own: Method) => Method> = {
    getAvailableForProviders: (own) => function (...args) { return (own.apply(this, args) as Model[]).filter((m) => refusal(rule, m) === null); },
    getApiKey: (own) => async function (...args) { return refusal(rule, args[0] as Model) === null ? own.apply(this, args) : undefined; },
    getApiKeyWithCredentialForProvider: (own) => async function (...args) { return rule.providers.has(args[0]) ? own.apply(this, args) : undefined; },
    resolver: (own) => function (...args) {
      const target = args[0] as Model | string;
      const why = typeof target !== "string" ? refusal(rule, target) : rule.providers.has(target) ? null : `${target} has no permitted model`;
      return why === null ? own.apply(this, args) : async () => { throw new Error(`LUCID sent nothing: ${why}.`); };
    },
  };
  if (!proto || Object.keys(wrap).some((name) => typeof proto[name] !== "function")) return "the model list of omp is not as LUCID knows it";
  for (const [name, around] of Object.entries(wrap)) proto[name] = around(proto[name]!);
  held[RULE] = rule;
  return null;
}
