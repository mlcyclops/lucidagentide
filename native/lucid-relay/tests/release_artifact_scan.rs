// The release artifact scan (contract AC-1 2.4 "No test clock in a deployable build", R3-M10, R4-H1, decision 48;
// G-AC-MEET): a shipped binary carries no test clock and no development-license path. It fails when a release
// binary contains the live check's variable name or feature marker, either development-license variable name, the
// `dev-license` marker, or the `lab-witness` marker (MR-2a 6.6: the mesh drills' lease file is never shipped).
//
// It scans every `lucid-relay` binary under target/release (or the folder in LUCID_RELEASE_ARTIFACTS, where release
// CI puts the signed binaries). The live check binary is never a release artifact: its presence there fails too.

use std::path::{Path, PathBuf};

/// The forbidden strings, split so this test's own binary does not carry them whole.
fn forbidden() -> Vec<String> {
    [["LUCID_LIVE_CHECK_", "SEAT_DAY_SECONDS"], ["lucid-live-", "check-clock"], ["LUCID_LICENSE_", "DEV"], ["LUCID_LICENSE_", "DEV_PUB"], ["lucid-dev-", "license"], ["lucid-lab-", "witness"]].iter().map(|p| p.concat()).collect()
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle)
}

/// The words found in `data`.
fn found(data: &[u8]) -> Vec<String> {
    forbidden().into_iter().filter(|w| contains(data, w.as_bytes())).collect()
}

// Do not execute an unauthenticated file just to learn its build profile.
fn has_release_identity(data: &[u8], target: &str, features: &str) -> bool {
    let marker = format!("lucid-relay-build-v1:release:{target}:{features}:end");
    (data.starts_with(b"\x7fELF") || data.starts_with(b"MZ") || data.starts_with(b"\xcf\xfa\xed\xfe"))
        && contains(data, marker.as_bytes())
}

#[test]
fn release_identity_rejects_a_wrong_target_profile_feature_or_nonprogram() {
    let data = b"\x7fELF\0lucid-relay-build-v1:release:linux:fips:end";
    assert!(has_release_identity(data, "linux", "fips"));
    assert!(!has_release_identity(data, "linux", ""));
    assert!(!has_release_identity(data, "windows", "fips"));
    assert!(!has_release_identity(&data[4..], "linux", "fips"));
    assert!(!has_release_identity(b"MZlucid-relay-build-v1:lab:linux::end", "linux", ""));
}

fn artifacts(dir: &Path, required: bool) -> std::io::Result<Vec<PathBuf>> {
    use std::io::{Error, ErrorKind};
    let rd = match std::fs::read_dir(dir) {
        Err(e) if !required && e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        other => other?,
    };
    let mut bins = Vec::new();
    for entry in rd {
        let entry = entry?;
        let p = entry.path();
        if !p.file_name().is_some_and(|s| s.to_string_lossy().starts_with("lucid-relay")) {
            continue;
        }
        // Only Cargo's known sidecars are not programs. A versioned Linux
        // executable can have a dotted suffix just like a renamed lab binary.
        if matches!(p.file_name().and_then(|n| n.to_str()), Some("lucid-relay.d" | "lucid-relay.pdb")) {
            continue;
        }
        if !entry.file_type()?.is_file() || entry.metadata()?.len() == 0 {
            return Err(Error::new(ErrorKind::InvalidData, format!("not a regular, nonempty binary: {}", p.display())));
        }
        bins.push(p);
    }
    if required && bins.is_empty() {
        return Err(Error::new(ErrorKind::NotFound, "no relay release binaries"));
    }
    Ok(bins)
}

#[test]
fn a_required_scan_rejects_missing_empty_and_unreadable_inputs() {
    let dir = std::env::temp_dir().join(format!("lucid-release-check-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    assert!(artifacts(&dir.join("missing"), true).is_err());
    assert!(artifacts(&dir, true).is_err());
    let path = dir.join("lucid-relay.exe");
    std::fs::write(&path, []).unwrap();
    assert!(artifacts(&path, true).is_err());
    assert!(artifacts(&dir, true).is_err());
    std::fs::write(&path, b"candidate").unwrap();
    assert_eq!(artifacts(&dir, true).unwrap(), [path]);
    let dotted = dir.join("lucid-relay-0.99.7");
    std::fs::write(&dotted, forbidden()[0].as_bytes()).unwrap();
    let all = artifacts(&dir, true).unwrap();
    assert!(all.contains(&dotted));
    assert!(all.iter().any(|p| !found(&std::fs::read(p).unwrap()).is_empty()));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_scan_finds_each_forbidden_string() {
    for w in forbidden() {
        let mut blob = b"\0\x7fELF padding ".to_vec();
        blob.extend_from_slice(w.as_bytes());
        blob.extend_from_slice(b" trailing");
        assert!(found(&blob).contains(&w), "{w}");
    }
    assert!(found(b"an ordinary relay binary").is_empty());
}

#[test]
fn release_binaries_carry_no_test_clock_and_no_development_license_path() {
    let supplied = std::env::var_os("LUCID_RELEASE_ARTIFACTS");
    let required = supplied.is_some() || !cfg!(debug_assertions);
    let dir = supplied.map(PathBuf::from).unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("release"));
    let bins = artifacts(&dir, required).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    if bins.is_empty() {
        eprintln!("release_artifact_scan: no release binaries under {}; build with `cargo build --release` to scan", dir.display());
        return;
    }
    for bin in bins {
        let name = bin.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
        assert!(!name.starts_with("lucid-relay-seatclock-check"), "the live check binary is never a release artifact: {}", bin.display());
        let data = std::fs::read(&bin).unwrap_or_else(|e| panic!("{}: {e}", bin.display()));
        let bad = found(&data);
        assert!(bad.is_empty(), "{} contains {bad:?}", bin.display());
        let target = env!("LUCID_BUILD_TARGET");
        let features = if cfg!(feature = "fips") { "fips" } else { "" };
        assert!(has_release_identity(&data, target, features)
                || (!required && has_release_identity(&data, target, if features.is_empty() { "fips" } else { "" })),
                "{} has no matching release identity for {target} (features: {features})", bin.display());
    }
}

/// A `--release` build with `live-check-clock` must not compile (decision 48). Slow (a full release build): run with
/// `cargo test --test release_artifact_scan -- --ignored`.
#[test]
#[ignore]
fn production_guards_reject_each_lab_feature() {
    for feature in ["live-check-clock", "dev-license", "lab-witness"] {
        let output = std::process::Command::new(env!("CARGO"))
            .args(["check", "--locked", "--release", "--features", feature, "--bin", "lucid-relay"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .expect("cargo runs");
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success() && errors.contains(&format!("error: the {feature} feature")),
                "expected the {feature} production guard, got {errors}");
    }
}
