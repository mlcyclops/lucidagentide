// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Chat links do not need the target to exist until the user confirms.

use std::fs;
use std::path::Path;

use lucid_base::chat_document::{confirmed_file, proposal};

fn workspace() -> &'static Path {
    Path::new(if cfg!(windows) { r"C:\lane" } else { "/lane" })
}

#[test]
fn chat_document_resolves_only_under_a_known_root_and_decodes_once() {
    let root = workspace();
    let href = "./docs/R%C3%A9sum%C3%A9%20100%25.PdF";
    assert_eq!(
        proposal("report%20%231.pdf", Some(root)),
        Some(root.join("report #1.pdf"))
    );
    assert_eq!(proposal(href, None), None);
    assert_eq!(proposal(href, Some(Path::new("relative"))), None);
    assert_eq!(
        proposal(href, Some(root)),
        Some(root.join("docs").join("Résumé 100%.PdF"))
    );
    assert_eq!(
        proposal("data.json", Some(root)),
        Some(root.join("data.json"))
    );
}

#[test]
fn chat_document_absolute_paths_are_independent_of_the_workspace() {
    #[cfg(windows)]
    let (expected, paths) = (
        r"D:\Shared Files\slides.pptx",
        [
            "file:///D:/Shared%20Files/slides.pptx",
            "D:/Shared%20Files/slides.pptx",
            r"D:\Shared Files\slides.pptx",
        ],
    );
    #[cfg(not(windows))]
    let (expected, paths) = (
        "/Shared Files/slides.pptx",
        [
            "file:///Shared%20Files/slides.pptx",
            "/Shared%20Files/slides.pptx",
            "/Shared Files/slides.pptx",
        ],
    );
    for href in paths {
        assert_eq!(proposal(href, None).as_deref(), Some(Path::new(expected)));
    }
}

#[test]
fn chat_document_rejects_ambiguous_or_unsafe_targets() {
    for href in [
        "https://host/a.txt",
        "file://host/share/a.txt",
        "file:relative.txt",
        "file:////host/share/a.txt",
        "file:///a/%2e%2e/b.md",
        "//host/share/a.txt",
        r"\\host\share\a.txt",
        r"\\?\C:\a.txt",
        r"\\.\C:\a.txt",
        "C:drive-relative.txt",
        "../a.md",
        "docs/../../a.md",
        "%2e./a.md",
        "%252e%252e/a.md",
        "docs%2fa.md",
        "%5c%5chost/a.txt",
        "dir//a.md",
        "a.md/.",
        "file.txt:stream.pdf",
        "file.txt%3astream.pdf",
        "CON.txt",
        "Com1 .pdf",
        "LPT².log.pdf",
        "x%00.pdf",
        "x%FF.pdf",
        "x%2.pdf",
        "x%0a.pdf",
        "x\u{202e}.pdf",
        "x%E2%81%A6.pdf",
        "x.pdf?download=a.txt",
        "x.pdf#name.txt",
        "x.pdf.lnk",
        "x.exe",
        "x.docm",
    ] {
        assert_eq!(proposal(href, Some(workspace())), None, "{href:?}");
    }
}

#[cfg(windows)]
#[test]
fn chat_document_unc_requires_the_same_trusted_share() {
    let root = Path::new(r"\\?\UNC\NAS\team\lane");
    let outside = Path::new(r"\\NAS\team\outside\report.xlsx");
    assert_eq!(
        proposal("//NAS/team/outside/report.xlsx", Some(root)).as_deref(),
        Some(outside)
    );
    assert_eq!(
        proposal("file://NAS/team/outside/report.xlsx", Some(root)).as_deref(),
        Some(outside)
    );
    assert_eq!(
        proposal("file://other/team/outside/report.xlsx", Some(root)),
        None
    );
    assert_eq!(proposal("file://NAS/team/outside/report.xlsx", None), None);
    assert_eq!(
        proposal("notes.md", Some(root)).as_deref(),
        Some(Path::new(r"\\NAS\team\lane\notes.md"))
    );
    for path in [
        "//NAS/team2/report.xlsx",
        "//other/team/report.xlsx",
        "file:///relative.pdf",
        "/relative.pdf",
    ] {
        assert_eq!(proposal(path, Some(root)), None, "{path}");
    }
}

#[test]
fn chat_document_confirmation_requires_a_real_regular_document() {
    let temp = fs::canonicalize(std::env::temp_dir()).expect("temp directory");
    let root = temp.join(format!("lucid-chat-doc-{}", std::process::id()));
    fs::create_dir(&root).expect("test directory");
    let file = proposal("notes.md", Some(&root)).expect("lexical proposal");
    assert!(!confirmed_file(&file));
    fs::write(&file, "notes").expect("test file");
    assert!(confirmed_file(&file));
    let folder = file.with_file_name("folder.md");
    fs::create_dir(&folder).expect("directory with a document extension");
    assert!(!confirmed_file(&folder));
    let app = file.with_extension("exe");
    fs::write(&app, "not a document").expect("test file");
    assert!(!confirmed_file(&app));
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let link = root.join("link.md");
        symlink(&file, &link).expect("file symlink");
        assert!(!confirmed_file(&link));
        let parent = root.join("alias");
        symlink(&root, &parent).expect("directory symlink");
        assert!(!confirmed_file(&parent.join("notes.md")));
    }
    fs::remove_dir_all(root).expect("clean test directory");
}

/// Windows only: elsewhere the names above cover it.
#[cfg(windows)]
#[test]
fn chat_document_on_a_mapped_drive_opens_and_one_behind_a_junction_does_not() {
    let run = |program: &str, args: &[&str]| {
        let done = std::process::Command::new(program).args(args).output();
        assert!(
            done.expect("it runs").status.success(),
            "{program} {args:?}"
        );
    };
    let temp = fs::canonicalize(std::env::temp_dir()).expect("temp directory");
    let root = temp.join(format!("lucid-chat-map-{}", std::process::id()));
    fs::create_dir_all(root.join("real")).expect("test directory");
    fs::write(root.join("real").join("Report.pdf"), "x").expect("test file");
    let plain = root.to_str().expect("text").replace(r"\\?\", "");
    run(
        "cmd.exe",
        &[
            "/c",
            "mklink",
            "/J",
            &format!(r"{plain}\moved"),
            &format!(r"{plain}\real"),
        ],
    );
    let drive = ('Q'..='Z')
        .map(|l| format!("{l}:"))
        .find(|d| !Path::new(&format!(r"{d}\")).exists())
        .expect("a free letter");
    run("subst.exe", &[&drive, &plain]);
    let opens = |name: &str| {
        [&drive, &plain].map(|top| confirmed_file(Path::new(&format!(r"{top}\{name}"))))
    };
    let seen = [r"real\Report.pdf", r"real\report.PDF", r"moved\Report.pdf"].map(opens);
    run("subst.exe", &[&drive, "/D"]);
    fs::remove_dir(root.join("moved")).expect("the junction");
    fs::remove_dir_all(&root).expect("clean test directory");
    assert_eq!(seen, [[true, true], [true, true], [false, false]]);
}
