// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/update_progress.ts - P-UPDATE.1 (ADR-0741): the update card's bar and time estimate. Pure, clock injected.
//
// Each phase weighs its work units (the download's bytes from electron-updater's `download-progress` total, which is
// already the differential size). The bar is max(previous, computed): a rate collapse, a phase that starts over, a
// total that grows or an earlier phase reporting late never moves it back. The estimate is remaining units over an
// EWMA of one-second rate samples, hidden until 5 s and 3 samples; while the CPU is busy it uses the slower of the
// latest sample and the EWMA, so it does not promise and then slip.

export type UpdatePhase = "download" | "verify" | "ready";

export interface ProgressView { phase: UpdatePhase; fraction: number; etaMs: number | null; eta: string | null }

const ORDER: readonly UpdatePhase[] = ["download", "verify", "ready"];
const SAMPLE_MS = 1000;
const GATE_MS = 5000;
const GATE_SAMPLES = 3;
const ALPHA = 0.3;
/** At or above this share of CPU time busy, the estimate takes the slower rate. */
const BUSY = 0.75;

export class UpdateProgress {
  private readonly weights: Record<UpdatePhase, number>;
  private fraction = 0;
  private last: { t: number; units: number } | null = null;
  private samples = 0;
  private latest = 0; // units per ms, the newest sample
  private ewma = 0;

  constructor(weights: Record<UpdatePhase, number>, private readonly startMs: number) {
    this.weights = { ...weights };
  }

  report(phase: UpdatePhase, done: number, total: number, nowMs: number, cpuBusy = 0): ProgressView {
    if (total > 0) this.weights[phase] = total;
    const sum = ORDER.reduce((n, p) => n + this.weights[p], 0);
    let computed = 1;
    if (phase !== "ready" && sum > 0) {
      const before = ORDER.slice(0, ORDER.indexOf(phase)).reduce((n, p) => n + this.weights[p], 0);
      computed = (before + Math.min(Math.max(done, 0), this.weights[phase])) / sum;
    }
    this.fraction = Math.min(1, Math.max(this.fraction, computed));

    // Rate samples count the bar's own units, so a restart reads as no progress, never as negative progress.
    const units = this.fraction * sum;
    if (!this.last) this.last = { t: nowMs, units };
    else if (nowMs - this.last.t >= SAMPLE_MS) {
      const rate = Math.max(0, units - this.last.units) / (nowMs - this.last.t);
      this.ewma = this.samples ? ALPHA * rate + (1 - ALPHA) * this.ewma : rate;
      this.latest = rate;
      this.samples++;
      this.last = { t: nowMs, units };
    }

    let etaMs: number | null = null;
    if (this.fraction < 1 && nowMs - this.startMs >= GATE_MS && this.samples >= GATE_SAMPLES) {
      const rate = cpuBusy >= BUSY ? Math.min(this.latest, this.ewma) : this.ewma;
      if (rate > 0) etaMs = ((1 - this.fraction) * sum) / rate;
    }
    return { phase, fraction: this.fraction, etaMs, eta: etaMs === null ? null : etaText(etaMs) };
  }
}

/** A time estimate in words: "under a minute", else "about N min". */
export function etaText(ms: number): string {
  return ms < 60_000 ? "under a minute" : `about ${Math.round(ms / 60_000)} min`;
}

interface CpuTimes { times: { user: number; nice: number; sys: number; idle: number; irq: number } }

/** Share of CPU time busy between two `os.cpus()` readings (`os.loadavg()` is always 0 on Windows), averaged over
 *  the CPUs, 0..1. A CPU with no elapsed time reads 0. */
export function cpuBusy(prev: readonly CpuTimes[], next: readonly CpuTimes[]): number {
  if (!next.length) return 0;
  let sum = 0;
  next.forEach((c, i) => {
    const p = prev[i]?.times;
    if (!p) return;
    const t = c.times;
    const total = t.user + t.nice + t.sys + t.idle + t.irq - (p.user + p.nice + p.sys + p.idle + p.irq);
    if (total > 0) sum += 1 - (t.idle - p.idle) / total;
  });
  return Math.min(1, Math.max(0, sum / next.length));
}
