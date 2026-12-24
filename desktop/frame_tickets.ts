// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/frame_tickets.ts - how a frame, an image or a download link of the old window is let in when the Rust app
// shows that window (ADR-R010): such a request cannot carry the token header, so its address carries a ticket instead.
// The window makes a random ticket for one exact address and registers it with the token in a header; the address then
// opens with that ticket and nothing else does. The window sets the address at once, so a request may arrive before
// its registration: it waits for it, for a moment.
//
// Only an engine the Rust app started takes tickets (LUCID_COMPANION=1); in any other the class is never made.

/** What a frame, an image or a download link of the window opens. */
const OPENED = new Set(["/api/preview/serve", "/api/viz/artifact/frame", "/api/kgw/asset", "/api/worlds/export"]);
const MAX_TICKETS = 256;
const TICKET = /^[0-9a-f]{32}$/;

/** An address as the browser sends it: its own URL parser escapes more than encodeURIComponent does. */
const asRequested = (address: string): string => { const u = new URL(address, "http://127.0.0.1"); return u.pathname + u.search; };

export class FrameTickets {
  /** ticket -> the address it opens. The oldest go first. */
  private readonly tickets = new Map<string, string>();
  private readonly waiting = new Map<string, Set<() => void>>();

  constructor(private readonly waitMs = 3000) {}

  /** `address`: path and query of this engine, as the window will request it, without the ticket. */
  register(ticket: unknown, address: unknown): boolean {
    if (typeof ticket !== "string" || !TICKET.test(ticket) || this.tickets.has(ticket)) return false;
    if (typeof address !== "string" || !address.startsWith("/api/") || address.length > 8192) return false;
    const requested = asRequested(address);
    if (!OPENED.has(requested.split("?")[0]!)) return false;
    this.tickets.set(ticket, requested);
    if (this.tickets.size > MAX_TICKETS) this.tickets.delete(this.tickets.keys().next().value!);
    for (const wake of this.waiting.get(ticket) ?? []) wake();
    return true;
  }

  /** Whether a request for `url` carries the ticket of exactly this address. */
  async admits(url: URL): Promise<boolean> {
    const at = /^(.*)&k=([0-9a-f]{32})$/.exec(url.pathname + url.search);
    if (!at || !OPENED.has(url.pathname)) return false; // no other request waits for a ticket
    const [, address, ticket] = at as unknown as [string, string, string];
    if (!this.tickets.has(ticket)) await this.arrival(ticket);
    return this.tickets.get(ticket) === address;
  }

  private async arrival(ticket: string): Promise<void> {
    if (this.waiting.size >= MAX_TICKETS) return;
    const come = Promise.withResolvers<void>();
    const wakes = this.waiting.get(ticket) ?? new Set();
    this.waiting.set(ticket, wakes.add(come.resolve));
    const timer = setTimeout(come.resolve, this.waitMs);
    await come.promise;
    clearTimeout(timer);
    wakes.delete(come.resolve);
    if (!wakes.size) this.waiting.delete(ticket);
  }
}
