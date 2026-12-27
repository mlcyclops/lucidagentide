// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/kgw_assets.test.ts`: magic-byte typing, caps, content ids, confinement and the index round
//! trip. Its "dev.ts wiring" test reads the routes' source and stays in TypeScript.

mod links;

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lucid_skills::kgw_assets::{
    AssetKind, AssetOrigin, IMAGE_BYTES, KgwAsset, MAX_INDEX_BYTES, MAX_INDEX_ENTRIES, NewAsset,
    TOTAL_BYTES, is_kgw_asset_id, keep_unstored_asset, list_assets, read_asset, remove_asset,
    save_chat_upload, sniff_asset, store_asset,
};

fn listed(kind: Option<AssetKind>, root: &Path) -> Vec<KgwAsset> {
    list_assets(kind, root)
}

fn removed(id: &str, root: &Path) -> bool {
    remove_asset(id, root).expect("the lock")
}

const LIST_FULL: &str =
    "The Knowledge World asset list is full. Remove some images or music first.";

/// A link to the file `target`, or false where this user may not make one. Windows allows it to an elevated or
/// developer-mode user, as CI is.
#[must_use]
fn link_file(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(target, link);
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(target, link);
    match made {
        Ok(()) => true,
        Err(e) if cfg!(windows) && may_skip_the_link(&e, std::env::var_os("CI").as_deref()) => {
            // Not `eprintln!`, which the test harness keeps back for a test that passes.
            let _ = writeln!(
                io::stderr(),
                "not run: the part with a link to {}, because Windows lets this user make none without \
                 developer mode ({e})",
                target.display()
            );
            false
        }
        Err(e) => panic!("link: {e}"),
    }
}

/// Only the missing right to make links (Windows error 1314), and never in CI.
fn may_skip_the_link(error: &io::Error, ci: Option<&std::ffi::OsStr>) -> bool {
    error.raw_os_error() == Some(1314) && ci.is_none()
}

#[test]
fn a_link_part_is_left_out_only_without_the_right_and_outside_ci() {
    let no_right = io::Error::from_raw_os_error(1314);
    assert!(may_skip_the_link(&no_right, None));
    assert!(!may_skip_the_link(&no_right, Some("true".as_ref())));
    assert!(!may_skip_the_link(&io::Error::from_raw_os_error(5), None));
}

/// A directory that is removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("lucid-kgw-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        Self(dir)
    }

    /// A store root that does not exist yet.
    fn root(&self) -> PathBuf {
        self.0.join("root")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn pad(head: &[u8]) -> Vec<u8> {
    let mut b = head.to_vec();
    b.resize(b.len().max(32), 0);
    b
}

fn png() -> Vec<u8> {
    pad(&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])
}
fn jpeg() -> Vec<u8> {
    pad(&[0xff, 0xd8, 0xff, 0xe0])
}
fn gif() -> Vec<u8> {
    pad(b"GIF89a")
}
fn wav() -> Vec<u8> {
    pad(b"RIFF\0\0\0\0WAVE")
}
fn mp3() -> Vec<u8> {
    pad(b"ID3")
}
fn ogg() -> Vec<u8> {
    pad(b"OggS")
}

fn add(
    root: &Path,
    kind: AssetKind,
    name: &str,
    data: &[u8],
    origin: Option<AssetOrigin>,
    now: i64,
) -> Result<KgwAsset, String> {
    let new = NewAsset {
        kind,
        name,
        data,
        origin,
    };
    store_asset(&new, root, now)
}

#[test]
fn types_each_accepted_format_by_its_header() {
    let mime = |b: &[u8]| sniff_asset(b).map(|s| (s.mime, s.ext));
    assert_eq!(mime(&png()), Some(("image/png", "png")));
    assert_eq!(mime(&jpeg()), Some(("image/jpeg", "jpg")));
    assert_eq!(mime(&gif()), Some(("image/gif", "gif")));
    assert_eq!(mime(&pad(b"GIF87a")), Some(("image/gif", "gif")));
    assert_eq!(
        mime(&pad(b"RIFF\0\0\0\0WEBP")),
        Some(("image/webp", "webp"))
    );
    assert_eq!(mime(&wav()), Some(("audio/wav", "wav")));
    assert_eq!(mime(&ogg()), Some(("audio/ogg", "ogg")));
    assert_eq!(mime(&pad(b"fLaC")), Some(("audio/flac", "flac")));
    assert_eq!(mime(&pad(b"\0\0\0 ftypM4A ")), Some(("audio/mp4", "m4a")));
    assert_eq!(mime(&mp3()), Some(("audio/mpeg", "mp3")));
    assert_eq!(
        mime(&pad(&[0xff, 0xfb, 0x90, 0x64])),
        Some(("audio/mpeg", "mp3"))
    );
}

