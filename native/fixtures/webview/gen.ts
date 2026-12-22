// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Golden fixtures for lucid-webview: run `bun native/fixtures/webview/gen.ts > native/fixtures/webview/navigation.json`.
import { externalHttpUrl, pluginSelfNavigation } from "../../../desktop/navigation_policy.ts";
import { pluginOrigin } from "../../../desktop/plugins/ports.ts";

const urls = [
  "https://example.com", "http://example.com/a?b=1#c", "HTTPS://Example.COM/x", "ftp://example.com",
  "file:///etc/passwd", "javascript:alert(1)", "https://user:pw@example.com/", "https://u@example.com/", "https://:@example.com/", "https://u:@example.com/",
  "https://example.com/a b", "https://exa\\mple.com", " https://example.com", "https://", "http:///x",
  "mailto:a@b.c", "https://[::1]:8080/", "http://127.0.0.1:47100/", "http://localhost:47899/p",
  "http://localhost:47900/", "http://localhost:47099/", "https://localhost:47100/", "http://0.0.0.0:47100/",
  "http://127.0.0.1:47500/a/../b", "http://LOCALHOST:47100/", "", "not a url", "https://例え.jp/パス",
  "http://example.com:80/", "https://example.com:443/x", "https://example.com\u0000",
];
const pairs: [string, string][] = [
  ["http://127.0.0.1:47100/", "http://127.0.0.1:47100/next"],
  ["http://127.0.0.1:47100/", "http://localhost:47100/"],
  ["http://127.0.0.1:47100/", "http://127.0.0.1:47101/"],
  ["http://127.0.0.1:47100/", "https://example.com/"],
  ["https://example.com/", "https://example.com/next"],
  ["http://localhost:47899/a", "http://localhost:47899/b?c"],
  ["", "http://localhost:47100/"],
];
console.log(JSON.stringify({
  external_http_url: urls.map((u) => [u, externalHttpUrl(u)]),
  plugin_origin: urls.map((u) => [u, pluginOrigin(u)]),
  plugin_self_navigation: pairs.map(([a, b]) => [a, b, pluginSelfNavigation(a, b)]),
}, null, 1));
