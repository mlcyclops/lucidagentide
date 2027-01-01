// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `cargo xtask release-check <folder> <version> [--unsigned-windows]`: whether `folder` holds exactly the files
//! of the release `version`, ready to upload. It looks at the version itself, the names, the sizes,
//! `SHA256SUMS.txt`, the feed files against the packages, the version inside every package, that a signature is
//! there, and that the Windows files are signed with the publisher's certificate. Whether a signature holds is for
//! the system to say: `verify-win-signatures.ps1` asks Windows.
//!
//! Runs on 64-bit Linux with `bsdtar` (libarchive-tools): the `AppImage` is asked to unpack the one file itself.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::UNIX_EPOCH;

use sha2::{Digest as _, Sha256};

use crate::package::feed;

mod msi;

/// The last release of the Electron app: every release of the Rust app is above it.
const LAST_ELECTRON: (u64, u64, u64) = (2, 8, 4);
/// Whose certificate signs a released Windows file (`win-signing.cjs`, `verify-win-signatures.ps1`): the installed
/// app takes no update signed by another.
const PUBLISHER: &str = "TECHLEAD 187 LLC";
const FEEDS: [&str; 3] = ["latest.yml", "latest-mac.yml", "latest-linux.yml"];
const SUMS: &str = "SHA256SUMS.txt";
/// Less than this is no package of the app: each holds Bun, Python and omp.
const SMALLEST: u64 = 20 << 20;
const VERSION_TS: &str = "desktop/version.ts";

/// The one file `member` out of a package: under `Contents/` of the Mac app, else under the app's folder.
type Inside = dyn Fn(&Path, &str) -> Result<Vec<u8>, String>;

/// Whether the Windows files must carry a signature.
#[derive(Clone, Copy)]
enum Windows {
    Signed,
    MayBeUnsigned,
}

/// The names of the packages of `version`.
fn packages(version: &str) -> [String; 6] {
    [
        "LucidAgent-Setup.exe".to_owned(),
        format!("LucidAgent-{version}-x64.msi"),
        "LucidAgent-mac-arm64.zip".to_owned(),
        "LucidAgent-x86_64.AppImage".to_owned(),
        format!("lucidagentide-desktop_{version}_amd64.deb"),
        format!("lucidagentide-desktop-{version}.x86_64.rpm"),
    ]
}

#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a CLI reports on the terminal"
)]
pub(crate) fn release_check(args: impl Iterator<Item = OsString>) -> ExitCode {
    let mut windows = Windows::Signed;
    let args: Vec<_> = args
        .filter(|a| {
            let flag = a == "--unsigned-windows";
            if flag {
                windows = Windows::MayBeUnsigned;
            }
            !flag
        })
        .collect();
    let [folder, version] = args.as_slice() else {
        eprintln!("usage: cargo xtask release-check <folder> <version> [--unsigned-windows]");
        return ExitCode::from(2);
    };
    let Some(version) = version.to_str() else {
        eprintln!("the version is not text");
        return ExitCode::from(2);
    };
    match check(Path::new(folder), version, windows, SMALLEST, &inside) {
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
        Ok(problems) if problems.is_empty() => {
            println!("release {version}: the files are complete and agree");
            ExitCode::SUCCESS
        }
        Ok(problems) => {
            for problem in &problems {
                eprintln!("- {problem}");
            }
            eprintln!(
                "release {version}: {} problem(s), upload nothing",
                problems.len()
            );
            ExitCode::FAILURE
        }
    }
}

