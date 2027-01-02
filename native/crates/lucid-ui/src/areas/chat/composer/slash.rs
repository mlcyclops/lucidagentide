// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! P-SLASH.1 / P-CMD.1: "/" on the main prompt bar. The autocomplete popup (`updateSlashAC`,
//! `applySlash`, `slashKeydown` in app.ts) and what a sent prompt's commands do
//! (`resolveSendText`, `activateUserCommandSkill`).
//!
//! The lists (`/api/commands`, `/api/usercommand`, `/api/skills`) are asked when a "/" word is
//! typed, never polled. A list that did not load is said so, and a command is not sent as plain
//! text while the saved commands are unknown.
//!
//! `/goal`, typed alone or picked from the list, opens the goal form. Not offered, because this app
//! has no form for it yet: `/figma`. Typed, it is answered with a notice and nothing is sent; so is
//! `/goal` with words after it.

use std::sync::{Arc, Mutex, PoisonError};

use egui::accesskit::Role;
use egui::text::{CCursor, CCursorRange};
use egui::text_edit::TextEditState;
use egui::{
    Align, Area, EventFilter, Frame, Id, Key, Layout, Modifiers, Order, Rect, ScrollArea, Sense,
    Stroke, Ui, WidgetInfo, pos2, vec2,
};
use lucid_api::agents::{OmpCommand, UserCommand};
use lucid_ui_kit::look::look;
use lucid_ui_kit::type_scale::{self, TypeStyle};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::{Value, json};

use super::super::goal::OpenGoal;
use super::commands::{
    agent_interview_prompt, command_builder_prompt, expand_body, expand_inline, inline_tokens,
    leading_args, slash_token,
};
use crate::areas::skills_plugins::bundled::{BundledSkill, Flavor, installed_skills};
use crate::areas::skills_plugins::dir::{Overrides, SkillView};
use crate::areas::skills_plugins::gov::{SkillRoot, skill_key};
use crate::areas::{AreaCtx, Engine, EngineCall, ShellEvent};

/// The popup's head line.
const HEAD: &str = "Tab to complete \u{b7} Up/Down to move \u{b7} Esc to dismiss";
/// Under the head while a list could not be read.
const NOT_LOADED: &str = "Some commands could not be loaded.";

const USAGE_KEY: &str = "lucid.skill-usage";
/// Names a saved command cannot take (`RESERVED_COMMAND_NAMES`): their tokens never wait for the
/// saved list.
const RESERVED: [&str; 16] = [
    "agent", "command", "commands", "skill", "skills", "goal", "loop", "task", "help", "new",
    "clear", "stop", "cancel", "reset", "undo", "redo",
];
const MAX_ROWS: usize = 8;
/// `.sl-nm`, `.sl-hint`, `.sl-head`.
const NAME: TypeStyle = TypeStyle::new(13.0).weight(600.0).mono();
const HINT: TypeStyle = TypeStyle::new(11.5);
const HEAD_STYLE: TypeStyle = type_scale::TINY;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Bundled,
    Project,
    Command,
}

#[derive(Debug, Clone)]
struct Item {
    label: String,
    hint: String,
    kind: Kind,
    /// A built-in skill runs on pick; anything else completes its text.
    skill: Option<&'static BundledSkill>,
    uses: u64,
}

impl Item {
    fn complete(label: String, hint: String, kind: Kind, uses: u64) -> Self {
        Self {
            label,
            hint,
            kind,
            skill: None,
            uses,
        }
    }
}

/// One engine list: not asked, asked, read, or failed.
#[derive(Debug, Default)]
enum List<T> {
    #[default]
    Unasked,
    Asked,
    Ready(Vec<T>),
    Failed,
}

impl<T> List<T> {
    fn get(&self) -> &[T] {
        match self {
            Self::Ready(v) => v,
            _ => &[],
        }
    }

    /// A newer reply replaces the list; a failed refresh keeps what was read before.
    fn land(&mut self, r: Option<Vec<T>>) {
        match r {
            Some(v) => *self = Self::Ready(v),
            None if !matches!(self, Self::Ready(_)) => *self = Self::Failed,
            None => {}
        }
    }
}

