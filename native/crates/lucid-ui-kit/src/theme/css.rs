// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Test-time re-parser for `styles.css`, the Rust twin of `gen_tokens.ts`. The drift test
//! compares its output with the generated tables.

/// `(name, value)` declarations.
pub(super) type Decls = Vec<(String, String)>;

/// One parsed `@palette` block.
#[derive(Debug, PartialEq)]
pub(super) struct ParsedPalette {
    pub(super) id: String,
    pub(super) dark: bool,
    pub(super) tokens: Decls,
}

/// Everything the generator reads from `styles.css`.
#[derive(Debug, PartialEq)]
pub(super) struct ParsedCss {
    pub(super) palettes: Vec<ParsedPalette>,
    pub(super) derived: Decls,
    pub(super) shape: Decls,
}

/// Parse failure: what was expected, as text (test-only, so no error type).
type ParseError = String;

fn strip_comments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("/*") {
        out.push_str(&rest[..i]);
        rest = rest[i + 2..]
            .find("*/")
            .map_or("", |j| &rest[i + 2 + j + 2..]);
    }
    out.push_str(rest);
    out
}

fn decls(body: &str) -> (Decls, Option<String>) {
    let mut tokens = Vec::new();
    let mut scheme = None;
    for d in strip_comments(body).split(';') {
        let Some((name, value)) = d.split_once(':') else {
            continue;
        };
        let (name, value) = (name.trim(), value.trim());
        if let Some(n) = name.strip_prefix("--") {
            tokens.push((n.to_owned(), value.to_owned()));
        } else if name == "color-scheme" {
            scheme = Some(value.to_owned());
        }
    }
    (tokens, scheme)
}

/// `(selector, body)` of the first rule after `at`.
fn rule_after(css: &str, at: usize) -> Option<(&str, &str)> {
    let open = css[at..].find('{')? + at;
    let close = css[open..].find('}')? + open;
    Some((css[at..open].trim(), &css[open + 1..close]))
}

fn shared(css: &str, marker: &str) -> Result<Decls, ParseError> {
    let err = || format!("no {marker} :root block");
    let start = css.find(marker).ok_or_else(err)?;
    let after_comment = css[start..].find("*/").ok_or_else(err)? + start + 2;
    let (sel, body) = rule_after(css, after_comment).ok_or_else(err)?;
    if sel != ":root" {
        return Err(err());
    }
    Ok(decls(body).0)
}

/// Parses every `/* @palette <id> */` block and the `@derived` / `@shape` `:root` blocks.
pub(super) fn parse(css: &str) -> Result<ParsedCss, ParseError> {
    const MARK: &str = "/* @palette ";
    let mut palettes = Vec::new();
    let mut from = 0;
    while let Some(i) = css[from..].find(MARK) {
        let id_start = from + i + MARK.len();
        let id_end = css[id_start..]
            .find(" */")
            .map(|j| j + id_start)
            .ok_or_else(|| "unterminated @palette marker".to_owned())?;
        let id = &css[id_start..id_end];
        let (sel, body) =
            rule_after(css, id_end + 3).ok_or_else(|| format!("@palette {id}: no rule"))?;
        if !sel.contains(&format!("[data-theme=\"{id}\"]")) {
            return Err(format!("@palette {id}: selector {sel}"));
        }
        let (tokens, scheme) = decls(body);
        let dark = match scheme.as_deref() {
            Some("dark") => true,
            Some("light") => false,
            other => return Err(format!("@palette {id}: color-scheme {other:?}")),
        };
        palettes.push(ParsedPalette {
            id: id.to_owned(),
            dark,
            tokens,
        });
        from = id_end;
    }
    Ok(ParsedCss {
        palettes,
        derived: shared(css, "/* @derived")?,
        shape: shared(css, "/* @shape")?,
    })
}

/// `(selectors, declarations)` of every top-level rule, at-rules skipped whole; whitespace in values is
/// collapsed. The twin of `topRules` in `gen_tokens.ts`.
pub(super) fn rules(css: &str) -> Vec<(Vec<String>, Decls)> {
    let css = strip_comments(css);
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(open) = css[at..].find('{').map(|i| i + at) {
        let head = css[at..open].trim();
        let mut depth = 1_usize;
        let mut end = open + 1;
        for (i, b) in css.bytes().enumerate().skip(open + 1) {
            match b {
                b'{' => depth += 1,
                b'}' => depth -= 1,
                _ => {}
            }
            end = i + 1;
            if depth == 0 {
                break;
            }
        }
        if !head.starts_with('@') {
            let decls = css[open + 1..end - 1]
                .split(';')
                .filter_map(|d| d.split_once(':'))
                .map(|(n, v)| {
                    let v = v.split_whitespace().collect::<Vec<_>>().join(" ");
                    (n.trim().to_owned(), v)
                })
                .collect();
            let selectors = head.split(',').map(|s| s.trim().to_owned()).collect();
            out.push((selectors, decls));
        }
        at = end;
    }
    out
}
