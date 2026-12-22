// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Math: `markdown.ts` `extractMath` (delimiter detection, kept byte-for-byte in behavior) and a `TeX` subset
//! rendered as Unicode text in place of `KaTeX`. Also `emojify`, which runs on the same pre-parse string.

use std::fmt;

use super::{js_trim, js_ws};

/// Sentinel that opens a stashed math index (`markdown.ts` `OPEN`, U+E000).
pub const OPEN: char = '\u{e000}';
/// Sentinel that closes a stashed math index (`markdown.ts` `CLOSE`, U+E001).
pub const CLOSE: char = '\u{e001}';

/// One extracted math expression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MathSpan {
    /// The `TeX` source, JS-trimmed (for environments: the whole `\begin..\end`).
    pub tex: String,
    /// Display (`$$`, `\[`, environments) or inline (`$`, `\(`).
    pub display: bool,
}

/// `extractMath`: replace each math expression in `text` with `OPEN index CLOSE` and return the stash.
/// Passes run in the TS order: `$$..$$`, `\[..\]`, environments, `\(..\)`, `$..$`.
#[must_use]
pub fn extract_math(text: &str) -> (String, Vec<MathSpan>) {
    let mut store = Vec::new();
    let s = delimited(text, "$$", "$$", Mode::Display, &mut store);
    let s = delimited(&s, "\\[", "\\]", Mode::Display, &mut store);
    let s = environments(&s, &mut store);
    let s = delimited(&s, "\\(", "\\)", Mode::Inline, &mut store);
    let s = dollars(&s, &mut store);
    (s, store)
}

/// Inline or display math.
#[derive(Clone, Copy)]
enum Mode {
    Inline,
    Display,
}

/// Push `tex` (trimmed) and return its sentinel.
fn stash(store: &mut Vec<MathSpan>, tex: &str, mode: Mode, out: &mut String) {
    out.push(OPEN);
    out.push_str(&store.len().to_string());
    out.push(CLOSE);
    store.push(MathSpan {
        tex: js_trim(tex).to_owned(),
        display: matches!(mode, Mode::Display),
    });
}

/// `/OPEN([\s\S]+?)CLOSE/g` for ASCII delimiters: the shortest non-empty body, left to right.
fn delimited(s: &str, open: &str, close: &str, mode: Mode, store: &mut Vec<MathSpan>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find(open) {
        let body_start = i + open.len();
        // The body is at least one char; delimiters are ASCII, so searching from the next char boundary is exact.
        let min = body_start
            + rest
                .get(body_start..)
                .and_then(|t| t.chars().next())
                .map_or(1, char::len_utf8);
        if let Some(j) = rest.get(min..).and_then(|t| t.find(close)) {
            out.push_str(rest.get(..i).unwrap_or_default());
            stash(
                store,
                rest.get(body_start..min + j).unwrap_or_default(),
                mode,
                &mut out,
            );
            rest = rest.get(min + j + close.len()..).unwrap_or_default();
        } else {
            // No match at i: the regex retries from the next char.
            let step = i + rest
                .get(i..)
                .and_then(|t| t.chars().next())
                .map_or(1, char::len_utf8);
            out.push_str(rest.get(..step).unwrap_or_default());
            rest = rest.get(step..).unwrap_or_default();
        }
    }
    out.push_str(rest);
    out
}

/// Environment names in the TS alternation (after the regex's backtracking these are exact names).
const ENVIRONMENTS: &[&str] = &[
    "align",
    "align*",
    "aligned",
    "equation",
    "equation*",
    "gather",
    "gather*",
    "gathered",
    "alignat",
    "alignat*",
    "multline",
    "multline*",
    "split",
    "cases",
    "array",
    "matrix",
    "pmatrix",
    "bmatrix",
    "Bmatrix",
    "vmatrix",
    "Vmatrix",
    "smallmatrix",
];

