// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! [`FileDialogs`] on `lucid-shell`'s rfd dialogs (`lucid:pickFolder`, `lucid:pickFile`,
//! `lucid:saveTextFile`). Each dialog runs on its own thread so the window keeps painting; its
//! result lands on the next frame.

#[cfg(all(unix, not(target_os = "macos")))]
use std::ffi::OsStr;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use eframe::egui;
use lucid_shell::os::dialogs::{
    Dialogs, FilePick, FolderPick, RfdDialogs, SaveOutcome, save_text_file,
};
use lucid_ui::areas::{DialogTicket, FileDialog, FileDialogResult, FileDialogs, FileFilter};
use serde_json::{Map, Value, json};

/// The renderer's options object for `dialog`: empty strings are left out so the TS defaults
/// apply, as the contract promises.
fn options(title: &str, filters: &[FileFilter]) -> Map<String, Value> {
    let mut o = Map::new();
    if !title.is_empty() {
        o.insert("title".into(), title.into());
    }
    if !filters.is_empty() {
        o.insert(
            "filters".into(),
            filters
                .iter()
                .map(|f| json!({ "name": f.name, "extensions": f.extensions }))
                .collect(),
        );
    }
    o
}

/// Runs one dialog to its end.
pub(crate) fn run(d: &dyn Dialogs, dialog: FileDialog) -> FileDialogResult {
    let picked = |p: Option<std::path::PathBuf>| {
        p.map_or(FileDialogResult::Cancelled, FileDialogResult::Picked)
    };
    match dialog {
        FileDialog::PickFolder {
            title,
            default_path,
            button_label,
        } => {
            let mut o = options(&title, &[]);
            if let Some(p) = default_path {
                o.insert("defaultPath".into(), p.display().to_string().into());
            }
            if !button_label.is_empty() {
                o.insert("buttonLabel".into(), button_label.into());
            }
            picked(d.pick_folder(&FolderPick::from_renderer(&Value::Object(o))))
        }
        FileDialog::PickFile { title, filters } => picked(d.pick_file(&FilePick::from_renderer(
            &Value::Object(options(&title, &filters)),
        ))),
        FileDialog::PickFiles { title, filters } => d
            .pick_files(&FilePick::from_renderer(&Value::Object(options(
                &title, &filters,
            ))))
            .map_or(FileDialogResult::Cancelled, FileDialogResult::PickedMany),
        FileDialog::SaveText {
            title,
            default_name,
            filters,
            text,
        } => {
            let mut o = options(&title, &filters);
            o.insert("defaultName".into(), default_name.into());
            o.insert("text".into(), text.into());
            match save_text_file(d, &Value::Object(o)) {
                SaveOutcome::Saved(p) => FileDialogResult::Picked(p),
                SaveOutcome::Canceled => FileDialogResult::Cancelled,
                SaveOutcome::Error(e) => FileDialogResult::Failed(e),
                _ => FileDialogResult::Failed("the file could not be saved".into()),
            }
        }
        _ => FileDialogResult::Failed("this dialog is not available".into()),
    }
}

/// The failure a dialog ends in when none can open here, instead of rfd's silent cancel.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one probe result, passed in so a test can choose it"
)]
fn unavailable(dialog: &FileDialog, installed: bool) -> Option<FileDialogResult> {
    if installed {
        return None;
    }
    let kind = match dialog {
        FileDialog::PickFolder { .. } => "folder",
        _ => "file",
    };
    Some(FileDialogResult::Failed(format!(
        "no {kind} dialog on this system"
    )))
}