/// Everything that is wrong with the files in `folder`. `Err`: the folder cannot be read at all.
fn check(
    folder: &Path,
    version: &str,
    windows: Windows,
    smallest: u64,
    inside: &Inside,
) -> Result<Vec<String>, String> {
    let mut problems = Vec::new();
    if !above_electron(version) {
        let (a, b, c) = LAST_ELECTRON;
        problems.push(format!(
            "version {version} is not above {a}.{b}.{c}, the last release of the Electron app"
        ));
    }
    let packages = packages(version);
    let mut there = BTreeMap::new();
    let entries = fs::read_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", folder.display()))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let meta = entry.metadata().map_err(|e| format!("{name}: {e}"))?;
        let known = name == SUMS || FEEDS.contains(&name.as_str()) || packages.contains(&name);
        if !known || !meta.is_file() {
            problems.push(format!("{name} is no file of release {version}"));
            continue;
        }
        there.insert(name, (entry.path(), meta.len()));
    }
    for name in packages
        .iter()
        .map(String::as_str)
        .chain(FEEDS)
        .chain([SUMS])
    {
        if !there.contains_key(name) {
            problems.push(format!("{name} is missing"));
        }
    }
    let present: Vec<(&str, &PathBuf)> = packages
        .iter()
        .filter_map(|name| Some((name.as_str(), &there.get(name)?.0)))
        .collect();
    for name in &packages {
        if let Some((_, size)) = there.get(name)
            && *size < smallest
        {
            problems.push(format!("{name} has {size} bytes, too few for a package"));
        }
    }
    sums(&there, &mut problems);
    feeds(&there, &present, version, &mut problems);
    for (name, path) in present {
        versions(name, path, version, windows, inside, &mut problems);
    }
    Ok(problems)
}

fn above_electron(version: &str) -> bool {
    let mut parts = version.split('.').map(|part| part.parse::<u64>().ok());
    let mut next = || parts.next().flatten();
    let three = (next(), next(), next());
    matches!(three, (Some(a), Some(b), Some(c)) if (a, b, c) > LAST_ELECTRON)
        && parts.next().is_none()
}

/// `SHA256SUMS.txt` names every other file once, with its hash.
fn sums(there: &BTreeMap<String, (PathBuf, u64)>, problems: &mut Vec<String>) {
    let Some((path, _)) = there.get(SUMS) else {
        return;
    };
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => return problems.push(format!("{SUMS}: {e}")),
    };
    let mut listed = BTreeMap::new();
    for line in text.lines() {
        match line.split_once("  ") {
            Some((hash, name)) if listed.insert(name, hash).is_none() => {}
            _ => problems.push(format!("{SUMS}: cannot take the line {line:?}")),
        }
    }
    for (name, (path, _)) in there.iter().filter(|(name, _)| *name != SUMS) {
        let Some(said) = listed.remove(name.as_str()) else {
            problems.push(format!("{SUMS} does not name {name}"));
            continue;
        };
        match sha256(path) {
            Ok(hash) if hash == said => {}
            Ok(_) => problems.push(format!("{SUMS}: {name} has another hash")),
            Err(e) => problems.push(format!("{name}: {e}")),
        }
    }
    for name in listed.keys() {
        problems.push(format!("{SUMS} names {name}, which is not there"));
    }
}

fn sha256(path: &Path) -> std::io::Result<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut fs::File::open(path)?, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

/// Each feed file is what the packaging writes for these packages, the release date aside.
fn feeds(
    there: &BTreeMap<String, (PathBuf, u64)>,
    present: &[(&str, &PathBuf)],
    version: &str,
    problems: &mut Vec<String>,
) {
    let files: Vec<PathBuf> = present.iter().map(|(_, path)| (*path).clone()).collect();
    let want = match feed::texts(&files, version, UNIX_EPOCH) {
        Ok(want) => want,
        Err(e) => return problems.push(e),
    };
    let lines = |text: &str| -> Vec<String> {
        text.lines()
            .filter(|line| !line.starts_with("releaseDate:"))
            .map(str::to_owned)
            .collect()
    };
    for (name, want) in want {
        let Some((path, _)) = there.get(name) else {
            continue;
        };
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) => {
                problems.push(format!("{name}: {e}"));
                continue;
            }
        };
        // The old updater reads all but `appImage`: an AppImage there reaches systems it cannot run on.
        if name == "latest-linux.yml"
            && text
                .split("appImage:")
                .next()
                .is_some_and(|old| old.contains(".AppImage"))
        {
            problems.push(format!("{name} offers the AppImage to 2.8.4"));
        }
        let (have, want) = (lines(&text), lines(&want));
        if have != want {
            let at = have.iter().zip(&want).take_while(|(a, b)| a == b).count();
            problems.push(format!(
                "{name} does not match the packages: line {} is {:?}, not {:?}",
                at + 1,
                have.get(at).map_or("", String::as_str),
                want.get(at).map_or("", String::as_str),
            ));
        }
    }
}

