// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The composer: a multi-line prompt field and its Send / Stop button (`#input` in app.ts).
//! Enter sends, Shift+Enter adds a line. Reused by any bar that sends a prompt (fleet lane,
//! worlds panel, Ask Lucid). A bar built [`ComposerOpts::with_attachments`] also gets the "+"
//! menu, the file tray, the image strip, drag and drop and Ctrl+U ([`Composer::ui_with`]).

pub mod attach_menu;
pub mod attachments;
mod chooser;
pub mod commands;
pub mod kinds;
pub(super) mod slash;
pub mod tray;

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use egui::{
    Color32, Frame, Id, Key, Modifiers, Rect, Sense, Stroke, TextBuffer, TextEdit, Ui, UiBuilder,
    vec2,
};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::{IconButton, IconButtonKind};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, clipboard_menu, one_line_label, tooltip};

use self::attach_menu::{PlusEvent, PlusItemId, PlusMenu, PlusMenuConfig};
use self::attachments::{
    Attachment, ImageBlock, MAX_ATTACHMENT_BYTES, REMOVE_IMAGE_LABEL, accept_attachment,
    prompt_image_blocks, thumb_tip,
};
use self::kinds::StagedAttachment;
use self::slash::{Prepared, SkillChip, Slash};
use self::tray::{
    AddFrom, PickedFile, Settler, Tray, base64, folder_drop_note, mime_of, off_thread,
};
use super::super::{AreaCtx, AreaId};
use crate::areas::settings::form::clicked_once;

/// The drop highlight's label (`bindFileDrop`).
pub const DROP_LABEL: &str = "Drop files to attach";

/// The prompt field's placeholder in app.ts (`#input`).
pub const PLACEHOLDER: &str = "Ask the agent\u{2026} every tool call is scanned";

/// How a composer is set up.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ComposerOpts {
    /// Placeholder of the empty field.
    pub placeholder: String,
    /// What a screen reader calls the field.
    pub name: String,
    /// Rows shown before the field scrolls (app.ts `autosize` grows to 3).
    pub max_rows: usize,
    /// egui id salt; give each composer on screen its own.
    pub id_salt: String,
    /// The "+" menu rows when this bar takes files; `None` = text only.
    pub attachments: Option<PlusMenuConfig>,
    /// "/" commands and skills (the main composer only: a lane's own agent never sees them).
    /// Needs [`ComposerOpts::with_attachments`].
    pub slash: bool,
}

impl Default for ComposerOpts {
    fn default() -> Self {
        Self {
            placeholder: PLACEHOLDER.to_owned(),
            name: "Message the agent".to_owned(),
            max_rows: 3,
            id_salt: "lucid-composer".to_owned(),
            attachments: None,
            slash: false,
        }
    }
}

impl ComposerOpts {
    /// The defaults with `placeholder`.
    pub fn with_placeholder(placeholder: impl Into<String>) -> Self {
        let placeholder = placeholder.into();
        Self {
            name: placeholder.clone(),
            placeholder,
            ..Self::default()
        }
    }

    /// These options with "/" commands and skills.
    #[must_use]
    pub fn with_slash(mut self) -> Self {
        self.slash = true;
        self
    }

    /// These options with the "+" menu, file tray and image strip ([`PlusMenuConfig::full`] for
    /// the main composer, [`PlusMenuConfig::ask_lucid`] for Ask Lucid).
    #[must_use]
    pub fn with_attachments(mut self, menu: PlusMenuConfig) -> Self {
        self.attachments = Some(menu);
        self
    }
}

/// What goes with a send besides its text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Outgoing {
    /// Image blocks of the strip (`images` in the `/api/chat` body).
    pub images: Vec<ImageBlock>,
    /// Staged files now marked sending (their ids are `attachments`).
    pub files: Vec<StagedAttachment>,
    /// The strip entries behind `images`, for [`Composer::put_back_images`] if the send fails.
    pub staged: Vec<Attachment>,
}

