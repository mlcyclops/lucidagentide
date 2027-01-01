// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Where installed plugins lie and how one is read: the port of `desktop/plugins/installed.ts`, with
//! `installedFilesProblem` of `desktop/plugins/runtime.ts`.
//!
//! `<root>/<id>/<version>/` holds the package, `<root>/<id>/current.json` names the version. The environment and
//! the home folder are the caller's to give.

use std::collections::HashMap;
use std::fs::{self, File};
use std::hash::BuildHasher;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use super::manifest::{
    Entry, Files, Kind, Manifest, PLUGIN_MANIFEST, safe_rel_path, valid_id, validate,
};
use super::package::hash_problem;
use crate::js::hex;

/// A variable that is set and not empty, as the TypeScript's `||` takes it.
fn named<'a, S: BuildHasher>(env: &'a HashMap<String, String, S>, name: &str) -> Option<&'a str> {
    env.get(name).map(String::as_str).filter(|v| !v.is_empty())
}

/// `dataRoot()`: `LUCID_DATA_ROOT`, else `~/.omp`.
pub fn data_root<S: BuildHasher>(env: &HashMap<String, String, S>, home: &Path) -> PathBuf {
    named(env, "LUCID_DATA_ROOT").map_or_else(|| home.join(".omp"), PathBuf::from)
}

/// `pluginsRoot()`: `LUCID_PLUGINS_DIR`, else `<data root>/plugins`.
pub fn plugins_root<S: BuildHasher>(env: &HashMap<String, String, S>, home: &Path) -> PathBuf {
    named(env, "LUCID_PLUGINS_DIR")
        .map_or_else(|| data_root(env, home).join("plugins"), PathBuf::from)
}

/// `pluginDataRoot()`: `LUCID_PLUGIN_DATA_DIR`, else `<data root>/plugin-data`.
pub fn plugin_data_root<S: BuildHasher>(env: &HashMap<String, String, S>, home: &Path) -> PathBuf {
    named(env, "LUCID_PLUGIN_DATA_DIR")
        .map_or_else(|| data_root(env, home).join("plugin-data"), PathBuf::from)
}

/// `pluginDataDir(id)`: the plugin's own writable folder, which no update removes.
pub fn plugin_data_dir<S: BuildHasher>(
    env: &HashMap<String, String, S>,
    home: &Path,
    id: &str,
) -> PathBuf {
    plugin_data_root(env, home).join(id)
}

/// Where an install came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS type")]
pub enum Source {
    /// The store's signed download.
    Catalog,
    /// A file the user picked.
    Private,
}

/// The installed, current version of a plugin.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the shared record")]
pub struct Installed {
    /// Validated again at this read.
    pub manifest: Manifest,
    /// The version folder.
    pub dir: PathBuf,
    /// As the pointer has it, "" when it has none.
    pub installed_at: String,
    /// A trusted publisher signed the package.
    pub signed: bool,
    /// Which one.
    pub key_id: Option<String>,
    /// Store or file.
    pub source: Source,
}

/// JavaScript's truthiness of a parsed value.
fn truthy(v: &Value) -> bool {
    lucid_session::util::truthy(v)
}

/// `readInstalled`: `None` when `id` is not installed under `root`, or cannot be read back.
pub fn read_installed(root: &Path, id: &str) -> Option<Installed> {
    if !valid_id(id) {
        return None;
    }
    let folder = root.join(id);
    let pointer = read_json(&folder.join("current.json"))?;
    if pointer.get("id").and_then(Value::as_str) != Some(id) {
        return None;
    }
    let version = pointer.get("version").and_then(Value::as_str)?;
    // Checked before it is joined: a version the manifest rules refuse could not match below either.
    if !super::manifest::valid_version(version) {
        return None;
    }
    // Rebuilt from its parts here and below, as `path.join` of the TypeScript engine writes it: one kind of separator
    // on Windows.
    let dir: PathBuf = folder.join(version).components().collect();
    let manifest = validate(read_json(&dir.join(PLUGIN_MANIFEST))?, Files::Required).ok()?;
    if manifest.id != id || manifest.version != version {
        return None;
    }
    let installed_at = match pointer.get("installedAt") {
        None | Some(Value::Null) => String::new(),
        Some(v) => lucid_session::util::js_string(v),
    };
    Some(Installed {
        manifest,
        dir,
        installed_at,
        signed: pointer.get("signed").is_some_and(truthy),
        key_id: pointer
            .get("keyId")
            .and_then(Value::as_str)
            .map(str::to_owned),
        // A pointer without a source is from the time the store was the only way.
        source: if pointer.get("source").and_then(Value::as_str) == Some("private") {
            Source::Private
        } else {
            Source::Catalog
        },
    })
}

/// `JSON.parse(readFileSync(path, "utf8"))`, `None` when either fails.
fn read_json(path: &Path) -> Option<Value> {
    let bytes = fs::read(path).ok()?;
    lucid_base::json::parse(&String::from_utf8_lossy(&bytes)).ok()
}

