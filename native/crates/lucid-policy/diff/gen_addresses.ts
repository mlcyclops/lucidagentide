// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Writes tests/fixtures/addresses.json: 10,000 generated addresses (seeded) judged by the TypeScript rules
// (addressVerdict, egressDecide over several addresses, embeddedIpv4, blockedAddress). Run with the desktop/ modules of
// the commit named in PORTING.md: bun native/crates/lucid-policy/diff/gen_addresses.ts

import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { addressVerdict, egressDecide, type AddressVerdict } from "../../../../desktop/egress_policy.ts";
import { blockedAddress } from "../../../../desktop/kgw_url_fetch.ts";
import { embeddedIpv4, normalizeHost } from "../../../../desktop/network_whitelist.ts";

let seed = 20261223n;
const next = (bound: number): number => {
  seed = (seed * 6364136223846793005n + 1442695040888963407n) & 0xffffffffffffffffn;
  return Number((seed >> 33n) % BigInt(bound));
};
const pick = <T>(list: readonly T[]): T => list[next(list.length)]!;

const hex = (n: number): string => n.toString(16);
const octet = (): number => next(256);

function v4(): number[] {
  const special: (() => number[])[] = [
    () => [0, next(2) ? 0 : octet(), 0, next(2)],
    () => [10, octet(), octet(), octet()],
    () => [100, 62 + next(68), octet(), octet()],
    () => [127, next(2) * octet(), 0, next(3)],
    () => [169, 253 + next(3), next(2) ? 169 : 170, next(2) ? 254 : 2],
    () => [172, 14 + next(20), octet(), octet()],
    () => [192, 0, next(4), octet()],
    () => [192, 167 + next(3), next(2), octet()],
    () => [198, 17 + next(4), next(2) ? 100 : octet(), octet()],
    () => [203, 0, 112 + next(3), octet()],
    () => [222 + next(34), octet(), octet(), octet()],
    () => pick([[169, 254, 169, 254], [169, 254, 170, 2], [169, 254, 170, 23], [100, 100, 100, 200], [169, 254, 42, 42], [192, 168, 1, 1], [10, 1, 2, 3], [127, 0, 0, 1]]),
  ];
  return next(3) === 0 ? [octet(), octet(), octet(), octet()] : pick(special)();
}

/** An IPv6 form that carries the IPv4 address. After four groups and `::` the tail is always written in hex: Bun's URL
 *  parser refuses a dotted one there, and no resolver writes it (PORTING.md). */
function carried(a: number[]): string {
  const dotted = a.join(".");
  const hi = hex((a[0]! << 8) | a[1]!);
  const lo = hex((a[2]! << 8) | a[3]!);
  const tail = next(2) ? dotted : `${hi}:${lo}`;
  return pick([
    `::ffff:${tail}`, `::ffff:0:${tail}`, `64:ff9b::${tail}`, `64:ff9b:1::${tail}`, `64:ff9b:1:${hex(next(65536))}::${hi}:${lo}`,
    `2002:${hi}:${lo}::${hex(next(3))}`, `::${tail}`, `64:ff9b:2::${tail}`, `::fffe:${tail}`,
  ]);
}

function v6(): string {
  const special = [
    "::", "::1", "::2", "fd00:ec2::254", "fd00:ec2::23", "fd20:ce::254", "fd00:c1::a9fe:a9fe", "fd00:42::42", "fe80::1", "fec0::1", "ff02::1",
    "2001:db8::1", "2001::1", "100::1", "2606:4700::1111", "fc00::1",
  ];
  if (next(3) === 0) return pick(special);
  const head = pick(["2001", "2606", "fc00", "fd12", "fe80", "febf", "fec1", "ff0e", "2002", "64", "100", "0", "3fff", hex(next(65536))]);
  const groups = [head, ...Array.from({ length: 7 }, () => (next(2) ? "0" : hex(next(65536))))];
  const text = groups.join(":");
  return next(2) ? text : new URL(`http://[${text}]/`).hostname.slice(1, -1);
}

const GARBAGE = [
  "", "1.2.3", "1.2.3.4.5", "256.1.1.1", "010.1.1.1", "8.8.8.8\n", " 8.8.8.8", "example.com", "[::1]", "1.2.3.4:80", "::ffff:1.2.3", "::g",
  "1::2::3", "12345::", "0x7f.1", "2130706433", "fe80::1%", "%eth0", "::1%eth0", "10.0.0.1%2",
];

function address(): string {
  const kind = next(20);
  if (kind === 0) return pick(GARBAGE);
  let a: string;
  if (kind < 8) a = v4().join(".");
  else if (kind < 14) a = carried(v4());
  else a = v6();
  if (a.includes(":")) {
    if (next(8) === 0) a = a.toUpperCase();
    if (next(10) === 0) a = a.replace(/(^|:)([0-9a-fA-F]{1,3})(?=:|$)/, (_, p, g) => `${p}${g.padStart(4, "0")}`);
    if (next(12) === 0) a = `${a}%${pick(["eth0", "2", "en0"])}`;
  }
  return a;
}