#[derive(Debug)]
enum Reply {
    Omp(Option<Vec<OmpCommand>>),
    User(Option<Vec<UserCommand>>),
    Skills(Option<Vec<SkillView>>),
    Activated {
        command: String,
        name: String,
        source: &'static str,
        ok: bool,
    },
    Cleared(bool),
}

type Inbox = Arc<Mutex<Vec<Reply>>>;

/// Tells the prompt bar which skill the engine holds now, from wherever it was asked.
#[derive(Debug, Clone, Default)]
pub(in crate::areas) struct SkillChip(Inbox);

impl SkillChip {
    /// The engine confirmed `name`; empty is none. It is said and shown as a skill turned on at
    /// the bar.
    pub(in crate::areas) fn tell(&self, name: &str) {
        let reply = if name.is_empty() {
            Reply::Cleared(true)
        } else {
            let Some(s) = installed_skills(Flavor::Agent).find(|s| s.name == name) else {
                return;
            };
            Reply::Activated {
                command: s.command.to_owned(),
                name: name.to_owned(),
                source: "bundled",
                ok: true,
            }
        };
        push(&self.0, reply);
    }
}

fn push(inbox: &Inbox, r: Reply) {
    inbox.lock().unwrap_or_else(PoisonError::into_inner).push(r);
}

/// The `data` of an `{ ok: true, data }` reply.
fn data(body: &str) -> Option<Value> {
    let mut v: Value = serde_json::from_str(body).ok()?;
    if v.get("ok").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    v.get_mut("data").map(Value::take).filter(|d| !d.is_null())
}

fn get<T: Send + 'static>(
    engine: &dyn Engine,
    inbox: &Inbox,
    path: &str,
    read: fn(Value) -> Option<Vec<T>>,
    reply: fn(Option<Vec<T>>) -> Reply,
) {
    let inbox = Arc::clone(inbox);
    engine.call(
        EngineCall::get(path),
        Box::new(move |r| push(&inbox, reply(r.ok().and_then(|b| data(&b)).and_then(read)))),
    );
}

/// What a sent prompt becomes.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::areas) enum Prepared {
    /// Send this text to the engine (the transcript shows what was typed).
    Send(String),
    /// A command did its work; nothing is sent.
    Done,
    /// Not sent; the text goes back into the field.
    Keep,
    /// The command did its work; this text after it goes back into the field.
    Rest(String),
}

/// A prompt that stays in the field until the engine answered: its skills, or the saved commands.
#[derive(Debug)]
struct Waiting {
    text: String,
    /// Its own skills are among those asked for.
    asked: bool,
}

/// The "/" state of one prompt bar.
#[derive(Debug, Default)]
pub(super) struct Slash {
    inbox: Inbox,
    omp: List<OmpCommand>,
    user: List<UserCommand>,
    skills: List<SkillView>,
    /// Bumped whenever a list changes, so the rows are rebuilt only then.
    version: u64,
    rows: Vec<Item>,
    rows_for: Option<(String, u64)>,
    selected: usize,
    /// The popup showed last frame: its keys are the popup's.
    open: bool,
    /// The text Esc closed the popup on.
    dismissed: Option<String>,
    /// The text a failed list already refused once; sending it again sends it as typed.
    refused: Option<String>,
    /// The skill the engine holds, by its chip label.
    active: Option<String>,
    waiting: Option<Waiting>,
    /// The skills the engine has not answered yet, by chip label.
    asking: Vec<String>,
    /// The prompt whose own skills are all on: it is on its way out.
    turned_on: Option<String>,
}

impl Slash {
    pub(super) fn active_skill(&self) -> Option<&str> {
        self.active.as_deref()
    }

    pub(super) fn skill_chip(&self) -> SkillChip {
        SkillChip(Arc::clone(&self.inbox))
    }

    /// Whether the prompt that waited in the field can go now. One the user changed waits no more.
    pub(super) fn ready(&mut self, text: &str, ctx: &AreaCtx<'_>) -> bool {
        self.waiting.take_if(|w| w.text != text);
        if self.waiting.is_none() {
            return false;
        }
        self.drain(ctx);
        if !self.asking.is_empty() || matches!(self.user, List::Asked) {
            return false;
        }
        let Some(w) = self.waiting.take() else {
            return false;
        };
        self.turned_on = w.asked.then_some(w.text);
        true
    }

