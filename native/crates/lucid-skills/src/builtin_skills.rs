// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The switches of the skills LUCID ships (the settings half of `desktop/shopping_skills.ts`):
//! `lucid-skill-enabled.json` beside the settings file holds the ones turned off.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use lucid_base::atomic_file::write_atomic;
use lucid_policy::json::Value;

use crate::lock;
use crate::real_file;
use crate::skill_publish::LOCK_WAIT;

/// Every built-in skill, in the order omp lists them.
pub const BUILTIN_SKILLS: [&str; 5] = [
    "comparison-report",
    "cross-retailer-compare",
    "amazon-cart-recovery",
    "price-watch-schedule",
    "lucid-sketch",
];
const FILE: &str = "lucid-skill-enabled.json";
const MAX_BYTES: u64 = 64 * 1024;

/// The built-ins turned off, as `builtin:<name>` in [`BUILTIN_SKILLS`] order.
pub type Overrides = Vec<String>;

/// The switches in a JSON value: an object whose `builtin:<name>` keys are booleans.
///
/// # Errors
/// The value is not an object, or a built-in's switch is not a boolean.
pub fn normalize_overrides(value: Option<&Value>) -> Result<Overrides, String> {
    let Some(value @ Value::Object(_)) = value else {
        return Err("skill overrides must be an object".into());
    };
    let mut off = Vec::new();
    for name in BUILTIN_SKILLS {
        let key = format!("builtin:{name}");
        match value.get(&key) {
            None | Some(Value::Bool(true)) => {}
            Some(Value::Bool(false)) => off.push(key),
            Some(_) => return Err(format!("invalid override: {key}")),
        }
    }
    Ok(off)
}

/// The stored switches in the settings folder `state`; none when there is no file.
///
/// # Errors
/// The file is there and cannot be read or is not a set of switches.
pub fn overrides(state: &Path) -> io::Result<Overrides> {
    let file = match real_file::open(&state.join(FILE)) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let bytes = real_file::read_capped(file, MAX_BYTES)?;
    let value = Value::parse(&String::from_utf8_lossy(&bytes)).map_err(io::Error::other)?;
    normalize_overrides(Some(&value)).map_err(io::Error::other)
}

/// Stores `off`. Whether anything changed.
///
/// # Errors
/// The stored file cannot be read, or the new one cannot be written.
pub fn set_overrides(state: &Path, off: &Overrides) -> io::Result<bool> {
    fs::create_dir_all(state)?;
    let _lock = lock::writer(state, lock::SKILLS_WRITE, LOCK_WAIT)?;
    if *off == overrides(state)? {
        return Ok(false);
    }
    let entries: Vec<String> = off.iter().map(|key| format!("\"{key}\":false")).collect();
    write_atomic(
        &state.join(FILE),
        format!("{{{}}}\n", entries.join(",")).as_bytes(),
    )?;
    Ok(true)
}

/// The settings folder: that of `LUCID_GUI_SETTINGS_FILE`, else `~/.omp`.
#[must_use]
pub fn state_dir() -> Option<PathBuf> {
    match std::env::var_os("LUCID_GUI_SETTINGS_FILE").filter(|v| !v.is_empty()) {
        Some(file) => Path::new(&file).parent().map(Path::to_path_buf),
        None => Some(lucid_session::util::home_dir()?.join(".omp")),
    }
}
