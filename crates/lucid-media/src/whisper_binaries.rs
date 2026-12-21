// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of desktop/whisper_binaries.ts: pinned whisper.cpp server bundle table and staging keep-filter.

use serde::Serialize;

pub const WHISPER_VERSION: &str = "1.9.1";

/// TS `WhisperPrebuilt | WhisperSource`, tagged by `kind`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum WhisperBinarySpec {
    Prebuilt {
        asset: &'static str,
        url: &'static str,
        sha256: &'static str,
        bytes: u64,
        member: &'static str,
    },
    Source {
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
            bytes: 9379235,
            member: "whisper-server",
        },
    ),
    (
        "linux-arm64",
        WhisperBinarySpec::Prebuilt {
            asset: "whisper-bin-ubuntu-arm64.tar.gz",
            url: "https://github.com/ggml-org/whisper.cpp/releases/download/v1.9.1/whisper-bin-ubuntu-arm64.tar.gz",
            sha256: "e0b66cd551ff6f2a28fabe3c6e89691eea037bb76833493abb9a71ca788994b3",
            bytes: 4555819,
            member: "whisper-server",
        },
    ),
    (
        "win32-x64",
        WhisperBinarySpec::Prebuilt {
            asset: "whisper-bin-x64.zip",
            url: "https://github.com/ggml-org/whisper.cpp/releases/download/v1.9.1/whisper-bin-x64.zip",
            sha256: "7d8be46ecd31828e1eb7a2ecdd0d6b314feafd82163038ab6092594b0a063539",
            bytes: 7982101,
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
    let _ = (platform, arch);
    todo!()
}

/// Which extracted archive members to keep when staging.
pub fn keep_whisper_member(basename: &str) -> bool {
    let _ = basename;
    todo!()
}