/// `\\begin\{(env)\}[\s\S]+?\\end\{\1\}`: the whole match is the `TeX`.
fn environments(s: &str, store: &mut Vec<MathSpan>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("\\begin{") {
        let after = rest.get(i + 7..).unwrap_or_default();
        let found = after.find('}').and_then(|e| {
            let name = after.get(..e)?;
            if !ENVIRONMENTS.contains(&name) {
                return None;
            }
            let body = after.get(e + 1..)?;
            let min = body.chars().next()?.len_utf8();
            let end = format!("\\end{{{name}}}");
            let j = body.get(min..)?.find(&end)?;
            Some(i + 7 + e + 1 + min + j + end.len())
        });
        if let Some(stop) = found {
            out.push_str(rest.get(..i).unwrap_or_default());
            stash(
                store,
                rest.get(i..stop).unwrap_or_default(),
                Mode::Display,
                &mut out,
            );
            rest = rest.get(stop..).unwrap_or_default();
        } else {
            out.push_str(rest.get(..=i).unwrap_or_default());
            rest = rest.get(i + 1..).unwrap_or_default();
        }
    }
    out.push_str(rest);
    out
}

/// `/(?<![\\$])\$(?!\s)([^\n$]+?)(?<!\s)\$(?!\$)/g`, skipping bodies that are pure currency (`/^[\d.,\s]+$/`).
fn dollars(s: &str, store: &mut Vec<MathSpan>) -> String {
    let c: Vec<(usize, char)> = s.char_indices().collect();
    let mut out = String::with_capacity(s.len());
    let mut copied = 0; // byte offset copied so far
    let mut k = 0;
    while k < c.len() {
        let Some(&(at, ch)) = c.get(k) else { break };
        let prev_ok = k == 0 || !matches!(c.get(k - 1), Some((_, '\\' | '$')));
        let next_ok = c.get(k + 1).is_some_and(|&(_, n)| !js_ws(n));
        if ch != '$' || !prev_ok || !next_ok {
            k += 1;
            continue;
        }
        // The body cannot hold `$` or `\n`, so the only candidate close is the first of those after k + 1.
        let close = c
            .iter()
            .skip(k + 2)
            .position(|&(_, x)| x == '$' || x == '\n')
            .map(|p| p + k + 2);
        let matched = close.filter(|&e| {
            c.get(e).is_some_and(|&(_, x)| x == '$')
                && c.get(e - 1).is_some_and(|&(_, x)| !js_ws(x))
                && c.get(e + 1).is_none_or(|&(_, x)| x != '$')
        });
        let Some(e) = matched else {
            k += 1;
            continue;
        };
        let (body_start, end) = (at + 1, c.get(e).map_or(s.len(), |&(b, _)| b));
        let body = s.get(body_start..end).unwrap_or_default();
        out.push_str(s.get(copied..at).unwrap_or_default());
        if body
            .chars()
            .all(|x| x.is_ascii_digit() || x == '.' || x == ',' || js_ws(x))
        {
            out.push_str(s.get(at..=end).unwrap_or_default());
        } else {
            stash(store, body, Mode::Inline, &mut out);
        }
        copied = end + 1;
        k = e + 1;
    }
    out.push_str(s.get(copied..).unwrap_or_default());
    out
}

/// `markdown.ts` `EMOJI`: shortcode to emoji.
const EMOJI: &[(&str, &str)] = &[
    ("rocket", "🚀"),
    ("check", "✅"),
    ("white_check_mark", "✅"),
    ("x", "❌"),
    ("warning", "⚠️"),
    ("fire", "🔥"),
    ("bulb", "💡"),
    ("lock", "🔒"),
    ("shield", "🛡️"),
    ("tada", "🎉"),
    ("sparkles", "✨"),
    ("thumbsup", "👍"),
    ("thumbsdown", "👎"),
    ("robot", "🤖"),
    ("brain", "🧠"),
    ("zap", "⚡"),
    ("bug", "🐛"),
    ("memo", "📝"),
    ("wrench", "🔧"),
    ("eyes", "👀"),
    ("heart", "❤️"),
    ("star", "⭐"),
    ("hourglass", "⏳"),
    ("package", "📦"),
    ("mag", "🔍"),
    ("bell", "🔔"),
    ("clipboard", "📋"),
];

