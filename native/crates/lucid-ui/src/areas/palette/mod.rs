// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What global search lists (P-SEARCH.1, `createPalette` in app.ts): every place, the window's
//! commands, the models, the agent's slash commands and every Settings card. The drawing is the
//! kit's `CommandPalette`; the shell runs what is picked (`shell/search.rs`).
//!
//! The list is read and built only while search is open, and built again only when a read lands.

use serde_json::Value;

use lucid_ui_kit::widgets::palette_rank::Rankable;

use crate::areas::providers::Screen;
use crate::areas::providers::picker::PickerScreen;
use crate::areas::settings::fetch::{Fetch, Load};
use crate::areas::settings::nav::{SETTINGS_SECTIONS, settings_category};
use crate::areas::{AreaCtx, AreaId};
use crate::old_window::{MORE, Place, of_area};

/// Show this screen of the providers area.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ShowProviders(pub(crate) Screen);

/// Open the Scheduled jobs sheet.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct OpenJobsSheet;

/// Start a new session, as the sessions list's own button does.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct NewSession;

/// Put something in the message box.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Compose {
    /// `/name `, ready to send.
    Command {
        name: String,
        description: String,
        hint: String,
    },
    /// The `/task` template.
    Task,
}

/// What an entry does.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Act {
    Open(AreaId),
    /// Not ported: a place of the old window.
    Old(Place),
    Setting(&'static str),
    Security,
    Memory,
    /// One zoom step up (`1.0`) or down (`-1.0`).
    Zoom(f32),
    ZoomReset,
    Sidebar,
    Inspector,
    Minimize,
    Maximize,
    Close,
    Docs,
    Providers(Screen),
    Jobs,
    NewSession,
    Refresh,
    Model(String),
    Command {
        name: String,
        description: String,
        hint: String,
    },
    Task,
}

#[derive(Debug)]
pub(crate) struct Entry {
    title: String,
    hint: String,
    keywords: String,
    icon: &'static str,
    pub(crate) act: Act,
}

impl Rankable for Entry {
    fn title(&self) -> &str {
        &self.title
    }
    fn hint(&self) -> Option<&str> {
        Some(&self.hint)
    }
    fn keywords(&self) -> Option<&str> {
        Some(&self.keywords)
    }
    fn icon(&self) -> &'static str {
        self.icon
    }
}

fn entry(title: impl Into<String>, icon: &'static str, hint: impl Into<String>, act: Act) -> Entry {
    Entry {
        title: title.into(),
        hint: hint.into(),
        keywords: String::new(),
        icon,
        act,
    }
}

/// The fixed commands, in the original's order.
fn commands() -> [Entry; 15] {
    let zoom = if cfg!(target_os = "macos") {
        "\u{2318}"
    } else {
        "Ctrl+"
    };
    [
        entry(
            "Choose model \u{00B7} mode \u{00B7} thinking\u{2026}",
            "spark",
            "config",
            Act::Providers(Screen::Models),
        ),
        entry(
            "Connect a provider\u{2026}",
            "plug",
            "providers",
            Act::Providers(Screen::Hub),
        ),
        entry(
            "Help: open the documentation",
            "info",
            "docs.lucid-agents.com",
            Act::Docs,
        ),
        entry(
            "Scheduled jobs",
            "calendar",
            "wake a Fleet agent while you are away",
            Act::Jobs,
        ),
        entry("Zoom in", "plus", format!("{zoom}+"), Act::Zoom(1.0)),
        entry("Zoom out", "minus", format!("{zoom}-"), Act::Zoom(-1.0)),
        entry(
            "Reset text zoom to 100%",
            "refresh",
            format!("{zoom}0"),
            Act::ZoomReset,
        ),
        entry("New session", "plus", "", Act::NewSession),
        entry("Toggle sidebar", "layout", "", Act::Sidebar),
        entry(
            "Collapse / expand inspector (metrics rail)",
            "collapse",
            "",
            Act::Inspector,
        ),
        entry("Refresh dashboards now", "refresh", "", Act::Refresh),
        entry("Minimize window", "minus", "window", Act::Minimize),
        entry(
            "Maximize / restore window",
            "expand",
            "window",
            Act::Maximize,
        ),
        entry("Close window", "close", "window", Act::Close),
        entry(
            "/task - delegate to subagents",
            "bolt",
            "proforma",
            Act::Task,
        ),
    ]
}

