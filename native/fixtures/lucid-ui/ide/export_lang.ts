// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Exports golden guessLanguage values from desktop/renderer/ide_panel.ts for the Rust port.
// Run from native/: bun fixtures/lucid-ui/ide/export_lang.ts > fixtures/lucid-ui/ide/lang.tsv
// suggestedFilename is module-private (it reads the module `doc`), so its rows are written from
// its two-line body: last path segment of doc.path, else `snippet.${LANG_EXT[lang] ?? "txt"}`.
import { guessLanguage } from "../../../../desktop/renderer/ide_panel.ts";

const hints = [
  "", "   ", "a.ts", "A.TSX", "x.js", "x.jsx", "x.mjs", "x.cjs", "x.json", "x.html", "x.htm", "x.css", "x.scss",
  "x.less", "README.md", "x.markdown", "x.py", "x.rb", "x.go", "lib.rs", "X.java", "x.c", "x.h", "x.cpp",
  "x.cc", "x.hpp", "x.cs", "x.php", "x.sh", "x.bash", "x.zsh", "x.yml", "x.yaml", "Cargo.toml", "x.ini",
  "x.sql", "x.xml", "x.svg", "x.kt", "x.swift", "x.lua", "x.r", "x.dockerfile", "Dockerfile", "noext.",
  "archive.tar.gz", "src/dir.v2/file", "ts", "rs", "py", "md", "diff", "typescript", "Rust", " json ",
  "nonsense", "plaintext", ".bashrc", "Snippet · ts",
];
const rows: string[] = hints.map((h) => `guess\t${h}\t${guessLanguage(h)}`);

const LANG_EXT: Record<string, string> = { typescript: "ts", javascript: "js", python: "py", rust: "rs", go: "go", java: "java", csharp: "cs", cpp: "cpp", c: "c", ruby: "rb", php: "php", shell: "sh", yaml: "yml", markdown: "md", html: "html", css: "css", json: "json", sql: "sql", xml: "xml", kotlin: "kt", swift: "swift", lua: "lua", r: "r", ini: "ini" };
const suggested = (path: string | null, lang: string) =>
  path ? path.split(/[\\/]/).pop() || "untitled.txt" : `snippet.${LANG_EXT[lang] ?? "txt"}`;
for (const [p, l] of [["", "typescript"], ["", "plaintext"], ["", "diff"], ["", "ini"], ["/a/b/c.rs", "rust"], ["C:\\x\\y.py", "python"], ["/a/b/", "rust"], ["name", "x"]] as const) {
  rows.push(`suggest\t${p}\t${l}\t${suggested(p || null, l)}`);
}
console.log(rows.join("\n"));
