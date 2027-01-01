// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The environment this program was started with, judged before anything reads from it.
//!
//! A shell passes each name once, with a `=`. A block built by hand need not, and then the readers disagree:
//! Bun takes the last of a name that is there twice and reads an entry without `=` as an empty value, where
//! Rust's `var_os` takes the first and `vars_os` leaves such an entry out. Nothing is started with such a block.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};

/// Why nothing is started with the environment of this process, if so. The sentence names the variable and
/// never a value of it.
pub(crate) fn refusal() -> Option<String> {
    let vars: Vec<_> = std::env::vars_os().collect();
    // Windows takes a name in any case: two that differ only in case are one variable to the readers there.
    let key = if cfg!(windows) {
        OsStr::to_ascii_uppercase
    } else {
        OsStr::to_os_string
    };
    if let Some(name) = twice(&vars, key) {
        let name = name.as_encoded_bytes().escape_ascii();
        return Some(format!(
            "the environment holds {name} twice with different values, so what it is set to is not certain"
        ));
    }
    let name = bare(entries())?.escape_ascii().to_string();
    Some(format!(
        "the environment holds {name} without \"=\", so what it is set to is not certain"
    ))
}

/// The first name of `vars` that comes again with another value; `key` gives names of one variable the same key.
fn twice(vars: &[(OsString, OsString)], key: fn(&OsStr) -> OsString) -> Option<&OsStr> {
    let mut first = HashMap::new();
    vars.iter()
        .find(|(name, value)| *first.entry(key(name)).or_insert(value) != value)
        .map(|(name, _)| name.as_os_str())
}

/// The first of `entries` that has no `=`. An empty entry names nothing.
fn bare<'a>(mut entries: impl Iterator<Item = &'a [u8]>) -> Option<&'a [u8]> {
    entries.find(|entry| !entry.is_empty() && !entry.contains(&b'='))
}

/// The entries of this process's environment as the system holds them. Read from `environ` itself and not from
/// `/proc`, whose files a program that may be run but not read cannot open.
#[cfg(unix)]
fn entries() -> impl Iterator<Item = &'static [u8]> {
    unsafe extern "C" {
        static mut environ: *const *const std::ffi::c_char;
    }
    // SAFETY: the C library's pointer to the entries of this process. This is read before the program starts a
    // thread, and nothing in it changes the environment.
    let mut at = unsafe { environ };
    std::iter::from_fn(move || {
        if at.is_null() {
            return None;
        }
        // SAFETY: the array ends in null, which `at` has not passed.
        let entry = unsafe { *at };
        if entry.is_null() {
            return None;
        }
        // SAFETY: the entry here was not null, so the array has one more element.
        at = unsafe { at.add(1) };
        // SAFETY: each entry is a string that ends in a zero byte and lives as long as the process.
        Some(unsafe { std::ffi::CStr::from_ptr(entry) }.to_bytes())
    })
}

/// Windows: only the names that are there twice are judged.
#[cfg(not(unix))]
fn entries() -> impl Iterator<Item = &'static [u8]> {
    std::iter::empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pairs.iter().map(|(n, v)| (n.into(), v.into())).collect()
    }

    #[test]
    fn a_name_twice_counts_only_with_another_value() {
        assert_eq!(
            twice(
                &vars(&[("A", "1"), ("B", "1"), ("A", "1")]),
                OsStr::to_os_string
            ),
            None
        );
        let other = vars(&[("A", "1"), ("B", "1"), ("A", "")]);
        assert_eq!(twice(&other, OsStr::to_os_string), Some(OsStr::new("A")));
        let cases = vars(&[("Path", "1"), ("PATH", "2")]);
        assert_eq!(twice(&cases, OsStr::to_os_string), None);
        assert_eq!(
            twice(&cases, OsStr::to_ascii_uppercase),
            Some(OsStr::new("PATH"))
        );
    }

    #[test]
    fn an_entry_without_an_equals_sign_is_found_and_an_empty_one_is_not() {
        let found = |entries: &[&'static str]| bare(entries.iter().map(|e| e.as_bytes()));
        assert_eq!(found(&["A=1", "", "B=", "=C"]), None);
        assert_eq!(found(&["A=1", "NAME"]), Some(&b"NAME"[..]));
        assert_eq!(found(&[]), None);
    }
}