/// `emojify`: `/:([a-z0-9_+-]+):/gi` to the emoji, unknown shortcodes left as typed.
#[must_use]
pub fn emojify(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let mut rest = t;
    while let Some(i) = rest.find(':') {
        let after = rest.get(i + 1..).unwrap_or_default();
        let n = after
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'-'))
            .count();
        if n > 0 && after.as_bytes().get(n) == Some(&b':') {
            let name = after.get(..n).unwrap_or_default().to_ascii_lowercase();
            out.push_str(rest.get(..i).unwrap_or_default());
            match EMOJI.iter().find(|(k, _)| *k == name) {
                Some((_, e)) => out.push_str(e),
                None => out.push_str(rest.get(i..i + n + 2).unwrap_or_default()),
            }
            rest = rest.get(i + n + 2..).unwrap_or_default();
        } else {
            out.push_str(rest.get(..=i).unwrap_or_default());
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// A `TeX` construct the Unicode subset does not render; the expression is then shown as raw `TeX`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsupported(pub String);

impl fmt::Display for Unsupported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unsupported TeX: {}", self.0)
    }
}

impl std::error::Error for Unsupported {}

/// Render `TeX` math as Unicode text (`KaTeX` stand-in), or say which construct it cannot render.
///
/// # Errors
/// [`Unsupported`] for anything outside the subset in PORTING.md (environments, `\binom`, a script
/// character with no Unicode super/subscript form, unbalanced braces, ...).
pub fn tex_to_unicode(tex: &str) -> Result<String, Unsupported> {
    let chars: Vec<char> = tex.chars().collect();
    let mut p = Tex {
        c: &chars,
        i: 0,
        depth: 0,
    };
    let out = p.seq(Close::End, Ctx::Normal)?;
    if p.i < chars.len() {
        return Err(Unsupported("}".into()));
    }
    // Operator padding can double up (`a=-b`); keep one space.
    let mut s = String::with_capacity(out.len());
    for ch in out.trim().chars() {
        if !(ch == ' ' && s.ends_with(' ')) {
            s.push(ch);
        }
    }
    Ok(s)
}

/// Deepest atom nesting (`{..}` groups, `\sqrt`, `\frac` and other argument-taking commands)
/// `tex_to_unicode` renders; deeper falls back to raw TeX so no input can overflow the stack.
const MAX_DEPTH: u32 = 128;

/// Spacing context: scripts get no operator padding.
#[derive(Clone, Copy)]
enum Ctx {
    Normal,
    Script,
}

/// Which script table.
#[derive(Clone, Copy)]
enum Script {
    Sup,
    Sub,
}

/// Where a sequence stops.
#[derive(Clone, Copy)]
enum Close {
    End,
    Brace,
}

struct Tex<'a> {
    c: &'a [char],
    i: usize,
    /// Nested `atom` calls; capped at [`MAX_DEPTH`] so every recursive path is bounded.
    depth: u32,
}

