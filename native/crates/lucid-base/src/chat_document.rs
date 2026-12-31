// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Local documents linked in chat. Parsing is purely lexical, even on a network workspace.

use std::borrow::Cow;
use std::fs;
use std::path::{Component, Path, PathBuf, Prefix};

fn document(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
        return false;
    };
    [
        "pdf", "docx", "xlsx", "pptx", "odt", "ods", "odp", "rtf", "txt", "md", "csv", "tsv",
        "json", "html", "htm", "zip", "png", "jpg", "jpeg", "gif", "webp",
    ]
    .iter()
    .any(|kind| ext.eq_ignore_ascii_case(kind))
}

// Do not use a URL parser: it would remove dot segments before we can reject them.
fn decode(raw: &str) -> Option<Cow<'_, str>> {
    if !raw.contains('%') {
        return Some(Cow::Borrowed(raw));
    }
    let mut bytes = raw.bytes();
    let mut out = Vec::with_capacity(raw.len());
    while let Some(mut b) = bytes.next() {
        if b == b'%' {
            let hi = char::from(bytes.next()?).to_digit(16)?;
            let lo = char::from(bytes.next()?).to_digit(16)?;
            b = u8::try_from(hi * 16 + lo).ok()?;
            if matches!(b, b'/' | b'\\' | b':') {
                return None;
            }
        }
        out.push(b);
    }
    // Refuse another layer of escapes, not a literal percent sign in a file name.
    if out
        .windows(3)
        .any(|w| w[0] == b'%' && w[1..].iter().all(u8::is_ascii_hexdigit))
    {
        return None;
    }
    Some(Cow::Owned(String::from_utf8(out).ok()?))
}

fn safe_name(name: &str) -> bool {
    if name.is_empty()
        || name.trim() != name
        || name.ends_with('.')
        || name.contains([':', '?', '*', '"', '<', '>', '|', '\\', '/'])
        || name.chars().any(|c| {
            c.is_control()
                || matches!(c, '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
        })
    {
        return false;
    }
    // Windows device aliases also work with extensions and spaces before the dot.
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    !["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$", "CLOCK$"]
        .iter()
        .any(|dev| stem.eq_ignore_ascii_case(dev))
        && !stem.split_at_checked(3).is_some_and(|(head, tail)| {
            (head.eq_ignore_ascii_case("COM") || head.eq_ignore_ascii_case("LPT"))
                && (matches!(tail.as_bytes(), [b'0'..=b'9']) || matches!(tail, "¹" | "²" | "³"))
        })
}

fn safe_path(path: &Path) -> bool {
    path.has_root() == path.is_absolute()
        && path.components().all(|part| match part {
            Component::Prefix(p) => match p.kind() {
                Prefix::Disk(_) => path.is_absolute(),
                Prefix::UNC(host, share) => {
                    host.to_str().is_some_and(safe_name) && share.to_str().is_some_and(safe_name)
                }
                _ => false,
            },
            Component::Normal(name) => name.to_str().is_some_and(safe_name),
            Component::ParentDir => false,
            Component::CurDir | Component::RootDir => true,
        })
}

// Only trusted roots and the result of canonicalize may carry Win32 verbatim prefixes.
fn ordinary(path: &Path) -> Option<Cow<'_, Path>> {
    if cfg!(windows) {
        let text = path.to_str()?;
        if let Some(tail) = text.strip_prefix(r"\\?\UNC\") {
            return Some(Cow::Owned(PathBuf::from(format!(r"\\{tail}"))));
        }
        if let Some(tail) = text.strip_prefix(r"\\?\") {
            return Some(Cow::Borrowed(Path::new(tail)));
        }
    }
    Some(Cow::Borrowed(path))
}

fn same_share(path: &Path, root: &Path) -> bool {
    let (Some(Component::Prefix(a)), Some(Component::Prefix(b))) =
        (path.components().next(), root.components().next())
    else {
        return false;
    };
    matches!((a.kind(), b.kind()), (Prefix::UNC(host, share), Prefix::UNC(server, volume))
        if host.eq_ignore_ascii_case(server) && share.eq_ignore_ascii_case(volume))
}

fn document_path(href: &str) -> Option<PathBuf> {
    let uri = href
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("file://"));
    let raw = if uri {
        let local = &href[7..];
        if local.starts_with("//") || local.contains('\\') {
            return None;
        }
        if let Some(drive) = local.strip_prefix('/') {
            if cfg!(windows) { drive } else { local }
        } else if cfg!(windows) {
            // Retain the two leading slashes. The trusted workspace must match this UNC share.
            &href[5..]
        } else {
            return None;
        }
    } else {
        href
    };
    if raw.contains('#') {
        return None;
    }
    let decoded = decode(raw)?;
    let text = decoded.as_ref();
    if text.ends_with(['/', '\\']) || (text.contains('\\') && text.contains('/')) {
        return None;
    }
    let unc = text.starts_with("//") || text.starts_with(r"\\");
    let rest = if unc { &text[2..] } else { text };
    if rest.contains("//") || rest.contains(r"\\") || text.ends_with('.') {
        return None;
    }
    let path = Path::new(text);
    if (uri && !path.is_absolute())
        || (unc && !cfg!(windows))
        || !document(path)
        || !safe_path(path)
    {
        return None;
    }
    Some(
        path.components()
            .filter(|c| *c != Component::CurDir)
            .collect(),
    )
}

/// Keep a supported chat document link clickable. No authority to open or probe the path.
#[must_use]
pub fn document_link(href: &str) -> bool {
    document_path(href).is_some()
}

/// Resolve a chat href for display, without accessing the filesystem. Only the UI's own trusted
/// workspace or lane may supply `root`. A proposal is not permission to open the file.
#[must_use]
pub fn proposal(href: &str, root: Option<&Path>) -> Option<PathBuf> {
    let path = document_path(href)?;
    let unc = matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::UNC(..)));
    if path.is_absolute() && !unc {
        return Some(path);
    }
    let root = ordinary(root?)?;
    if !root.is_absolute() || !safe_path(&root) {
        return None;
    }
    if unc {
        return same_share(&path, &root).then_some(path);
    }
    Some(root.join(path))
}

/// Check only the exact proposal the user just approved, immediately before desktop handoff.
/// Inspect each parent first so a redirect is not followed just to discover where it leads.
#[must_use]
pub fn confirmed_file(path: &Path) -> bool {
    if !path.is_absolute() || !document(path) || !safe_path(path) {
        return false;
    }
    let mut current = PathBuf::new();
    let mut parts = path.components().peekable();
    while let Some(part) = parts.next() {
        current.push(part);
        if !matches!(part, Component::Normal(_)) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&current) else {
            return false;
        };
        // Neither is true of a link or a junction.
        let expected = if parts.peek().is_some() {
            meta.is_dir()
        } else {
            meta.is_file()
        };
        if !expected {
            return false;
        }
    }
    same_file(path).unwrap_or(false)
}

/// Whether the system finds `path` where it says. A mapped drive (`N:`) is no redirect: only the way from its root on
/// counts. Nor is another case of the letters, which the same file answers to.
fn same_file(path: &Path) -> Option<bool> {
    let top: PathBuf = path
        .components()
        .take_while(|c| !matches!(c, Component::Normal(_)))
        .collect();
    let rest = path.strip_prefix(&top).ok()?;
    let expected = fs::canonicalize(&top).ok()?.join(rest);
    let real = fs::canonicalize(path).ok()?;
    Some(real.to_str()?.to_lowercase() == expected.to_str()?.to_lowercase())
}