/// The version inside one package, and its signature where it has one.
fn versions(
    name: &str,
    path: &Path,
    version: &str,
    windows: Windows,
    inside: &Inside,
    problems: &mut Vec<String>,
) {
    let mut says = |member: &str, needle: &str| match inside(path, member) {
        Ok(text) if holds(&text, needle.as_bytes()) => {}
        Ok(_) => problems.push(format!("{name}: {member} does not say version {version}")),
        Err(e) => problems.push(format!("{name}: {e}")),
    };
    let ts = format!("APP_VERSION = \"{version}\"");
    match path.extension().and_then(|e| e.to_str()) {
        Some("zip") => {
            says(&format!("Resources/repo/{VERSION_TS}"), &ts);
            says("Info.plist", &format!("<string>{version}</string>"));
            if let Err(e) = inside(path, "_CodeSignature/CodeResources") {
                problems.push(format!("{name} has no signature: {e}"));
            }
        }
        Some(kind @ ("exe" | "msi")) => {
            let bytes = match fs::read(path) {
                Ok(bytes) => bytes,
                Err(e) => return problems.push(format!("{name}: {e}")),
            };
            let (found, want, signature) = if kind == "exe" {
                let Some(program) = pe(&bytes) else {
                    return problems.push(format!("{name} is no Windows program"));
                };
                let want = format!("{version}.0");
                (program.version, want, program.signature.to_vec())
            } else {
                let Some(msi) = msi::Msi::open(&bytes) else {
                    return problems.push(format!("{name} is no MSI"));
                };
                (
                    msi.property("ProductVersion"),
                    version.to_owned(),
                    msi.signature().unwrap_or_default(),
                )
            };
            if found.as_deref() != Some(want.as_str()) {
                let found = found.as_deref().unwrap_or("none");
                problems.push(format!("{name} has version {found}, not {want}"));
            }
            if signature.is_empty() {
                if matches!(windows, Windows::Signed) {
                    problems.push(format!("{name} is not signed"));
                }
            } else if !names_publisher(&signature) {
                problems.push(format!(
                    "{name} is signed, but not by {PUBLISHER} (a test certificate?)"
                ));
            }
        }
        _ => says(&format!("resources/repo/{VERSION_TS}"), &ts),
    }
}

fn holds(bytes: &[u8], needle: &[u8]) -> bool {
    bytes.windows(needle.len()).any(|at| at == needle)
}

/// Whether a certificate in this signature is issued to `PUBLISHER`: a common name (OID 2.5.4.3) of that text, as
/// `UTF8String` or `PrintableString`.
/// ponytail: that this certificate made the signature, and that it holds, is for Windows to say.
fn names_publisher(signature: &[u8]) -> bool {
    signature.windows(7 + PUBLISHER.len()).any(|at| {
        at.starts_with(&[0x06, 0x03, 0x55, 0x04, 0x03])
            && matches!(at[5], 0x0c | 0x13)
            && usize::from(at[6]) == PUBLISHER.len()
            && at[7..] == *PUBLISHER.as_bytes()
    })
}

/// What a Windows program says about itself.
struct Program<'a> {
    /// The product version of the version resource, `a.b.c.d`.
    version: Option<String>,
    /// Its certificate table, with the Authenticode signature; empty if it has none.
    signature: &'a [u8],
}

