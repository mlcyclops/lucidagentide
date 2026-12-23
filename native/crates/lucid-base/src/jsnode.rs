// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! JavaScript / Node `path` semantics the ported modules rely on (crate-private).
//!
//! The TS code calls `path.posix.*` and `path.win32.*` explicitly so that a platform string,
//! not the host, picks the rules; `std::path` cannot do that, so the needed functions live here.

/// JS `String.prototype.trim` whitespace: Unicode `Zs`, TAB, VT, FF, ZWNBSP and line terminators.
pub(crate) fn is_js_space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{FEFF}'
}

pub(crate) fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

/// JS `Number(s)` for decimal literals; `0x`/`0o`/`0b` prefixes are NaN (documented divergence).
pub(crate) fn js_number(s: &str) -> f64 {
    let t = js_trim(s);
    if t.is_empty() {
        return 0.0;
    }
    let body = t.strip_prefix(['+', '-']).unwrap_or(t);
    let (mant, exp) = match body.find(['e', 'E']) {
        Some(i) => (&body[..i], Some(&body[i + 1..])),
        None => (body, None),
    };
    let digits_ok = |x: &str| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit());
    let (int, frac) = match mant.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => (mant, None),
    };
    let mant_ok = match frac {
        None => digits_ok(int),
        Some(f) => {
            (digits_ok(int) || int.is_empty())
                && (digits_ok(f) || f.is_empty())
                && !(int.is_empty() && f.is_empty())
        }
    };
    let exp_ok = exp.is_none_or(|e| digits_ok(e.strip_prefix(['+', '-']).unwrap_or(e)));
    if !(mant_ok && exp_ok) {
        // JS also accepts "Infinity"
        return match t {
            "Infinity" | "+Infinity" => f64::INFINITY,
            "-Infinity" => f64::NEG_INFINITY,
            _ => f64::NAN,
        };
    }
    t.parse::<f64>().unwrap_or(f64::NAN)
}

/// Node's `normalizeString`: collapse `.` and `..` segments of a separator-split path.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "signature mirrors Node's internal normalizeString(path, allowAboveRoot, ...)"
)]
fn normalize_string(path: &str, allow_above_root: bool, seps: &[char], sep: char) -> String {
    let mut out: Vec<&str> = Vec::new();
    for seg in path.split(|c| seps.contains(&c)) {
        match seg {
            "" | "." => {}
            ".." => {
                if out.last().is_some_and(|l| *l != "..") {
                    out.pop();
                } else if allow_above_root {
                    out.push("..");
                }
            }
            s => out.push(s),
        }
    }
    out.join(&sep.to_string())
}

pub(crate) mod posix {
    use super::normalize_string;

    pub(crate) fn is_absolute(p: &str) -> bool {
        p.starts_with('/')
    }

    pub(crate) fn normalize(path: &str) -> String {
        if path.is_empty() {
            return ".".into();
        }
        let abs = is_absolute(path);
        let trailing = path.ends_with('/');
        let mut p = normalize_string(path, !abs, &['/'], '/');
        if p.is_empty() {
            if abs {
                return "/".into();
            }
            return if trailing { "./".into() } else { ".".into() };
        }
        if trailing {
            p.push('/');
        }
        if abs { format!("/{p}") } else { p }
    }

    /// Node `posix.dirname`.
    #[cfg(unix)]
    pub(crate) fn dirname(path: &str) -> String {
        let b = path.as_bytes();
        if b.is_empty() {
            return ".".into();
        }
        let has_root = b[0] == b'/';
        let mut end = None;
        let mut matched_slash = true;
        for i in (1..b.len()).rev() {
            if b[i] == b'/' {
                if !matched_slash {
                    end = Some(i);
                    break;
                }
            } else {
                matched_slash = false;
            }
        }
        match end {
            None => {
                if has_root {
                    "/".into()
                } else {
                    ".".into()
                }
            }
            Some(1) if has_root => "//".into(),
            Some(e) => path[..e].into(),
        }
    }

    pub(crate) fn join(parts: &[&str]) -> String {
        let joined = parts
            .iter()
            .filter(|p| !p.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join("/");
        if joined.is_empty() {
            ".".into()
        } else {
            normalize(&joined)
        }
    }
}

pub(crate) mod win32 {
    use super::normalize_string;

