// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for netdiag's pure helpers: imports the original TS and records inputs plus outputs.
// The watcher itself (OS tools, timer) is not replayed.
import { diffSockets, isLoopback, parseLsofLine, parseNetstatLine, parseTasklistCsv, portOf, relevant, socketKey, type NetSocket } from "../../../../desktop/netdiag.ts";

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [];
  const addrs = ["", ":", "127.0.0.1:1455", "[::1]:1455", "0.0.0.0:5173", "*:*", "[::]:80", "[FE80::1]:9", "x:12abc", "x: 7", "x:\u00a0+8", "x:-5", "x:0x10", "host", "10.127.0.0.1:1", "::ffff:127.0.0.1:5", "127x:1"];
  for (const a of addrs) out.push({ fn: "addr", input: a, output: { port: portOf(a), loopback: isLoopback(a) } });
  const netstat = [
    "", "   ", "Active Connections", "  Proto  Local Address          Foreign Address        State           PID",
    "  TCP    127.0.0.1:1455         0.0.0.0:0              LISTENING       1234", "  TCP    10.0.0.2:5000   93.1.1.1:443   ESTABLISHED   7", "  UDP    127.0.0.1:1900         *:*                                   4567",
    "  UDP    0.0.0.0:53  *:*", "TCP", "TCP a", "tcp 1.1.1.1:1 2.2.2.2:2 X 3", "\tTCP\u00a0[::1]:8\t[::]:0\tLISTENING\t0",
  ];
  for (const line of netstat) out.push({ fn: "netstat", input: line, output: parseNetstatLine(line) });
  const lsof = [
    "", "COMMAND   PID USER   FD   TYPE DEVICE SIZE/OFF NODE NAME", "omp     1234 operator   7u  IPv4 0x1  0t0  TCP 127.0.0.1:1455 (LISTEN)",
    "firefox 9999 operator  30u  IPv4 0x2  0t0  TCP 127.0.0.1:53998->127.0.0.1:1455 (ESTABLISHED)", "a 1 u 2u IPv6 0x3 0t0 TCP [::1]:3->[::1]:4 (CLOSE_WAIT)", "a 1 u 2u IPv4 0x3 0t0 TCP *:22",
    "a 1 u 2u IPv4 0x3 0t0 TCP *:22 (listen)", "a 1 u 2u IPv4 0x3 0t0 TCP *:22 () (A1) (LISTEN) (B)", "(x) 1 u 2u IPv4 0x3 0t0 TCP a->b->c:9 ((LISTEN)", "a 1 u 2u IPv4 0x3 0t0 TCP",
    "a 1 u 2u IPv4 0x3 0t0 TCP 1.2.3.4:5->6.7.8.9:10 (SYN_SENT) extra",
  ];
  for (const line of lsof) out.push({ fn: "lsof", input: line, output: parseLsofLine(line) });
  const csv = ["", '"omp.exe","1234","Console"\r\n"chrome.exe","42"', '"a","1"\n"b","1"', '"only"', '"name",""', 'junk "a" x "2" y "3', '"a""3"', '"odd","4","x', "\"\",\"5\""];
  for (const text of csv) out.push({ fn: "tasklist", input: text, output: [...parseTasklistCsv(text)].sort() });
  const sockets: NetSocket[] = [...netstat.map((l) => parseNetstatLine(l)), ...lsof.map(parseLsofLine)].filter((s): s is NetSocket => !!s);
  for (const s of sockets) out.push({ fn: "socket", input: s, output: { key: socketKey(s), relevant: relevant(s) } });
  const snap = (list: NetSocket[]) => new Map(list.map((s) => [socketKey(s), s]));
  for (const [a, b, ports] of [[0, sockets.length, [1455]], [3, 9, []], [5, 5, [22]], [sockets.length, 0, [3]]] as [number, number, number[]][]) {
    // prev = the first `a` sockets, cur = every other one of the first `b`, plus one repeated key.
    const prev = sockets.slice(0, a);
    const cur = [...sockets.slice(0, b).filter((_, i) => i % 2 === 0), ...sockets.slice(0, Math.min(b, 1))];
    out.push({ fn: "diff", input: { prev, cur, ports }, output: diffSockets(snap(prev), snap(cur), 1000, ports) });
  }
  return out;
}
