// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential fixture generator for native/crates/lucid-vault: runs the TypeScript originals in desktop/ on a fixed
// case list and writes inputs + outputs to tests/fixtures/differential.json. tests/differential.rs replays
// the same inputs through the Rust port and compares. Run from the repo root: bun native/crates/lucid-vault/diff/gen.ts
// Deterministic: no clock, no network, no randomness (fetch and the clock are stubbed). The auth_vault cases write
// throwaway SQLite files under the temp folder.

import { writeFileSync } from "node:fs";
import { DEVICE_LOGIN_ALIASES, DeviceCodeScanner, deviceUrlAllowed, extractDeviceCode, isShowCodeLogin, stripAnsi, vaultProviderFor } from "../../../../desktop/device_code.ts";
import { extractOauthFailure, oauthFailureHint } from "../../../../desktop/oauth_failure.ts";
import { backfillCanonicalFromInstance, extractOsCryptKey, seedInstanceFromCanonical } from "../../../../desktop/oscrypt_seed.ts";
import { isSecretStoredView } from "../../../../desktop/secret_intake_view.ts";
import { lockedVaultHint } from "../../../../desktop/vault_hint.ts";
import { parseTokenRecord, renewRecord, viewOf } from "../../../../desktop/market_token.ts";
import { SECRET_MANAGER_LABELS } from "../../../../desktop/secret_intake_view.ts";
import credVaultCases from "./cases_cred_vault.ts";
import meetingsHubCases from "./cases_meetings_hub.ts";
import credEnvCases from "./cases_cred_env.ts";
import authVaultCases from "./cases_auth_vault.ts";
import marketAuthStoreCases from "./cases_market_auth_store.ts";
import oauthReloginCases from "./cases_oauth_relogin.ts";
import envFileCases from "./cases_env_file.ts";
import envNamePolicyCases from "./cases_env_name_policy.ts";
import fipsCryptoCases from "./cases_fips_crypto.ts";
import vaultStoreCases from "./cases_vault_store.ts";

type Case = { name: string; input: unknown; expected: unknown };
const out: Record<string, Case[]> = {};
export type Add = typeof add;
function add<I>(fn: string, name: string, input: I, run: (i: I) => unknown | Promise<unknown>) {
  const c: Case = { name, input, expected: undefined as unknown };
  (out[fn] ??= []).push(c);
  pending.push(async () => { c.expected = await run(input); });
}
const pending: Array<() => Promise<void>> = [];
const E = "\u001b";

// ---- device_code ----
const OMP = "Initiating device authorization\u2026\n\nOpen this URL in your browser:\nhttps://auth.openai.com/codex/device\nEnter code: LT9B-4W72V\n\nWaiting (code: LT9B-4W72V)\u2026\n";
const stripCases: Record<string, string> = {
  empty: "", plain: "hello", sgr: `${E}[1;32mgreen${E}[0m`, csi_private: `${E}[?25lhidden${E}[?25h`, csi_intermediate: `${E}[2 qx`,
  osc_bel: `${E}]0;title\u0007after`, osc_st: `${E}]8;;http://x${E}\\link${E}]8;;${E}\\`, lone_two_byte: `${E}Mup${E}=k`, unterminated_osc: `${E}]0;title no end`,
  unicode: `\u00e9${E}[31m\u4e2d\u6587${E}[0m \ud83d\ude00`, crlf: `a\r\n${E}[2Kb\r\n`, esc_at_end: `abc${E}`, nested: `${E}[${E}[31mx`, c1_not_esc: "\u009b31mx",
};
for (const [k, v] of Object.entries(stripCases)) add("strip_ansi", k, v, stripAnsi);