    const SEPS: [char; 2] = ['\\', '/'];
    fn sep(c: char) -> bool {
        c == '\\' || c == '/'
    }
    fn drive(c: char) -> bool {
        c.is_ascii_alphabetic()
    }

    /// `[\\/]` at the start, or `X:[\\/]`.
    pub(crate) fn is_absolute(p: &str) -> bool {
        let c: Vec<char> = p.chars().take(3).collect();
        match c.as_slice() {
            [a, ..] if sep(*a) => true,
            [a, ':', s, ..] => drive(*a) && sep(*s),
            _ => false,
        }
    }

    pub(crate) fn normalize(path: &str) -> String {
        let ch: Vec<char> = path.chars().collect();
        let len = ch.len();
        if len == 0 {
            return ".".into();
        }
        if len == 1 {
            return if sep(ch[0]) { "\\".into() } else { path.into() };
        }
        let slice = |a: usize, b: usize| ch[a..b].iter().collect::<String>();
        let mut root_end = 0;
        let mut device: Option<String> = None;
        let mut absolute = false;
        if sep(ch[0]) {
            absolute = true;
            if sep(ch[1]) {
                let mut j = 2;
                let mut last = j;
                while j < len && !sep(ch[j]) {
                    j += 1;
                }
                if j < len && j != last {
                    let first = slice(last, j);
                    last = j;
                    while j < len && sep(ch[j]) {
                        j += 1;
                    }
                    if j < len && j != last {
                        last = j;
                        while j < len && !sep(ch[j]) {
                            j += 1;
                        }
                        if j == len {
                            return format!("\\\\{first}\\{}\\", slice(last, len));
                        }
                        if j != last {
                            device = Some(format!("\\\\{first}\\{}", slice(last, j)));
                            root_end = j;
                        }
                    }
                }
            } else {
                root_end = 1;
            }
        } else if drive(ch[0]) && ch[1] == ':' {
            device = Some(slice(0, 2));
            root_end = 2;
            if len > 2 && sep(ch[2]) {
                absolute = true;
                root_end = 3;
            }
        }
        let mut tail = if root_end < len {
            normalize_string(&slice(root_end, len), !absolute, &SEPS, '\\')
        } else {
            String::new()
        };
        if tail.is_empty() && !absolute {
            tail = ".".into();
        }
        if !tail.is_empty() && sep(ch[len - 1]) {
            tail.push('\\');
        }
        match device {
            None => {
                if absolute {
                    format!("\\{tail}")
                } else {
                    tail
                }
            }
            Some(d) => {
                if absolute {
                    format!("{d}\\{tail}")
                } else {
                    format!("{d}{tail}")
                }
            }
        }
    }

    pub(crate) fn join(parts: &[&str]) -> String {
        let mut it = parts.iter().filter(|p| !p.is_empty());
        let Some(first) = it.next() else {
            return ".".into();
        };
        let mut joined = (*first).to_string();
        for p in it {
            joined.push('\\');
            joined.push_str(p);
        }
        let f: Vec<char> = first.chars().collect();
        let mut needs_replace = true;
        let mut slashes = 0;
        if sep(f[0]) {
            slashes = 1;
            if f.len() > 1 && sep(f[1]) {
                slashes = 2;
                if f.len() > 2 {
                    if sep(f[2]) {
                        slashes = 3;
                    } else {
                        needs_replace = false;
                    }
                }
            }
        }
        if needs_replace {
            let jc: Vec<char> = joined.chars().collect();
            while slashes < jc.len() && sep(jc[slashes]) {
                slashes += 1;
            }
            if slashes >= 2 {
                joined = format!("\\{}", jc[slashes..].iter().collect::<String>());
            }
        }
        normalize(&joined)
    }

    /// Node `win32.basename` without extension: last segment, trailing separators ignored,
    /// and a leading drive (`C:`) is not part of the name.
    pub(crate) fn basename(path: &str) -> String {
        let start = match path.as_bytes() {
            [a, b':', ..] if a.is_ascii_alphabetic() => 2,
            _ => 0,
        };
        let t = path[start..].trim_end_matches(SEPS);
        match t.rfind(SEPS) {
            Some(i) => t[i + 1..].into(),
            None => t.into(),
        }
    }