    pub(super) fn is_waiting(&self) -> bool {
        self.waiting.is_some()
    }

    /// The prompt in the field waits no more: it goes with the next press.
    pub(super) fn stop_waiting(&mut self) {
        self.waiting = None;
    }

    /// Leaves `text` in the field until the engine answered.
    fn wait(&mut self, text: &str) -> Prepared {
        let asked = self.waiting.as_ref().is_some_and(|w| w.asked);
        self.waiting = Some(Waiting {
            text: text.to_owned(),
            asked,
        });
        Prepared::Keep
    }

    fn load(&mut self, engine: &dyn Engine) {
        if !matches!(self.omp, List::Ready(_)) {
            self.omp = List::Asked;
        }
        get(
            engine,
            &self.inbox,
            "/api/commands",
            |d| serde_json::from_value(d).ok(),
            Reply::Omp,
        );
        self.load_user(engine);
        get(
            engine,
            &self.inbox,
            "/api/skills",
            |d| Some(SkillView::list_from(&d)),
            Reply::Skills,
        );
    }

    fn load_user(&mut self, engine: &dyn Engine) {
        // A failed list stays said to be failed while it is asked again.
        if matches!(self.user, List::Unasked) {
            self.user = List::Asked;
        }
        get(
            engine,
            &self.inbox,
            "/api/usercommand",
            |d| serde_json::from_value(d).ok(),
            Reply::User,
        );
    }

    /// A command saved during this run (`onSlashCommandCreated`) joins the list.
    pub(super) fn add_command(&mut self, c: UserCommand) {
        if let List::Ready(v) = &mut self.user {
            v.retain(|x| x.name != c.name);
            v.insert(0, c);
            self.version += 1;
        }
    }

    /// Lands engine replies.
    pub(super) fn drain(&mut self, ctx: &AreaCtx<'_>) {
        let replies =
            std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        for r in replies {
            self.version += 1;
            if let Reply::Activated { name, ok, .. } = &r {
                if let Some(at) = self.asking.iter().position(|n| n == name) {
                    self.asking.remove(at);
                }
                if !ok {
                    self.waiting = None;
                }
            }
            match r {
                Reply::Omp(v) => self.omp.land(v),
                Reply::User(v) => self.user.land(v),
                Reply::Skills(v) => self.skills.land(v),
                Reply::Activated {
                    command,
                    name,
                    source,
                    ok: true,
                } => {
                    let body = json!({ "command": command, "name": name, "source": source });
                    ctx.engine().call(
                        EngineCall::post("/api/skill/activated", body.to_string()),
                        Box::new(|_| {}),
                    );
                    ctx.toast(
                        ToastOpts::new(
                            format!("Skill on: {name}"),
                            "Guides the agent until you clear it (the chip under the prompt).",
                        )
                        .timeout(2800.0),
                    );
                    self.active = Some(name);
                }
                Reply::Activated { name, .. } => ctx.toast(
                    ToastOpts::new(
                        format!("{name} is not on"),
                        "The engine did not take the skill. Try again.",
                    )
                    .tone(ToastTone::Warn),
                ),
                Reply::Cleared(true) => {
                    self.active = None;
                    ctx.toast(
                        ToastOpts::new("Skill cleared", "No bundled skill is steering the agent.")
                            .timeout(2000.0),
                    );
                }
                Reply::Cleared(false) => ctx.toast(
                    ToastOpts::new("Skill not cleared", "The engine did not answer. Try again.")
                        .tone(ToastTone::Warn),
                ),
            }
        }
    }

    fn activate(
        &mut self,
        engine: &dyn Engine,
        command: String,
        name: String,
        source: &'static str,
        prompt: &str,
    ) {
        self.asking.push(name.clone());
        let body = json!({ "name": name, "prompt": prompt }).to_string();
        let inbox = Arc::clone(&self.inbox);
        engine.call(
            EngineCall::post("/api/skill", body),
            Box::new(move |r| {
                let ok = r.ok().and_then(|b| data(&b)).is_some();
                push(
                    &inbox,
                    Reply::Activated {
                        command,
                        name,
                        source,
                        ok,
                    },
                );
            }),
        );
    }