const extractCases: Array<[string, string]> = [
  ["omp", OMP], ["lowercase", OMP.replace("LT9B-4W72V\n", "lt9b-4w72v\n")], ["gem_490", "Codex home: /tmp/gem-codex-login-abc123\nSession: CODEX-LOGIN\nEnter this one-time code: ABCD-EFGH\n"],
  ["path_only", "Codex home: /tmp/CODEX-LOGIN\nstill starting\n"], ["own_line", "Enter code:\n  WXYZ-1234\n"], ["two_lines_down", "Enter code:\n\nWXYZ-1234\n"],
  ["words_before", "Enter code: your code is WXYZ-1234\n"], ["words_after", "Enter code: WXYZ-1234 (expires soon)\n"], ["ansi", `${E}[1;32mEnter code:${E}[0m ${E}[36mLT9B-4W72V${E}[0m\n`],
  ["osc", `${E}]0;title\u0007Enter code: AAAA-BBBB\n`], ["cut", "Enter code: LT9B-4W72"], ["complete", "Enter code: LT9B-4W72V\n"], ["crlf", "Enter code: LT9B-4W72V\r\nnext"],
  ["crlf_own_line", "Enter code:\r\n  LT9B-4W72V\r\n"], ["no_colon", "Enter code LT9B-4W72V\n"], ["upper_instruction", "ENTER CODE: ab12-cd34\n"], ["short_code", "Enter code: ABC-1234\n"],
  ["long_code", "Enter code: ABCDEFGHI-1234\n"], ["min_max", "Enter code: ABCD-12345678\n"], ["two_hyphens", "Enter code: AB-CD-EFGH\n"], ["empty", ""], ["only_instruction", "Enter code:"],
  ["first_instruction_wins", "Enter code: nope\nEnter code: AAAA-BBBB\n"], ["tab_sep", "Enter code:\t\tAAAA-BBBB\t\n"], ["nbsp", "Enter code:\u00a0AAAA-BBBB\n"], ["nel", "Enter code:\u0085AAAA-BBBB\n"],
  ["bom", "Enter code:\ufeffAAAA-BBBB\n"], ["ideographic_space", "Enter code:\u3000AAAA-BBBB\u3000\n"], ["word_boundary_accent", "\u00e9Enter code: AAAA-BBBB\n"], ["word_boundary_ascii", "xEnter code: AAAA-BBBB\n"],
  ["long_s", "Enter code: ABC\u017f-1234\n"], ["kelvin", "Enter code: ABCD-123\u212a\n"], ["kelvin_instruction", "Enter code: AAAA-BBBB\n"], ["unicode_noise", "\u4e2d\u6587 \ud83d\ude00\nEnter code: AAAA-BBBB\n"],
  ["lf_ls", "Enter code: AAAA-BBBB\u2028"], ["this_one_time", "Enter this one-time code:\n  ZZZZ-0000\n"], ["this_one_time_tab", "Enter this one-time code\u00a0: ZZZZ-0000\n"],
];
for (const [k, v] of extractCases) for (const fin of [false, true]) add("extract_device_code", `${k}/final=${fin}`, { text: v, final: fin }, (i) => extractDeviceCode(i.text, i.final));

type Seq = { keep: number | null; chunks: string[]; final: boolean };
const seqCases: Array<[string, Seq]> = [
  ["real_split", { keep: null, final: false, chunks: ["Open this URL in your browser:\nhttps://auth.open", "ai.com/codex/device\nEnter co", "de: LT9B-", "4W72V\n\nWaiting", "more output, Enter code: ZZZZ-9999\n"] }],
  ["bounded_tail", { keep: 256, final: false, chunks: [...Array.from({ length: 50 }, () => "x".repeat(100) + "\n"), "Enter code: QQQQ-RRRR\n"] }],
  ["byte_at_a_time", { keep: null, final: false, chunks: [..."Enter code: ABCD-EFGH\nrest"] }],
  ["final_lifts_guard", { keep: null, final: true, chunks: ["Enter code: ", "ABCD-EFGH"] }],
  ["no_final_never", { keep: null, final: false, chunks: ["Enter code: ", "ABCD-EFGH"] }],
  ["empty_chunks", { keep: null, final: false, chunks: ["", "", "Enter code: AAAA-BBBB\n", ""] }],
  ["keep_too_small", { keep: 8, final: false, chunks: ["Enter code: AAAA-BBBB\n"] }],
  ["keep_exact", { keep: "Enter code: AAAA-BBBB\n".length, final: false, chunks: ["Enter code: AAAA-BBBB\n"] }],
  ["keep_one_short", { keep: "Enter code: AAAA-BBBB\n".length - 1, final: false, chunks: ["Enter code: AAAA-BBBB\n"] }],
  ["keep_1", { keep: 1, final: false, chunks: ["Enter code: AAAA-BBBB\n"] }],
  ["ansi_split", { keep: null, final: false, chunks: [`${E}[1;3`, "2mEnter code:", `${E}[0m AAAA-`, `BBBB${E}[0m\n`] }],
  ["crlf_split", { keep: null, final: false, chunks: ["Enter code:\r", "\n AAAA-BBBB\r", "\nx"] }],
  ["unicode_bmp_tail", { keep: 40, final: false, chunks: ["\u4e2d\u6587".repeat(30), "Enter code: AAAA-BBBB\n"] }],
  ["first_wins", { keep: null, final: false, chunks: ["Enter code: AAAA-BBBB\n", "Enter code: CCCC-DDDD\n"] }],
  ["path_then_code", { keep: null, final: false, chunks: ["Session: CODEX-LOGIN\n", "Enter code: EEEE-FFFF\n"] }],
];
for (const [k, s] of seqCases) add("device_code_scanner", k, s, (i) => {
  const sc = i.keep === null ? new DeviceCodeScanner() : new DeviceCodeScanner(i.keep);
  const pushes = i.chunks.map((c, n) => sc.push(c, i.final && n === i.chunks.length - 1));
  return { pushes, code: sc.code };
});