/// Whether a file or folder dialog can open here. On Linux rfd asks the XDG `FileChooser` portal,
/// then zenity, and reports having neither as a cancel; the caller must hear a failure instead
/// (to toast it, or to open its own folder browser).
// ponytail: looks for an installed backend, not a running one; a broken portal still reads as a
// cancel until rfd reports errors.
#[cfg(all(unix, not(target_os = "macos")))]
fn file_chooser_installed(path: &OsStr, data_dirs: &OsStr) -> bool {
    std::env::split_paths(path).any(|d| d.join("zenity").is_file())
        || std::env::split_paths(data_dirs)
            .filter_map(|d| std::fs::read_dir(d.join("xdg-desktop-portal/portals")).ok())
            .flatten()
            .flatten()
            .any(|f| {
                std::fs::read_to_string(f.path())
                    .is_ok_and(|t| t.contains("org.freedesktop.impl.portal.FileChooser"))
            })
}

#[cfg(all(unix, not(target_os = "macos")))]
fn can_show_dialog() -> bool {
    let data = std::env::var_os("XDG_DATA_DIRS")
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    file_chooser_installed(&std::env::var_os("PATH").unwrap_or_default(), &data)
}

#[cfg(not(all(unix, not(target_os = "macos"))))]
fn can_show_dialog() -> bool {
    true
}

/// A panic in the dialog thread still owes its caller an answer.
fn guarded(dialog: impl FnOnce() -> FileDialogResult) -> FileDialogResult {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(dialog))
        .unwrap_or_else(|_| FileDialogResult::Failed("the file dialog stopped working".into()))
}

type Done = Arc<Mutex<Vec<(DialogTicket, FileDialogResult)>>>;

/// The window's file dialogs. `ctx` is set on the first frame; results wake the window.
#[derive(Debug)]
pub(crate) struct AppDialogs {
    done: Done,
    ctx: Arc<OnceLock<egui::Context>>,
}

impl AppDialogs {
    /// Dialogs that wake the window behind `ctx` once it is set.
    pub(crate) fn new(ctx: Arc<OnceLock<egui::Context>>) -> Self {
        Self {
            done: Done::default(),
            ctx,
        }
    }
}

impl FileDialogs for AppDialogs {
    fn open(&mut self, ticket: DialogTicket, dialog: FileDialog) {
        let done = Arc::clone(&self.done);
        let ctx = Arc::clone(&self.ctx);
        // Off the UI thread on every system. On macOS rfd sends the panel to the main queue while
        // NSApp runs (`run_on_main`), which winit's event loop does, and this thread waits for it.
        std::thread::spawn(move || {
            let r = guarded(|| {
                unavailable(&dialog, can_show_dialog()).unwrap_or_else(|| run(&RfdDialogs, dialog))
            });
            done.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((ticket, r));
            if let Some(c) = ctx.get() {
                c.request_repaint();
            }
        });
    }