#[test]
fn refuses_svg_html_text_a_bare_riff_and_anything_too_short() {
    let text = |s: &str| pad(format!("{s:<32}").as_bytes());
    for bad in [
        text("<svg xmlns='http://www.w3.org/2000/svg'>"),
        text("<!doctype html><script>"),
        text("hello world"),
        pad(b"RIFF\0\0\0\0AVI "),
        vec![0x89, 0x50],
        // sync bits but a reserved layer and bitrate
        pad(&[0xff, 0xff, 0xff, 0xff]),
    ] {
        assert_eq!(sniff_asset(&bad), None, "{bad:?}");
    }
}

#[test]
fn stores_by_content_id_lists_reads_back_dedupes_and_removes() {
    let dir = TempDir::new();
    let root = dir.root();
    let a = add(
        &root,
        AssetKind::Image,
        r"C:\pics\frame one.png",
        &png(),
        Some(AssetOrigin::Painted),
        1000,
    )
    .expect("stored");
    assert!(is_kgw_asset_id(&a.id));
    assert_eq!(a.id.len(), 28);
    assert_eq!(a.id.split_once('.').map(|(_, ext)| ext), Some("png"));
    assert_eq!(
        (a.kind, a.name.as_str(), a.mime.as_str()),
        (AssetKind::Image, "frame one.png", "image/png")
    );
    assert_eq!(a.bytes, 32.0);
    assert_eq!(a.origin, Some(AssetOrigin::Painted));
    assert_eq!(a.created_at, "1970-01-01T00:00:01.000Z");

    let again = add(&root, AssetKind::Image, "other.png", &png(), None, 2000).expect("same");
    assert_eq!((&again.id, again.name.as_str()), (&a.id, "frame one.png"));

    let song = Some(AssetOrigin::ElevenlabsMusic);
    add(&root, AssetKind::Audio, "song.mp3", &mp3(), song, 3000).expect("stored");
    let kinds: Vec<AssetKind> = listed(None, &root).iter().map(|a| a.kind).collect();
    assert_eq!(kinds, [AssetKind::Audio, AssetKind::Image]); // newest first
    assert_eq!(listed(Some(AssetKind::Image), &root).len(), 1);

    let read = read_asset(&a.id, &root).expect("read");
    assert_eq!((read.mime, read.data.len()), ("image/png", 32));

    assert!(removed(&a.id, &root));
    assert!(read_asset(&a.id, &root).is_none());
    assert_eq!(listed(Some(AssetKind::Image), &root), []);
    assert!(!removed(&a.id, &root));
}

#[test]
fn refuses_an_unknown_type_a_kind_mismatch_and_an_oversize_file() {
    let dir = TempDir::new();
    let root = dir.root();
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg'></svg>";
    assert_eq!(
        add(&root, AssetKind::Image, "x.svg", svg, None, 0),
        Err("Only PNG, JPEG, WebP or GIF images can be added.".into())
    );
    assert_eq!(
        add(&root, AssetKind::Audio, "x.mp3", &png(), None, 0),
        Err("That file is an image, not audio.".into())
    );
    let mut big = png();
    big.resize(usize::try_from(IMAGE_BYTES).expect("fits") + 1, 0);
    assert_eq!(
        add(&root, AssetKind::Image, "big.png", &big, None, 0),
        Err("That image is 12 MB, over the 12 MB limit.".into())
    );
    assert!(!root.exists(), "nothing was written");
}

#[test]
fn an_empty_or_hostile_name_falls_back_to_a_kind_based_name() {
    let dir = TempDir::new();
    let a = add(&dir.root(), AssetKind::Audio, "../..", &wav(), None, 0).expect("stored");
    assert_eq!(a.name, "audio.wav");
}

