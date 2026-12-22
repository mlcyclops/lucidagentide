// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of desktop/whistle_assets.ts: pinned Whistle / Needle assets, dir resolver, size-then-hash verdict.

use std::collections::HashMap;

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum WhistleAssetName {
    #[serde(rename = "needle.js")]
    NeedleJs,
    #[serde(rename = "needle.wasm")]
    NeedleWasm,
    #[serde(rename = "whistle.cact")]
    WhistleCact,
}

impl WhistleAssetName {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NeedleJs => "needle.js",
            Self::NeedleWasm => "needle.wasm",
            Self::WhistleCact => "whistle.cact",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WhistleAssetSpec {
    pub name: WhistleAssetName,
    pub url: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
}

/// The three pinned assets in order (HF resolve by commit, never a branch).
pub const WHISTLE_ASSETS: [WhistleAssetSpec; 3] = [
    WhistleAssetSpec {
        name: WhistleAssetName::NeedleJs,
        url: "https://huggingface.co/Cactus-Compute/needle3/resolve/c7c415a3d1b3d929014bc6e866d51ebb971f7089/wasm/needle.js",
        sha256: "f3f7366dcad9555b792ee519d2518f3c506038bcb2ffd179e76e850000749359",
        bytes: 62823,
    },
    WhistleAssetSpec {
        name: WhistleAssetName::NeedleWasm,
        url: "https://huggingface.co/Cactus-Compute/needle3/resolve/c7c415a3d1b3d929014bc6e866d51ebb971f7089/wasm/needle.wasm",
        sha256: "c19b9ddf9c7de4eb4f37e5f1811c5bbea9f099041d2a27284daf89789ee8523d",
        bytes: 903655,
    },
    WhistleAssetSpec {
        name: WhistleAssetName::WhistleCact,
        url: "https://huggingface.co/Cactus-Compute/whistle/resolve/b358ddadd89b7a713b5aa131f23032d3cca1b251/whistle.cact",
        sha256: "b6e02f048568ac5d01a2042556c658061e699acbc0aa2a1439f52f3d461dffeb",
        bytes: 16919407,
    },
];

/// The model pin, recorded on every measured timeline as `alignedBy.modelSha256`.
pub const WHISTLE_MODEL_SHA256: &str =
    "b6e02f048568ac5d01a2042556c658061e699acbc0aa2a1439f52f3d461dffeb";

/// TS `WhistleDirIO & { env }`.
pub struct WhistleDirIo<'a> {
    pub env: &'a HashMap<String, String>,
    pub resources_path: Option<&'a str>,
    pub staged_dir: Option<&'a str>,
    pub exists: &'a dyn Fn(&str) -> bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WhistleDirSource {
    Env,
    Bundled,
    Staged,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WhistleDir {
    pub dir: String,
    pub source: WhistleDirSource,
}

/// env LUCID_WHISTLE_DIR, then `<resourcesPath>/whistle`, then stagedDir; first dir holding all three wins.
pub fn resolve_whistle_dir(io: &WhistleDirIo) -> Option<WhistleDir> {
    let mut candidates = Vec::new();
    if let Some(d) = io.env.get("LUCID_WHISTLE_DIR").filter(|d| !d.is_empty()) {
        candidates.push(WhistleDir {
            dir: d.clone(),
            source: WhistleDirSource::Env,
        });
    }
    if let Some(r) = io.resources_path.filter(|r| !r.is_empty()) {
        candidates.push(WhistleDir {
            dir: join_path(r, "whistle"),
            source: WhistleDirSource::Bundled,
        });
    }
    if let Some(s) = io.staged_dir.filter(|s| !s.is_empty()) {
        candidates.push(WhistleDir {
            dir: s.to_string(),
            source: WhistleDirSource::Staged,
        });
    }
    candidates.into_iter().find(|c| {
        WHISTLE_ASSETS
            .iter()
            .all(|spec| (io.exists)(&join_path(&c.dir, spec.name.as_str())))
    })
}

/// TS `{ ok: true } | { ok: false; reason }`: Ok(()) or Err(reason).
pub type AssetVerdict = Result<(), String>;

/// Size first, then the caller-computed sha256 (case-insensitive).
pub fn verify_whistle_asset(
    spec: &WhistleAssetSpec,
    bytes: &[u8],
    sha256_hex: &str,
) -> AssetVerdict {
    if bytes.len() as u64 != spec.bytes {
        return Err(format!(
            "{}: size mismatch (got {} bytes, pinned {})",
            spec.name.as_str(),
            bytes.len(),
            spec.bytes
        ));
    }
    let got = sha256_hex.to_lowercase();
    if got != spec.sha256 {
        let head = |s: &str| s.chars().take(12).collect::<String>();
        return Err(format!(
            "{}: sha256 mismatch (got {}, pinned {})",
            spec.name.as_str(),
            head(&got),
            head(spec.sha256)
        ));
    }
    Ok(())
}

/// Node `path.join` (posix) as used by the resolver; exposed so tests build the same paths.
pub fn join_path(a: &str, b: &str) -> String {
    let joined = [a, b]
        .iter()
        .filter(|s| !s.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("/");
    if joined.is_empty() {
        return ".".to_string();
    }
    let absolute = joined.starts_with('/');
    let trailing = joined.ends_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for seg in joined.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|p| *p != "..") {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            s => parts.push(s),
        }
    }
    let mut out = parts.join("/");
    if out.is_empty() && !absolute {
        out.push('.');
    }
    if !out.is_empty() && trailing {
        out.push('/');
    }
    if absolute {
        out.insert(0, '/');
    }
    out
}