/// What opens in the old window: the held places this build has, then those without an area here.
fn old_places(ctx: &AreaCtx<'_>) -> Vec<Entry> {
    if !ctx.old_window() {
        return Vec::new();
    }
    let held = HELD
        .iter()
        .filter(|a| ctx.in_old_window(**a))
        .filter_map(|a| {
            let mut e = entry(a.title(), a.icon(), "view", Act::Old(of_area(*a)?));
            e.keywords = a.module().replace('_', "/");
            Some(e)
        });
    let more = MORE.iter().filter_map(|&(title, at, words)| {
        let place = Some(Place::new(title, at)).filter(Place::opens)?;
        let mut e = entry(title, "window", "view", Act::Old(place));
        words.clone_into(&mut e.keywords);
        Some(e)
    });
    held.chain(more).collect()
}

/// Places with no screen yet, or on hold until the owner decides (Creator, design, the 3D
/// views): not listed.
const HELD: &[AreaId] = &[
    AreaId::Creator,
    AreaId::Design,
    AreaId::Kgw,
    AreaId::Viz,
    AreaId::Orbit,
    AreaId::Mascot,
    AreaId::Onboarding,
];

/// The places in the original's order (the Ask Lucid button, then the rail), then those the
/// old rail does not list.
fn places() -> impl Iterator<Item = Entry> {
    const FIRST: [AreaId; 4] = [
        AreaId::AskLucid,
        AreaId::Chat,
        AreaId::KnowledgeFlat,
        AreaId::Preview,
    ];
    let place = |a: AreaId| {
        let hint = if a == AreaId::AskLucid {
            "tool"
        } else {
            "view"
        };
        let mut e = entry(a.title(), a.icon(), hint, Act::Open(a));
        e.keywords = a.module().replace('_', "/");
        e
    };
    let rest = AreaId::ALL
        .into_iter()
        .filter(|a| a.on_rail() && !HELD.contains(a) && !FIRST.contains(a));
    [
        place(AreaId::AskLucid),
        entry("Sessions panel", "sidebar", "view", Act::Sidebar),
        place(AreaId::Chat),
        entry("Security", "shield", "view", Act::Security),
        entry("Memory & context", "layers", "view", Act::Memory),
        place(AreaId::KnowledgeFlat),
        place(AreaId::Preview),
    ]
    .into_iter()
    .chain(rest.map(place))
}

/// Every entry: `old` as [`old_places`], `models` as [`PickerScreen::choices`], `slash` as `GET /api/commands` answered.
fn entries(old: Vec<Entry>, models: Vec<(String, String, bool)>, slash: &[Value]) -> Vec<Entry> {
    let models = models.into_iter().map(|(value, name, current)| {
        let hint = if current { "current" } else { "" };
        entry(format!("Model: {name}"), "spark", hint, Act::Model(value))
    });
    let slash = slash.iter().filter_map(|c| {
        let text = |k: &str| c.get(k).and_then(Value::as_str).unwrap_or_default();
        let name = text("name");
        if name.is_empty() {
            return None;
        }
        let (hint, description) = (text("hint"), text("description"));
        let title = if hint.is_empty() {
            format!("/{name}")
        } else {
            format!("/{name} {hint}")
        };
        let short: String = if description.is_empty() {
            "omp".to_owned()
        } else {
            description.chars().take(26).collect()
        };
        Some(entry(
            title,
            "command",
            short,
            Act::Command {
                name: name.to_owned(),
                description: description.to_owned(),
                hint: hint.to_owned(),
            },
        ))
    });
    let settings = SETTINGS_SECTIONS.iter().filter(|s| !s.unlisted).map(|s| {
        let cat = settings_category(s.cat);
        let mut e = entry(
            format!("Settings: {}", s.title),
            "sliders",
            cat.map_or("", |c| c.label),
            Act::Setting(s.sec),
        );
        e.keywords = format!("{}/{}", s.sub, s.keywords.join("/"));
        e
    });
    places()
        .chain(old)
        .chain(commands())
        .chain(models)
        .chain(slash)
        .chain(settings)
        .collect()
}