/// What the user asked for this frame.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ComposerAction {
    /// Send this prompt (the field is cleared).
    Send(String),
    /// Stop the running turn.
    Stop,
}

/// A prompt field with its Send / Stop button.
#[derive(Debug)]
pub struct Composer {
    opts: ComposerOpts,
    text: String,
    tray: Tray,
    menu: PlusMenu,
    images: Vec<Attachment>,
    /// Images being read off the UI thread, by name, in the order they were added.
    loading: VecDeque<(String, Receiver<Option<String>>)>,
    img_seq: u64,
    had_focus: bool,
    policy_asked: bool,
    /// The rest of the drop zone besides the bar (the chat column), from the last frame.
    drop_zone: Option<egui::Rect>,
    /// The box's height last frame.
    box_h: f32,
    /// Where the box drew last (the "/" popup sits above it).
    box_rect: Rect,
    slash: Option<Slash>,
    paused: bool,
}

impl Composer {
    /// An empty composer.
    pub fn new(opts: ComposerOpts) -> Self {
        let menu = PlusMenu::new(&opts.id_salt);
        let slash = opts.slash.then(Slash::default);
        Self {
            opts,
            text: String::new(),
            tray: Tray::new(),
            menu,
            images: Vec::new(),
            loading: VecDeque::new(),
            img_seq: 0,
            had_focus: false,
            policy_asked: false,
            drop_zone: None,
            box_h: BOX_H,
            box_rect: Rect::NOTHING,
            slash,
            paused: false,
        }
    }

    /// Pauses Send while the session status is checked (app.ts `recoveryChecking`).
    pub fn pause(&mut self) {
        self.paused = true;
    }

    /// Ends [`Composer::pause`].
    pub fn resume(&mut self) {
        self.paused = false;
    }

    /// Whether [`Composer::pause`] holds Send.
    pub(in super::super) fn is_paused(&self) -> bool {
        self.paused
    }

    /// The file tray (queued prompts take and restore its files).
    pub fn tray_mut(&mut self) -> &mut Tray {
        &mut self.tray
    }

    /// The staged images of the strip.
    #[must_use]
    pub fn images(&self) -> &[Attachment] {
        &self.images
    }

    /// Takes what goes with the send just made: the strip's images (cleared) and the ready
    /// files (held as sending until a [`Settler`] settles them).
    pub fn take_outgoing(&mut self) -> Outgoing {
        let images = prompt_image_blocks(&self.images);
        Outgoing {
            images,
            files: self.tray.hold(),
            staged: std::mem::take(&mut self.images),
        }
    }

    /// Takes the strip's images off the bar (to a staged prompt).
    pub fn take_images(&mut self) -> Vec<Attachment> {
        std::mem::take(&mut self.images)
    }

    /// Puts the images of a prompt that was not sent back on the strip, ahead of newer ones.
    pub fn put_back_images(&mut self, mut staged: Vec<Attachment>) {
        staged.append(&mut self.images);
        self.images = staged;
    }

    /// Checks pictures that come with a prompt from elsewhere as a pasted one is checked, `held` being
    /// those the prompt has already. What does not pass is left out.
    pub fn check_images(
        &mut self,
        held: &[Attachment],
        list: &[(String, Option<String>)],
    ) -> Vec<Attachment> {
        let mut all = held.to_vec();
        for (url, name) in list {
            self.img_seq += 1;
            let id = format!("att_{}", self.img_seq);
            if let Ok(a) = accept_attachment(&all, url, &id, name.as_deref()) {
                all.push(a);
            }
        }
        all.split_off(held.len())
    }

    /// Settles held files from an engine reply.
    #[must_use]
    pub fn settler(&self) -> Settler {
        self.tray.settler()
    }