/// `listInstalled`: every plugin that reads back, by folder name.
pub fn list_installed(root: &Path) -> Vec<Installed> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    names.sort_unstable();
    names
        .iter()
        .filter_map(|n| read_installed(root, n))
        .collect()
}

/// The SHA-256 of the regular file at `path`.
fn file_sha256(path: &Path) -> io::Result<String> {
    // A pipe would block, so the kind is asked before the open.
    if !fs::metadata(path)?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    let mut chunk = vec![0; 64 * 1024];
    loop {
        match file.read(&mut chunk) {
            Ok(0) => return Ok(hex(&hash.finalize())),
            Ok(n) => hash.update(chunk.get(..n).unwrap_or_default()),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

/// `installedFilesProblem`: the first installed file that no longer matches its SHA-256 of the signed manifest,
/// else the first that is gone. `None` when every one is as signed.
pub fn installed_files_problem(installed: &Installed) -> Option<String> {
    let manifest = &installed.manifest;
    let present = manifest
        .files_in_order()
        .into_iter()
        .filter_map(|name| Some((name, file_sha256(&installed.dir.join(name)).ok()?)));
    hash_problem(manifest, present)
}

/// The file name of a world's kept package.
pub fn world_package_name(id: &str, version: &str) -> String {
    format!("{id}-{version}.lplugin.zip")
}

/// `<root>/<id>/<id>-<version>.lplugin.zip`: the signed package as it came, outside the version folder.
pub fn world_package_path(root: &Path, id: &str, version: &str) -> PathBuf {
    root.join(id).join(world_package_name(id, version))
}

/// One world of `GET /api/worlds`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "the wire record")]
pub struct InstalledWorld {
    /// Its plugin id.
    pub id: String,
    /// Its version.
    pub version: String,
    /// For the user.
    pub name: String,
    /// The same origin URL of its module.
    pub module: String,
    /// The world API it was made for.
    pub api_version: u16,
    /// When.
    pub installed_at: String,
}

/// `listInstalledWorlds`.
pub fn list_installed_worlds(root: &Path) -> Vec<InstalledWorld> {
    list_installed(root)
        .into_iter()
        .filter_map(|p| {
            let m = p.manifest;
            let Entry::World {
                module,
                api_version,
            } = m.entry
            else {
                return None;
            };
            Some(InstalledWorld {
                module: format!("/worlds/{}/{}/{module}", m.id, m.version),
                id: m.id,
                version: m.version,
                name: m.name,
                api_version,
                installed_at: p.installed_at,
            })
        })
        .collect()
}

/// The only file types a world serves, by extension.
fn world_content_type(rel: &str) -> Option<&'static str> {
    let base = rel.rsplit('/').next().unwrap_or(rel);
    // `extname`: a leading dot starts no extension.
    let dot = base.rfind('.').filter(|&at| at > 0)?;
    Some(match base.get(dot..)?.to_lowercase().as_str() {
        ".js" => "text/javascript; charset=utf-8",
        ".json" => "application/json; charset=utf-8",
        ".png" => "image/png",
        ".webp" => "image/webp",
        ".svg" => "image/svg+xml",
        ".jpg" => "image/jpeg",
        ".ktx2" => "application/octet-stream",
        _ => return None,
    })
}

/// `decodeURIComponent`, `None` where it throws.
fn decode_component(s: &str) -> Option<String> {
    let mut bytes = s.bytes();
    let mut out = Vec::with_capacity(s.len());
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let digit = |b: u8| char::from(b).to_digit(16);
        let high = digit(bytes.next()?)?;
        let low = digit(bytes.next()?)?;
        out.push(u8::try_from(high * 16 + low).ok()?);
    }
    String::from_utf8(out).ok()
}

/// `resolveWorldAsset`: the file and content type of `/worlds/<id>/<version>/<path>`, or `None` (404). Only a
/// world, only its current version, only a safe path the signed `files` list has, only the served types.
pub fn resolve_world_asset(root: &Path, pathname: &str) -> Option<(PathBuf, &'static str)> {
    let rest = pathname.strip_prefix("/worlds/")?;
    let (id, rest) = rest.split_once('/')?;
    let (version, path) = rest.split_once('/')?;
    let units = lucid_session::util::len_utf16;
    if !valid_id(id)
        || !(1..=60).contains(&units(version))
        || !(1..=400).contains(&units(path))
        || path.contains(['\n', '\r', '\u{2028}', '\u{2029}'])
    {
        return None;
    }
    let rel = decode_component(path)?;
    if !safe_rel_path(&rel) {
        return None;
    }
    let content_type = world_content_type(&rel)?;
    let p = read_installed(root, id)?;
    if p.manifest.kind != Kind::World
        || p.manifest.version != version
        || !p.manifest.files.contains_key(&rel)
    {
        return None;
    }
    Some((p.dir.join(rel).components().collect(), content_type))
}
