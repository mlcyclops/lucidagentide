// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Creator flavor, and no model downloads: fetches to huggingface.co (the Whistle assets) fail at once, so the
// QA engine stays on this machine without changing its network status.
process.env.LUCID_BUILD_FLAVOR = "creator";
const realFetch = globalThis.fetch;
globalThis.fetch = Object.assign((input: any, init?: any) => {
  const url = typeof input === "string" ? input : input instanceof URL ? input.href : input?.url ?? "";
  if (/^https?:\/\/([^/]+\.)?(huggingface\.co|hf\.co)(\/|$)/i.test(url)) return Promise.reject(new Error("model downloads are blocked in this capture"));
  return realFetch(input, init);
}, realFetch);