    /// Starts reading the image files the tray routed here (`stageImageFiles`): one that is over
    /// the limit toasts "Image too large" at once, the rest are read and encoded off the UI thread.
    fn read_images(&mut self, ctx: &AreaCtx<'_>) {
        let mut files = self.tray.take_images();
        files.retain(|f| {
            let fits = usize::try_from(f.size).is_ok_and(|s| s <= MAX_ATTACHMENT_BYTES);
            if !fits {
                let name = if f.name.is_empty() { "image" } else { &f.name };
                ctx.toast(
                    ToastOpts::new("Image too large", format!("{name} exceeds the limit."))
                        .tone(ToastTone::Warn),
                );
            }
            fits
        });
        let names: Vec<String> = files.iter().map(|f| f.name.clone()).collect();
        let reads = off_thread(files, |f| image_url(&f));
        self.loading.extend(names.into_iter().zip(reads));
    }

    /// Puts the images that have been read on the strip, in order (`addPastedImage`): toasts
    /// "Image attached" or "Couldn't attach image".
    fn land_images(&mut self, ctx: &AreaCtx<'_>) {
        while let Some((_, read)) = self.loading.front() {
            let url = match read.try_recv() {
                Err(TryRecvError::Empty) => return,
                read => read.ok().flatten(),
            };
            let Some((name, _)) = self.loading.pop_front() else {
                return;
            };
            match url {
                Some(url) => self.put_image(&url, Some(&name), ctx),
                None => ctx.toast(
                    ToastOpts::new("Couldn't attach image", "The file could not be read.")
                        .tone(ToastTone::Warn),
                ),
            }
        }
    }

    /// An image pasted from the clipboard (`addPastedImage`), sent on as a PNG.
    fn paste_image(&mut self, image: &egui::ColorImage, ctx: &AreaCtx<'_>) {
        let limit = self.tray.policy().filter(|p| p.enabled);
        if limit.is_some_and(|p| self.draft_atts() >= p.files) {
            ctx.toast(
                ToastOpts::new("Couldn't attach image", "This message is full.")
                    .tone(ToastTone::Warn),
            );
            return;
        }
        let Some(bytes) = png_of(image) else {
            ctx.toast(
                ToastOpts::new("Couldn't attach image", "The image could not be read.")
                    .tone(ToastTone::Warn),
            );
            return;
        };
        if bytes.len() > MAX_ATTACHMENT_BYTES {
            ctx.toast(
                ToastOpts::new("Image too large", "The pasted image exceeds the limit.")
                    .tone(ToastTone::Warn),
            );
            return;
        }
        let url = format!("data:image/png;base64,{}", base64(&bytes));
        self.put_image(&url, None, ctx);
    }

    fn put_image(&mut self, url: &str, name: Option<&str>, ctx: &AreaCtx<'_>) {
        self.img_seq += 1;
        let id = format!("att_{}", self.img_seq);
        match accept_attachment(&self.images, url, &id, name) {
            Ok(a) => {
                self.images.push(a);
                ctx.toast(
                    ToastOpts::new(
                        "Image attached",
                        "Add instructions, then press Enter to send.",
                    )
                    .timeout(1800.0),
                );
            }
            Err(e) => ctx.toast(
                ToastOpts::new("Couldn't attach image", e.to_string()).tone(ToastTone::Warn),
            ),
        }
    }

    /// Hands `files` to the bar as a pick or drop would (images to the strip, the rest staged).
    pub fn add_files(&mut self, files: Vec<PickedFile>, from: AddFrom, ctx: &AreaCtx<'_>) {
        self.tray.set_image_count(self.image_count());
        self.tray.add(files, from, ctx.engine());
        self.land(ctx);
    }

    /// Images on the strip and on their way to it.
    fn image_count(&self) -> usize {
        self.images.len() + self.loading.len()
    }

