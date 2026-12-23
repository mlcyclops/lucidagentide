// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The tab strip (`renderPrevTabs`): Yours and Agent, then the Ask Lucid tab once it exists.

use egui::accesskit::Role;
use egui::{ScrollArea, Sense, Ui, WidgetInfo, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::paint_icon;
use lucid_ui_kit::parts::{context_menu, menu_item};
use lucid_ui_kit::widgets::tooltip;

use super::{Tab, tool};
use crate::preview_tabs::{PreviewTab, preview_kind_icon, preview_kind_label, preview_path_kind};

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
    Reveal,
}

/// The strip, at most `width` wide; `pad` is a tab's padding. `reveal` offers "Show in folder".
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that every caller has as a bool"
)]
pub(super) fn show(
    ui: &mut Ui,
    strip: &Strip<'_>,
    width: f32,
    pad: f32,
    reveal: bool,
) -> Option<StripPress> {
    let mut press = None;
    ScrollArea::horizontal()
        .id_salt("lucid-preview-tabs")
        .max_width(width)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            lucid_ui_kit::clip::report_clip(ui);
            ui.spacing_mut().item_spacing.x = 2.0;
            let yours = tool::tab(ui, None, "Yours", strip.current == Tab::Yours, pad);
            let tip = "Your preview|Files you open stay here - the agent can't clobber this tab.";
            if tooltip(yours, tip).clicked() {
                press = Some(StripPress::Show(Tab::Yours));
            }
            let agent = tool::tab(ui, None, "Agent", strip.current == Tab::Agent, pad);
            let tip = "The agent's preview|What the agent is building or reviewing. It updates here \
                       without stealing your tab.";
            if tooltip(agent, tip).clicked() {
                press = Some(StripPress::Show(Tab::Agent));
            }
            if strip.agent_dot {
                let size = vec2(7.0, ui.available_height());
                let (rect, dot) = ui.allocate_exact_size(size, Sense::hover());
                dot.widget_info(|| WidgetInfo::labeled(Role::Label, true, "new update"));
                let ink = look(ui.ctx()).accent_2;
                ui.painter().circle_filled(rect.center(), 3.5, ink);
                ui.add_space(4.0);
            }
            if let Some(ask) = strip.ask {
                press = press.or(ask_tab(ui, strip, ask, reveal));
            }
        });
    press
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that every caller has as a bool"
)]
fn ask_tab(ui: &mut Ui, strip: &Strip<'_>, ask: &PreviewTab, reveal: bool) -> Option<StripPress> {
    let mut press = None;
    let kind = preview_path_kind(&ask.path);
    let icon = kind.map(preview_kind_icon);
    let tab = tool::tab(ui, icon, &ask.label, strip.current == Tab::AskLucid, 8.0);
    let tab = tooltip(
        tab,
        &format!(
            "Ask Lucid|The image Ask Lucid edited: {} ({}).",
            ask.path,
            preview_kind_label(kind)
        ),
    );
    context_menu(&tab, |ui| {
        if menu_item(ui, true, "Copy path", "").clicked() {
            press = Some(StripPress::CopyPath);
            ui.close();
        }
        if reveal && menu_item(ui, true, "Show in folder", "").clicked() {
            press = Some(StripPress::Reveal);
            ui.close();
        }
    });
    if tab.clicked() {
        press = Some(StripPress::Show(Tab::AskLucid));
    }
    // `.prev-tab-x`: quiet until the pointer is on it.
    let size = vec2(15.0, ui.available_height());
    let (rect, x) = ui.allocate_exact_size(size, Sense::click());
    x.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Close this tab"));
    let l = look(ui.ctx());
    let ink = if x.hovered() || x.has_focus() {
        l.txt
    } else {
        l.txt_3
    };
    let at = egui::Rect::from_center_size(rect.center(), vec2(10.0, 10.0));
    paint_icon(ui.painter(), at, "close", ink);
    ui.add_space(6.0);
    if tooltip(x, "Close this tab|The edited image stays saved on disk.").clicked() {
        press = Some(StripPress::CloseAsk);
    }
    press
}