#[test]
fn malformed_ids_never_reach_a_path() {
    let dir = TempDir::new();
    let root = dir.root();
    add(&root, AssetKind::Image, "a.gif", &gif(), None, 0).expect("stored");
    for bad in [
        "../assets.json",
        "assets.json",
        "ABCDEF0123456789abcdef01.png",
        "0123456789abcdef01234567.svg",
        "",
    ] {
        assert!(read_asset(bad, &root).is_none(), "{bad}");
        assert!(!removed(bad, &root), "{bad}");
    }
}

#[test]
fn a_file_whose_bytes_were_swapped_is_not_served() {
    let dir = TempDir::new();
    let root = dir.root();
    let a = add(&root, AssetKind::Image, "a.jpg", &jpeg(), None, 0).expect("stored");
    std::fs::write(
        root.join(&a.id),
        "<html><script>alert(1)</script></html>    ",
    )
    .expect("swap");
    assert!(read_asset(&a.id, &root).is_none());
}

#[test]
fn a_tampered_index_entry_is_dropped() {
    let dir = TempDir::new();
    let root = dir.root();
    std::fs::create_dir_all(&root).expect("root");
    std::fs::write(
        root.join("assets.json"),
        r#"{"assets":[{"id":"../../evil","kind":"image","name":"x","mime":"text/html","bytes":1,"createdAt":""}]}"#,
    )
    .expect("index");
    assert_eq!(listed(None, &root), []);
}

/// Hands out `parts` one read at a time.
struct Parts(Vec<Vec<u8>>);

impl Read for Parts {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.0.is_empty() {
            return Ok(0);
        }
        let part = self.0.remove(0);
        buf[..part.len()].copy_from_slice(&part);
        Ok(part.len())
    }
}

/// A body whose connection drops.
struct Broken;

impl Read for Broken {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::from(io::ErrorKind::ConnectionReset))
    }
}

fn upload(root: &Path, name: &str, parts: &[&[u8]], max: u64) -> Result<PathBuf, String> {
    let mut body = Parts(parts.iter().map(|p| p.to_vec()).collect());
    save_chat_upload(
        Some(&mut body),
        name,
        root,
        max,
        std::time::Duration::from_secs(60),
    )
}

#[test]
fn streams_a_zip_or_json_export_to_a_random_confined_name() {
    let dir = TempDir::new();
    let root = dir.root();
    let zip = upload(
        &root,
        "export.ZIP",
        &[b"PK\x03\x04", b"rest of the zip"],
        1 << 20,
    )
    .expect("saved");
    assert!(zip.starts_with(&root), "{}", zip.display());
    let name = zip.file_name().and_then(|n| n.to_str()).expect("a name");
    let (stem, ext) = name.split_once('.').expect("stem.ext");
    assert_eq!((stem.len(), ext), (24, "zip"));
    assert_eq!(
        std::fs::read(&zip).expect("kept"),
        b"PK\x03\x04rest of the zip"
    );
    let json = "\u{feff}  {\"conversations\": []}".as_bytes();
    upload(&root, "prod-grok-backend.json", &[json], 1 << 20).expect("saved");
}

#[test]
fn refuses_another_extension_a_wrong_header_an_empty_or_oversize_body() {
    let dir = TempDir::new();
    let root = dir.root();
    let max = 1 << 20;
    assert_eq!(
        upload(&root, "page.html", &[b"<html>"], max),
        Err("Choose the export .zip (or the .json inside it).".into())
    );
    assert_eq!(
        upload(&root, "export.zip", &[b"not a zip at all"], max),
        Err("That file is not a .zip export.".into())
    );
    assert_eq!(
        upload(&root, "export.json", &[b"<html></html>"], max),
        Err("That file is not a JSON export.".into())
    );
    assert_eq!(
        upload(&root, "export.json", &[], max),
        Err("The upload was empty.".into())
    );
    assert_eq!(
        save_chat_upload(
            None,
            "export.json",
            &root,
            max,
            std::time::Duration::from_secs(60)
        ),
        Err("The upload was empty.".into())
    );
    let big = format!("[{}1]", "1,".repeat(100));
    assert_eq!(
        upload(&root, "export.json", &[big.as_bytes()], 50),
        Err("That export is over the 0 MB limit.".into())
    );
    assert_eq!(
        save_chat_upload(
            Some(&mut Broken),
            "export.json",
            &root,
            max,
            std::time::Duration::from_secs(60)
        ),
        Err("The upload could not be read.".into())
    );
    let left = std::fs::read_dir(&root).expect("root").count();
    assert_eq!(left, 0, "every refusal deleted its partial file");
}