fn pe(bytes: &[u8]) -> Option<Program<'_>> {
    let word = |at: usize| Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
    let long = |at: usize| {
        let four = bytes.get(at..at + 4)?.try_into().ok()?;
        usize::try_from(u32::from_le_bytes(four)).ok()
    };
    let head = long(0x3c)?;
    if !bytes.starts_with(b"MZ") || bytes.get(head..head + 4)? != b"PE\0\0" {
        return None;
    }
    let optional = head + 24;
    let directories = optional + if word(optional)? == 0x20b { 112 } else { 96 };
    // The fifth directory is the certificate table; its first number is a place in the file.
    let signature = if long(directories - 4)? > 4 {
        let (at, size) = (long(directories + 32)?, long(directories + 36)?);
        bytes.get(at..at.checked_add(size)?)?
    } else {
        &[]
    };
    let mut section = optional + usize::from(word(head + 20)?);
    let mut version = None;
    for _ in 0..word(head + 6)? {
        if bytes.get(section..section + 8)? == b".rsrc\0\0\0" {
            let (size, start) = (long(section + 16)?, long(section + 20)?);
            let resources = bytes.get(start..start.checked_add(size)?)?;
            // VS_FIXEDFILEINFO: its signature, then the product version 16 bytes on.
            let fixed = resources
                .windows(4)
                .position(|at| at == 0xFEEF_04BD_u32.to_le_bytes());
            if let Some(fixed) = fixed {
                let mut text = String::new();
                for half in [18, 16, 22, 20] {
                    let _ = write!(text, ".{}", word(start + fixed + half)?);
                }
                version = Some(text.split_off(1));
            }
        }
        section += 40;
    }
    Some(Program { version, signature })
}

/// Reads one file out of a real package.
fn inside(package: &Path, member: &str) -> Result<Vec<u8>, String> {
    let kind = package.extension().and_then(|e| e.to_str()).unwrap_or("");
    let installed = format!("*opt/LucidAgentIDE/{member}");
    let tar = |from: &Path, what: &str| {
        let mut command = Command::new("bsdtar");
        command.arg("-xOf").arg(from).arg(what);
        command
    };
    match kind {
        "zip" => output(&mut tar(
            package,
            &format!("LucidAgentIDE.app/Contents/{member}"),
        )),
        "rpm" => output(&mut tar(package, &installed)),
        "deb" => {
            let mut outer = tar(package, "data.tar*")
                .stdout(Stdio::piped())
                .spawn()
                .map_err(|e| format!("bsdtar: {e}"))?;
            let data = outer.stdout.take().ok_or("bsdtar has no output")?;
            let out = output(tar(Path::new("-"), &installed).stdin(data));
            let status = outer.wait().map_err(|e| format!("bsdtar: {e}"))?;
            match (status.success(), out) {
                (true, out) => out,
                (false, _) => Err(format!("bsdtar cannot read it ({status})")),
            }
        }
        "AppImage" => appimage(package, member),
        _ => Err(format!("no way to look into a .{kind}")),
    }
}