    fn poll(&mut self) -> Vec<(DialogTicket, FileDialogResult)> {
        std::mem::take(&mut *self.done.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::path::PathBuf;

    use lucid_shell::os::dialogs::SavePick;

    use super::*;

    #[derive(Default)]
    struct Fake {
        answer: Option<PathBuf>,
        folders: RefCell<Vec<FolderPick>>,
        files: RefCell<Vec<FilePick>>,
        saves: RefCell<Vec<SavePick>>,
    }

    impl Dialogs for Fake {
        fn pick_folder(&self, o: &FolderPick) -> Option<PathBuf> {
            self.folders.borrow_mut().push(o.clone());
            self.answer.clone()
        }
        fn pick_file(&self, o: &FilePick) -> Option<PathBuf> {
            self.files.borrow_mut().push(o.clone());
            self.answer.clone()
        }
        fn pick_files(&self, o: &FilePick) -> Option<Vec<PathBuf>> {
            self.files.borrow_mut().push(o.clone());
            self.answer.clone().map(|a| vec![a.clone(), a])
        }
        fn save_file(&self, o: &SavePick) -> Option<PathBuf> {
            self.saves.borrow_mut().push(o.clone());
            self.answer.clone()
        }
    }

    #[test]
    fn a_panic_in_the_dialog_is_a_failure() {
        let r = guarded(|| panic!("boom"));
        assert!(matches!(r, FileDialogResult::Failed(_)), "{r:?}");
    }

    #[test]
    fn empty_titles_take_the_typescript_defaults_and_cancel_is_cancelled() {
        let f = Fake::default();
        let r = run(
            &f,
            FileDialog::PickFolder {
                title: String::new(),
                default_path: None,
                button_label: String::new(),
            },
        );
        assert_eq!(r, FileDialogResult::Cancelled);
        assert_eq!(
            f.folders.borrow()[0].title,
            "Choose or create a workspace folder"
        );
        assert_eq!(f.folders.borrow()[0].button_label, None);
        run(
            &f,
            FileDialog::PickFile {
                title: String::new(),
                filters: vec![FileFilter::new("Backups", ["json"])],
            },
        );
        let file = &f.files.borrow()[0];
        assert_eq!(file.title, "Choose a file");
        assert_eq!(
            file.filters.as_ref().map(|v| v[0].extensions.clone()),
            Some(vec!["json".to_owned()])
        );
    }

    #[test]
    fn pick_files_returns_every_path_or_cancelled() {
        let ask = || FileDialog::PickFiles {
            title: "Add".into(),
            filters: Vec::new(),
        };
        assert_eq!(run(&Fake::default(), ask()), FileDialogResult::Cancelled);
        let f = Fake {
            answer: Some("/tmp/a".into()),
            ..Fake::default()
        };
        let many = vec![PathBuf::from("/tmp/a"), PathBuf::from("/tmp/a")];
        assert_eq!(run(&f, ask()), FileDialogResult::PickedMany(many));
        assert_eq!(f.files.borrow()[0].title, "Add");
    }

    #[test]
    fn every_dialog_fails_out_loud_when_none_can_open() {
        let failed = |d: FileDialog| unavailable(&d, false);
        let file = Some(FileDialogResult::Failed(
            "no file dialog on this system".into(),
        ));
        assert_eq!(
            failed(FileDialog::PickFile {
                title: String::new(),
                filters: Vec::new(),
            }),
            file
        );
        assert_eq!(
            failed(FileDialog::SaveText {
                title: String::new(),
                default_name: String::new(),
                filters: Vec::new(),
                text: String::new(),
            }),
            file
        );
        let folder = FileDialog::PickFolder {
            title: String::new(),
            default_path: None,
            button_label: String::new(),
        };
        assert_eq!(unavailable(&folder, true), None);
        assert_eq!(
            failed(folder),
            Some(FileDialogResult::Failed(
                "no folder dialog on this system".into()
            ))
        );
    }

    #[test]
    fn save_text_writes_the_file_at_the_picked_path() {
        let dir = std::env::temp_dir().join(format!("lucid-app-dialogs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("out.txt");
        let f = Fake {
            answer: Some(path.clone()),
            ..Fake::default()
        };
        let r = run(
            &f,
            FileDialog::SaveText {
                title: "Save it".into(),
                default_name: "../x/out.txt".into(),
                filters: Vec::new(),
                text: "hello".into(),
            },
        );
        assert_eq!(r, FileDialogResult::Picked(path.clone()));
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "hello");
        assert_eq!(
            f.saves.borrow()[0].default_path,
            Some(PathBuf::from("out.txt"))
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn a_dialog_needs_zenity_or_a_file_chooser_portal() {
        let dir = std::env::temp_dir().join(format!("lucid-dialogs-{}", std::process::id()));
        let portals = dir.join("share/xdg-desktop-portal/portals");
        std::fs::create_dir_all(&portals).unwrap();
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        let has =
            || file_chooser_installed(dir.join("bin").as_os_str(), dir.join("share").as_os_str());
        std::fs::write(portals.join("wlr.portal"), "Interfaces=a.ScreenCast;").unwrap();
        assert!(!has());
        std::fs::write(dir.join("bin/zenity"), "").unwrap();
        assert!(has());
        std::fs::remove_file(dir.join("bin/zenity")).unwrap();
        let chooser = "Interfaces=org.freedesktop.impl.portal.FileChooser;";
        std::fs::write(portals.join("gtk.portal"), chooser).unwrap();
        assert!(has());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