    /// Whether something added is not yet on the bar, ready to go: a folder or an image being
    /// read, or a file being scanned.
    pub(in super::super) fn is_staging(&self) -> bool {
        self.tray.pending() > 0 || !self.loading.is_empty() || self.menu.is_reading()
    }

    fn land(&mut self, ctx: &AreaCtx<'_>) {
        self.read_images(ctx);
        self.land_images(ctx);
        for note in self.tray.take_notes() {
            ctx.toast(
                ToastOpts::new("Folder added", note)
                    .tone(ToastTone::Info)
                    .timeout(7000.0),
            );
        }
    }

    /// The image strip (`renderComposerThumbs`), hidden when empty.
    fn strip_ui(&mut self, ui: &mut Ui) {
        if self.images.is_empty() {
            return;
        }
        let mut remove = None;
        ui.horizontal_wrapped(|ui| {
            for a in &self.images {
                let v = ui.visuals().clone();
                Frame::new()
                    .fill(v.faint_bg_color)
                    .stroke(Stroke::new(1.0, v.widgets.noninteractive.bg_stroke.color))
                    .corner_radius(6)
                    .inner_margin(4)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            tray::file_icon(ui, kinds::AttachKind::Image, "");
                            ui.scope(|ui| {
                                ui.set_max_width(120.0);
                                tooltip(one_line_label(ui, thumb_tip(a)), thumb_tip(a));
                            });
                            let x = lucid_ui_kit::widgets::icon_button(
                                ui,
                                "\u{d7}",
                                REMOVE_IMAGE_LABEL,
                            );
                            if clicked_once(&x) {
                                remove = Some(a.id.clone());
                            }
                        });
                    });
            }
        });
        if let Some(id) = remove {
            self.images.retain(|a| a.id != id);
        }
    }

    /// Draws the bar with ctx: as [`Self::ui`], plus (for a bar built
    /// [`ComposerOpts::with_attachments`]) the image strip, the file tray, the "+" menu, the path
    /// field where no system dialog can open, drag and drop with its highlight, and Ctrl+U. Menu rows for Knowledge, Skills and
    /// Connectors open their areas. A bar with files or images sends with no text.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "the shared composer contract other bars code against is `running: bool`"
    )]
    pub fn ui_with(
        &mut self,
        ui: &mut Ui,
        running: bool,
        ctx: &AreaCtx<'_>,
    ) -> Option<ComposerAction> {
        let Some(cfg) = self.opts.attachments.clone() else {
            return self.ui(ui, running);
        };
        let engine = ctx.engine();
        let id = self.field_id();
        // The policy is asked once, and again when the field takes focus after a failed ask.
        let focused = ui.memory(|m| m.has_focus(id));
        if self.tray.policy().is_none() && (!self.policy_asked || focused && !self.had_focus) {
            self.policy_asked = true;
            self.tray.ensure_policy(engine);
        }
        self.had_focus = focused;
        self.tray.set_image_count(self.image_count());
        if self.tray.drain(engine) || self.tray.has_replies() {
            ui.ctx().request_repaint();
        }
        self.land(ctx);
        let enabled = self.tray.policy().is_some_and(|p| p.enabled);
        // Ctrl+U (Cmd+U) on the focused field opens Add files (`isAttachShortcut`).
        if enabled && focused && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::U)) {
            self.menu.pick_files(ctx);
        }
        // An image on the clipboard arrives as its own event (text pastes go to the field).
        if focused {
            let pasted: Vec<_> = ui.input(|i| {
                i.events
                    .iter()
                    .filter_map(|e| match e {
                        egui::Event::PasteImage(image) => Some(Arc::clone(image)),
                        _ => None,
                    })
                    .collect()
            });
            for image in pasted {
                self.paste_image(&image, ctx);
            }
        }
        let top = ui.cursor().min;
        self.strip_ui(ui);
        if !self.tray.items().is_empty()
            && let Some(key) = self.tray.ui(ui)
        {
            self.tray.remove(&key, engine);
        }
        if let Some(PlusEvent::Add(files, from)) = self.menu.path_ui(ui, ctx) {
            self.add_files(files, from, ctx);
        }
        // Folders, images and large files are read on threads of their own: keep drawing until
        // they land.
        if self.is_staging() {
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        }
        if !running
            && let Some(s) = &mut self.slash
            && let Some(i) = s.keys(ui, id, &self.text)
        {
            s.apply(i, ui, id, &mut self.text, ctx);
        }
        let mut act = self.ui(ui, running);
        // Hidden while a turn streams (`updateSlashAC`).
        if let Some(s) = &mut self.slash {
            let shown = if running { "" } else { &self.text };
            if let Some(i) = s.popup(ui, id, shown, self.box_rect, ctx) {
                s.apply(i, ui, id, &mut self.text, ctx);
            }
        }
        self.drop_ui(
            ui,
            egui::Rect::from_min_max(top, ui.min_rect().max),
            &cfg,
            ctx,
        );
        if matches!(act, Some(ComposerAction::Send(_)))
            && !self.may_send(ctx)
            && let Some(ComposerAction::Send(t)) = act.take()
        {
            self.text = t;
        }
        act
    }

    /// Whether a prompt may leave now (app.ts `send()`): not while something added is still being
    /// read or scanned, nor while Send is paused ([`Composer::pause`]). A refusal says why in a
    /// toast.
    pub fn may_send(&self, ctx: &AreaCtx<'_>) -> bool {
        let (title, desc) = if self.is_staging() {
            (
                "Files are still being scanned",
                "Send again in a moment: a file goes with a prompt only after LUCID has copied and scanned it.",
            )
        } else if self.paused {
            (
                "Checking connection",
                "Wait for the status check, or reconnect before sending.",
            )
        } else {
            return true;
        };
        ctx.toast(
            ToastOpts::new(title, desc)
                .tone(ToastTone::Warn)
                .timeout(4000.0),
        );
        false
    }

    /// The "+" button and its menu, first in the tools row under the box, and the chip of the
    /// active skill. No "+" for a bar without attachments or while the managed policy turns
    /// them off.
    pub fn plus_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        if let Some(cfg) = self.opts.attachments.clone()
            && self.tray.policy().is_some_and(|p| p.enabled)
        {
            match self.menu.button_ui(ui, &cfg, ctx) {
                Some(PlusEvent::Open(PlusItemId::Knowledge)) => ctx.open(AreaId::KnowledgeFlat),
                Some(PlusEvent::Open(PlusItemId::Skills)) => ctx.open(AreaId::SkillsPlugins),
                Some(PlusEvent::Open(PlusItemId::Connectors)) => ctx.open(AreaId::Providers),
                _ => {}
            }
        }
        if let Some(s) = &self.slash
            && let Some(name) = s.active_skill()
        {
            let label = format!("Skill: {name} \u{d7}");
            let chip = lucid_ui_kit::parts::Button::new(&label)
                .tip("Clear|Stop guiding the agent with this skill");
            if ui.add(chip).clicked() {
                s.clear_skill(ctx.engine());
            }
        }
    }

    /// The skill the engine holds, by its name.
    pub(in super::super) fn active_skill(&self) -> Option<&str> {
        self.slash.as_ref()?.active_skill()
    }

    /// Where a skill asked for outside the prompt bar is told to it.
    pub(in super::super) fn skill_chip(&self) -> SkillChip {
        self.slash
            .as_ref()
            .map(Slash::skill_chip)
            .unwrap_or_default()
    }

    /// Runs the "/" commands of a prompt about to be sent.
    pub(in super::super) fn prepare(&mut self, text: &str, ctx: &AreaCtx<'_>) -> Prepared {
        let atts = self.draft_atts();
        match &mut self.slash {
            Some(s) => s.prepare(text, atts, ctx),
            None => Prepared::Send(text.to_owned()),
        }
    }

    /// The session changed: the prompt that waited for the engine stays in the field and is not sent by itself.
    pub(in super::super) fn stop_waiting(&mut self) {
        if let Some(s) = &mut self.slash {
            s.stop_waiting();
        }
    }

    /// A prompt in the field waits for the engine's answers ([`Self::prepare`]).
    pub(in super::super) fn awaits_engine(&self) -> bool {
        self.slash.as_ref().is_some_and(Slash::is_waiting)
    }

    /// The prompt in the field, once the engine gave the answers it waited for ([`Self::prepare`]).
    pub(in super::super) fn take_ready(&mut self, ctx: &AreaCtx<'_>) -> Option<String> {
        if self.paused || self.is_staging() {
            return None;
        }
        let text = self.text.trim();
        if !self.slash.as_mut()?.ready(text, ctx) {
            return None;
        }
        let text = text.to_owned();
        self.text.clear();
        Some(text)
    }

    /// A command the agent saved joins the "/" list.
    pub(in super::super) fn add_command(&mut self, c: lucid_api::agents::UserCommand) {
        if let Some(s) = &mut self.slash {
            s.add_command(c);
        }
    }

    /// Widens the drop zone past the bar to `rect` (the chat column the bar belongs to).
    pub fn set_drop_zone(&mut self, rect: egui::Rect) {
        self.drop_zone = Some(rect);
    }

    /// Takes files dropped on the chat; highlights `rect` with [`DROP_LABEL`] while files hover.
    fn drop_ui(&mut self, ui: &mut Ui, rect: egui::Rect, cfg: &PlusMenuConfig, ctx: &AreaCtx<'_>) {
        let (hovering, dropped) =
            ui.input(|i| (!i.raw.hovered_files.is_empty(), i.raw.dropped_files.clone()));
        if !hovering && dropped.is_empty() {
            return;
        }
        // A drop outside the chat column and its bar (app.ts bindFileDrop binds the column), or over
        // an overlay or another window (Settings, the Timeline), is not the chat's. A platform that
        // reports no pointer during the drag leaves only the overlay check.
        let zone = self.drop_zone.map_or(rect, |z| z.union(rect));
        let layer = ui.layer_id();
        let modal = ui.ctx().memory(egui::Memory::top_modal_layer);
        let pos = ui.input(|i| i.pointer.latest_pos());
        if pos.is_some_and(|p| !zone.contains(p)) {
            return;
        }
        let over = pos.and_then(|p| ui.ctx().layer_id_at(p));
        if modal.into_iter().chain(over).any(|l| l != layer) {
            return;
        }
        if hovering {
            let accent = ui.visuals().selection.stroke.color;
            let p = ui.painter();
            p.rect(
                rect.expand(2.0),
                8,
                accent.gamma_multiply(0.12),
                Stroke::new(1.5, accent),
                egui::StrokeKind::Outside,
            );
            p.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                DROP_LABEL,
                egui::FontId::proportional(14.0),
                if ui.visuals().dark_mode {
                    Color32::WHITE
                } else {
                    accent
                },
            );
        }
        if dropped.is_empty() {
            return;
        }
        let mut folders = 0u64;
        let mut files = Vec::new();
        for d in dropped {
            let p = d.path();
            if p.is_dir() {
                folders += 1;
            } else {
                files.extend(PickedFile::from_path(p));
            }
        }
        let note = folder_drop_note(folders, cfg.has_folder());
        if !note.is_empty() {
            ctx.toast(
                ToastOpts::new("Folder not added", note)
                    .tone(ToastTone::Info)
                    .timeout(6000.0),
            );
        }
        self.add_files(files, AddFrom::Files, ctx);
    }

    /// The prompt as typed.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Images on the strip (or on their way to it) plus files on the tray (staging or ready).
    #[must_use]
    pub fn draft_atts(&self) -> usize {
        self.image_count() + self.tray.count()
    }

    /// app.ts composerHasDraft: text, images, files or a folder the user is putting together.
    #[must_use]
    pub fn has_draft(&self) -> bool {
        !self.text.trim().is_empty() || self.draft_atts() > 0 || self.menu.is_reading()
    }

    /// Replaces the prompt.
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
    }

    /// Puts `text` back ahead of anything typed since.
    pub(in super::super) fn put_back_text(&mut self, mut text: String) {
        if !self.text.trim().is_empty() {
            text.push('\n');
            text.push_str(&self.text);
        }
        self.text = text;
    }

    /// The egui id of the text field (focus checks by callers).
    pub fn field_id(&self) -> Id {
        Id::unique(&self.opts.id_salt)
    }

    /// Draws the field and button. While `running` (a turn streams) the button is Stop and
    /// Enter does not send. A blank prompt never sends.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "the shared composer contract other bars code against is `running: bool`"
    )]
    pub fn ui(&mut self, ui: &mut Ui, running: bool) -> Option<ComposerAction> {
        let id = self.field_id();
        // Any non-Shift Enter (plain, Ctrl or Cmd) in the focused field is taken before the field
        // sees it, so only Shift+Enter reaches it as a newline. While a turn runs it does nothing.
        let enter = ui.memory(|m| m.has_focus(id))
            && ui.input_mut(|i| {
                let mods = i.modifiers;
                !mods.shift && i.consume_key(mods, Key::Enter)
            });
        let row = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(vec2(row, self.box_h), Sense::hover());
        // `.send-btn` sits at the bottom, outside the box.
        let send = Rect::from_min_max(rect.max - vec2(SEND, SEND), rect.max);
        self.box_rect = rect.with_max_x(send.left() - 8.0);
        self.field_ui(ui, self.box_rect);
        // Staged images or files are a prompt too (app.ts send: text, images or files). Read after
        // the field, so this frame's typing counts (app.ts: Send disabled when empty).
        let has = self.has_draft();
        let pressed = ui
            .scope_builder(UiBuilder::new().max_rect(send), |ui| {
                self.send_ui(ui, running, has)
            })
            .inner;
        match (running, pressed, enter && !self.paused) {
            (true, true, _) => Some(ComposerAction::Stop),
            (false, true, _) | (false, _, true) if has => {
                // app.ts send() trims the prompt.
                let text = self.text.trim().to_owned();
                self.text.clear();
                Some(ComposerAction::Send(text))
            }
            _ => None,
        }
    }

    /// `.composer` and its textarea in `rect`; the box follows the text's height a frame later.
    fn field_ui(&mut self, ui: &mut Ui, rect: Rect) {
        let l = look(ui.ctx());
        let part = &l.composer;
        let id = self.field_id();
        let focused = ui.memory(|m| m.has_focus(id));
        let face = if focused { &part.focus } else { &part.rest };
        face.paint(ui.painter(), rect);
        let style = l.composer_text.text;
        let color = if focused { l.txt_3 } else { l.txt_4 };
        let mut layouter = |ui: &Ui, text: &dyn TextBuffer, width: f32| {
            style.wrapped(ui.ctx(), text.as_str(), l.txt, width)
        };
        // `.composer textarea`: `padding: 7px 0 7px 4px`.
        let pad = vec2(part.pad.left + 1.0, part.pad.top + 1.0) + vec2(4.0, 7.0);
        let inner = Rect::from_min_max(rect.min + pad, rect.max - vec2(part.pad.right + 1.0, 0.0));
        if self.text.is_empty() {
            // `:placeholder-shown`: one line, ellipsized (#788); egui's own hint would wrap.
            let hint = &self.opts.placeholder;
            let hint = style.one_line(ui.ctx(), hint, color, inner.width());
            ui.painter().galley(inner.min, hint, color);
        }
        let used = ui
            .scope_builder(UiBuilder::new().max_rect(inner), |ui| {
                let max = style.line_px() * row_count(self.opts.max_rows);
                egui::ScrollArea::vertical()
                    .id_salt(("composer-scroll", &self.opts.id_salt))
                    .max_height(max)
                    .min_scrolled_height(max)
                    .show(ui, |ui| {
                        let mut field = ui.add(
                            TextEdit::multiline(&mut self.text)
                                .id(id)
                                .frame(Frame::NONE)
                                .margin(egui::Margin::ZERO)
                                .desired_rows(1)
                                .desired_width(f32::INFINITY)
                                .layouter(&mut layouter),
                        );
                        clipboard_menu(&mut field, &mut self.text);
                    })
                    .content_size
                    .y
                    .min(max)
            })
            .inner;
        ui.ctx().accesskit_node_builder(id, |n| {
            n.set_label(self.opts.name.as_str());
            n.set_placeholder(self.opts.placeholder.as_str());
        });
        let height = (used + 2.0 * pad.y).max(BOX_H);
        if (height - self.box_h).abs() > 0.5 {
            self.box_h = height;
            ui.ctx().request_repaint();
        }
    }

    /// Send, or Stop while a turn runs. True when pressed.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "the two facts the button's state is made of"
    )]
    fn send_ui(&self, ui: &mut Ui, running: bool, has: bool) -> bool {
        if running {
            let stop = IconButton::new("square", "Stop|Interrupt the reply + tool calls");
            return ui
                .add(stop.kind(IconButtonKind::Stop).glyph_size(16.0))
                .clicked();
        }
        let send = IconButton::new("send", "Send|Enter").kind(IconButtonKind::Send);
        // A disabled control shows only its disabled-hover tip.
        let (title, detail) = if self.paused {
            (
                "Checking connection",
                "Sending is paused until session status is confirmed",
            )
        } else {
            ("Send", "Enter")
        };
        ui.add_enabled(!self.paused && has, send)
            .on_disabled_hover_ui(|ui| {
                ui.strong(title);
                ui.label(detail);
            })
            .clicked()
    }
}