    /// Asks the engine to drop the active skill.
    pub(super) fn clear_skill(&self, engine: &dyn Engine) {
        let inbox = Arc::clone(&self.inbox);
        engine.call(
            EngineCall::post("/api/skill", r#"{"clear":true}"#),
            Box::new(move |r| {
                push(
                    &inbox,
                    Reply::Cleared(r.ok().and_then(|b| data(&b)).is_some()),
                );
            }),
        );
    }

    fn activate_command(&mut self, engine: &dyn Engine, c: &UserCommand) {
        self.activate(
            engine,
            format!("cmd:{}", c.name),
            format!("/{}", c.name),
            "project",
            &c.body,
        );
    }

    /// Runs the commands of a prompt about to be sent (app.ts `send()`).
    pub(super) fn prepare(&mut self, text: &str, atts: usize, ctx: &AreaCtx<'_>) -> Prepared {
        self.close();
        let on = self.turned_on.take();
        self.drain(ctx);
        if !self.asking.is_empty() {
            return self.wait(text);
        }
        if !text.contains('/') {
            return Prepared::Send(text.to_owned());
        }
        if let Some(desc) = leading_args(text, "agent") {
            return Prepared::Send(agent_interview_prompt(desc));
        }
        if let Some(desc) = leading_args(text, "command") {
            return Prepared::Send(command_builder_prompt(desc));
        }
        if leading_args(text, "figma").is_some() {
            ctx.toast(
                ToastOpts::new(
                    "Figma import is not in this app yet",
                    "Nothing was sent. Use the desktop app's /figma form to import a design.",
                )
                .tone(ToastTone::Warn),
            );
            return Prepared::Keep;
        }
        if let Some(words) = leading_args(text, "goal") {
            if words.is_empty() {
                ctx.raise(ShellEvent::of(OpenGoal));
                return Prepared::Done;
            }
            ctx.toast(
                ToastOpts::new(
                    "The goal goes in its form",
                    "Nothing was sent. Send /goal alone to open the goal form.",
                )
                .tone(ToastTone::Warn),
            );
            return Prepared::Keep;
        }
        let named = inline_tokens(text).any(|(a, b)| {
            let n = &text[a + 1..b];
            !RESERVED.iter().any(|r| r.eq_ignore_ascii_case(n))
        });
        if !named {
            return Prepared::Send(text.to_owned());
        }
        if !matches!(self.user, List::Ready(_)) {
            if matches!(self.user, List::Failed) && self.refused.as_deref() == Some(text) {
                return Prepared::Send(text.to_owned());
            }
            self.load_user(ctx.engine());
            // An engine that answers at once lands before the next send.
            self.drain(ctx);
        }
        if !matches!(self.user, List::Ready(_)) {
            if !matches!(self.user, List::Failed) {
                return self.wait(text);
            }
            self.refused = Some(text.to_owned());
            ctx.toast(
                ToastOpts::new(
                    "Your commands could not be loaded",
                    "Nothing was sent. Send again to send the text as typed.",
                )
                .tone(ToastTone::Warn),
            );
            return Prepared::Keep;
        }
        let leading = self.user.get().iter().find_map(|c| {
            let args = leading_args(text, &c.name)?;
            Some((c.clone(), args))
        });
        if let Some((c, args)) = leading {
            if c.mode == "skill" {
                self.activate_command(ctx.engine(), &c);
                return if args.is_empty() {
                    Prepared::Done
                } else {
                    Prepared::Rest(args.to_owned())
                };
            }
            return Prepared::Send(expand_body(&c.body, args));
        }
        let inline = expand_inline(text, self.user.get());
        if !inline.skills.is_empty()
            && on.as_deref() != Some(text)
            && !self.turn_on(&inline.skills, text, ctx)
        {
            return Prepared::Keep;
        }
        if !inline.text.is_empty() {
            Prepared::Send(inline.text)
        } else if atts == 0 && !inline.skills.is_empty() {
            Prepared::Done
        } else {
            Prepared::Send(text.to_owned())
        }
    }

    /// Turns on the `skills` of the prompt `text`; true once the engine has them all. The prompt waits in the
    /// field until then, and a refusal leaves it there.
    fn turn_on(&mut self, skills: &[String], text: &str, ctx: &AreaCtx<'_>) -> bool {
        let own = |c: &&UserCommand| skills.contains(&c.name);
        let own: Vec<UserCommand> = self.user.get().iter().filter(own).cloned().collect();
        for c in &own {
            self.activate_command(ctx.engine(), c);
        }
        self.waiting = Some(Waiting {
            text: text.to_owned(),
            asked: true,
        });
        // An engine that answers at once.
        self.drain(ctx);
        self.asking.is_empty() && self.waiting.take().is_some()
    }

    fn close(&mut self) {
        self.open = false;
        self.selected = 0;
        self.rows_for = None;
    }

    /// The popup's keys, taken before the field sees them. Returns the row to apply.
    pub(super) fn keys(&mut self, ui: &Ui, id: Id, text: &str) -> Option<usize> {
        let n = self.rows.len();
        if !self.open || n == 0 || !ui.memory(|m| m.has_focus(id)) {
            return None;
        }
        // Esc closes a menu that lies over the list first.
        let menu = egui::Popup::is_any_open(ui.ctx());
        let (down, up, pick, esc) = ui.input_mut(|i| {
            // Shift+Enter stays a new line.
            let enter = !i.modifiers.shift && i.consume_key(Modifiers::NONE, Key::Enter);
            (
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::Tab) || enter,
                !menu && i.consume_key(Modifiers::NONE, Key::Escape),
            )
        });
        if down {
            self.selected = (self.selected + 1) % n;
        }
        if up {
            self.selected = (self.selected + n - 1) % n;
        }
        if esc {
            self.close();
            self.dismissed = Some(text.to_owned());
        }
        pick.then_some(self.selected)
    }

