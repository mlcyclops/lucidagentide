// Differential cases for net_addrs: imports the original TS and records inputs plus outputs.
// `localBindAddresses` reads the OS; its pure tail (the 127.0.0.1 fallback) is recorded by running the real
// function body with its `node:os` import swapped for a stub returning each raw interface map (Bun's
// mock.module does not intercept builtins outside `bun test`, and the host's real addresses must never leak
// into the fixture).
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

type Raw = { address: string; family: string | number; internal: boolean };
type Ifaces = Record<string, Raw[] | undefined>;

const v4 = (address: string, internal = false): Raw => ({ address, family: "IPv4", internal });
const v6 = (address: string, internal = false): Raw => ({ address, family: "IPv6", internal });

const inputs: Ifaces[] = [
  {},
  { lo: [v4("127.0.0.1", true)] },
  {
    lo: [v4("127.0.0.1", true)],
    eth0: [v4("192.168.1.42")],
    wlan0: [v4("10.0.0.5")],
    tailscale0: [v4("100.101.102.103")],
    pub: [v4("203.0.113.7")],
  },
  { wg0: [v4("10.8.0.2")] },
  {
    a: [{ address: "192.168.0.9", family: 4, internal: false }],
    b: [v4("192.168.0.9")],
    c: undefined,
    d: [v4("")],
  },
  { lo6: [v6("::1", true)], ll: [v6("fe80::1")] },
  // ordering: IPv4 before IPv6 inside a kind, then localeCompare (ICU: punctuation before digits, case folded)
  { e: [v6("fe80::b"), v6("FE80::A"), v6("fe80:0::2"), v6("fe80::1"), v6("fe80::a"), v4("10.0.0.50"), v4("10.0.0.5"), v4("10.1.0.1"), v4("10.10.0.1")] },
  { p: [v6("2001:db8::1"), v6("2001:db8:0:1::1"), v6("2001:DB8::2"), v4("8.8.8.8"), v4("1.1.1.1"), v4("203.0.113.70"), v4("203.0.113.7")] },
  // CGNAT range edges and RFC 1918 172.16/12 edges
  { x: [v4("100.63.255.255"), v4("100.64.0.1"), v4("100.127.0.1"), v4("100.128.0.1"), v4("172.15.0.1"), v4("172.16.0.1"), v4("172.31.255.1"), v4("172.32.0.1")] },
  // tunnel names: public address on a tunnel is VPN; Tailscale label only for /tail/i
  {
    utun3: [v4("8.8.4.4")],
    ZeroTier1: [v4("192.168.50.1")],
    ppp0: [v6("fe80::9")],
    Tailnet: [v4("100.70.0.1")],
    nordlynx: [v4("10.5.0.2")],
    proton0: [v4("203.0.113.9")],
    eth1: [v4("198.51.100.1")],
  },
  // internal flag wins even off 127.x; trimmed addresses; family spellings
  {
    weird: [
      { address: "  10.9.9.9  ", family: "IPv4", internal: true },
      { address: "127.1.2.3", family: 4, internal: false },
      { address: "::ffff:127.0.0.1", family: "ipv6", internal: false },
      { address: "fd00::1", family: 6, internal: false },
      { address: "192.168.7.7", family: "inet6", internal: false },
      { address: "192.168.7.8", family: "IP6", internal: false },
      { address: "192.168.7.9", family: "", internal: false },
      { address: "10.9.9.9", family: "IPv4", internal: false },
    ],
  },
  // Object.entries order: integer-like keys come first, ascending
  { zeta: [v4("10.0.0.1")], "10": [v4("10.0.0.1"), v4("10.0.0.2")], "2": [v4("10.0.0.2")], alpha: [v4("10.0.0.3")] },
  { "ключ": [v4("10.0.0.7")], "wg-юникод": [v4("8.8.8.8")], "tail/scale\\0": [v4("9.9.9.9")] },
  { lo: [v4("127.0.0.2", true)], eth0: [v4("192.168.1.2")] },
  { eth0: [v4("192.168.1.2")], lo: [v4("127.0.0.1", true)] },
];

const rawJson = (list: Raw[]) => list.map((r) => ({ address: r.address, family: String(r.family), internal: r.internal }));

export async function cases(): Promise<unknown[]> {
  const src = readFileSync(new URL("../../../../desktop/collab/net_addrs.ts", import.meta.url), "utf8");
  const importLine = 'import { networkInterfaces } from "node:os";';
  if (!src.includes(importLine)) throw new Error("net_addrs.ts import of node:os changed");
  const dir = mkdtempSync(join(tmpdir(), "net_addrs-diff-"));
  const file = join(dir, "net_addrs.ts");
  writeFileSync(file, src.replace(importLine, "const networkInterfaces = () => (globalThis as { __ifaces?: unknown }).__ifaces;"));
  // dynamic import: the patched copy only exists at run time
  const { classifyBindAddresses, localBindAddresses } = await import(file);
  const g = globalThis as { __ifaces?: unknown };
  const out: unknown[] = [];
  for (const ifaces of inputs) {
    // the Rust input is the Object.entries order; undefined lists become empty (`list ?? []`)
    const input = Object.entries(ifaces).map(([name, list]) => [name, rawJson(list ?? [])]);
    out.push({ fn: "classifyBindAddresses", input, output: classifyBindAddresses(ifaces) });
  }
  for (const ifaces of inputs) {
    g.__ifaces = ifaces;
    out.push({ fn: "withLoopbackFallback", input: classifyBindAddresses(ifaces), output: localBindAddresses() });
  }
  delete g.__ifaces;
  rmSync(dir, { recursive: true, force: true });
  return out;
}
