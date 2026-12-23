// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The tab strip (`renderPrevTabs`): Yours and Agent, then the Ask Lucid tab once it exists.

use egui::accesskit::Role;
use egui::{Align, Button, Layout, Sense, Ui, WidgetInfo, vec2};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::{icon_button, tooltip};

use super::Tab;
use crate::preview_tabs::{PreviewTab, preview_kind_label, preview_path_kind};

/// The widest an extra tab's label gets before it is cut (`.prev-tab-lane{max-width:170px}`).
const LABEL_MAX: f32 = 130.0;

/// What the strip shows.
pub(super) struct Strip<'a> {
    pub(super) current: Tab,
    pub(super) agent_dot: bool,
    pub(super) ask: Option<&'a PreviewTab>,
}

/// What the user did on the strip.
#[derive(Clone, Copy, Debug)]
pub(super) enum StripPress {
    Show(Tab),
    CloseAsk,
    CopyPath,
}

fn tab(ui: &mut Ui, strip: &Strip<'_>, which: Tab, label: &str, tip: &str) -> Option<StripPress> {
    let pressed = tooltip(
        ui.add(Button::new(label).selected(strip.current == which)),
        tip,
    )
    .clicked();
    pressed.then_some(StripPress::Show(which))
}

/// The strip, with what `tools` adds at the right edge of its row.
pub(super) fn show(
    ui: &mut Ui,
    strip: &Strip<'_>,
    palette: &Palette,
    tools: impl FnOnce(&mut Ui),
) -> Option<StripPress> {
    ui.horizontal(|ui| {
        let mut press = tab(
            ui,
            strip,
            Tab::Yours,
            "Yours",
            "Your preview|Files you open stay here - the agent can't clobber this tab.",
        );
        press = tab(
            ui,
            strip,
            Tab::Agent,
            "Agent",
            "The agent's preview|What the agent is building or reviewing. It updates here without \
             stealing your tab.",
        )
        .or(press);
        if strip.agent_dot {
            let (rect, dot) = ui.allocate_exact_size(vec2(7.0, 7.0), Sense::hover());
            dot.widget_info(|| WidgetInfo::labeled(Role::Label, true, "new update"));
            if let Some(color) = palette.color("accent-2") {
                ui.painter().circle_filled(rect.center(), 3.5, color);
            }
        }
        if let Some(ask) = strip.ask {
            let kind = preview_path_kind(&ask.path);
            let shown = ui
                .scope(|ui| {
                    ui.set_max_width(LABEL_MAX);
                    ui.add(
                        Button::new(ask.label.as_str())
                            .selected(strip.current == Tab::AskLucid)
                            .truncate(),
                    )
                })
                .inner;
            let shown = tooltip(
                shown,
                &format!(
                    "Ask Lucid|The image Ask Lucid edited: {} ({}).",
                    ask.path,
                    preview_kind_label(kind)
                ),
            );
            shown.context_menu(|ui| {
                if ui.button("Copy path").clicked() {
                    press = Some(StripPress::CopyPath);
                    ui.close();
                }
            });
            if shown.clicked() {
                press = Some(StripPress::Show(Tab::AskLucid));
            }
            if icon_button(
                ui,
                "\u{d7}",
                "Close this tab|The edited image stays saved on disk.",
            )
            .clicked()
            {
                press = Some(StripPress::CloseAsk);
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), tools);
        press
    })
    .inner
}
