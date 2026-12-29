// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Device viewports (`PREV_DEVICES`, `applyDeviceScale`, `openDeviceMenu`): the button, its menu and
//! the frame a document is laid out in.

use egui::{CornerRadius, Rect, ScrollArea, StrokeKind, Ui, UiBuilder, Vec2, vec2};
use lucid_ui_kit::widgets::Popover;

use super::menu::Menu;
use super::pan::{self, Pan};
use super::tool::{self, Glyph, Tool};

/// The space kept around the frame (`.preview-body.device .preview-viewport{padding:14px}`).
const AROUND: f32 = 14.0;
/// The smallest a frame is fitted to.
const MIN_FIT: f32 = 0.2;
/// `.preview-frame{border-radius:18px}`.
const RADIUS: f32 = 18.0;

macro_rules! svg {
    ($body:literal) => {
        concat!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#fff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">"##,
            $body,
            "</svg>"
        )
    };
}

/// The viewport the preview is reviewed at.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Device {
    /// Fit to the panel.
    #[default]
    Desktop,
    PhonePortrait,
    PhoneLandscape,
    TabletLandscape,
}

impl Device {
    const ALL: [Self; 4] = [
        Self::Desktop,
        Self::PhonePortrait,
        Self::PhoneLandscape,
        Self::TabletLandscape,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Desktop => "Desktop (fit to panel)",
            Self::PhonePortrait => "Phone (Portrait)",
            Self::PhoneLandscape => "Phone (Landscape)",
            Self::TabletLandscape => "Tablet (Landscape)",
        }
    }

    /// Its name in the agent's tools.
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::PhonePortrait => "phone-portrait",
            Self::PhoneLandscape => "phone-landscape",
            Self::TabletLandscape => "tablet-landscape",
        }
    }

    /// `devSvg`.
    fn glyph(self) -> Glyph {
        Glyph::Svg(match self {
            Self::Desktop => svg!(
                r#"<rect x="2" y="4" width="20" height="13" rx="2"/><line x1="9" y1="21" x2="15" y2="21"/><line x1="12" y1="17" x2="12" y2="21"/>"#
            ),
            Self::PhonePortrait => svg!(
                r#"<rect x="7" y="2" width="10" height="20" rx="2.2"/><line x1="11" y1="18.5" x2="13" y2="18.5"/>"#
            ),
            Self::PhoneLandscape => svg!(
                r#"<rect x="2" y="7" width="20" height="10" rx="2.2"/><line x1="18.5" y1="11" x2="18.5" y2="13"/>"#
            ),
            Self::TabletLandscape => svg!(
                r#"<rect x="2" y="5" width="20" height="14" rx="2.2"/><line x1="18.5" y1="11" x2="18.5" y2="13"/>"#
            ),
        })
    }

    /// The device's size in CSS pixels; none for the desktop.
    pub(super) fn size(self) -> Option<Vec2> {
        match self {
            Self::Desktop => None,
            Self::PhonePortrait => Some(vec2(390.0, 844.0)),
            Self::PhoneLandscape => Some(vec2(844.0, 390.0)),
            Self::TabletLandscape => Some(vec2(1024.0, 768.0)),
        }
    }
}

/// How much a `device`-sized page is scaled in a viewport of `room`: fitted whole, then zoomed.
pub(super) fn scale(room: Vec2, device: Vec2, zoom: f32) -> f32 {
    let inside = room - Vec2::splat(2.0 * AROUND);
    let fit = (inside.x.max(1.0) / device.x)
        .min(inside.y.max(1.0) / device.y)
        .clamp(MIN_FIT, 1.0);
    fit * zoom
}

/// The toolbar button and its menu.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that every caller has as a bool"
)]
pub(super) fn button(ui: &mut Ui, device: &mut Device, menu: &mut Option<Menu>, bare: bool) {
    let mut open = *menu == Some(Menu::Device);
    // At rest it reads as a phone: the way to the small sizes.
    let (glyph, label) = if *device == Device::Desktop {
        (Device::PhonePortrait.glyph(), "Device")
    } else {
        (device.glyph(), device.label())
    };
    let anchor = Tool {
        bare,
        on: *device != Device::Desktop,
        chevron: true,
        ..Tool::new(
            glyph,
            label,
            "Device viewport|Preview at phone or tablet size (portrait / landscape) - for reviewing \
             a PWA or a mobile / responsive layout.",
        )
    }
    .show(ui);
    if anchor.clicked() {
        open = !open;
    }
    let mut picked = None;
    let pop = Popover::new("lucid-preview-device").width(264.0);
    pop.show(ui.ctx(), anchor.rect, &mut open, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for choice in Device::ALL {
            let size = choice
                .size()
                .map_or_else(String::new, |s| format!("{}\u{d7}{}", s.x, s.y));
            let on = *device == choice;
            if tool::row(ui, Some(choice.glyph()), choice.label(), &size, on).clicked() {
                picked = Some(choice);
            }
        }
    });
    if let Some(picked) = picked {
        *device = picked;
        open = false;
    }
    if open {
        *menu = Some(Menu::Device);
    } else {
        Menu::Device.close(menu);
    }
}

/// Lays out a `page`-sized frame at `scale` in the middle of the room left, scrolling when it does
/// not fit, and hands `add` the frame.
pub(super) fn frame(ui: &mut Ui, page: Vec2, scale: f32, pan: Pan, add: impl FnOnce(&mut Ui)) {
    let size = page * scale;
    ScrollArea::both()
        .id_salt("lucid-preview-device-frame")
        .auto_shrink(false)
        .show_viewport(ui, |ui, viewport| {
            let room = ui.available_size().max(size + Vec2::splat(2.0 * AROUND));
            let (all, _) = ui.allocate_exact_size(room, egui::Sense::hover());
            let at = Rect::from_center_size(all.center(), size);
            let inside = UiBuilder::new().max_rect(at).id_salt("lucid-preview-frame");
            let mut child = ui.new_child(inside);
            child.shrink_clip_rect(at);
            add(&mut child);
            let line = ui.visuals().widgets.noninteractive.bg_stroke;
            ui.painter().rect_stroke(
                at,
                CornerRadius::from(RADIUS * scale),
                line,
                StrokeKind::Outside,
            );
            if pan == Pan::On {
                pan::surface(ui, viewport);
            }
        });
}
