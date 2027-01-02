// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Native file dialogs behind `lucid:pickFolder`, `lucid:pickFile`, `lucid:saveTextFile` and the dialog half of
//! `lucid:saveEditedImageAs` (`desktop/main.ts`). [`RfdDialogs`] uses `rfd` (XDG desktop portal on Linux, no GTK).

use std::path::{Path, PathBuf};

use serde_json::Value;

/// One file type filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFilter {
    /// Shown name.
    pub name: String,
    /// Extensions without the dot.
    pub extensions: Vec<String>,
}

/// `lucid:pickFolder` options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderPick {
    /// Title.
    pub title: String,
    /// Folder the dialog starts in.
    pub default_path: Option<PathBuf>,
    /// Accept button label (Electron `buttonLabel`; rfd has no equivalent, so it is not shown).
    pub button_label: Option<String>,
}

/// `lucid:pickFile` options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePick {
    /// Title.
    pub title: String,
    /// Filters, or all files.
    pub filters: Option<Vec<FileFilter>>,
}

/// Save dialog options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavePick {
    /// Title.
    pub title: String,
    /// Suggested path or file name.
    pub default_path: Option<PathBuf>,
    /// Filters, or all files.
    pub filters: Option<Vec<FileFilter>>,
}

fn str_field(o: &Value, k: &str) -> Option<String> {
    o.get(k).and_then(Value::as_str).map(str::to_owned)
}

/// Filters from the renderer. Malformed entries are dropped here.
fn filters(o: &Value) -> Option<Vec<FileFilter>> {
    let arr = o.get("filters")?.as_array()?;
    Some(
        arr.iter()
            .filter_map(|f| {
                let extensions = f
                    .get("extensions")?
                    .as_array()?
                    .iter()
                    .map(|e| e.as_str().map(str::to_owned))
                    .collect::<Option<_>>()?;
                Some(FileFilter {
                    name: f.get("name")?.as_str()?.to_owned(),
                    extensions,
                })
            })
            .collect(),
    )
}

/// Node's `path.basename` for the platform's separators.
fn basename(p: &str) -> &str {
    let seps: &[char] = if cfg!(windows) { &['/', '\\'] } else { &['/'] };
    p.trim_end_matches(seps).rsplit(seps).next().unwrap_or("")
}

impl FolderPick {
    /// The renderer's options with the TS defaults.
    pub fn from_renderer(o: &Value) -> Self {
        Self {
            title: str_field(o, "title")
                .unwrap_or_else(|| "Choose or create a workspace folder".into()),
            default_path: str_field(o, "defaultPath")
                .filter(|s| !s.is_empty())
                .map(PathBuf::from),
            button_label: str_field(o, "buttonLabel").filter(|s| !s.is_empty()),
        }
    }
}

impl FilePick {
    /// The renderer's options with the TS defaults.
    pub fn from_renderer(o: &Value) -> Self {
        Self {
            title: str_field(o, "title").unwrap_or_else(|| "Choose a file".into()),
            filters: filters(o),
        }
    }
}

/// The native dialogs. `None` is cancel (or an empty pick).
pub trait Dialogs {
    /// Choose or create a folder anywhere on the machine.
    fn pick_folder(&self, opts: &FolderPick) -> Option<PathBuf>;
    /// Choose one existing file.
    fn pick_file(&self, opts: &FilePick) -> Option<PathBuf>;
    /// Choose one or more existing files.
    fn pick_files(&self, opts: &FilePick) -> Option<Vec<PathBuf>>;
    /// Choose where to save.
    fn save_file(&self, opts: &SavePick) -> Option<PathBuf>;
}

/// [`Dialogs`] on `rfd`. No parent window is set (Electron passed the sender's window; the caller may wrap this).
#[derive(Debug, Default, Clone, Copy)]
pub struct RfdDialogs;

fn with_filters(mut d: rfd::FileDialog, filters: Option<&[FileFilter]>) -> rfd::FileDialog {
    for f in filters.into_iter().flatten() {
        d = d.add_filter(&f.name, &f.extensions);
    }
    d
}

impl Dialogs for RfdDialogs {
    fn pick_folder(&self, opts: &FolderPick) -> Option<PathBuf> {
        let mut d = rfd::FileDialog::new()
            .set_title(&opts.title)
            .set_can_create_directories(true);
        if let Some(p) = &opts.default_path {
            d = d.set_directory(p);
        }
        d.pick_folder()
    }

