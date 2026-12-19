use std::env;
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn main() {
    if env::var("TARGET").unwrap().ends_with("-windows-msvc") {
        // Declare modern Windows compatibility so a fresh copy and a subsequent launch
        // use the same loader policy. The release verifier still requires an exact match.
        let manifest = std::path::Path::new(&env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("release/windows.manifest");
        println!("cargo:rustc-link-arg-bin=lucid-relay=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bin=lucid-relay=/MANIFESTINPUT:{}", manifest.display());
    }
    // Cargo calls profiles inheriting from release "release" too. Use the actual profile
    // directory, so an optimized lab build can never advertise itself as release.
    let out = std::path::PathBuf::from(env::var_os("OUT_DIR").unwrap());
    // Cargo 1.100 split build/<package>-<hash>/out into build/<package>/<hash>/out.
    // Anchor on the build directory, never PROFILE (which also calls lab a release).
    let profile = out.ancestors().find(|dir| dir.ends_with("build"))
        .and_then(|dir| dir.parent())
        .and_then(|dir| dir.file_name())
        .and_then(|name| name.to_str())
        .expect("Cargo OUT_DIR must identify a build profile");
    println!("cargo:rustc-env=LUCID_BUILD_PROFILE={profile}");
    println!("cargo:rustc-env=LUCID_BUILD_TARGET={}", env::var("TARGET").unwrap());
    let mut features: Vec<_> = env::vars_os().filter_map(|(k, _)| {
        let key = k.to_str()?.strip_prefix("CARGO_FEATURE_")?;
        (key != "DEFAULT").then(|| key.to_ascii_lowercase().replace('_', "-"))
    }).collect();
    features.sort_unstable();
    println!("cargo:rustc-env=LUCID_BUILD_FEATURES={}", features.join(","));
    // Do not publish arbitrary compiler arguments (they can include private paths).
    // Signing accepts only the reviewed Cargo profile without extra rustflags.
    let extra = !env::var_os("CARGO_ENCODED_RUSTFLAGS").unwrap_or_default().is_empty();
    println!("cargo:rustc-env=LUCID_BUILD_EXTRA_FLAGS={extra}");
    println!("cargo:rustc-env=LUCID_BUILD_OPT={}", env::var("OPT_LEVEL").unwrap());
    // A commit can change the revision or clean bit without touching the sources.
    for path in ["Cargo.toml", "Cargo.lock", "build.rs", "src", "data", "console", "deploy", "release", "tests"] {
        println!("cargo:rerun-if-changed={path}");
    }
    for name in [Some("HEAD".to_owned()), git(&["symbolic-ref", "-q", "HEAD"])].into_iter().flatten() {
        if let Some(path) = git(&["rev-parse", "--git-path", &name]) {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    // A checkout without Git or a clean, pinned revision can run but cannot be signed.
    let rev = git(&["rev-parse", "--verify", "HEAD"]).unwrap_or_else(|| "unknown".to_owned());
    let clean = git(&["--no-optional-locks", "status", "--porcelain", "--untracked-files=normal", "--", "."]).as_deref() == Some("");
    println!("cargo:rustc-env=LUCID_BUILD_REVISION={rev}");
    println!("cargo:rustc-env=LUCID_BUILD_CLEAN={clean}");
}