fn output(command: &mut Command) -> Result<Vec<u8>, String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let out = command.output().map_err(|e| format!("{program}: {e}"))?;
    if out.status.success() {
        return Ok(out.stdout);
    }
    Err(format!(
        "{program}: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    ))
}

/// An `AppImage` unpacks the named file itself, into the folder it is started in. A download has lost its right to
/// run, which this gives back.
fn appimage(package: &Path, member: &str) -> Result<Vec<u8>, String> {
    let package = std::path::absolute(package).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&package, fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
    }
    let scratch = std::env::temp_dir().join(format!("release-check-{}", std::process::id()));
    fs::create_dir_all(&scratch).map_err(|e| format!("{}: {e}", scratch.display()))?;
    let out = output(
        Command::new(&package)
            .arg("--appimage-extract")
            .arg(member)
            .current_dir(&scratch),
    )
    .and_then(|_| {
        fs::read(scratch.join("squashfs-root").join(member)).map_err(|e| format!("{member}: {e}"))
    });
    let _ = fs::remove_dir_all(&scratch);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    use msi::tests::msi;

    const V: &str = "2.9.0";

    /// A signature as far as it is read: the common name of a certificate, a `UTF8String` as in a real one.
    const SIGNED: &[u8] = b"\x06\x03\x55\x04\x03\x0c\x10TECHLEAD 187 LLC";
    /// What `sign.ps1 -Throwaway` leaves.
    const TEST_SIGNED: &[u8] = b"\x06\x03\x55\x04\x03\x0c\x0dLUCID dry run";
    const UNSIGNED: &[u8] = b"";

    /// A Windows program with a version resource, and `signature` as its certificate table.
    fn program(version: [u16; 4], signature: &[u8]) -> Vec<u8> {
        let mut out = vec![0; 0x400];
        let mut put = |at: usize, what: &[u8]| out[at..at + what.len()].copy_from_slice(what);
        put(0, b"MZ");
        put(0x3c, &0x80_u32.to_le_bytes());
        put(0x80, b"PE\0\0");
        put(0x86, &1_u16.to_le_bytes()); // one section
        put(0x94, &224_u16.to_le_bytes()); // size of the optional header
        put(0x98, &0x10b_u16.to_le_bytes()); // PE32
        put(0x98 + 92, &16_u32.to_le_bytes()); // directories
        put(0x98 + 96 + 32, &0x400_u32.to_le_bytes());
        let size = u32::try_from(signature.len()).expect("short");
        put(0x98 + 96 + 36, &size.to_le_bytes());
        let section = 0x98 + 224;
        put(section, b".rsrc\0\0\0");
        put(section + 16, &0x100_u32.to_le_bytes());
        put(section + 20, &0x200_u32.to_le_bytes());
        put(0x210, &0xFEEF_04BD_u32.to_le_bytes());
        let [a, b, c, d] = version;
        for (at, half) in [(18, a), (16, b), (22, c), (20, d)] {
            put(0x210 + at, &half.to_le_bytes());
        }
        out.extend(signature);
        out
    }

    /// What a package of the tests holds: the fake reader gives it back for every member.
    fn held(version: &str) -> Vec<u8> {
        format!("APP_VERSION = \"{version}\" <string>{version}</string>").into_bytes()
    }

    fn reader(package: &Path, member: &str) -> Result<Vec<u8>, String> {
        let bytes = fs::read(package).map_err(|e| e.to_string())?;
        if member.starts_with("_CodeSignature") && holds(&bytes, b"no-signature") {
            return Err("not in the archive".to_owned());
        }
        Ok(bytes)
    }

    fn write(dir: &Path, name: &str, bytes: &[u8]) {
        fs::write(dir.join(name), bytes).expect("write");
    }

    /// The feed files and the sums, as the release workflow writes them for the packages in `dir`.
    fn finish(dir: &Path) {
        let files: Vec<_> = packages(V).iter().map(|name| dir.join(name)).collect();
        feed::write(dir, &files, V, UNIX_EPOCH).expect("feeds");
        sum(dir);
    }

    fn sum(dir: &Path) {
        let mut text = String::new();
        for entry in fs::read_dir(dir).expect("read") {
            let entry = entry.expect("entry");
            let name = entry.file_name().to_string_lossy().into_owned();
            if name != SUMS {
                let _ = writeln!(text, "{}  {name}", sha256(&entry.path()).expect("hash"));
            }
        }
        write(dir, SUMS, text.as_bytes());
    }

    /// A complete set, each test in a folder of its own.
    fn good(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xtask-release-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        let [setup, windows, rest @ ..] = packages(V);
        write(&dir, &setup, &program([2, 9, 0, 0], SIGNED));
        write(&dir, &windows, &msi(V, SIGNED));
        for name in rest {
            write(&dir, &name, &held(V));
        }
        finish(&dir);
        dir
    }

    fn problems(dir: &Path, windows: Windows, smallest: u64) -> String {
        check(dir, V, windows, smallest, &reader)
            .expect("check")
            .join("\n")
    }

    #[test]
    fn a_complete_set_passes() {
        assert_eq!(problems(&good("complete"), Windows::Signed, 1), "");
    }

    #[test]
    #[expect(clippy::too_many_lines, reason = "a table of broken sets")]
    fn a_broken_set_is_refused_and_says_why() {
        type Break = fn(&Path);
        let cases: [(&str, Break, &str); 13] = [
            (
                "missing",
                |d| fs::remove_file(d.join("latest-mac.yml")).expect("remove"),
                "latest-mac.yml is missing",
            ),
            (
                "extra",
                |d| write(d, "LucidAgent-2.8.4-x64.msi", b"old"),
                "LucidAgent-2.8.4-x64.msi is no file of release 2.9.0",
            ),
            (
                "changed",
                |d| write(d, "LucidAgent-Setup.exe", &program([2, 9, 0, 0], UNSIGNED)),
                "SHA256SUMS.txt: LucidAgent-Setup.exe has another hash",
            ),
            (
                "stale-feed",
                |d| {
                    write(
                        d,
                        "LucidAgent-mac-arm64.zip",
                        &[held(V), b"again".to_vec()].concat(),
                    );
                    sum(d);
                },
                "latest-mac.yml does not match the packages",
            ),
            (
                "offered",
                |d| {
                    let text = fs::read_to_string(d.join("latest-linux.yml")).expect("feed");
                    let (old, apart) = text.split_once("appImage:\n").expect("appImage");
                    let text = old.replacen("files:\n", &format!("files:\n{apart}"), 1);
                    write(d, "latest-linux.yml", text.as_bytes());
                    sum(d);
                },
                "latest-linux.yml offers the AppImage to 2.8.4",
            ),
            (
                "old-deb",
                |d| {
                    write(d, "lucidagentide-desktop_2.9.0_amd64.deb", &held("2.8.4"));
                    finish(d);
                },
                "resources/repo/desktop/version.ts does not say version 2.9.0",
            ),
            (
                "old-setup",
                |d| {
                    write(d, "LucidAgent-Setup.exe", &program([2, 8, 4, 0], SIGNED));
                    finish(d);
                },
                "LucidAgent-Setup.exe has version 2.8.4.0, not 2.9.0.0",
            ),
            (
                "old-msi",
                |d| {
                    write(d, "LucidAgent-2.9.0-x64.msi", &msi("2.8.4", SIGNED));
                    finish(d);
                },
                "LucidAgent-2.9.0-x64.msi has version 2.8.4, not 2.9.0",
            ),
            (
                "unsigned-msi",
                |d| {
                    write(d, "LucidAgent-2.9.0-x64.msi", &msi(V, UNSIGNED));
                    finish(d);
                },
                "LucidAgent-2.9.0-x64.msi is not signed",
            ),
            (
                "test-setup",
                |d| {
                    write(
                        d,
                        "LucidAgent-Setup.exe",
                        &program([2, 9, 0, 0], TEST_SIGNED),
                    );
                    finish(d);
                },
                "LucidAgent-Setup.exe is signed, but not by TECHLEAD 187 LLC",
            ),
            (
                "test-msi",
                |d| {
                    write(d, "LucidAgent-2.9.0-x64.msi", &msi(V, TEST_SIGNED));
                    finish(d);
                },
                "LucidAgent-2.9.0-x64.msi is signed, but not by TECHLEAD 187 LLC",
            ),
            (
                "unsigned-mac",
                |d| {
                    let bytes = [held(V), b"no-signature".to_vec()].concat();
                    write(d, "LucidAgent-mac-arm64.zip", &bytes);
                    finish(d);
                },
                "LucidAgent-mac-arm64.zip has no signature",
            ),
            (
                "wrong-sums",
                |d| {
                    let text = fs::read_to_string(d.join(SUMS)).expect("sums");
                    write(d, SUMS, format!("{text}00  gone.deb\n").as_bytes());
                },
                "SHA256SUMS.txt names gone.deb, which is not there",
            ),
        ];
        for (tag, harm, want) in cases {
            let dir = good(tag);
            harm(&dir);
            let said = problems(&dir, Windows::Signed, 1);
            assert!(said.contains(want), "{tag}: {said}");
        }
    }

    #[test]
    fn a_version_not_above_the_last_electron_release_is_refused() {
        for (version, above) in [
            ("2.8.5", true),
            ("2.10.0", true),
            ("3.0.0", true),
            ("2.8.4", false),
            ("2.7.9", false),
            ("2.9", false),
            ("2.9.0.1", false),
            ("2.9.0-rc1", false),
        ] {
            assert_eq!(above_electron(version), above, "{version}");
        }
        let said = check(&good("floor"), "2.8.4", Windows::Signed, 1, &reader).expect("check");
        assert!(
            said[0].starts_with("version 2.8.4 is not above 2.8.4"),
            "{said:?}"
        );
    }

    #[test]
    fn a_package_that_is_too_small_is_refused() {
        let said = problems(&good("small"), Windows::Signed, 1 << 20);
        assert!(said.contains("too few for a package"), "{said}");
    }

    #[test]
    fn unsigned_windows_files_pass_only_when_asked_for() {
        let dir = good("unsigned");
        write(
            &dir,
            "LucidAgent-Setup.exe",
            &program([2, 9, 0, 0], UNSIGNED),
        );
        finish(&dir);
        assert!(problems(&dir, Windows::Signed, 1).contains("LucidAgent-Setup.exe is not signed"));
        assert_eq!(problems(&dir, Windows::MayBeUnsigned, 1), "");
    }

    /// Needs `bsdtar` and a Linux that runs the stand-in `AppImage`: the release workflow runs it before it checks.
    #[test]
    #[ignore = "needs bsdtar (libarchive-tools); run by release-rust.yml"]
    #[cfg(target_os = "linux")]
    fn one_file_is_read_out_of_every_kind_of_package() {
        let dir = good("readers");
        let bsdtar = |args: &[&str]| {
            output(Command::new("bsdtar").args(args).current_dir(&dir)).expect("bsdtar");
        };
        let member = "resources/repo/desktop/version.ts";
        let tree = dir.join("tree/opt/LucidAgentIDE/resources/repo/desktop");
        let bundle = dir.join("mac/LucidAgentIDE.app/Contents");
        fs::create_dir_all(&tree).expect("tree");
        fs::create_dir_all(&bundle).expect("bundle");
        write(&tree, "version.ts", b"inside");
        write(&bundle, "Info.plist", b"plist");

        bsdtar(&["-a", "-cf", "p.zip", "-C", "mac", "LucidAgentIDE.app"]);
        assert_eq!(
            inside(&dir.join("p.zip"), "Info.plist").expect("zip"),
            b"plist"
        );

        write(&dir, "debian-binary", b"2.0\n");
        bsdtar(&["-czf", "data.tar.gz", "-C", "tree", "./opt"]);
        bsdtar(&[
            "--format=ar",
            "-cf",
            "p.deb",
            "debian-binary",
            "data.tar.gz",
        ]);
        assert_eq!(inside(&dir.join("p.deb"), member).expect("deb"), b"inside");

        // An rpm is a lead, two headers (here empty) and a packed cpio.
        bsdtar(&[
            "--format=newc",
            "-czf",
            "payload.cpio.gz",
            "-C",
            "tree",
            "./opt",
        ]);
        let header = [0x8e, 0xad, 0xe8, 0x01, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let mut rpm = vec![0; 96];
        rpm[..4].copy_from_slice(&[0xed, 0xab, 0xee, 0xdb]);
        rpm[4] = 3;
        rpm.extend(header);
        rpm.extend(header);
        rpm.extend(fs::read(dir.join("payload.cpio.gz")).expect("payload"));
        write(&dir, "p.rpm", &rpm);
        assert_eq!(inside(&dir.join("p.rpm"), member).expect("rpm"), b"inside");

        let script = "#!/bin/sh\nmkdir -p \"squashfs-root/${2%/*}\" && printf inside > \"squashfs-root/$2\"\n";
        write(&dir, "p.AppImage", script.as_bytes());
        assert_eq!(
            inside(&dir.join("p.AppImage"), member).expect("AppImage"),
            b"inside"
        );

        assert!(inside(&dir.join("p.zip"), "nothing").is_err());
        assert!(inside(&dir.join("p.deb"), "nothing").is_err());
    }
}
