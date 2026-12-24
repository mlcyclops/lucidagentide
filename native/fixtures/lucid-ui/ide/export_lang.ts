// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Exports golden guessLanguage values from desktop/renderer/ide_panel.ts for the Rust port.
// Run from native/: bun fixtures/lucid-ui/ide/export_lang.ts > fixtures/lucid-ui/ide/lang.tsv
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

console.log(rows.join("\n"));