/// `.composer` around one line of text: 22.5 + 14 of the textarea, 16 of padding, the border.
const BOX_H: f32 = 54.5;
/// `.send-btn`.
const SEND: f32 = 36.0;

/// The data URL of an image file, read no further than one byte past the limit (a larger one is
/// then refused); `None` when it cannot be read. Runs off the UI thread.
fn image_url(f: &PickedFile) -> Option<String> {
    let limit = u64::try_from(MAX_ATTACHMENT_BYTES).unwrap_or(u64::MAX);
    let bytes = f.read_max(limit).ok()?;
    Some(format!(
        "data:{};base64,{}",
        mime_of(&f.name),
        base64(&bytes)
    ))
}

/// `image` as a PNG file.
fn png_of(image: &egui::ColorImage) -> Option<Vec<u8>> {
    let [w, h] = image.resolution();
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, u32::try_from(w).ok()?, u32::try_from(h).ok()?);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_compression(png::Compression::Fast);
    let pixels: Vec<u8> = image
        .pixels()
        .iter()
        .flat_map(Color32::to_srgba_unmultiplied)
        .collect();
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(&pixels).ok()?;
    writer.finish().ok()?;
    Some(out)
}

fn row_count(rows: usize) -> f32 {
    u16::try_from(rows).map_or(f32::from(u16::MAX), f32::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_is_the_app_ts_text() {
        assert_eq!(
            Composer::new(ComposerOpts::default()).opts.placeholder,
            "Ask the agent\u{2026} every tool call is scanned"
        );
        let mut c = Composer::new(ComposerOpts::with_placeholder("Ask Lucid"));
        c.set_text("hi");
        assert_eq!(c.text(), "hi");
        assert_eq!(c.opts.placeholder, "Ask Lucid");
    }
}