const ids = ["openai-codex-device", "openai-codex", "xai-oauth", "", "OPENAI-CODEX-DEVICE", "constructor", "__proto__", "toString", "hasOwnProperty", " openai-codex-device", "antigravity-cli", "\u00e9", "gemini-cli", "openai-codex-device\n", "openai-codex-device-2"];
for (const id of ids) add("vault_provider_for", JSON.stringify(id), id, vaultProviderFor);
// TS `isShowCodeLogin` uses `in`, so inherited names ("constructor", "__proto__") read true: a TS quirk the port deliberately
// does not copy (PORTING.md). Those ids are left out of this function's cases; device_login_alias covers them with hasOwn.
for (const id of ids.filter((x) => !(x in Object.prototype))) add("is_show_code_login", JSON.stringify(id), id, isShowCodeLogin);
// `in` on a plain object sees inherited keys ("constructor", "toString"): the Rust port must not.
for (const id of ids) add("device_login_alias", JSON.stringify(id), id, (i) => (Object.hasOwn(DEVICE_LOGIN_ALIASES, i) ? { storesAs: DEVICE_LOGIN_ALIASES[i]!.storesAs, hosts: DEVICE_LOGIN_ALIASES[i]!.hosts } : null));

const urls = [
  "https://auth.openai.com/codex/device", "http://auth.openai.com/codex/device", "https://auth.openai.com.evil.example/codex/device", "https://evil.example/?auth.openai.com", "not a url", "",
  "https://AUTH.OPENAI.COM/x", "HTTPS://auth.openai.com/x", "https://user:pw@auth.openai.com/x", "https://evil.example@auth.openai.com/x", "https://auth.openai.com@evil.example/x",
  "https://auth.openai.com:443/x", "https://auth.openai.com:8443/x", "https://auth.openai.com./x", "  https://auth.openai.com/x", "https://auth.openai.com", "https://auth.openai.com?x=1", "https://auth.openai.com#frag",
  "https://sub.auth.openai.com/x", "ftp://auth.openai.com/x", "//auth.openai.com/x", "https:auth.openai.com/x", "https:\\\\auth.openai.com\\x", "https://auth.openai.com\\@evil.example/x", "https://evil.example\\@auth.openai.com/x",
  "https://auth.openai.com%2eevil.example/x", "https://auth%2eopenai.com/x", "https://auth.openai.com\t/x", "https://auth.\nopenai.com/x", "javascript:https://auth.openai.com/", "https://\u00e9.openai.com/", "https://auth.openai.com:99999/x",
];
for (const u of urls) for (const id of ["openai-codex-device", "xai-oauth"]) add("device_url_allowed", `${id} ${JSON.stringify(u)}`, { id, url: u }, (i) => deviceUrlAllowed(i.id, i.url));