const wl = (entries: unknown[], allowAll = false) => ({ version: 1, posture: { allowAll, allowWebSearch: true }, entries });
const domain = (pattern: string, extra = {}) => ({ id: pattern, kind: "domain", pattern, zone: "internal", scope: "always", ...extra });
const ip = (pattern: string) => ({ id: pattern, kind: "ip", pattern, zone: "internal", scope: "always" });
const SETUPS: { whitelist: unknown; egress: Record<string, unknown>; managed?: Record<string, unknown> }[] = [
  { whitelist: null, egress: {} },
  { whitelist: wl([domain("git.corp.example"), domain("example.com")]), egress: {} },
  { whitelist: wl([ip("10.0.0.0/8"), ip("127.0.0.1"), ip("fd00:ec2::254"), domain("169.254.169.254"), domain("[2002:a01:203::1]")]), egress: { allowHosts: ["192.168.1.1", "100.64.0.0/10", "fd12::5", "::1"] } },
  { whitelist: null, egress: { alwaysAskHosts: ["10.0.0.0/8", "169.254.169.254", "192.0.2.7", "172.16.0.0/12", "[2001:db8::1]"] } },
  { whitelist: null, egress: {}, managed: { deniedHosts: ["10.0.0.0/8", "[fd00::1]", "192.168.0.0/16"], allowedHosts: ["git.corp.example", "*.example.com", "127.0.0.0/8"] } },
  { whitelist: null, egress: { unreadable: true } },
  { whitelist: wl([]), egress: { dangerMode: true } },
  { whitelist: wl([domain("git.corp.example", { localAddress: true }), domain("nas.local", { noLookup: true })]), egress: {} },
  { whitelist: wl([domain("git.corp.example", { loopbackAddress: true }), domain("example.com", { localAddress: true, loopbackAddress: true })]), egress: {} },
  { whitelist: wl([]), egress: {}, managed: { allowedHosts: ["git.corp.example"] } },
  { whitelist: null, egress: {}, managed: { deniedHosts: ["exa mple.org"] } },
  { whitelist: wl([], true), egress: {}, managed: { disableDangerMode: true } },
];
const HOSTS = ["git.corp.example", "example.com", "nas.local", "build01", "printer.lan"];

/** "" for fine, else rank, what is remembered, and the sentence without the name in front. */
const code = (v: AddressVerdict, host: string): string =>
  v.ok ? "" : `${v.rank} ${v.remember ?? "-"} ${(v.refused ?? v.question ?? "").replace(`${host} `, "")}`;

const input = (s: number) => ({ whitelist: SETUPS[s]!.whitelist as never, egress: SETUPS[s]!.egress as never, managed: SETUPS[s]!.managed as never });

const addresses = Array.from({ length: 10_000 }, () => address());
const rows = addresses.map((a, i) => {
  const host = pick(HOSTS);
  const setup = next(SETUPS.length);
  const bare = a.split("%")[0]!;
  const normal = normalizeHost(bare.includes(":") && !bare.startsWith("[") ? `[${bare}]` : bare);
  return [a, setup, host, code(addressVerdict(host, a, input(setup)), host), blockedAddress(a) ?? "", (normal && embeddedIpv4(normal)) ?? ""];
});

/** Names with several addresses: the verdict and the sentence of the whole decision. */
const lists = Array.from({ length: 2_000 }, () => {
  const host = pick(HOSTS);
  const setup = next(SETUPS.length);
  const some = Array.from({ length: 2 + next(3) }, () => pick(addresses));
  const d = egressDecide({ url: `https://${host}/`, addresses: some, ...input(setup), egress: SETUPS[setup]!.egress as never });
  return [some, setup, host, `${d.verdict} ${d.via} ${d.remember ?? "-"} ${d.refused ?? d.question ?? ""}`];
});

const here = dirname(fileURLToPath(import.meta.url));
const text = JSON.stringify({ setups: SETUPS, rows, lists })
  .replace(/[\u007f-\uffff]/g, (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`)
  .replace(/\],\[/g, "],\n[");
writeFileSync(join(here, "..", "tests", "fixtures", "addresses.json"), text + "\n");
const count = (pred: (r: (typeof rows)[number]) => boolean) => rows.filter(pred).length;
console.log(`rows ${rows.length}: fine ${count((r) => r[3] === "")}, ${[1, 2, 3, 4].map((n) => `rank${n} ${count((r) => String(r[3]).startsWith(`${n} `))}`).join(", ")}, carried ${count((r) => r[5] !== "")}; lists ${lists.length}: allow ${lists.filter((l) => String(l[3]).startsWith("allow")).length}; distinct ${new Set(addresses).size}`);
