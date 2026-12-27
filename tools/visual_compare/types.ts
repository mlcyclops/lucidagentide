// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The screen manifest (docs/parity/visual/screens/*.json) and the measurement dump both sides write.

export interface Screen {
  id: string;
  title: string;
  /** The capture entry that walks the old app to the state; absent when no fixture reaches it (`blocked` says why). */
  old?: { manifest: string; entry: string; upto?: number; extra?: unknown[] };
  blocked?: string;
  /** How the Rust shell is driven to the same state: see tests/visual_compare.rs. */
  new?: { steps?: unknown[] };
  elements: { name: string; old: { css: string; nth?: number; text?: string } | null; new: Record<string, unknown> | null }[];
}

export interface Shot {
  theme: "lucid-dark" | "lucid-light";
  width: number;
  height: number;
}

export type Rgba = number[];

export interface Measured {
  x: number;
  y: number;
  w: number;
  h: number;
  background?: Rgba | null;
  radius?: number | null;
  border?: { width: number; color: Rgba } | null;
  shadow?: boolean;
  text?: {
    sample: string;
    size: number;
    weight: number;
    family: string;
    used?: string | null;
    lineHeight?: number | null;
    color: Rgba;
    inset?: number[] | null;
  } | null;
  error?: string;
}

export interface Dump extends Shot {
  side: "old" | "new";
  screen: string;
  elements: Record<string, Measured | null>;
  problems: string[];
}