// ---- oauth_failure ----
const GEMINI = "This account requires setting the GOOGLE_CLOUD_PROJECT or GOOGLE_CLOUD_PROJECT_ID environment variable.\nSee https://goo.gle/gemini-cli-auth-docs#workspace-gca";
const hintCases = ["", GEMINI, "Token exchange failed: 403 Forbidden", "cloud project", "CLOUD PROJECT", "google_cloud_project", "a Cloud  project", "Cloud\nproject", "needs a Cloud project id", "GOOGLE_CLOUD_PROJECT_ID", "\u00e9 Cloud project \u4e2d", "cloudproject"];
for (const m of hintCases) add("oauth_failure_hint", JSON.stringify(m), m, oauthFailureHint);
type Ex = { out: string; err: string; cap?: number };
const exCases: Array<[string, Ex]> = [
  ["gemini", { out: "Open this URL in your browser:\nhttps://accounts.google.com/o/oauth2/v2/auth?x=1\nExchanging authorization code for tokens...\nChecking for existing Cloud Code Assist project...", err: `Error: ${GEMINI}` }],
  ["stderr_wins_last_line", { out: "Token exchange failed: earlier", err: "loadCodeAssist failed: 429 rate limited\nonboardUser failed: 403 Forbidden: no license" }],
  ["bun_error_object", { out: "", err: ["659 | \t</body>", "OAuthError: Antigravity CLI sign-in failed; try signing in again", '       kind: "validation",', '   provider: "antigravity-cli",', "     status: undefined,", "", "      at Xwi (cli.js:664:673)"].join("\n") }],
  ["fallback_last_line_ansi", { out: "progress a\n\u001b[31mfinal line\u001b[0m\n\n", err: "" }],
  ["both_empty", { out: "", err: "" }], ["whitespace_only", { out: "  \n\t\n", err: " \r\n " }],
  ["cap_default", { out: "", err: "Error: " + "x".repeat(2000) }], ["cap_small", { out: "", err: "Error: " + "x".repeat(50), cap: 10 }], ["cap_exact", { out: "", err: "Error: abc", cap: 10 }], ["cap_one_over", { out: "", err: "Error: abcd", cap: 10 }],
  ["cap_1", { out: "", err: "Error: abcd", cap: 1 }], ["cap_unicode_bmp", { out: "", err: "Error: " + "\u4e2d".repeat(30), cap: 12 }],
  ["block_two_followers", { out: "", err: "Error: first\nline two\nline three\nline four" }],
  ["block_stops_at_prop", { out: "", err: 'Error: boom\nmore\n  kind: "x",\nafter' }], ["block_stops_at_stack", { out: "", err: "Error: boom\n  at foo (a.js:1:2)\nafter" }],
  ["prop_kinds", { out: "", err: 'Error: boom\nn: 42,\nb: true,\nz: null,\nu: undefined,\ns: "str"' }], ["prop_negative", { out: "", err: "Error: boom\nn: -42" }], ["prop_float_not_prop", { out: "", err: "Error: boom\nn: 4.2" }],
  ["crlf", { out: "", err: "Error: a\r\nSee b\r\n" }], ["lone_cr", { out: "", err: "Error: a\rSee b" }], ["ls_inside", { out: "", err: "Error: a\u2028b\nat x\u2028y" }], ["at_with_ls", { out: "", err: "Error: boom\nat foo\u2028bar" }],
  ["nbsp_trim", { out: "", err: "\u00a0Error: x\u00a0" }], ["bom_trim", { out: "", err: "\ufeffError: x\ufeff" }], ["nel_trim", { out: "", err: "\u0085Error: x\u0085" }],
  ["case_insensitive_kw", { out: "", err: "FAILED to sign in" }], ["kw_each", { out: "", err: "operation timed out" }], ["kw_timeout", { out: "", err: "timeout reached" }], ["kw_timed_out", { out: "", err: "Timed Out" }],
  ["kw_cancelled", { out: "", err: "user cancelled" }], ["kw_canceled", { out: "", err: "user canceled" }], ["kw_quota", { out: "", err: "daily quota" }], ["kw_not_authorized", { out: "", err: "not authorized" }],
  ["kw_none", { out: "", err: "all good here" }], ["out_errorish_err_plain", { out: "Error: from out", err: "plain note" }], ["out_errorish_err_empty", { out: "Error: from out", err: "" }],
  ["only_out_fallback", { out: "line a\nline b", err: "" }], ["ansi_non_sgr_kept", { out: "", err: `${E}[2KError: x${E}[0m` }], ["ansi_in_middle", { out: "", err: `Er${E}[1mror: x` }],
  ["unicode_message", { out: "", err: "Error: \u00e9\u4e2d\u6587 failed" }], ["kelvin_kw", { out: "", err: "\u212aERR" }], ["long_s_kw", { out: "", err: "inva\u017fid? no" }], ["dollar_prop", { out: "", err: 'Error: x\n$id: "v",' }],
  ["prop_unicode_key_not_prop", { out: "", err: 'Error: x\n\u00e9: "v",' }], ["prop_unicode_digits", { out: "", err: "Error: x\nn: \u0663" }], ["stderr_later_line_errorish_after_noise", { out: "", err: "Error: real\nnoise one\nnoise two" }],
];
for (const [k, v] of exCases) add("extract_oauth_failure", k, v, (i) => (i.cap === undefined ? extractOauthFailure(i.out, i.err) : extractOauthFailure(i.out, i.err, i.cap)));

