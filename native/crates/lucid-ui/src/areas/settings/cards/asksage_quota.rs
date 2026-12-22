// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `asksageQuota` card. Not ported yet: shows the shared "not ported" note.

use egui::Ui;

use super::{Card, CardReq, not_ported};
use crate::areas::AreaCtx;

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(Stub)
}

#[derive(Debug)]
struct Stub;

impl Card for Stub {
    fn ui(&mut self, ui: &mut Ui, _ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        not_ported(ui);
    }

    fn shown(&mut self, _ctx: &AreaCtx<'_>) -> bool {
        false
    }
}