impl Tex<'_> {
    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }

    /// Atoms until end of input (or `}` when `until` is `Close::Brace`).
    fn seq(&mut self, until: Close, ctx: Ctx) -> Result<String, Unsupported> {
        let mut out = String::new();
        loop {
            // Whitespace is dropped in math mode; skip it here so `{b }` still sees its `}`.
            while self.peek().is_some_and(char::is_whitespace) {
                self.i += 1;
            }
            let Some(ch) = self.peek() else { break };
            if ch == '}' {
                if matches!(until, Close::Brace) {
                    return Ok(out);
                }
                return Err(Unsupported("}".into()));
            }
            match ch {
                '^' | '_' => {
                    self.i += 1;
                    let arg = self.atom(Ctx::Script)?;
                    out.push_str(&script_form(
                        &arg,
                        if ch == '^' { Script::Sup } else { Script::Sub },
                    )?);
                }
                _ => out.push_str(&self.atom(ctx)?),
            }
        }
        match until {
            Close::Brace => Err(Unsupported("{".into())),
            Close::End => Ok(out),
        }
    }

    /// One atom: a group, a command, or a char. Whitespace is skipped, as in `TeX` math mode.
    fn atom(&mut self, ctx: Ctx) -> Result<String, Unsupported> {
        if self.depth >= MAX_DEPTH {
            return Err(Unsupported("nesting too deep".into()));
        }
        self.depth += 1;
        let r = self.atom_inner(ctx);
        self.depth -= 1;
        r
    }

    fn atom_inner(&mut self, ctx: Ctx) -> Result<String, Unsupported> {
        while self.peek().is_some_and(char::is_whitespace) {
            self.i += 1;
        }
        let Some(ch) = self.peek() else {
            return Err(Unsupported("missing argument".into()));
        };
        self.i += 1;
        let pad = |s: &str| match ctx {
            Ctx::Script => s.to_owned(),
            Ctx::Normal => format!(" {s} "),
        };
        Ok(match ch {
            '{' => self.group_body(ctx)?,
            '\\' => self.command(ctx)?,
            '+' => pad("+"),
            '-' => pad("−"),
            '=' => pad("="),
            '<' => pad("<"),
            '>' => pad(">"),
            '*' => "∗".into(),
            '\'' => "′".into(),
            '~' => "\u{a0}".into(),
            '&' | '#' | '%' | '$' | '^' | '_' => return Err(Unsupported(ch.to_string())),
            c => c.to_string(),
        })
    }

    /// After a consumed `{`: the group's content up to its `}`.
    fn group_body(&mut self, ctx: Ctx) -> Result<String, Unsupported> {
        let s = self.seq(Close::Brace, ctx)?;
        self.i += 1; // the `}`
        Ok(s)
    }

    /// A `{..}` argument (or a single atom, as `TeX` allows `\frac12`).
    fn arg(&mut self, ctx: Ctx) -> Result<String, Unsupported> {
        self.atom(ctx)
    }

    /// The raw text of a `{..}` argument (for `\text`), braces balanced, spaces kept.
    fn raw_arg(&mut self) -> Result<String, Unsupported> {
        while self.peek().is_some_and(char::is_whitespace) {
            self.i += 1;
        }
        if self.peek() != Some('{') {
            return Err(Unsupported("\\text without {".into()));
        }
        self.i += 1;
        let mut depth = 1_u32;
        let mut out = String::new();
        while let Some(ch) = self.peek() {
            self.i += 1;
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(out);
                    }
                }
                '\\' => return Err(Unsupported("command inside \\text".into())),
                _ => {}
            }
            out.push(ch);
        }
        Err(Unsupported("{".into()))
    }

    fn command(&mut self, ctx: Ctx) -> Result<String, Unsupported> {
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            self.i += 1;
        }
        if self.i == start {
            // A control symbol: `\,` `\{` ...
            let Some(ch) = self.peek() else {
                return Err(Unsupported("\\".into()));
            };
            self.i += 1;
            return match ch {
                ',' => Ok("\u{2009}".into()),
                ':' | ';' | ' ' => Ok(" ".into()),
                '!' => Ok(String::new()),
                '{' | '}' | '_' | '%' | '$' | '#' | '&' => Ok(ch.to_string()),
                '|' => Ok("‖".into()),
                _ => Err(Unsupported(format!("\\{ch}"))),
            };
        }
        let name: String = self
            .c
            .get(start..self.i)
            .unwrap_or_default()
            .iter()
            .collect();
        let pad = |s: &str| match ctx {
            Ctx::Script => s.to_owned(),
            Ctx::Normal => format!(" {s} "),
        };
        if let Some(sym) = symbol(&name) {
            return Ok(sym.into());
        }
        if let Some(rel) = relation(&name) {
            return Ok(pad(rel));
        }
        if FUNCTIONS.contains(&name.as_str()) {
            return Ok(match ctx {
                Ctx::Script => name,
                Ctx::Normal => format!("{name} "),
            });
        }
        match name.as_str() {
            "frac" | "dfrac" | "tfrac" => {
                let (a, b) = (self.arg(ctx)?, self.arg(ctx)?);
                Ok(format!("{}/{}", wrap(a.trim()), wrap(b.trim())))
            }
            "sqrt" => self.sqrt(ctx),
            "text" | "textrm" | "textit" | "textbf" | "mbox" | "mathrm" | "mathit" | "mathbf"
            | "operatorname" => self.raw_arg(),
            "mathbb" => self.mathbb(),
            "hat" | "bar" | "overline" | "vec" | "dot" | "ddot" | "tilde" => {
                let mark = match name.as_str() {
                    "hat" => '\u{302}',
                    "bar" | "overline" => '\u{304}',
                    "vec" => '\u{20d7}',
                    "dot" => '\u{307}',
                    "ddot" => '\u{308}',
                    _ => '\u{303}',
                };
                let a = self.arg(Ctx::Script)?;
                let mut it = a.chars();
                match (it.next(), it.next()) {
                    (Some(c), None) => Ok(format!("{c}{mark}")),
                    _ => Err(Unsupported(format!(
                        "\\{name} over more than one character"
                    ))),
                }
            }
            "left" | "right" | "big" | "Big" | "bigg" | "Bigg" | "bigl" | "bigr" | "Bigl"
            | "Bigr" | "displaystyle" | "textstyle" | "limits" | "nolimits" => {
                if (name == "left" || name == "right") && self.peek() == Some('.') {
                    self.i += 1;
                }
                Ok(String::new())
            }
            "quad" => Ok("\u{2003}".into()),
            "qquad" => Ok("\u{2003}\u{2003}".into()),
            _ => Err(Unsupported(format!("\\{name}"))),
        }
    }
}

