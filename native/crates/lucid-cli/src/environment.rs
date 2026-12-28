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
    if let Some(name) = twice(&vars) {
        let name = name.as_encoded_bytes().escape_ascii();
        return Some(format!(
            "the environment holds {name} twice with different values, so what it is set to is not certain"
        ));
    }
    let name = bare(&block())?.escape_ascii().to_string();
    Some(format!(
        "the environment holds {name} without \"=\", so what it is set to is not certain"
    ))
}

/// The first name of `vars` that comes again with another value.
fn twice(vars: &[(OsString, OsString)]) -> Option<&OsStr> {
    let mut first = HashMap::new();
    vars.iter()
        .find(|(name, value)| *first.entry(name).or_insert(value) != value)
        .map(|(name, _)| name.as_os_str())
}

/// The first entry of an environment `block`, its entries ended by a zero byte, that has no `=`. An empty
/// entry names nothing.
fn bare(block: &[u8]) -> Option<&[u8]> {
    block
        .split(|b| *b == 0)
        .find(|entry| !entry.is_empty() && !entry.contains(&b'='))
}

/// The entries of this process's environment as the system holds them, each ended by a zero byte. Empty when
/// they cannot be read: then only what `vars_os` shows is judged.
#[cfg(target_os = "linux")]
fn block() -> Vec<u8> {
    std::fs::read("/proc/self/environ").unwrap_or_default()
}

#[cfg(target_os = "macos")]
fn block() -> Vec<u8> {
    let mut block = Vec::new();
    // SAFETY: the function takes nothing and gives the address of this process's `environ`.
    let environ = unsafe { libc::_NSGetEnviron() };
    // SAFETY: that address is valid, and nothing in this program changes the environment.
    let mut at = unsafe { *environ };
    while !at.is_null() {
        // SAFETY: `at` is inside the array, which ends in null and has not been passed yet.
        let entry = unsafe { *at };
        if entry.is_null() {
            break;
        }
        // SAFETY: each entry is a string that ends in a zero byte and lives as long as the process.
        let entry = unsafe { std::ffi::CStr::from_ptr(entry) };
        block.extend_from_slice(entry.to_bytes_with_nul());
        // SAFETY: the entry here was not null, so the array has one more element.
        at = unsafe { at.add(1) };
    }
    block
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn block() -> Vec<u8> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pairs.iter().map(|(n, v)| (n.into(), v.into())).collect()
    }

    #[test]
    fn a_name_twice_counts_only_with_another_value() {
        assert_eq!(twice(&vars(&[("A", "1"), ("B", "1"), ("A", "1")])), None);
        let other = vars(&[("A", "1"), ("B", "1"), ("A", "")]);
        assert_eq!(twice(&other), Some(OsStr::new("A")));
    }

    #[test]
    fn an_entry_without_an_equals_sign_is_found_and_an_empty_one_is_not() {
        assert_eq!(bare(b"A=1\0\0B=\0=C\0"), None);
        assert_eq!(bare(b"A=1\0NAME\0"), Some(&b"NAME"[..]));
        assert_eq!(bare(b""), None);
    }
}
