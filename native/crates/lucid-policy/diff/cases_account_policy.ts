// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import {
  type AccountView, type DeriveArgs, LUCID_INACTIVE_CAUSE, type StoredAccount,
  deriveAccounts, identityLabel, oauthAccountId, oneActiveKeep, switchOffer, validAccountName,
} from "../../../../desktop/account_policy.ts";

type Case = { input: unknown; output: unknown };

/** JSON-safe copy: undefined fields become null, key order kept. */
const js = (v: unknown): unknown => JSON.parse(JSON.stringify(v, (_k, x) => (x === undefined ? null : x)));

const P = LUCID_INACTIVE_CAUSE;
const W: StoredAccount = { id: "key:w", name: "Work key", kind: "key", key: "sk-work-1234", createdAt: 1 };
const Q: StoredAccount = { id: "key:p", name: "Personal", kind: "key", key: "sk-pers-9999", createdAt: 2 };
const NOKEY: StoredAccount = { id: "key:n", name: "Empty", kind: "key", createdAt: 3 };
const SHORT: StoredAccount = { id: "key:s", name: "Short", kind: "key", key: "ab", createdAt: 4 };
const REN: StoredAccount = { id: "oauth:email:a@work.com", name: "Company sub", kind: "oauth", identityKey: "email:a@work.com", createdAt: 5 };
const RENGONE: StoredAccount = { id: "oauth:email:gone@x.com", name: "Gone", kind: "oauth", identityKey: "email:gone@x.com", createdAt: 6 };

const EMO: StoredAccount = { id: "key:e", name: "Emoji", kind: "key", key: "k\u{1F600}\u{1F600}\u{1F600}", createdAt: 7 };
const EMO2: StoredAccount = { id: "key:f", name: "Emoji2", kind: "key", key: "ab\u{1F600}", createdAt: 8 };
const deriveInputs: DeriveArgs[] = [
  { oauthRows: [], stored: [EMO, EMO2], legacyKey: "\u{1F600}\u{1F600}\u{1F600}" },
  { oauthRows: [], stored: [], legacyKey: "abc\u{1F600}" },
  { oauthRows: [], stored: [{ ...W, key: "\uFEFFabcd" }, { ...Q, key: "abcd\u0085" }], legacyKey: "\uFEFFabcd" },
  { oauthRows: [], stored: [] },
  { oauthRows: [{ identityKey: "email:a@work.com", disabledCause: P }, { identityKey: "email:a@work.com", disabledCause: null }, { identityKey: "email:b@home.com", disabledCause: P }], stored: [] },
  { oauthRows: [{ identityKey: "email:a@work.com", disabledCause: null }], stored: [REN, RENGONE] },
  { oauthRows: [], stored: [W], legacyKey: "sk-other-5555" },
  { oauthRows: [], stored: [W], legacyKey: "sk-work-1234" },
  { oauthRows: [{ identityKey: "email:a@work.com", disabledCause: null }], stored: [W, Q], legacyKey: "sk-pers-9999", activeId: "key:p" },
  { oauthRows: [{ identityKey: "email:a@work.com", disabledCause: null }], stored: [W], activeId: "key:gone" },
  { oauthRows: [{ identityKey: null, disabledCause: null }, { identityKey: "account:uuid-1", disabledCause: P }], stored: [] },
  { oauthRows: [{ identityKey: "email:b@home.com", disabledCause: P }, { identityKey: "email:a@work.com", disabledCause: P }], stored: [NOKEY, SHORT], legacyKey: "zz" },
  { oauthRows: [{ identityKey: "email:ü@例え.jp", disabledCause: "logged out by user" }], stored: [W], activeId: "oauth:email:ü@例え.jp" },
  { oauthRows: [{ identityKey: "noprefix", disabledCause: null }, { identityKey: ":leading", disabledCause: null }], stored: [Q], legacyKey: "", activeId: "" },
  { oauthRows: [{ identityKey: "email:b@home.com", disabledCause: P }], stored: [W], legacyKey: "sk-other-5555", activeId: "key:legacy" },
];

const ids: (string | null)[] = ["email:\u{1F600}", "oauth:x\u{1F600}", null, "", "email:a@work.com", "account:uuid", "noprefix", ":leading", "a:b:c", "email:ü@例え.jp", "C:\\path\\x", "unknown", "a/b:c/d"];


const switchInputs: { providerId: string; accounts: AccountView[] }[] = [
  { providerId: "anthropic", accounts: [] },
  ...deriveInputs.map((a, i) => ({ providerId: i % 2 ? "anthropic" : "openai-codex", accounts: deriveAccounts(a) })),
  { providerId: "", accounts: [{ id: "key:x", name: "X", kind: "key", active: false, removable: true }, { id: "key:y", name: "Y", kind: "key", active: false, removable: true }] },
];

const A = { identityKey: "email:a@work.com", updatedAt: 100 };
const B = { identityKey: "email:b@home.com", updatedAt: 200 };
const L = { identityKey: null, updatedAt: 50 };
const keepInputs: { active: { identityKey: string | null; updatedAt: number }[]; activeId: string | null }[] = [
  { active: [], activeId: null },
  { active: [A], activeId: null },
  { active: [A, { ...A, updatedAt: 300 }], activeId: null },
  { active: [A, B], activeId: "oauth:email:a@work.com" },
  { active: [A, B], activeId: null },
  { active: [A, B], activeId: "key:w" },
  { active: [B, A], activeId: "oauth:email:gone@x.com" },
  { active: [L, A], activeId: "oauth:unknown" },
  { active: [L, A], activeId: null },
  { active: [{ ...A, updatedAt: 200 }, B], activeId: null },
  { active: [A, B, { identityKey: "email:c@x.com", updatedAt: 150 }], activeId: "oauth:email:c@x.com" },
  { active: [{ identityKey: "", updatedAt: 1 }, L], activeId: "oauth:unknown" },
];

const names: unknown[] = ["  Work   sub ", "a<b>", "", "x".repeat(48), "x".repeat(49), "  ", "line\tone", "ünïcödé 名前", "a>b", 42, null, "path/to\\name", " ".repeat(3) + "y".repeat(48) + " ".repeat(3),
  // UTF-16 units: an astral char counts 2; U+FEFF and U+0085 are JS whitespace
  "x".repeat(47) + "\u{1F600}", "x".repeat(46) + "\u{1F600}", "\u{1F600}".repeat(24), "\u{1F600}".repeat(25), "\uFEFFname\uFEFF", "a\u0085b", "\u0085", "a\u00A0\u2003b", "\u200Bz", "a\u2028b"];

export default function cases(): Record<string, Case[]> {
  return {
    oauthAccountId: ids.map((input) => ({ input, output: oauthAccountId(input) })),
    identityLabel: ids.map((input) => ({ input, output: identityLabel(input) })),
    deriveAccounts: deriveInputs.map((input) => ({ input: js(input), output: js(deriveAccounts(input)) })),
    switchOffer: switchInputs.map((input) => ({ input: js(input), output: js(switchOffer(input.providerId, input.accounts)) })),
    oneActiveKeep: keepInputs.map((input) => ({ input, output: js(oneActiveKeep(input.active, input.activeId ?? undefined)) })),
    validAccountName: names.map((input) => ({ input, output: validAccountName(input) })),
  };
}
