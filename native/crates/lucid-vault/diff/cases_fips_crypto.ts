// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for harness/crypto/fips_crypto.ts. gen.ts calls the default export with its `add`.
// Inputs are described by a label and a length; both sides build the same bytes from them (`det`).

import { createCipheriv, createHash, pbkdf2Sync } from "node:crypto";
import { managedRequireFips } from "../../../../desktop/managed_config.ts";
import { aesGcmEncrypt, corecryptoClaim, hmacSha256, pbkdf2Sha256, sha256, windowsCngClaim } from "../../../../harness/crypto/fips_crypto.ts";
import type { Add } from "./gen.ts";

/** SHA-256(label:counter) blocks. */
export function det(label: string, n: number): Buffer {
  const out = Buffer.alloc(n);
  for (let i = 0, off = 0; off < n; i++, off += 32) createHash("sha256").update(`${label}:${i}`).digest().copy(out, off);
  return out;
}
/** Long outputs are compared by hash. */
const short = (b: Buffer) => (b.length <= 100 ? b.toString("hex") : createHash("sha256").update(b).digest("hex"));

export default function fipsCryptoCases(add: Add): void {
  for (const n of [0, 1, 15, 16, 17, 31, 32, 33, 63, 64, 65, 100, 1000, 4101, 65_539]) for (const aad of [0, 1, 13, 16, 20, 71]) {
    add("aes_gcm_encrypt", `${n}/${aad}`, { n, aad }, (i) => {
      const r = aesGcmEncrypt(det("gcm-key", 32), det("gcm-iv", 12), det("pt", i.n), det("aad", i.aad));
      return { ct: short(r.ct), tag: r.tag.toString("hex") };
    });
  }
  const kdf: Array<[number, number, number, number]> = [
    [0, 16, 1, 32], [1, 16, 2, 32], [8, 16, 1000, 32], [24, 36, 4096, 40], [64, 16, 3, 64], [65, 32, 5, 100], [13, 0, 7, 17], [200, 64, 2, 1], [0, 0, 1, 1], [32, 16, 100, 33],
  ];
  for (const [pw, salt, iters, len] of kdf) add("pbkdf2_sha256", `${pw}/${salt}/${iters}/${len}`, { pw, salt, iters, len }, (i) => short(pbkdf2Sha256(det("pw", i.pw), det("salt", i.salt), i.iters, i.len)));
  for (const n of [0, 1, 55, 56, 63, 64, 65, 119, 120, 1000]) add("sha256", `${n}`, n, (i) => sha256(det("sha", i)).toString("hex"));
  for (const k of [0, 1, 32, 64, 65, 200]) for (const n of [0, 1, 100]) add("hmac_sha256", `${k}/${n}`, { k, n }, (i) => hmacSha256(det("hk", i.k), det("hd", i.n)).toString("hex"));

  // Blobs as the code before ADR-0473 sealed them, with node:crypto and no provider in between.
  ["", "x", "{\"nodes\":[],\"edges\":[]}", "\u00fc".repeat(100), "1", "22", "333", "4444", "55555", "666666"].forEach((text, i) => {
    add("legacy_blob", `${i}`, text, (t) => {
      const kek = pbkdf2Sync(Buffer.from("correct horse battery staple", "utf8"), det("kg-salt", 16), 1000, 32, "sha256");
      const c = createCipheriv("aes-256-gcm", kek, det(`kg-iv-${i}`, 12));
      const ct = Buffer.concat([c.update(Buffer.from(t, "utf8")), c.final()]);
      return { iv: det(`kg-iv-${i}`, 12).toString("base64"), tag: c.getAuthTag().toString("base64"), ct: ct.toString("base64") };
    });
  });

  const builds = [0, 10240, 10586, 14393, 15063, 16299, 17134, 17763, 18362, 18363, 19041, 19042, 19043, 19044, 19045, 20348, 22000, 22621, 22631, 26100];
  for (const build of builds) for (const policy of [true, false, null]) for (const ubr of build === 20348 ? [null, 1, 2401, 2402] : build === 22621 ? [null, 3446, 3447] : [null, 9999]) {
    add("windows_cng_claim", `${build}/${policy}/${ubr}`, { policy, build, ubr }, (i) => windowsCngClaim(i.policy, i.build, i.ubr));
  }
  for (const rel of ["19.6.0", "20.1.0", "21.6.0", "22.0.0", "23.6.0", "24.1.0", "25.0.0", "garbage", "", "24"]) for (const arch of ["x64", "arm64", "ia32"]) {
    add("corecrypto_claim", `${rel}/${arch}`, { rel, arch }, (i) => corecryptoClaim(i.rel, i.arch));
  }
  const docs: unknown[] = [
    { security: { crypto: { requireFips: true } } }, { security: { crypto: { requireFips: false } } }, { security: { crypto: { requireFips: "true" } } }, { security: { crypto: { requireFips: 1 } } },
    { security: { crypto: {} } }, { security: { crypto: null } }, { security: {} }, { security: null }, {}, null, { requireFips: true }, { security: { crypto: [true] } },
  ];
  docs.forEach((d, i) => add("requires_fips", `${i}`, d, (x) => managedRequireFips(x as never)));
}