    /// Rebuilds the rows. A list that lands late keeps the marked row marked, so Enter never runs
    /// another one.
    fn set_rows(&mut self, prefix: &str, usage: &Value, off: &Overrides) {
        let rows = self.filter(prefix, usage, off);
        if self.rows_for.as_ref().is_some_and(|(p, _)| p == prefix)
            && let Some(on) = self.rows.get(self.selected)
            && let Some(at) = rows
                .iter()
                .position(|r| r.kind == on.kind && r.label == on.label)
        {
            self.selected = at;
        }
        self.rows = rows;
    }

    /// Rows for `prefix` (`filterSlash`): prefix matches first, then loose ones, each by use.
    fn filter(&self, prefix: &str, usage: &Value, off: &Overrides) -> Vec<Item> {
        // A skill the user switched off is not offered (`isSkillEnabled`).
        let on = |root, name: &str, enableable: bool| {
            off.is_enabled(&skill_key(root, name), enableable.into())
        };
        let used = |k: &str| usage.get(k).and_then(Value::as_u64).unwrap_or(0);
        let mut all = vec![
            Item::complete(
                "/agent".to_owned(),
                "Build an AI agent: LUCID interviews you, then opens the Agent Builder".to_owned(),
                Kind::Command,
                9000 + used("agent"),
            ),
            Item::complete(
                "/command".to_owned(),
                "Create your own /command: describe it, LUCID interviews you and saves it"
                    .to_owned(),
                Kind::Command,
                8500 + used("command"),
            ),
        ];
        // Creator-only skills are left out (the standard flavor).
        let bundled =
            installed_skills(Flavor::Agent).filter(|s| on(SkillRoot::Bundled, s.command, true));
        all.extend(bundled.map(|s| Item {
            label: s.name.to_owned(),
            hint: s.description.to_owned(),
            kind: Kind::Bundled,
            skill: Some(s),
            uses: used(s.command),
        }));
        // A flagged project skill is never offered.
        let found = self.skills.get().iter();
        all.extend(
            found
                .filter(|s| on(s.root, &s.name, s.enableable))
                .map(|s| {
                    let hint = if s.description.is_empty() {
                        s.root.label().to_owned()
                    } else {
                        s.description.clone()
                    };
                    Item::complete(s.invocation.clone(), hint, Kind::Project, 0)
                }),
        );
        all.extend(self.user.get().iter().map(|c| {
            let hint = match (c.description.is_empty(), c.mode == "skill") {
                (false, _) => c.description.clone(),
                (true, true) => "your skill".to_owned(),
                (true, false) => "your command".to_owned(),
            };
            Item::complete(format!("/{}", c.name), hint, Kind::Command, 100)
        }));
        all.extend(self.omp.get().iter().map(|c| {
            let hint = c.description.clone().unwrap_or_default();
            Item::complete(format!("/{}", c.name), hint, Kind::Command, 0)
        }));
        let p = prefix.to_lowercase();
        let slashed = format!("/{p}");
        let mut scored: Vec<(u8, Item)> = all
            .into_iter()
            .filter_map(|it| {
                let name = it.label.to_lowercase();
                let key = if let Some(skill) = it.skill {
                    skill.command
                } else {
                    let k = name.strip_prefix('/').unwrap_or(&name);
                    k.strip_prefix("skill:").unwrap_or(k)
                };
                let score = if p.is_empty() {
                    0
                } else if key.starts_with(&p) || name.starts_with(&p) || name.starts_with(&slashed)
                {
                    2
                } else if key.contains(&p) || it.hint.to_lowercase().contains(&p) {
                    1
                } else {
                    return None;
                };
                Some((score, it))
            })
            .collect();
        scored.sort_by(|(sa, a), (sb, b)| {
            sb.cmp(sa)
                .then(b.uses.cmp(&a.uses))
                .then(a.kind.cmp(&b.kind))
                .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
        });
        scored
            .into_iter()
            .take(MAX_ROWS)
            .map(|(_, it)| it)
            .collect()
    }