impl Tex<'_> {
    fn sqrt(&mut self, ctx: Ctx) -> Result<String, Unsupported> {
        let root = if self.peek() == Some('[') {
            let close = self
                .c
                .get(self.i..)
                .and_then(|t| t.iter().position(|&c| c == ']'));
            let Some(close) = close else {
                return Err(Unsupported("\\sqrt[".into()));
            };
            let n: String = self
                .c
                .get(self.i + 1..self.i + close)
                .unwrap_or_default()
                .iter()
                .collect();
            self.i += close + 1;
            match n.trim() {
                "3" => '∛',
                "4" => '∜',
                other => return Err(Unsupported(format!("\\sqrt[{other}]"))),
            }
        } else {
            '√'
        };
        Ok(format!("{root}({})", self.arg(ctx)?.trim()))
    }

    fn mathbb(&mut self) -> Result<String, Unsupported> {
        let a = self.arg(Ctx::Script)?;
        a.chars()
            .map(|c| match c {
                'R' => Ok('ℝ'),
                'N' => Ok('ℕ'),
                'Z' => Ok('ℤ'),
                'Q' => Ok('ℚ'),
                'C' => Ok('ℂ'),
                'P' => Ok('ℙ'),
                'H' => Ok('ℍ'),
                _ => Err(Unsupported(format!("\\mathbb{{{c}}}"))),
            })
            .collect()
    }
}

/// `a/b` keeps single-character parts bare and parenthesizes the rest.
fn wrap(s: &str) -> String {
    if s.chars().count() <= 1 {
        s.to_owned()
    } else {
        format!("({s})")
    }
}

/// Map every char of a rendered script to its Unicode superscript or subscript form.
fn script_form(s: &str, which: Script) -> Result<String, Unsupported> {
    s.chars()
        .map(|c| {
            let table = match which {
                Script::Sup => SUPERSCRIPTS,
                Script::Sub => SUBSCRIPTS,
            };
            table
                .iter()
                .find(|(from, _)| *from == c)
                .map(|(_, to)| *to)
                .ok_or_else(|| {
                    Unsupported(format!(
                        "{}{c}",
                        match which {
                            Script::Sup => '^',
                            Script::Sub => '_',
                        }
                    ))
                })
        })
        .collect()
}