    fn pick_file(&self, opts: &FilePick) -> Option<PathBuf> {
        with_filters(
            rfd::FileDialog::new().set_title(&opts.title),
            opts.filters.as_deref(),
        )
        .pick_file()
    }

    fn pick_files(&self, opts: &FilePick) -> Option<Vec<PathBuf>> {
        with_filters(
            rfd::FileDialog::new().set_title(&opts.title),
            opts.filters.as_deref(),
        )
        .pick_files()
    }

    fn save_file(&self, opts: &SavePick) -> Option<PathBuf> {
        let mut d = with_filters(
            rfd::FileDialog::new().set_title(&opts.title),
            opts.filters.as_deref(),
        );
        if let Some(p) = &opts.default_path {
            if let Some(dir) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
                d = d.set_directory(dir);
            }
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                d = d.set_file_name(name);
            }
        }
        d.save_file()
    }
}

/// What a save channel replies: the path, `null` on cancel, or `{ error }`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SaveOutcome {
    /// Written there.
    Saved(PathBuf),
    /// The user canceled.
    Canceled,
    /// The message (at most 200 characters).
    Error(String),
}

fn error(e: &std::io::Error) -> SaveOutcome {
    SaveOutcome::Error(e.to_string().chars().take(200).collect())
}

/// `lucid:saveTextFile`: ask where, then write the text owner-only (0600 where the OS honors it, on create).
pub fn save_text_file(dialogs: &dyn Dialogs, opts: &Value) -> SaveOutcome {
    let Some(text) = opts.get("text").and_then(Value::as_str) else {
        return SaveOutcome::Error("nothing to save".into());
    };
    let pick = SavePick {
        title: str_field(opts, "title").unwrap_or_else(|| "Save file".into()),
        default_path: str_field(opts, "defaultName")
            .filter(|s| !s.is_empty())
            .map(|n| PathBuf::from(basename(&n))),
        filters: filters(opts),
    };
    let Some(path) = dialogs.save_file(&pick) else {
        return SaveOutcome::Canceled;
    };
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    match o
        .open(&path)
        .and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()))
    {
        Ok(()) => SaveOutcome::Saved(path),
        Err(e) => error(&e),
    }
}