// ---- oscrypt_seed ----
const ST = (o: unknown) => JSON.stringify(o);
const KA = "RFBBUEkA_canonical_key", KB = "RFBBUEkA_divergent_key";
const lsCases: Array<[string, string]> = [
  ["key", ST({ os_crypt: { encrypted_key: KA, audit_enabled: true } })], ["empty", ""], ["spaces", "  \n "], ["garbage", "not json {"], ["array", "[1,2]"], ["string", '"x"'], ["null", "null"], ["number", "5"],
  ["no_os_crypt", ST({ browser: { theme: "dark" } })], ["os_crypt_array", ST({ os_crypt: [1] })], ["os_crypt_null", ST({ os_crypt: null })], ["key_number", ST({ os_crypt: { encrypted_key: 42 } })], ["key_empty", ST({ os_crypt: { encrypted_key: "" } })],
  ["key_null", ST({ os_crypt: { encrypted_key: null } })], ["padded", `\n  ${ST({ os_crypt: { encrypted_key: KA } })}\n`], ["unicode_key", ST({ os_crypt: { encrypted_key: "k\u00e9\u4e2d\ud83d\ude00" } })],
  ["escaped_in_source", '{"os_crypt":{"encrypted_key":"a\\u00e9\\n\\"q\\""}}'], ["key_order", '{"z":1,"os_crypt":{"b":1,"encrypted_key":"K","a":2},"a":3}'], ["numbers", '{"a":1.0,"b":1e3,"c":0.1,"d":100,"e":-5,"f":1E+2,"os_crypt":{"encrypted_key":"K"}}'],
  ["nested", '{"a":{"b":[1,{"c":null}],"d":true},"os_crypt":{"encrypted_key":"K"}}'], ["duplicate_keys", '{"os_crypt":{"encrypted_key":"A"},"os_crypt":{"encrypted_key":"B"}}'],
  ["ls_char", '{"a":"x\u2028y","os_crypt":{"encrypted_key":"K"}}'], ["slash_escape", '{"p":"a\\/b","os_crypt":{"encrypted_key":"K"}}'], ["control_escape", '{"p":"\\u0001\\u001f\\b\\f\\t","os_crypt":{"encrypted_key":"K"}}'],
  ["proto_key", '{"__proto__":{"x":1},"os_crypt":{"encrypted_key":"K"}}'], ["bom_prefix", "\ufeff" + ST({ os_crypt: { encrypted_key: KA } })],
];
for (const [k, v] of lsCases) add("extract_os_crypt_key", k, v, (i) => extractOsCryptKey(i));
const norm = (r: { changed: boolean; content?: string; reason?: string }) => ({ changed: r.changed, content: r.content ?? null, reason: r.reason ?? null });
const seedCanon = [lsCases[0]![1], "", ST({ os_crypt: {} }), lsCases[3]![1]];
for (const [ck, c] of [["canon_key", lsCases[0]![1]], ["canon_empty", ""], ["canon_nokey", ST({ browser: 1 })], ["canon_garbage", "garbage{"]] as const)
  for (const [ik, v] of lsCases) {
    if (!["key", "empty", "garbage", "no_os_crypt", "os_crypt_array", "key_empty", "key_order", "numbers", "nested", "duplicate_keys", "spaces", "array", "unicode_key", "escaped_in_source", "proto_key", "padded", "control_escape", "slash_escape"].includes(ik)) continue;
    add("seed_instance_from_canonical", `${ck}/${ik}`, { canonical: c, instance: v }, (i) => norm(seedInstanceFromCanonical(i.canonical, i.instance)));
    add("backfill_canonical_from_instance", `${ck}/${ik}`, { canonical: c, instance: v }, (i) => norm(backfillCanonicalFromInstance(i.canonical, i.instance)));
  }
void seedCanon; void KB;

// ---- vault_hint ----
type Hs = { scope: string; personalConfigured: boolean; personalUnlocked: boolean; cuiConfigured: boolean; cuiUnlocked: boolean; count?: number | null };
const hs = (o: Partial<Hs>): Hs => ({ scope: "personal", personalConfigured: false, personalUnlocked: false, cuiConfigured: false, cuiUnlocked: false, ...o });
const hintStates: Array<[string, Hs]> = [
  ["personal_locked", hs({ personalConfigured: true })], ["personal_unlocked", hs({ personalConfigured: true, personalUnlocked: true })], ["never_set_up", hs({})], ["combined_locked", hs({ scope: "combined", personalConfigured: true })],
  ["work_locked", hs({ scope: "work", personalConfigured: true })], ["cui_locked", hs({ scope: "cui", cuiConfigured: true })], ["cui_unlocked", hs({ scope: "cui", cuiConfigured: true, cuiUnlocked: true })], ["cui_never", hs({ scope: "cui" })],
  ["cui_sees_no_main", hs({ scope: "cui", personalConfigured: true })], ["personal_sees_no_cui", hs({ personalConfigured: true, personalUnlocked: true, cuiConfigured: true })], ["both_locked_personal", hs({ personalConfigured: true, cuiConfigured: true })],
  ["both_locked_cui", hs({ scope: "cui", personalConfigured: true, cuiConfigured: true })], ["unlocked_flag_unconfigured", hs({ personalUnlocked: true })],
  ...[47, 1, 2, 0, -3, 0.5, 2.5, 1e21, 1e-7, 123456789012, 1e20, 100, 1.0, 1000000, 0.000001, 12345.678].map((n): [string, Hs] => [`count_${n}`, hs({ personalConfigured: true, count: n })]),
  ["count_cui", hs({ scope: "cui", cuiConfigured: true, count: 3 })], ["count_null", hs({ personalConfigured: true, count: null })], ["count_unlocked_ignored", hs({ personalConfigured: true, personalUnlocked: true, count: 9 })],
];
for (const [k, v] of hintStates) add("locked_vault_hint", k, v, (i) => { const { count, ...rest } = i; return lockedVaultHint(count === null || count === undefined ? (rest as never) : ({ ...rest, count } as never)); });

