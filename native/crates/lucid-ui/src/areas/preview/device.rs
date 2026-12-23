// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Device viewports (`PREV_DEVICES`, `applyDeviceScale`, `openDeviceMenu`): the button, its menu and
//! the frame a document is laid out in.

use egui::{
    Button, Color32, CornerRadius, Rect, ScrollArea, Stroke, StrokeKind, Ui, UiBuilder, Vec2, vec2,
};
use lucid_ui_kit::widgets::{Popover, tooltip};

use super::menu::Menu;
use super::pan::{self, Pan};

/// The space kept around the frame (`.preview-body.device .preview-viewport{padding:14px}`).
const AROUND: f32 = 14.0;
/// The smallest a frame is fitted to.
const MIN_FIT: f32 = 0.2;
/// `.preview-frame{border-radius:18px}`.
const RADIUS: f32 = 18.0;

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
pub(super) fn button(ui: &mut Ui, device: &mut Device, menu: &mut Option<Menu>) {
    let mut open = *menu == Some(Menu::Device);
    let label = if *device == Device::Desktop {
        "Device"
    } else {
        device.label()
    };
    let anchor = tooltip(
        ui.add(Button::new(label).selected(*device != Device::Desktop)),
        "Device viewport|Preview at phone or tablet size (portrait / landscape) - for reviewing a PWA \
         or a mobile / responsive layout.",
    );
    if anchor.clicked() {
        open = !open;
    }
    let mut picked = None;
    Popover::new("lucid-preview-device").show(ui.ctx(), anchor.rect, &mut open, |ui| {
        ui.set_min_width(210.0);
        for choice in Device::ALL {
            let mut row = Button::new(choice.label()).selected(*device == choice);
            if let Some(size) = choice.size() {
                row = row.shortcut_text(format!("{}\u{d7}{}", size.x, size.y));
            }
            if ui
                .add_sized(vec2(ui.available_width(), 28.0), row)
                .clicked()
            {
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
            let line = ui.visuals().widgets.noninteractive.bg_stroke.color;
            ui.painter().rect_stroke(
                at,
                CornerRadius::from(RADIUS * scale),
                Stroke::new(
                    1.0,
                    if line == Color32::TRANSPARENT {
                        Color32::GRAY
                    } else {
                        line
                    },
                ),
                StrokeKind::Outside,
            );
            if pan == Pan::On {
                pan::surface(ui, viewport);
            }
        });
}
