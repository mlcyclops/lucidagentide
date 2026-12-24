// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What comes back when the old window closes ([`crate::old_window`]): the prompts its page had
//! not sent, and the session as it is now, with the turn that may still run.

use lucid_ui_kit::widgets::ToastOpts;

use super::super::composer::kinds::StagedAttachment;
use super::super::queue::{AddOpts, QueueMode, add_queued};
use super::{ChatArea, ChatPart};
use crate::areas::{AreaCtx, ShellEvent};
use crate::old_window::{Returned, Unsent};

#[derive(Debug)]
pub(super) struct Part;

impl ChatPart for Part {
    fn on_shell_event(&mut self, chat: &mut ChatArea, event: &ShellEvent, ctx: &AreaCtx<'_>) {
        if let Some(unsent) = event.get::<Unsent>() {
            take(chat, unsent, ctx);
        }
        if event.get::<Returned>().is_some() {
            chat.on_return(ctx);
        }
    }
}

/// The pictures and files of the page's message box go to this one, and its staged prompts behind
/// those staged here. The engine describes the files again; a picture is checked as a pasted one.
fn take(chat: &mut ChatArea, unsent: &Unsent, ctx: &AreaCtx<'_>) {
    let on_bar = chat.composer.images().to_vec();
    let pictures = chat.composer.check_images(&on_bar, &unsent.pictures);
    chat.composer.put_back_images(pictures);
    chat.composer
        .tray_mut()
        .adopt_ids(unsent.files.clone(), ctx.engine());
    let mut moved = 0;
    for prompt in &unsent.staged {
        let opts = AddOpts {
            atts: chat.composer.check_images(&[], &prompt.pictures),
            files: prompt
                .files
                .iter()
                .filter_map(StagedAttachment::from_json)
                .collect(),
            before: None,
            // None is dropped because this window has staged prompts of its own.
            cap: Some(usize::MAX),
        };
        // Refused: empty, or the same text as the one before it.
        if let Ok(staged) = add_queued(&chat.staged, &prompt.text, QueueMode::Hold, opts) {
            chat.staged = staged;
            chat.came_along.extend(chat.staged.last().cloned());
            moved += 1;
        }
    }
    if moved > 0 {
        let title = if moved == 1 {
            "1 staged prompt came along".to_owned()
        } else {
            format!("{moved} staged prompts came along")
        };
        let what = "They wait above the message box, as they did in the other window.";
        ctx.toast(ToastOpts::new(title, what).timeout(4000.0));
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::areas::{Area, NoEngine, Requests};
    use crate::old_window::UnsentPrompt;

    /// A picture of one point.
    const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

    #[test]
    fn what_the_page_had_not_sent_goes_on_here_behind_what_waits_here() {
        let mut chat = ChatArea::default();
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &NoEngine);
        let own = add_queued(
            &chat.staged,
            "staged here",
            QueueMode::Hold,
            AddOpts::default(),
        );
        chat.staged = own.expect("a prompt of this window");
        let file = json!({ "id": "f1", "name": "plan.pdf", "bytes": 10, "stagedPath": "/s/f1" });
        let picture = (PNG.to_owned(), Some("shot.png".to_owned()));
        let prompt = |text: &str, pictures: Vec<_>, files: Vec<_>| UnsentPrompt {
            text: text.to_owned(),
            pictures,
            files,
        };
        let unsent = Unsent {
            pictures: vec![picture.clone(), ("not a picture".to_owned(), None)],
            files: Vec::new(),
            staged: vec![
                prompt("then this", vec![picture], vec![file]),
                prompt("then this", Vec::new(), Vec::new()),
                prompt("  ", Vec::new(), Vec::new()),
                prompt("and that", Vec::new(), Vec::new()),
            ],
        };
        Area::on_event(&mut chat, &ShellEvent::of(unsent), &ctx);
        let staged: Vec<_> = chat
            .staged()
            .iter()
            .map(|s| (s.text.as_str(), s.atts.len(), s.files.len()))
            .collect();
        assert_eq!(
            staged,
            [
                ("staged here", 0, 0),
                ("then this", 1, 1),
                ("and that", 0, 0)
            ],
            "in order; the same text twice and an empty one are left out"
        );
        assert_eq!(chat.staged()[1].files[0].name, "plan.pdf");
        let names: Vec<_> = chat
            .composer
            .images()
            .iter()
            .map(|i| i.name.as_deref())
            .collect();
        assert_eq!(names, [Some("shot.png")], "what is no picture is left out");
        assert_eq!(q.take_toasts().len(), 1, "one notice for all of them");
    }
}