// ---- secret_intake_view ----
const stored = { stored: true, ref: "r", kind: "apikey", label: "l", envName: null, last4: null };
const storedCases: Array<[string, unknown]> = [
  ["ok_nulls", stored], ["ok_strings", { ...stored, envName: "E", last4: "abcd" }], ["extra_fields", { ...stored, extra: 1 }], ["stored_false", { ...stored, stored: false }], ["stored_string", { ...stored, stored: "true" }],
  ["no_stored", (({ stored: _s, ...r }) => r)(stored)], ["ref_number", { ...stored, ref: 1 }], ["kind_null", { ...stored, kind: null }], ["label_missing", (({ label: _l, ...r }) => r)(stored)], ["env_undefined_key_missing", (({ envName: _e, ...r }) => r)(stored)],
  ["env_number", { ...stored, envName: 5 }], ["last4_number", { ...stored, last4: 1234 }], ["last4_missing", (({ last4: _l, ...r }) => r)(stored)], ["null", null], ["string", "stored"], ["number", 5], ["array", [stored]], ["empty_obj", {}], ["bool", true], ["empty_strings", { stored: true, ref: "", kind: "", label: "", envName: "", last4: "" }],
];
for (const [k, v] of storedCases) add("is_secret_stored_view", k, v, (i) => isSecretStoredView(i));
add("secret_manager_label", "all", Object.keys(SECRET_MANAGER_LABELS), (i) => Object.fromEntries(i.map((a) => [a, SECRET_MANAGER_LABELS[a as keyof typeof SECRET_MANAGER_LABELS]])));

// ---- market_token ----
const rec = (o: Record<string, unknown> = {}) => ({ idToken: "id", expiresAt: 10_000_000, ...o });
const big = (n: number) => "x".repeat(n);
const parseCases: Array<[string, unknown]> = [
  ["minimal", rec()], ["full", rec({ email: "a@b.c", refreshToken: "rt", driveToken: "dt", driveExpiresAt: 5 })], ["null", null], ["array", [rec()]], ["string", "x"], ["number", 5], ["empty_obj", {}],
  ["empty_id", rec({ idToken: "" })], ["id_8192", rec({ idToken: big(8192) })], ["id_8193", rec({ idToken: big(8193) })], ["id_number", rec({ idToken: 1 })], ["exp_zero", rec({ expiresAt: 0 })], ["exp_negative", rec({ expiresAt: -1 })],
  ["exp_string", rec({ expiresAt: "5" })], ["exp_missing", { idToken: "id" }], ["exp_one", rec({ expiresAt: 1 })], ["email_ok_320", rec({ email: big(320) })], ["email_321", rec({ email: big(321) })], ["email_empty", rec({ email: "" })],
  ["email_number", rec({ email: 5 })], ["email_null", rec({ email: null })], ["rt_empty", rec({ refreshToken: "" })], ["rt_8192", rec({ refreshToken: big(8192) })], ["rt_8193", rec({ refreshToken: big(8193) })], ["rt_null", rec({ refreshToken: null })],
  ["drive_both", rec({ driveToken: "d", driveExpiresAt: 7 })], ["drive_no_exp", rec({ driveToken: "d" })], ["drive_bad_exp", rec({ driveToken: "d", driveExpiresAt: 0 })], ["drive_exp_only", rec({ driveExpiresAt: 7 })], ["drive_empty", rec({ driveToken: "", driveExpiresAt: 7 })],
  ["drive_too_long_dropped", rec({ driveToken: big(8193), driveExpiresAt: 7 })], ["drive_number", rec({ driveToken: 5, driveExpiresAt: 7 })], ["unknown_fields_dropped", rec({ extra: "x", renewable: true })], ["unicode_bmp_len", rec({ email: "\u4e2d".repeat(320) })],
  ["unicode_bmp_len_over", rec({ email: "\u4e2d".repeat(321) })], ["id_unicode", rec({ idToken: "\u00e9\u4e2d" })],
];
for (const [k, v] of parseCases) add("parse_token_record", k, v, (i) => parseTokenRecord(i));
const viewCases: Array<[string, unknown]> = [
  ["minimal", rec()], ["full", rec({ email: "a@b.c", refreshToken: "rt", driveToken: "dt", driveExpiresAt: 5 })], ["no_refresh", rec({ email: "e" })], ["refresh_only", rec({ refreshToken: "r" })], ["drive_only", rec({ driveToken: "d", driveExpiresAt: 9 })],
  ["email_only", rec({ email: "e@x" })], ["all_but_email", rec({ refreshToken: "r", driveToken: "d", driveExpiresAt: 9 })], ["unicode", rec({ email: "\u00e9@\u4e2d", idToken: "t\u00e9" })], ["long_id", rec({ idToken: big(8192) })], ["exp_1", rec({ expiresAt: 1 })],
];
for (const [k, v] of viewCases) add("view_of", k, v, (i) => viewOf(parseTokenRecord(i)!));