/// The entries of the open search and the reads behind them.
#[derive(Debug)]
pub(crate) struct Sources {
    slash: Fetch,
    models: PickerScreen,
    list: Vec<Entry>,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            slash: Fetch::new("/api/commands"),
            models: PickerScreen::new(),
            list: Vec::new(),
        }
    }
}

impl Sources {
    /// The list to show now. `open` is whether search is on screen: closed, nothing is read and
    /// the list is empty.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a plain on/off that every caller has as a bool"
    )]
    pub(crate) fn list(&mut self, ctx: &AreaCtx<'_>, open: bool) -> &[Entry] {
        // The reply to a model picked here lands (and warns) after search closed.
        let arrived = self.models.pump(ctx);
        if !open {
            self.list.clear();
            return &self.list;
        }
        let opening = self.list.is_empty();
        if opening {
            self.slash.reload(ctx);
            self.models.refresh_choices(ctx);
        }
        let waiting = self.slash.pending();
        self.slash.poll(ctx);
        if opening || arrived || self.models.pump(ctx) || waiting != self.slash.pending() {
            let slash = match self.slash.state() {
                Load::Ready(v) if v.get("ok") == Some(&Value::Bool(true)) => {
                    v.get("data").and_then(Value::as_array)
                }
                _ => None,
            };
            self.list = entries(
                old_places(ctx),
                self.models.choices(),
                slash.map_or(&[], Vec::as_slice),
            );
        }
        &self.list
    }

    pub(crate) fn choose_model(&mut self, ctx: &AreaCtx<'_>, value: String) {
        self.models.choose(ctx, value);
    }
}

#[cfg(test)]
mod tests {
    use lucid_ui_kit::widgets::palette_rank::rank_palette;

    use super::*;

    #[test]
    fn every_area_and_settings_card_is_found_by_its_name() {
        let all = entries(Vec::new(), Vec::new(), &[]);
        for a in AreaId::ALL
            .into_iter()
            .filter(|a| a.on_rail() && !HELD.contains(a))
        {
            let first = rank_palette(&all, a.title())[0];
            assert_eq!(first.act, Act::Open(a), "{}", a.title());
        }
        let vault = rank_palette(&all, "credential vault");
        assert_eq!(vault[0].act, Act::Setting("vault"));
    }

    #[test]
    fn what_is_not_ported_is_listed_only_with_the_old_window_and_only_what_this_build_has() {
        use crate::areas::{NoEngine, Requests};

        let requests = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &requests, &NoEngine);
        assert!(old_places(&ctx).is_empty());
        requests.set_old_window(Some(&[AreaId::Creator, AreaId::Design]));
        let all = entries(old_places(&ctx), Vec::new(), &[]);
        for (title, at) in [
            ("Knowledge World", "world"),
            ("Meetings", "meetings"),
            ("Trainer", "trainer"),
        ] {
            assert_eq!(
                rank_palette(&all, title)[0].act,
                Act::Old(Place::new(title, at))
            );
        }
        for closed in ["plugins", "share", "tour", "settings/miniLucid"] {
            let there = |e: &Entry| matches!(&e.act, Act::Old(p) if p.at == closed);
            assert!(!all.iter().any(there), "{closed} stays closed");
        }
        let creator = |e: &Entry| matches!(&e.act, Act::Old(p) if p.at == "creator");
        assert!(!all.iter().any(creator));
    }
}