#[test]
fn a_root_that_is_a_link_is_never_written_through() {
    let dir = TempDir::new();
    let target = dir.0.join("elsewhere");
    std::fs::create_dir_all(&target).expect("target");
    let link = dir.0.join("linked-root");
    links::folder(&target, &link);
    assert_eq!(
        add(&link, AssetKind::Audio, "a.ogg", &ogg(), None, 0),
        Err("The asset folder is a link, so nothing was written to it.".into())
    );
    assert_eq!(listed(None, &link), []);
    assert_eq!(std::fs::read_dir(&target).expect("target").count(), 0);
}

// Not in the TS tests.

#[test]
fn writes_the_index_bytes_javascript_writes() {
    let dir = TempDir::new();
    let root = dir.root();
    let a = add(
        &root,
        AssetKind::Image,
        "q\"é🦀.png",
        &png(),
        Some(AssetOrigin::Upload),
        1_790_000_000_123,
    )
    .expect("stored");
    let text = std::fs::read_to_string(root.join("assets.json")).expect("index");
    let want = format!(
        "{{\n \"assets\": [\n  {{\n   \"id\": \"{}\",\n   \"kind\": \"image\",\n   \"name\": \"qé🦀.png\",\n   \"mime\": \"image/png\",\n   \"bytes\": 32,\n   \"createdAt\": \"2026-09-21T14:13:20.123Z\",\n   \"origin\": \"upload\"\n  }}\n ]\n}}",
        a.id
    );
    assert_eq!(text, want);
    assert!(removed(&a.id, &root));
    let text = std::fs::read_to_string(root.join("assets.json")).expect("index");
    assert_eq!(text, "{\n \"assets\": []\n}");
}

#[test]
fn a_planted_link_or_a_huge_file_is_not_read() {
    let dir = TempDir::new();
    let root = dir.root();
    let a = add(&root, AssetKind::Audio, "a.wav", &wav(), None, 0).expect("stored");
    let file = root.join(&a.id);
    let elsewhere = dir.0.join("secret.wav");
    std::fs::write(&elsewhere, wav()).expect("target");
    std::fs::remove_file(&file).expect("removed");
    if link_file(&elsewhere, &file) {
        assert!(read_asset(&a.id, &root).is_none());
        assert_eq!(listed(None, &root), []);
        // removing takes the link, not what it points at
        assert!(removed(&a.id, &root));
        assert!(elsewhere.exists());
    }
    let big = std::fs::File::create(&file).expect("file");
    big.set_len(lucid_skills::kgw_assets::AUDIO_BYTES + 1)
        .expect("sparse");
    assert!(read_asset(&a.id, &root).is_none());
}

/// A PNG of its own for every `n`.
fn png_n(n: u32) -> Vec<u8> {
    let mut b = png();
    b.extend(n.to_le_bytes());
    b
}

#[test]
fn listing_while_the_store_writes_never_reads_empty() {
    let dir = TempDir::new();
    let root = dir.root();
    add(&root, AssetKind::Image, "a.png", &png(), None, 0).expect("stored");
    let (mut empty, mut looks) = (0, 0);
    std::thread::scope(|s| {
        let writer = s.spawn(|| {
            // one asset comes and goes, so the index stays small and is replaced often
            (0..300).all(|_| {
                add(&root, AssetKind::Image, "n.png", &png_n(1), None, 0)
                    .is_ok_and(|n| removed(&n.id, &root))
            })
        });
        while !writer.is_finished() {
            looks += 1;
            empty += u32::from(listed(None, &root).is_empty());
        }
        assert!(writer.join().expect("writer"), "a store failed");
    });
    assert_eq!(empty, 0, "of {looks} lists");
}

#[test]
fn stores_at_the_same_time_keep_every_entry() {
    let dir = TempDir::new();
    let root = dir.root();
    std::thread::scope(|s| {
        for t in 0..8 {
            let root = &root;
            s.spawn(move || {
                for n in 0..25 {
                    let data = png_n(t * 100 + n);
                    add(root, AssetKind::Image, "n.png", &data, None, 0).expect("stored");
                }
            });
        }
    });
    assert_eq!(listed(None, &root).len(), 200);
}