    /// Draws the popup above `anchor` while the text before the caret ends in a "/" word.
    /// Returns a clicked row.
    pub(super) fn popup(
        &mut self,
        ui: &Ui,
        id: Id,
        text: &str,
        anchor: Rect,
        ctx: &AreaCtx<'_>,
    ) -> Option<usize> {
        self.drain(ctx);
        let card = id.with("slash-ac");
        // A press on a row takes the focus from the field: the popup stays while the pointer is
        // on it.
        let over = self.open
            && ui
                .ctx()
                .memory(|m| m.area_rect(card))
                .zip(ui.ctx().pointer_latest_pos())
                .is_some_and(|(r, p)| r.contains(p));
        let focused = ui.memory(|m| m.has_focus(id));
        let at = TextEditState::load(ui.ctx(), id)
            .and_then(|s| s.cursor.char_range())
            .map(|r| r.primary.index.0);
        let caret = at
            .and_then(|n| text.char_indices().nth(n))
            .map_or(text.len(), |(i, _)| i);
        if self.dismissed.as_deref() != Some(text) {
            self.dismissed = None;
        }
        let token = (focused || over)
            .then(|| slash_token(&text[..caret]))
            .flatten()
            .filter(|_| self.dismissed.is_none());
        let Some(token) = token else {
            self.close();
            return None;
        };
        if !self.open && self.rows_for.is_none() {
            self.load(ctx.engine());
            self.drain(ctx);
        }
        let prefix = &token[1..];
        if self
            .rows_for
            .as_ref()
            .is_none_or(|(p, v)| p != prefix || *v != self.version)
        {
            let usage = ctx
                .prefs()
                .get(USAGE_KEY)
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();
            let off = Overrides::stored(ctx.prefs()).unwrap_or_default();
            self.set_rows(prefix, &usage, &off);
            self.rows_for = Some((prefix.to_owned(), self.version));
        }
        let failed = matches!(self.omp, List::Failed)
            || matches!(self.user, List::Failed)
            || matches!(self.skills, List::Failed);
        self.open = !self.rows.is_empty();
        if !self.open {
            return None;
        }
        self.selected = self.selected.min(self.rows.len() - 1);
        // Escape closes the popup, not the field's focus: said after the field set its own filter.
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            );
        });
        let l = look(ui.ctx());
        let mut clicked = None;
        let width = anchor.width();
        Area::new(card)
            .order(Order::Foreground)
            .pivot(egui::Align2::LEFT_BOTTOM)
            .fixed_pos(pos2(anchor.left(), anchor.top() - 8.0))
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).inner_margin(0).show(ui, |ui| {
                    ui.set_width(width - 2.0);
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    let note = failed.then_some(NOT_LOADED);
                    for line in [Some(HEAD), note].into_iter().flatten() {
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.add_space(12.0);
                            HEAD_STYLE.line_label(ui, line, l.txt_4);
                        });
                        ui.add_space(6.0);
                    }
                    ScrollArea::vertical()
                        .max_height(270.0)
                        .min_scrolled_height(270.0)
                        .show(ui, |ui| {
                            for (i, it) in self.rows.iter().enumerate() {
                                if row_ui(ui, it, (i, self.selected)) {
                                    clicked = Some(i);
                                }
                            }
                        });
                });
            });
        clicked
    }

    /// Picks row `i`: a built-in skill turns on and its "/" word goes; anything else completes it.
    pub(super) fn apply(
        &mut self,
        i: usize,
        ui: &Ui,
        id: Id,
        text: &mut String,
        ctx: &AreaCtx<'_>,
    ) {
        let Some(it) = self.rows.get(i).cloned() else {
            return;
        };
        self.close();
        let mut state = TextEditState::load(ui.ctx(), id).unwrap_or_default();
        let caret = state
            .cursor
            .char_range()
            .and_then(|r| text.char_indices().nth(r.primary.index.0))
            .map_or(text.len(), |(i, _)| i);
        let start = caret - slash_token(&text[..caret]).map_or(0, str::len);
        let put = match it.skill {
            // `/goal` is the loop itself (P-GOAL.1): its form opens (app.ts `applySlash`).
            Some(s) if s.command == "goal" => {
                ctx.raise(ShellEvent::of(OpenGoal));
                String::new()
            }
            Some(s) => {
                bump(s.command, ctx);
                self.activate(
                    ctx.engine(),
                    s.command.to_owned(),
                    s.name.to_owned(),
                    "bundled",
                    s.system_prompt,
                );
                String::new()
            }
            None => format!("{} ", it.label),
        };
        text.replace_range(start..caret, &put);
        let at = text[..start + put.len()].chars().count();
        state
            .cursor
            .set_char_range(Some(CCursorRange::one(CCursor::new(
                egui::text::CharIndex(at),
            ))));
        state.store(ui.ctx(), id);
        ui.memory_mut(|m| m.request_focus(id));
        ui.ctx().request_repaint();
    }
}