const SUPERSCRIPTS: &[(char, char)] = &[
    ('0', '⁰'),
    ('1', '¹'),
    ('2', '²'),
    ('3', '³'),
    ('4', '⁴'),
    ('5', '⁵'),
    ('6', '⁶'),
    ('7', '⁷'),
    ('8', '⁸'),
    ('9', '⁹'),
    ('+', '⁺'),
    ('−', '⁻'),
    ('=', '⁼'),
    ('(', '⁽'),
    (')', '⁾'),
    ('a', 'ᵃ'),
    ('b', 'ᵇ'),
    ('c', 'ᶜ'),
    ('d', 'ᵈ'),
    ('e', 'ᵉ'),
    ('f', 'ᶠ'),
    ('g', 'ᵍ'),
    ('h', 'ʰ'),
    ('i', 'ⁱ'),
    ('j', 'ʲ'),
    ('k', 'ᵏ'),
    ('l', 'ˡ'),
    ('m', 'ᵐ'),
    ('n', 'ⁿ'),
    ('o', 'ᵒ'),
    ('p', 'ᵖ'),
    ('r', 'ʳ'),
    ('s', 'ˢ'),
    ('t', 'ᵗ'),
    ('u', 'ᵘ'),
    ('v', 'ᵛ'),
    ('w', 'ʷ'),
    ('x', 'ˣ'),
    ('y', 'ʸ'),
    ('z', 'ᶻ'),
    ('A', 'ᴬ'),
    ('B', 'ᴮ'),
    ('D', 'ᴰ'),
    ('E', 'ᴱ'),
    ('G', 'ᴳ'),
    ('H', 'ᴴ'),
    ('I', 'ᴵ'),
    ('J', 'ᴶ'),
    ('K', 'ᴷ'),
    ('L', 'ᴸ'),
    ('M', 'ᴹ'),
    ('N', 'ᴺ'),
    ('O', 'ᴼ'),
    ('P', 'ᴾ'),
    ('R', 'ᴿ'),
    ('T', 'ᵀ'),
    ('U', 'ᵁ'),
    ('V', 'ⱽ'),
    ('W', 'ᵂ'),
    ('α', 'ᵅ'),
    ('β', 'ᵝ'),
    ('γ', 'ᵞ'),
    ('δ', 'ᵟ'),
    ('φ', 'ᵠ'),
    ('χ', 'ᵡ'),
    ('θ', 'ᶿ'),
    ('′', '′'),
    ('∗', '*'),
    ('∘', '°'),
    ('\u{2009}', '\u{2009}'),
];

const SUBSCRIPTS: &[(char, char)] = &[
    ('0', '₀'),
    ('1', '₁'),
    ('2', '₂'),
    ('3', '₃'),
    ('4', '₄'),
    ('5', '₅'),
    ('6', '₆'),
    ('7', '₇'),
    ('8', '₈'),
    ('9', '₉'),
    ('+', '₊'),
    ('−', '₋'),
    ('=', '₌'),
    ('(', '₍'),
    (')', '₎'),
    ('a', 'ₐ'),
    ('e', 'ₑ'),
    ('h', 'ₕ'),
    ('i', 'ᵢ'),
    ('j', 'ⱼ'),
    ('k', 'ₖ'),
    ('l', 'ₗ'),
    ('m', 'ₘ'),
    ('n', 'ₙ'),
    ('o', 'ₒ'),
    ('p', 'ₚ'),
    ('r', 'ᵣ'),
    ('s', 'ₛ'),
    ('t', 'ₜ'),
    ('u', 'ᵤ'),
    ('v', 'ᵥ'),
    ('x', 'ₓ'),
    ('β', 'ᵦ'),
    ('γ', 'ᵧ'),
    ('ρ', 'ᵨ'),
    ('φ', 'ᵩ'),
    ('χ', 'ᵪ'),
    ('\u{2009}', '\u{2009}'),
];