#[test]
#[cfg_attr(not(unix), ignore = "there are no Unix file modes here")]
fn an_upload_is_readable_by_its_owner_only() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = TempDir::new();
        let path = upload(&dir.root(), "export.json", &[b"[]"], 1 << 20).expect("saved");
        let mode = std::fs::metadata(path).expect("kept").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn a_zip_behind_a_byte_order_mark_is_saved() {
    let dir = TempDir::new();
    upload(&dir.root(), "e.zip", &[b"\xef\xbb\xbfPK\x03\x04"], 1 << 20).expect("saved");
}

#[test]
fn other_bytes_under_an_id_are_not_served_and_storing_again_repairs_the_file() {
    let dir = TempDir::new();
    let root = dir.root();
    let a = add(&root, AssetKind::Image, "a.png", &png(), None, 0).expect("stored");
    std::fs::write(root.join(&a.id), png_n(7)).expect("swap");
    assert!(read_asset(&a.id, &root).is_none());
    let again = add(&root, AssetKind::Image, "b.png", &png(), None, 1).expect("stored");
    assert_eq!(again, a);
    assert_eq!(read_asset(&a.id, &root).expect("served").data, png());
}

#[test]
fn bytes_of_another_type_than_the_id_names_are_not_served() {
    let dir = TempDir::new();
    let root = dir.root();
    let a = add(&root, AssetKind::Image, "a.png", &png(), None, 0).expect("stored");
    // the same bytes, so the hash of the id still matches
    let renamed = a.id.replace(".png", ".ogg");
    std::fs::write(root.join(&renamed), png()).expect("file");
    assert!(read_asset(&renamed, &root).is_none());
}

/// The indexes set aside in `root`, as text.
fn set_aside(root: &Path) -> Vec<String> {
    std::fs::read_dir(root)
        .expect("root")
        .map(|e| e.expect("entry").path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("assets.json.unreadable-"))
        })
        .map(|p| std::fs::read_to_string(p).expect("kept"))
        .collect()
}

#[test]
fn an_index_that_cannot_be_parsed_is_set_aside_and_never_lost() {
    let deep = format!(
        r#"{{"x":{}{},"assets":[]}}"#,
        "[".repeat(600),
        "]".repeat(600)
    );
    for text in [deep.as_str(), "{", "", "[]", r#"{"assets":5}"#] {
        let dir = TempDir::new();
        let root = dir.root();
        std::fs::create_dir_all(&root).expect("root");
        std::fs::write(root.join("assets.json"), text).expect("index");
        assert_eq!(listed(None, &root), []);
        assert!(
            set_aside(&root).is_empty(),
            "a list changes nothing: {text:?}"
        );
        let a = add(&root, AssetKind::Audio, "b.wav", &wav(), None, 0).expect("stored");
        assert_eq!(set_aside(&root), [text], "{text:?}");
        assert_eq!(listed(None, &root)[0].id, a.id);
    }
}

