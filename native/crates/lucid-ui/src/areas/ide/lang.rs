// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Language ids, ported from `EXT_LANG`, `LANG_EXT` and `guessLanguage`
//! in `desktop/renderer/ide_panel.ts:134-151`. Ids are Monaco language ids.

/// File extension (lower case) to Monaco language id. `ide_panel.ts:134-140`.
///
/// Quirk kept from the original: `toml` maps to `ini`.
const EXT_LANG: &[(&str, &str)] = &[
    ("ts", "typescript"),
    ("tsx", "typescript"),
    ("js", "javascript"),
    ("jsx", "javascript"),
    ("mjs", "javascript"),
    ("cjs", "javascript"),
    ("json", "json"),
    ("html", "html"),
    ("htm", "html"),
    ("css", "css"),
    ("scss", "scss"),
    ("less", "less"),
    ("md", "markdown"),
    ("markdown", "markdown"),
    ("py", "python"),
    ("rb", "ruby"),
    ("go", "go"),
    ("rs", "rust"),
    ("java", "java"),
    ("c", "c"),
    ("h", "c"),
    ("cpp", "cpp"),
    ("cc", "cpp"),
    ("hpp", "cpp"),
    ("cs", "csharp"),
    ("php", "php"),
    ("sh", "shell"),
    ("bash", "shell"),
    ("zsh", "shell"),
    ("yml", "yaml"),
    ("yaml", "yaml"),
    ("toml", "ini"),
    ("ini", "ini"),
    ("sql", "sql"),
    ("xml", "xml"),
    ("svg", "xml"),
    ("kt", "kotlin"),
    ("swift", "swift"),
    ("lua", "lua"),
    ("r", "r"),
    ("dockerfile", "dockerfile"),
];

/// Monaco language id to the extension syntect knows the grammar by (`LANG_EXT`,
/// `ide_panel.ts:141`).
pub(super) const LANG_EXT: &[(&str, &str)] = &[
    ("typescript", "ts"),
    ("javascript", "js"),
    ("python", "py"),
    ("rust", "rs"),
    ("go", "go"),
    ("java", "java"),
    ("csharp", "cs"),
    ("cpp", "cpp"),
    ("c", "c"),
    ("ruby", "rb"),
    ("php", "php"),
    ("shell", "sh"),
    ("yaml", "yml"),
    ("markdown", "md"),
    ("html", "html"),
    ("css", "css"),
    ("json", "json"),
    ("sql", "sql"),
    ("xml", "xml"),
    ("kotlin", "kt"),
    ("swift", "swift"),
    ("lua", "lua"),
    ("r", "r"),
    ("ini", "ini"),
];

fn lookup<'a>(table: &[(&str, &'a str)], key: &str) -> Option<&'a str> {
    table.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

/// Guess a Monaco language id from a filename or a fenced-code language token.
///
/// Port of `guessLanguage` (`ide_panel.ts:142-147`). A hint containing `.` is a filename and
/// resolves by its last extension, else `plaintext`. A bare token resolves through the
/// extension table, else it is returned as-is (quirk kept: any unknown token, such as `diff`
/// or `nonsense`, is assumed to already be a Monaco id).
pub(super) fn guess_language(hint: &str) -> String {
    // JS `trim()` and `toLowerCase()`; Rust's Unicode-aware versions match for these inputs.
    let h = hint.trim().to_lowercase();
    if h.is_empty() {
        return "plaintext".to_owned();
    }
    if let Some(dot) = h.rfind('.') {
        return lookup(EXT_LANG, &h[dot + 1..])
            .unwrap_or("plaintext")
            .to_owned();
    }
    lookup(EXT_LANG, &h).map_or(h.clone(), str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Golden values exported from the TypeScript by `fixtures/lucid-ui/ide/export_lang.ts`.
    const GOLDEN: &str = include_str!("../../../../../fixtures/lucid-ui/ide/lang.tsv");

    #[test]
    fn matches_typescript_golden() {
        let mut n = 0;
        for line in GOLDEN.lines().filter(|l| !l.is_empty()) {
            let cols: Vec<&str> = line.split('\t').collect();
            assert_eq!(cols[0], "guess", "unknown fixture kind");
            let got = guess_language(cols[1]);
            assert_eq!(&got, cols.last().expect("row has columns"), "row {line:?}");
            n += 1;
        }
        assert!(n > 40, "fixture has rows");
    }
}
