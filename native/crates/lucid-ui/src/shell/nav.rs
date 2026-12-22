// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Navigation state: which area fills the main area, and which overlay sits over it.

use crate::areas::AreaId;

/// Where the window is. The original switches views with `data-rail` strings in `app.ts`; here
/// it is a closed enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "main view or one overlay, nothing else"
)]
pub enum Nav {
    /// The area filling the main area.
    Main(AreaId),
    /// `top` is open as an overlay over `under` (ADR-0615 asides).
    Overlay {
        /// The area left in the main area.
        under: AreaId,
        /// The overlay area.
        top: AreaId,
    },
}

impl Default for Nav {
    /// The conversation, as the original opens.
    fn default() -> Self {
        Self::Main(AreaId::Chat)
    }
}

impl Nav {
    /// The area in the main area.
    pub fn main(self) -> AreaId {
        match self {
            Self::Main(a) | Self::Overlay { under: a, .. } => a,
        }
    }

    /// The open overlay, if any.
    pub fn overlay(self) -> Option<AreaId> {
        match self {
            Self::Main(_) => None,
            Self::Overlay { top, .. } => Some(top),
        }
    }

    /// Whether egui draws over the main area, so an embedded web view there must hide
    /// (ADR-R002).
    pub fn main_covered(self) -> bool {
        self.overlay().is_some()
    }

    /// A rail press on `id`. An overlay area opens over the current main area, and pressing the
    /// open overlay again closes it (the rail toggles Settings). Any other area replaces the main
    /// area and closes the overlay. The shell area has no rail entry and changes nothing.
    #[must_use]
    pub fn open(self, id: AreaId) -> Self {
        if !id.on_rail() {
            return self;
        }
        if id.is_overlay() {
            if self.overlay() == Some(id) {
                return self.back();
            }
            return Self::Overlay {
                under: self.main(),
                top: id,
            };
        }
        Self::Main(id)
    }

    /// Esc: closes the overlay; with none open, nothing changes.
    #[must_use]
    pub fn back(self) -> Self {
        Self::Main(self.main())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_opens_over_main_and_toggles() {
        let n = Nav::default().open(AreaId::Fleet).open(AreaId::Settings);
        assert_eq!(n.main(), AreaId::Fleet);
        assert_eq!(n.overlay(), Some(AreaId::Settings));
        assert!(n.main_covered());
        assert_eq!(n.open(AreaId::Settings), Nav::Main(AreaId::Fleet));
    }

    #[test]
    fn overlay_switches_and_main_press_closes_it() {
        let n = Nav::default().open(AreaId::Settings).open(AreaId::Creator);
        assert_eq!(n.overlay(), Some(AreaId::Creator));
        assert_eq!(n.main(), AreaId::Chat);
        assert_eq!(n.open(AreaId::Preview), Nav::Main(AreaId::Preview));
    }

    #[test]
    fn back_and_shell() {
        assert_eq!(Nav::default().back(), Nav::default());
        assert_eq!(
            Nav::default().open(AreaId::Vault).open(AreaId::Shell),
            Nav::Main(AreaId::Vault)
        );
        assert_eq!(
            Nav::default().open(AreaId::Settings).back(),
            Nav::Main(AreaId::Chat)
        );
    }
}