type Fx = { throw: true } | { status: number; body: string };
type Rn = { rec: unknown; apiKey: string; now: number; skewMs?: number; force?: boolean; fetch: Fx };
const okBody = (o: Record<string, unknown>) => JSON.stringify({ id_token: "NEW", ...o });
const errBody = (m: unknown) => JSON.stringify({ error: { message: m } });
const NOW = 1_000_000;
const FRESH = rec({ expiresAt: NOW + 3_600_000, refreshToken: "rt" }), NEAR = rec({ expiresAt: NOW + 60_000, refreshToken: "rt" }), LAPSED = rec({ expiresAt: NOW - 1, refreshToken: "rt" });
const renewCases: Array<[string, Rn]> = [
  ["fresh_no_fetch", { rec: FRESH, apiKey: "k", now: NOW, fetch: { throw: true } }], ["fresh_force", { rec: FRESH, apiKey: "k", now: NOW, force: true, fetch: { status: 200, body: okBody({ expires_in: "3600" }) } }],
  ["skew_boundary_equal", { rec: rec({ expiresAt: NOW + 300_000, refreshToken: "rt" }), apiKey: "k", now: NOW, fetch: { status: 200, body: okBody({}) } }], ["skew_boundary_plus1", { rec: rec({ expiresAt: NOW + 300_001, refreshToken: "rt" }), apiKey: "k", now: NOW, fetch: { throw: true } }],
  ["custom_skew_renews", { rec: FRESH, apiKey: "k", now: NOW, skewMs: 4_000_000, fetch: { status: 200, body: okBody({}) } }], ["custom_skew_zero_fresh", { rec: NEAR, apiKey: "k", now: NOW, skewMs: 0, fetch: { throw: true } }],
  ["near_renews", { rec: NEAR, apiKey: "k", now: NOW, fetch: { status: 200, body: okBody({ expires_in: 7200, refresh_token: "ROLLED" }) } }], ["no_rt_live", { rec: rec({ expiresAt: NOW + 10 }), apiKey: "k", now: NOW, fetch: { throw: true } }],
  ["no_rt_lapsed", { rec: rec({ expiresAt: NOW - 1 }), apiKey: "k", now: NOW, fetch: { throw: true } }], ["no_rt_exp_equal_now", { rec: rec({ expiresAt: NOW }), apiKey: "k", now: NOW, fetch: { throw: true } }], ["no_api_key", { rec: LAPSED, apiKey: "", now: NOW, fetch: { throw: true } }],
  ["offline", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { throw: true } }], ["definitive_invalid_refresh", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 400, body: errBody("INVALID_REFRESH_TOKEN") } }],
  ["definitive_token_expired_suffix", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 400, body: errBody("TOKEN_EXPIRED : more") } }], ["definitive_user_disabled", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 400, body: errBody("USER_DISABLED") } }],
  ["definitive_user_not_found", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 400, body: errBody("USER_NOT_FOUND") } }], ["definitive_leading_space", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 400, body: errBody("  INVALID_REFRESH_TOKEN  ") } }],
  ["definitive_tab_split", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 400, body: errBody("TOKEN_EXPIRED\tx") } }], ["other_400", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 400, body: errBody("INVALID_GRANT_TYPE") } }],
  ["definitive_but_500", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 500, body: errBody("INVALID_REFRESH_TOKEN") } }], ["definitive_but_401", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 401, body: errBody("INVALID_REFRESH_TOKEN") } }],
  ["lowercase_code", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 400, body: errBody("invalid_refresh_token") } }], ["msg_not_string", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 400, body: errBody(5) } }],
  ["400_not_json", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 400, body: "<html>" } }], ["400_empty", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 400, body: "" } }], ["400_no_error", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 400, body: "{}" } }],
  ["400_null_json", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 400, body: "null" } }], ["400_error_null", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 400, body: '{"error":null}' } }], ["503", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 503, body: "" } }],
  ["302", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 302, body: "" } }], ["ok_201", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 201, body: okBody({}) } }], ["ok_not_json", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 200, body: "nope" } }],
  ["ok_empty_body", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 200, body: "" } }], ["ok_null_json", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 200, body: "null" } }], ["ok_no_id_token", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 200, body: "{}" } }],
  ["ok_empty_id_token", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 200, body: JSON.stringify({ id_token: "" }) } }], ["ok_id_token_number", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 200, body: JSON.stringify({ id_token: 5 }) } }],
  ["ok_id_token_too_long", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 200, body: JSON.stringify({ id_token: big(8193) }) } }], ["ok_id_token_8192", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 200, body: JSON.stringify({ id_token: big(8192) }) } }],
  ["ttl_default", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 200, body: okBody({}) } }], ["ttl_zero", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 200, body: okBody({ expires_in: 0 }) } }], ["ttl_negative", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 200, body: okBody({ expires_in: -5 }) } }],
  ["ttl_string_num", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 200, body: okBody({ expires_in: "7200" }) } }], ["ttl_string_junk", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 200, body: okBody({ expires_in: "abc" }) } }],
  ["ttl_string_empty", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 200, body: okBody({ expires_in: "" }) } }], ["ttl_true", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 200, body: okBody({ expires_in: true }) } }], ["ttl_null", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 200, body: okBody({ expires_in: null }) } }],
  ["ttl_float", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 200, body: okBody({ expires_in: 1.5 }) } }],  ["ttl_padded_string", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 200, body: okBody({ expires_in: " 60 " }) } }],
  ["rolled_empty_keeps_old", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 200, body: okBody({ refresh_token: "" }) } }], ["rolled_number_keeps_old", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 200, body: okBody({ refresh_token: 5 }) } }],
  ["rolled_new", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 200, body: okBody({ refresh_token: "R2" }) } }], ["carries_drive_and_email", { rec: rec({ expiresAt: NOW - 1, refreshToken: "rt", email: "e@x", driveToken: "d", driveExpiresAt: 77 }), apiKey: "k", now: NOW, fetch: { status: 200, body: okBody({}) } }],
  ["key_and_token_escaped", { rec: rec({ expiresAt: NOW - 1, refreshToken: "a b&c=d/\u00e9\u4e2d+%" }), apiKey: "k e&y/\u00e9?", now: NOW, fetch: { status: 200, body: okBody({}) } }], ["key_reserved_chars", { rec: LAPSED, apiKey: "A-_.!~*'()", now: NOW, fetch: { status: 200, body: okBody({}) } }],
  ["force_no_rt_live", { rec: rec({ expiresAt: NOW + 10 }), apiKey: "k", now: NOW, force: true, fetch: { throw: true } }], ["force_no_rt_lapsed", { rec: rec({ expiresAt: NOW - 10 }), apiKey: "k", now: NOW, force: true, fetch: { throw: true } }],
  ["force_no_key", { rec: FRESH, apiKey: "", now: NOW, force: true, fetch: { throw: true } }], ["ok_extra_fields_ignored", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 200, body: okBody({ user_id: "u", project_id: "p", token_type: "Bearer" }) } }],
  ["rolled_8192", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 200, body: okBody({ refresh_token: big(8192) }) } }], ["rolled_8193_keeps_old", { rec: LAPSED, apiKey: "k", now: NOW, fetch: { status: 200, body: okBody({ refresh_token: big(8193) }) } }],
];
for (const [k, v] of renewCases) add("renew_record", k, v, async (i) => {
  const calls: Array<{ url: string; body: string }> = [];
  const fetchImpl = (async (url: string, init: { body: string }) => {
    calls.push({ url, body: init.body });
    if ("throw" in i.fetch) throw new Error("offline");
    return new Response(i.fetch.body, { status: i.fetch.status });
  }) as unknown as typeof fetch;
  const o: { apiKey: string; fetchImpl: typeof fetch; now: number; skewMs?: number; force?: boolean } = { apiKey: i.apiKey, fetchImpl, now: i.now };
  if (i.skewMs !== undefined) o.skewMs = i.skewMs;
  if (i.force !== undefined) o.force = i.force;
  const r = await renewRecord(parseTokenRecord(i.rec)!, o);
  return { result: r, request: calls[0] ?? null, calls: calls.length };
});

// ---- cred_vault ----
credVaultCases(add);

// ---- meetings_hub ----
meetingsHubCases(add);

// ---- cred_env ----
credEnvCases(add);

// ---- auth_vault ----
authVaultCases(add);

// ---- env_name_policy ----
envNamePolicyCases(add);

// ---- env_file ----
envFileCases(add);

// ---- oauth_relogin ----
oauthReloginCases(add);

// ---- market_auth_store ----
marketAuthStoreCases(add);

// ---- fips_crypto ----
fipsCryptoCases(add);

// ---- engine_vault, vault_store, vault_backup ----
vaultStoreCases(add);

for (const p of pending) await p();
const dest = new URL("../tests/fixtures/differential.json", import.meta.url);
writeFileSync(dest, JSON.stringify(out, null, 1) + "\n");
const counts = Object.entries(out).map(([k, v]) => `${k}=${v.length}`).join(" ");
console.log(counts);