/// `lucid:saveEditedImageAs` after the source gate: `source` is the resolved image `saveAsSource` approved (that gate
/// is not in this crate), `pictures` the user's Pictures folder. Saving over itself is a success with no copy.
pub fn save_edited_image_as(dialogs: &dyn Dialogs, source: &Path, pictures: &Path) -> SaveOutcome {
    let name = source.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let ext = name.rsplit('.').next().unwrap_or("png").to_lowercase();
    let label = match ext.as_str() {
        "png" => "PNG image",
        "webp" => "WebP image",
        _ => "JPEG image",
    };
    let pick = SavePick {
        title: "Save image as".into(),
        default_path: Some(pictures.join(name)),
        filters: Some(vec![FileFilter {
            name: label.into(),
            extensions: vec![ext],
        }]),
    };
    let Some(path) = dialogs.save_file(&pick) else {
        return SaveOutcome::Canceled;
    };
    // Same file through a link, `..` or other case: copying onto itself would truncate it first.
    let same = match (std::fs::canonicalize(&path), std::fs::canonicalize(source)) {
        (Ok(a), Ok(b)) => a == b,
        _ => std::path::absolute(&path).is_ok_and(|p| p == source),
    };
    if same {
        return SaveOutcome::Saved(path);
    }
    match std::fs::copy(source, &path) {
        Ok(_) => SaveOutcome::Saved(path),
        Err(e) => error(&e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::RefCell;

    struct Fake {
        answer: Option<PathBuf>,
        asked: RefCell<Vec<SavePick>>,
    }
    impl Dialogs for Fake {
        fn pick_folder(&self, _: &FolderPick) -> Option<PathBuf> {
            self.answer.clone()
        }
        fn pick_file(&self, _: &FilePick) -> Option<PathBuf> {
            self.answer.clone()
        }
        fn pick_files(&self, _: &FilePick) -> Option<Vec<PathBuf>> {
            self.answer.clone().map(|p| vec![p])
        }
        fn save_file(&self, o: &SavePick) -> Option<PathBuf> {
            self.asked.borrow_mut().push(o.clone());
            self.answer.clone()
        }
    }

    #[test]
    fn renderer_options_and_defaults() {
        let f = FolderPick::from_renderer(&json!({}));
        assert_eq!(f.title, "Choose or create a workspace folder");
        assert_eq!(f.default_path, None);
        let f = FolderPick::from_renderer(
            &json!({ "title": "T", "defaultPath": "/x", "buttonLabel": "" }),
        );
        assert_eq!(
            (f.title.as_str(), f.default_path, f.button_label),
            ("T", Some(PathBuf::from("/x")), None)
        );
        let p = FilePick::from_renderer(
            &json!({ "filters": [{ "name": "PEM", "extensions": ["pem"] }, { "bad": 1 }] }),
        );
        assert_eq!(p.title, "Choose a file");
        assert_eq!(
            p.filters,
            Some(vec![FileFilter {
                name: "PEM".into(),
                extensions: vec!["pem".into()]
            }])
        );
        assert_eq!(
            FilePick::from_renderer(&json!({ "filters": "x" })).filters,
            None
        );
    }

    #[test]
    fn save_text_file_paths() {
        let dir = crate::os::test_dir::TempDir::new();
        let none = Fake {
            answer: None,
            asked: RefCell::default(),
        };
        assert_eq!(
            save_text_file(&none, &json!({})),
            SaveOutcome::Error("nothing to save".into())
        );
        assert_eq!(
            save_text_file(
                &none,
                &json!({ "text": "x", "defaultName": "../a/b.lucidvault" })
            ),
            SaveOutcome::Canceled
        );
        assert_eq!(
            none.asked.borrow()[0].default_path,
            Some(PathBuf::from("b.lucidvault"))
        );
        assert_eq!(none.asked.borrow()[0].title, "Save file");
        let target = dir.0.join("v.lucidvault");
        let yes = Fake {
            answer: Some(target.clone()),
            asked: RefCell::default(),
        };
        assert_eq!(
            save_text_file(&yes, &json!({ "text": "cipher" })),
            SaveOutcome::Saved(target.clone())
        );
        assert_eq!(std::fs::read_to_string(&target).expect("written"), "cipher");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&target)
                    .expect("meta")
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        let bad = Fake {
            answer: Some(dir.0.join("missing/x")),
            asked: RefCell::default(),
        };
        assert!(matches!(
            save_text_file(&bad, &json!({ "text": "x" })),
            SaveOutcome::Error(_)
        ));
    }

    #[test]
    fn save_edited_image() {
        let dir = crate::os::test_dir::TempDir::new();
        let src = dir.0.join("edit.webp");
        std::fs::write(&src, b"img").expect("src");
        let out = dir.0.join("copy.webp");
        let d = Fake {
            answer: Some(out.clone()),
            asked: RefCell::default(),
        };
        assert_eq!(
            save_edited_image_as(&d, &src, Path::new("/pics")),
            SaveOutcome::Saved(out.clone())
        );
        assert_eq!(std::fs::read(&out).expect("copied"), b"img");
        let asked = d.asked.borrow()[0].clone();
        assert_eq!(asked.default_path, Some(PathBuf::from("/pics/edit.webp")));
        assert_eq!(
            asked.filters,
            Some(vec![FileFilter {
                name: "WebP image".into(),
                extensions: vec!["webp".into()]
            }])
        );
        let same = Fake {
            answer: Some(src.clone()),
            asked: RefCell::default(),
        };
        assert_eq!(
            save_edited_image_as(&same, &src, Path::new("/pics")),
            SaveOutcome::Saved(src.clone())
        );
        // The same file by another spelling must not be copied onto itself (that empties it).
        std::fs::create_dir(dir.0.join("sub")).expect("sub");
        let other = dir.0.join("sub").join("..").join("edit.webp");
        let via = Fake {
            answer: Some(other.clone()),
            asked: RefCell::default(),
        };
        assert_eq!(
            save_edited_image_as(&via, &src, Path::new("/pics")),
            SaveOutcome::Saved(other)
        );
        assert_eq!(std::fs::read(&src).expect("src"), b"img");
        #[cfg(unix)]
        {
            let link = dir.0.join("link.webp");
            std::os::unix::fs::symlink(&src, &link).expect("symlink");
            let via_link = Fake {
                answer: Some(link.clone()),
                asked: RefCell::default(),
            };
            assert_eq!(
                save_edited_image_as(&via_link, &src, Path::new("/pics")),
                SaveOutcome::Saved(link)
            );
            assert_eq!(std::fs::read(&src).expect("src"), b"img", "symlink");
        }
    }
}