/// Counts a built-in skill pick (`bumpSkillUsage`).
fn bump(command: &str, ctx: &AreaCtx<'_>) {
    let mut usage: serde_json::Map<String, Value> = ctx
        .prefs()
        .get(USAGE_KEY)
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let n = usage.get(command).and_then(Value::as_u64).unwrap_or(0);
    usage.insert(command.to_owned(), (n + 1).into());
    // Only the order of the popup depends on it.
    drop(
        ctx.prefs()
            .set(USAGE_KEY, &Value::Object(usage).to_string()),
    );
}

/// One `.sl-opt` row. True when pressed.
fn row_ui(ui: &mut Ui, it: &Item, (at, selected): (usize, usize)) -> bool {
    let on = at == selected;
    let l = look(ui.ctx());
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::ListBoxOption, true, on, &it.label));
    if on || r.hovered() {
        let fill = ui.visuals().widgets.hovered.weak_bg_fill;
        ui.painter().rect_filled(rect, 0, fill);
    }
    if on {
        let accent = ui.visuals().selection.stroke.color;
        ui.painter()
            .vline(rect.left() + 1.0, rect.y_range(), Stroke::new(2.0, accent));
        r.scroll_to_me(None);
    }
    let mut row = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(vec2(12.0, 0.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    row.spacing_mut().item_spacing.x = 10.0;
    NAME.line_label(&mut row, &it.label, l.txt);
    HINT.line_label(&mut row, &it.hint, l.txt_3);
    // The labels sit over the row: the press is read from the rect.
    r.clicked()
        || ui.input(|x| {
            x.pointer.primary_pressed()
                && x.pointer
                    .interact_pos()
                    .is_some_and(|p| rect.contains(p) && ui.clip_rect().contains(p))
        })
}
