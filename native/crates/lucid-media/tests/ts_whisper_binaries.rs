// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/whisper_binaries.test.ts` (11 tests; the last 4 exercise `whisper_manager::resolve_whisper_bin`)
//! plus `char_` tests.
use std::collections::HashMap;

use lucid_media::whisper_binaries::*;
use lucid_media::whisper_manager::{BinResolveIo, BinSource, ResolvedBin, resolve_whisper_bin};

fn is_hex64(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[test]
fn ts_whisper_binaries_windows_x64_the_pinned_verified_release_asset() {
    let s = whisper_binary_spec("win32", "x64");
    let Some(WhisperBinarySpec::Prebuilt {
        asset,
        url,
        sha256,
        bytes,
        member,
    }) = s
    else {
        panic!("expected prebuilt, got {s:?}")
    };
    assert_eq!(member, "whisper-server.exe");
    assert_eq!(asset, "whisper-bin-x64.zip");
    assert_eq!(
        sha256,
        "7d8be46ecd31828e1eb7a2ecdd0d6b314feafd82163038ab6092594b0a063539"
    );
    assert_eq!(bytes, 7_982_101);
    assert!(url.contains(&format!("/v{WHISPER_VERSION}/")));
}

#[test]
fn ts_whisper_binaries_linux_x64_arm64_pinned_prebuilt_tarballs_server_member_is_whisper_server() {
    for arch in ["x64", "arm64"] {
        let s = whisper_binary_spec("linux", arch);
        let Some(WhisperBinarySpec::Prebuilt {
            asset,
            sha256,
            member,
            ..
        }) = s
        else {
            panic!("expected prebuilt, got {s:?}")
        };
        assert_eq!(member, "whisper-server");
        assert!(asset.contains("ubuntu"));
        assert!(is_hex64(sha256));
    }
}

#[test]
fn ts_whisper_binaries_macos_build_from_source_no_prebuilt_server_asset_exists_upstream() {
    assert!(matches!(
        whisper_binary_spec("darwin", "arm64"),
        Some(WhisperBinarySpec::Source { .. })
    ));
    assert!(matches!(
        whisper_binary_spec("darwin", "x64"),
        Some(WhisperBinarySpec::Source { .. })
    ));
}

#[test]
fn ts_whisper_binaries_unknown_platform_arch_null() {
    assert_eq!(whisper_binary_spec("aix", "ppc"), None);
    assert_eq!(whisper_binary_spec("win32", "arm64"), None);
}

#[test]
fn ts_whisper_binaries_keeps_the_server_binary_on_every_platform() {
    assert!(keep_whisper_member("whisper-server"));
    assert!(keep_whisper_member("whisper-server.exe"));
}

#[test]
fn ts_whisper_binaries_keeps_whisper_ggml_shared_libs_across_so_dylib_dll_versioned_symlinks() {
    let keep = [
        "libwhisper.so",
        "libwhisper.so.1",
        "libwhisper.so.1.9.1",
        "libggml.so",
        "libggml.so.0",
        "libggml.so.0.15.1",
        "libggml-base.so.0.15.1",
        "libggml-cpu-haswell.so",
        "libggml-cpu-zen4.so",
        "libggml-cpu-x64.so",
        "libwhisper.1.9.1.dylib",
        "libwhisper.dylib",
        "libggml-metal.0.16.0.dylib",
        "libggml-cpu.0.16.0.dylib",
        "whisper.dll",
        "ggml.dll",
        "ggml-base.dll",
        "ggml-cpu-alderlake.dll",
    ];
    for m in keep {
        assert!(keep_whisper_member(m), "{m}");
    }
}

#[test]
fn ts_whisper_binaries_drops_the_other_binaries_libs_the_archives_ship() {
    let drop = [
        "whisper-cli",
        "main",
        "whisper-bench",
        "whisper-quantize",
        "test-vad",
        "test-vad-full",
        "parakeet-cli",
        "libparakeet.so",
        "libparakeet.so.1.9.1",
        "whisper-cli.exe",
        "main.exe",
        "stream.exe",
        "wchess.exe",
        "SDL2.dll",
        "parakeet.dll",
        "LICENSE",
        "test-common-utf8",
    ];
    for m in drop {
        assert!(!keep_whisper_member(m), "{m}");
    }
}

fn no_which(_: &str) -> Option<String> {
    None
}

#[test]
fn ts_whisper_binaries_finds_the_binary_bundled_under_resources_whisper() {
    let env = HashMap::new();
    let exists = |p: &str| p == "/App/Contents/Resources/whisper/whisper-server";
    let io = BinResolveIo {
        env: &env,
        exists: &exists,
        which: &no_which,
        resources_path: Some("/App/Contents/Resources"),
        staged_dir: None,
        platform: "darwin",
    };
    assert_eq!(
        resolve_whisper_bin(&io),
        Some(ResolvedBin {
            path: "/App/Contents/Resources/whisper/whisper-server".into(),
            source: BinSource::Bundled
        })
    );
}

#[test]
fn ts_whisper_binaries_uses_whisper_server_exe_under_the_bundle_on_windows() {
    let env = HashMap::new();
    let exists = |p: &str| p == "C:/res/whisper/whisper-server.exe";
    let io = BinResolveIo {
        env: &env,
        exists: &exists,
        which: &no_which,
        resources_path: Some("C:/res"),
        staged_dir: None,
        platform: "win32",
    };
    let r = resolve_whisper_bin(&io);
    assert_eq!(r.as_ref().map(|r| r.source), Some(BinSource::Bundled));
    assert_eq!(
        r.map(|r| r.path).as_deref(),
        Some("C:/res/whisper/whisper-server.exe")
    );
}

#[test]
fn ts_whisper_binaries_an_explicit_lucid_whisper_bin_still_wins_over_the_bundle() {
    let env: HashMap<String, String> = [(
        "LUCID_WHISPER_BIN".to_string(),
        "/custom/whisper-server".to_string(),
    )]
    .into();
    let io = BinResolveIo {
        env: &env,
        exists: &|_| true,
        which: &no_which,
        resources_path: Some("/App/Contents/Resources"),
        staged_dir: None,
        platform: "darwin",
    };
    assert_eq!(
        resolve_whisper_bin(&io),
        Some(ResolvedBin {
            path: "/custom/whisper-server".into(),
            source: BinSource::Env
        })
    );
}

#[test]
fn ts_whisper_binaries_no_env_no_bundle_nothing_on_path_null_the_ui_then_offers_guided_setup() {
    let env = HashMap::new();
    let io = BinResolveIo {
        env: &env,
        exists: &|_| false,
        which: &no_which,
        resources_path: None,
        staged_dir: None,
        platform: "darwin",
    };
    assert_eq!(resolve_whisper_bin(&io), None);
}

#[test]
fn char_whisper_binaries_table_order_and_lookup_is_exact_key() {
    let keys: Vec<&str> = WHISPER_BINARIES.iter().map(|(k, _)| *k).collect();
    assert_eq!(
        keys,
        [
            "linux-x64",
            "linux-arm64",
            "win32-x64",
            "darwin-arm64",
            "darwin-x64"
        ]
    );
    // the lookup key is "<platform>-<arch>"; exact and case-sensitive
    assert_eq!(whisper_binary_spec("linux-x64", ""), None);
    assert_eq!(whisper_binary_spec("linux", "x64-"), None);
    assert_eq!(whisper_binary_spec("Linux", "x64"), None);
    assert_eq!(whisper_binary_spec("", ""), None);
    assert_eq!(
        whisper_binary_spec("darwin", "arm64"),
        Some(WhisperBinarySpec::Source {
            member: "whisper-server"
        })
    );
}

#[test]
fn char_whisper_binaries_keep_filter_edge_cases() {
    // a bare ".so" / ".dll" suffix alone is a shared lib, but the name still has to match a prefix
    assert!(!keep_whisper_member(".so"));
    assert!(!keep_whisper_member(""));
    // "libwhisper" prefix is enough, even for odd names
    assert!(keep_whisper_member("libwhisperX.so"));
    // ggml dll match is case-sensitive; uppercase DLL is not a shared lib
    assert!(!keep_whisper_member("ggml.DLL"));
    assert!(!keep_whisper_member("GGML.dll"));
    // version suffix after .so must be dot-number groups only
    assert!(!keep_whisper_member("libggml.so.1a"));
    assert!(keep_whisper_member("libggml.so.1.2.3.4"));
    // dylib with versions after the extension also counts
    assert!(keep_whisper_member("libggml.dylib.2"));
    // a path is not a basename: prefix check fails
    assert!(!keep_whisper_member("lib/libggml.so"));
    assert!(!keep_whisper_member("whisper-server.app"));
}
