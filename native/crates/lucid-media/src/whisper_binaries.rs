// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/whisper_binaries.ts`: pinned whisper.cpp server bundle table and staging keep-filter.

use serde::Serialize;

/// Pinned whisper.cpp release tag (without the leading `v`).
pub const WHISPER_VERSION: &str = "1.9.1";

/// TS `WhisperPrebuilt | WhisperSource`, tagged by `kind`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
#[non_exhaustive]
pub enum WhisperBinarySpec {
    /// A release archive downloaded and verified by size and sha256.
    Prebuilt {
        /// Release asset file name.
        asset: &'static str,
        /// Pinned download URL.
        url: &'static str,
        /// Expected sha256 of the archive, lowercase hex.
        sha256: &'static str,
        /// Expected archive size in bytes.
        bytes: u64,
        /// Server binary name inside the archive.
        member: &'static str,
    },
    /// No prebuilt: the server is built from source.
    Source {
        /// Server binary name produced by the build.
        member: &'static str,
    },
}

/// The table keyed by `<platform>-<arch>`, in TS insertion order.
pub const WHISPER_BINARIES: [(&str, WhisperBinarySpec); 5] = [
    (
        "linux-x64",
        WhisperBinarySpec::Prebuilt {
            asset: "whisper-bin-ubuntu-x64.tar.gz",
            url: "https://github.com/ggml-org/whisper.cpp/releases/download/v1.9.1/whisper-bin-ubuntu-x64.tar.gz",
            sha256: "f3bf3b4369a99b54665b0f19b88483b30de27f25963b0414235dea03198515c5",
            bytes: 9_379_235,
            member: "whisper-server",
        },
    ),
    (
        "linux-arm64",
        WhisperBinarySpec::Prebuilt {
            asset: "whisper-bin-ubuntu-arm64.tar.gz",
            url: "https://github.com/ggml-org/whisper.cpp/releases/download/v1.9.1/whisper-bin-ubuntu-arm64.tar.gz",
            sha256: "e0b66cd551ff6f2a28fabe3c6e89691eea037bb76833493abb9a71ca788994b3",
            bytes: 4_555_819,
            member: "whisper-server",
        },
    ),
    (
        "win32-x64",
        WhisperBinarySpec::Prebuilt {
            asset: "whisper-bin-x64.zip",
            url: "https://github.com/ggml-org/whisper.cpp/releases/download/v1.9.1/whisper-bin-x64.zip",
            sha256: "7d8be46ecd31828e1eb7a2ecdd0d6b314feafd82163038ab6092594b0a063539",
            bytes: 7_982_101,
            member: "whisper-server.exe",
        },
    ),
    (
        "darwin-arm64",
        WhisperBinarySpec::Source {
            member: "whisper-server",
        },
    ),
    (
        "darwin-x64",
        WhisperBinarySpec::Source {
            member: "whisper-server",
        },
    ),
];

/// Spec for a Node platform/arch pair, or None.
pub fn whisper_binary_spec(platform: &str, arch: &str) -> Option<WhisperBinarySpec> {
    let key = format!("{platform}-{arch}");
    WHISPER_BINARIES
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, s)| s.clone())
}

/// Which extracted archive members to keep when staging.
#[expect(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "TS regexes are case-sensitive"
)]
pub fn keep_whisper_member(basename: &str) -> bool {
    if basename == "whisper-server" || basename == "whisper-server.exe" {
        return true;
    }
    let is_shared_lib = so_dylib_suffix(basename) || basename.ends_with(".dll");
    if !is_shared_lib {
        return false;
    }
    basename.starts_with("libwhisper")
        || basename.starts_with("libggml")
        || basename == "whisper.dll"
        || (basename.starts_with("ggml")
            && basename.ends_with(".dll")
            && !basename[4..basename.len() - 4].contains(['\n', '\r', '\u{2028}', '\u{2029}']))
}

/// `/\.(so|dylib)(\.[0-9]+)*$/`: strip trailing `.<digits>` groups, then require `.so` or `.dylib`.
/// Regex backtracking is irrelevant: any match ends in such a run, and stripping all groups greedily
/// still leaves the `.so`/`.dylib` (digits never contain the letters of the extension).
#[expect(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "TS regex is case-sensitive"
)]
fn so_dylib_suffix(s: &str) -> bool {
    let mut rest = s;
    loop {
        if rest.ends_with(".so") || rest.ends_with(".dylib") {
            return true;
        }
        let trimmed = rest.trim_end_matches(|c: char| c.is_ascii_digit());
        if trimmed.len() == rest.len() || !trimmed.ends_with('.') {
            return false;
        }
        rest = &trimmed[..trimmed.len() - 1];
    }
}