/// Named functions set upright with a following space (`\sin x` reads "sin x").
const FUNCTIONS: &[&str] = &[
    "sin", "cos", "tan", "cot", "sec", "csc", "arcsin", "arccos", "arctan", "sinh", "cosh", "tanh",
    "log", "ln", "lg", "exp", "lim", "max", "min", "sup", "inf", "det", "gcd", "deg", "arg", "dim",
    "ker", "Pr", "mod", "bmod",
];

/// Ordinary symbols: no spacing.
fn symbol(name: &str) -> Option<&'static str> {
    Some(match name {
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" => "ϵ",
        "varepsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" => "θ",
        "vartheta" => "ϑ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "pi" => "π",
        "varpi" => "ϖ",
        "rho" => "ρ",
        "varrho" => "ϱ",
        "sigma" => "σ",
        "varsigma" => "ς",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" => "ϕ",
        "varphi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Xi" => "Ξ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Upsilon" => "Υ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        "sum" => "∑",
        "prod" => "∏",
        "coprod" => "∐",
        "int" => "∫",
        "iint" => "∬",
        "iiint" => "∭",
        "oint" => "∮",
        "bigcup" => "⋃",
        "bigcap" => "⋂",
        "infty" => "∞",
        "partial" => "∂",
        "nabla" => "∇",
        "forall" => "∀",
        "exists" => "∃",
        "nexists" => "∄",
        "neg" | "lnot" => "¬",
        "emptyset" | "varnothing" => "∅",
        "ldots" | "dots" => "…",
        "cdots" => "⋯",
        "vdots" => "⋮",
        "ddots" => "⋱",
        "prime" => "′",
        "hbar" => "ℏ",
        "ell" => "ℓ",
        "Re" => "ℜ",
        "Im" => "ℑ",
        "aleph" => "ℵ",
        "angle" => "∠",
        "triangle" => "△",
        "degree" => "°",
        "langle" => "⟨",
        "rangle" => "⟩",
        "lfloor" => "⌊",
        "rfloor" => "⌋",
        "lceil" => "⌈",
        "rceil" => "⌉",
        "lvert" | "rvert" | "vert" => "|",
        "lVert" | "rVert" | "Vert" => "‖",
        "lbrace" => "{",
        "rbrace" => "}",
        "backslash" => "\\",
        _ => return None,
    })
}

/// Relations and binary operators: spaced on both sides outside scripts.
fn relation(name: &str) -> Option<&'static str> {
    Some(match name {
        "le" | "leq" => "≤",
        "ge" | "geq" => "≥",
        "ne" | "neq" => "≠",
        "approx" => "≈",
        "equiv" => "≡",
        "sim" => "∼",
        "simeq" => "≃",
        "cong" => "≅",
        "propto" => "∝",
        "in" => "∈",
        "notin" => "∉",
        "ni" => "∋",
        "subset" => "⊂",
        "subseteq" => "⊆",
        "supset" => "⊃",
        "supseteq" => "⊇",
        "to" | "rightarrow" => "→",
        "leftarrow" | "gets" => "←",
        "Rightarrow" => "⇒",
        "Leftarrow" => "⇐",
        "leftrightarrow" => "↔",
        "Leftrightarrow" | "iff" => "⇔",
        "mapsto" => "↦",
        "implies" => "⟹",
        "ll" => "≪",
        "gg" => "≫",
        "mid" => "∣",
        "parallel" => "∥",
        "perp" => "⊥",
        "pm" => "±",
        "mp" => "∓",
        "times" => "×",
        "div" => "÷",
        "cdot" => "⋅",
        "ast" => "∗",
        "star" => "⋆",
        "circ" => "∘",
        "bullet" => "∙",
        "cap" => "∩",
        "cup" => "∪",
        "wedge" | "land" => "∧",
        "vee" | "lor" => "∨",
        "oplus" => "⊕",
        "otimes" => "⊗",
        "setminus" => "∖",
        _ => return None,
    })
}