    /// Node `win32.extname`.
    pub(crate) fn extname(path: &str) -> String {
        let base = basename(path);
        match base.rfind('.') {
            Some(i) if i > 0 && base != ".." => base[i..].into(),
            _ => String::new(),
        }
    }
}

/// A JS regex `\w` byte (ASCII, as without the `u` flag).
pub(crate) fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// `(^|[-/])o\d`: an `OpenAI` o-series id in `s`.
pub(crate) fn has_o_series(s: &str) -> bool {
    let b = s.as_bytes();
    s.match_indices('o').any(|(i, _)| {
        i.checked_sub(1)
            .is_none_or(|p| matches!(b.get(p), Some(b'-' | b'/')))
            && b.get(i + 1).is_some_and(u8::is_ascii_digit)
    })
}

/// JS `Math.round`: halves go toward +infinity.
pub(crate) fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// `process.platform` spelling of the host OS.
pub(crate) fn host_platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    }
}

/// JS `slice(0, n)` counted in UTF-16 units, without splitting a char.
pub(crate) fn slice_utf16(s: &str, n: usize) -> &str {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > n {
            return &s[..i];
        }
    }
    s
}

/// The host's own `node:path` flavor (`path.join`, `path.resolve`, `path.sep`, ...).
/// Windows hosts: the win32 rules are applied lexically; drive-relative `resolve` is not modeled.
pub(crate) mod host {
    #[cfg(unix)]
    use super::posix as flavor;
    #[cfg(windows)]
    use super::win32 as flavor;

    pub(crate) const SEP: char = std::path::MAIN_SEPARATOR;

    pub(crate) fn is_absolute(p: &str) -> bool {
        flavor::is_absolute(p)
    }

    pub(crate) fn join(parts: &[&str]) -> String {
        flavor::join(parts)
    }

    pub(crate) fn dirname(p: &str) -> String {
        #[cfg(unix)]
        {
            super::posix::dirname(p)
        }
        #[cfg(windows)]
        {
            std::path::Path::new(p)
                .parent()
                .map_or_else(|| p.to_string(), |d| d.to_string_lossy().into_owned())
        }
    }

    /// Node `path.resolve(...parts)`: right to left until absolute, else the cwd; normalized, no trailing
    /// separator except on a root.
    pub(crate) fn resolve(parts: &[&str]) -> String {
        let mut acc = String::new();
        for p in parts.iter().rev().filter(|p| !p.is_empty()) {
            acc = if acc.is_empty() {
                (*p).to_string()
            } else {
                format!("{p}{SEP}{acc}")
            };
            if is_absolute(p) {
                break;
            }
        }
        if !is_absolute(&acc) {
            let cwd = std::env::current_dir()
                .map(|d| d.to_string_lossy().into_owned())
                .unwrap_or_default();
            acc = if acc.is_empty() {
                cwd
            } else {
                format!("{cwd}{SEP}{acc}")
            };
        }
        let n = flavor::normalize(&acc);
        let trimmed = n.trim_end_matches(SEP);
        // A root ("/" or "C:\") keeps its separator.
        if trimmed.is_empty() || (cfg!(windows) && trimmed.ends_with(':')) {
            n
        } else {
            trimmed.to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn js_number_literals() {
        assert_eq!(js_number(" 12.5 "), 12.5);
        assert_eq!(js_number(""), 0.0);
        assert_eq!(js_number(".5"), 0.5);
        assert_eq!(js_number("1e3"), 1000.0);
        assert!(js_number("0x10").is_nan());
        assert!(js_number("1_0").is_nan());
        assert!(js_number(".").is_nan());
    }

    #[test]
    fn node_path_shapes() {
        assert_eq!(posix::join(&["/a/", "../b", "c/"]), "/b/c/");
        assert_eq!(
            win32::join(&["C:\\", "System32", "x.exe"]),
            "C:\\System32\\x.exe"
        );
        assert_eq!(
            win32::join(&["\\\\srv\\share", "a", "..", "b"]),
            "\\\\srv\\share\\b"
        );
        assert_eq!(win32::basename("C:\\a\\B\\"), "B");
        assert_eq!(win32::extname("blender.exe"), ".exe");
    }
}