#[test]
fn an_index_that_is_a_link_is_set_aside_and_its_target_is_left_alone() {
    let dir = TempDir::new();
    let root = dir.root();
    std::fs::create_dir_all(&root).expect("root");
    let elsewhere = dir.0.join("index.json");
    std::fs::write(&elsewhere, r#"{"assets":[]}"#).expect("target");
    let index = root.join("assets.json");
    if !link_file(&elsewhere, &index) {
        return;
    }
    add(&root, AssetKind::Audio, "b.wav", &wav(), None, 0).expect("stored");
    assert!(index.symlink_metadata().expect("index").is_file());
    let target = std::fs::read_to_string(&elsewhere).expect("target");
    assert_eq!(target, r#"{"assets":[]}"#);
}

#[test]
fn an_index_over_its_size_limit_refuses_new_assets_and_stays() {
    let dir = TempDir::new();
    let root = dir.root();
    std::fs::create_dir_all(&root).expect("root");
    let index = root.join("assets.json");
    std::fs::write(&index, " ".repeat(MAX_INDEX_BYTES + 1)).expect("index");
    let stored = add(&root, AssetKind::Audio, "b.wav", &wav(), None, 0);
    assert_eq!(stored, Err(LIST_FULL.into()));
    assert_eq!(listed(None, &root), []);
    let len = std::fs::metadata(&index).expect("kept").len();
    assert_eq!(len, u64::try_from(MAX_INDEX_BYTES + 1).expect("fits"));
    assert_eq!(set_aside(&root), Vec::<String>::new());
}

#[test]
fn a_list_at_its_entry_limit_still_lists_and_removes_but_takes_no_new_asset() {
    let dir = TempDir::new();
    let root = dir.root();
    std::fs::create_dir_all(&root).expect("root");
    let entries: Vec<String> = (0..MAX_INDEX_ENTRIES)
        .map(|i| format!(r#"{{"id":"{i:024x}.mp3","kind":"audio","name":"a","mime":"audio/mpeg","bytes":1,"createdAt":"2"}}"#))
        .collect();
    std::fs::write(
        root.join("assets.json"),
        format!(r#"{{"assets":[{}]}}"#, entries.join(",")),
    )
    .expect("index");
    let first = format!("{:024x}.mp3", 0);
    std::fs::write(root.join(&first), mp3()).expect("file");
    assert_eq!(listed(None, &root).len(), 1);
    assert_eq!(
        add(&root, AssetKind::Audio, "b.wav", &wav(), None, 0),
        Err(LIST_FULL.into())
    );
    assert!(removed(&first, &root));
    add(&root, AssetKind::Audio, "b.wav", &wav(), None, 0).expect("room again");
}

#[test]
fn the_total_limit_counts_the_files_in_the_folder_not_the_index() {
    let dir = TempDir::new();
    let root = dir.root();
    std::fs::create_dir_all(&root).expect("root");
    let id = "0123456789abcdef01234567.mp3";
    let entry = format!(
        r#"{{"id":"{id}","kind":"audio","name":"a","mime":"audio/mpeg","bytes":{TOTAL_BYTES},"createdAt":"2"}}"#
    );
    std::fs::write(
        root.join("assets.json"),
        format!(r#"{{"assets":[{entry}]}}"#),
    )
    .expect("index");
    add(&root, AssetKind::Audio, "b.wav", &wav(), None, 0)
        .expect("the number in the index does not count");
    // a file nobody listed does count
    let file = std::fs::File::create(root.join("ffffffffffffffffffffffff.wav")).expect("file");
    file.set_len(TOTAL_BYTES - 10).expect("sparse");
    assert_eq!(
        add(&root, AssetKind::Image, "c.png", &png(), None, 0),
        Err(
            "The Knowledge World asset store is full (1536 MB). Remove some images or music first."
                .into()
        )
    );
}

#[test]
fn a_store_that_cannot_get_the_lock_is_refused_and_writes_nothing() {
    let dir = TempDir::new();
    let root = dir.root();
    std::fs::create_dir_all(&root).expect("root");
    let held = lucid_base::common_lock::group_lock(&root, "kgw-assets", std::time::Duration::ZERO)
        .expect("lock")
        .expect("free");
    let why = add(&root, AssetKind::Audio, "b.wav", &wav(), None, 0).expect_err("held");
    assert!(
        why.starts_with("The asset could not be stored: another engine"),
        "{why}"
    );
    assert!(remove_asset("0123456789abcdef01234567.mp3", &root).is_err());
    assert!(!root.join("assets.json").exists());
    drop(held);
    add(&root, AssetKind::Audio, "b.wav", &wav(), None, 0).expect("free again");
}

#[test]
fn an_upload_past_its_time_limit_is_stopped_and_leaves_no_file() {
    struct Slow(u8);
    impl Read for Slow {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            std::thread::sleep(std::time::Duration::from_millis(30));
            self.0 -= 1;
            buf[0] = b'[';
            Ok(usize::from(self.0 > 0))
        }
    }
    let dir = TempDir::new();
    let root = dir.root();
    let got = save_chat_upload(
        Some(&mut Slow(100)),
        "a.json",
        &root,
        1 << 20,
        std::time::Duration::from_millis(50),
    );
    assert_eq!(
        got,
        Err("The upload ran past its time limit and was stopped.".into())
    );
    assert_eq!(std::fs::read_dir(&root).expect("root").count(), 0);
}

#[test]
fn bytes_that_could_not_be_stored_are_kept_as_a_file_of_the_users_own() {
    let dir = TempDir::new();
    let root = dir.root();
    let kept = keep_unstored_asset(&mp3(), &root).expect("kept");
    assert_eq!(std::fs::read(&kept).expect("there"), mp3());
    assert_ne!(
        keep_unstored_asset(&mp3(), &root),
        Some(kept),
        "a new file each time"
    );
}
