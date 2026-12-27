// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Navigation state: what is open beside, over and instead of the conversation.

use super::places::{Form, form};
use crate::areas::AreaId;

/// What is open. The original keeps one flag per surface in `app.ts` and closes the others by
/// hand; here each kind of place holds at most one area, so two side panels cannot be open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Nav {
    /// Beside the chat or in its place; [`AreaId::Chat`] when neither.
    main: AreaId,
    /// Floats over the chat, and stays while `main` changes.
    dock: Option<AreaId>,
    /// The drawer or dialog over everything.
    overlay: Option<AreaId>,
}

impl Default for Nav {
    /// The conversation, as the original opens.
    fn default() -> Self {
        Self {
            main: AreaId::Chat,
            dock: None,
            overlay: None,
        }
    }
}

impl Nav {
    /// The side panel or view that is open, else the conversation.
    pub fn main(self) -> AreaId {
        self.main
    }

    /// The area floating over the conversation (the Fleet dock), if any.
    pub fn dock(self) -> Option<AreaId> {
        self.dock
    }

    /// The open dialog or drawer, if any.
    pub fn overlay(self) -> Option<AreaId> {
        self.overlay
    }

    /// Whether egui draws over the main area, so an embedded web view there must hide
    /// (ADR-R002).
    pub fn main_covered(self) -> bool {
        self.overlay.is_some()
    }

    /// Shows `id` in its place. A dialog or drawer opens over what is there; anything else also
    /// closes the open one. The sidebar and the shell are no places of their own.
    #[must_use]
    pub fn open(self, id: AreaId) -> Self {
        match form(id) {
            Form::Sidebar => self,
            Form::Chat if id == AreaId::Shell => self,
            Form::Drawer | Form::Dialog => Self {
                overlay: Some(id),
                ..self
            },
            Form::Dock => Self {
                dock: Some(id),
                overlay: None,
                ..self
            },
            Form::Chat | Form::Side | Form::Center | Form::Full => Self {
                main: id,
                overlay: None,
                ..self
            },
        }
    }

    /// A press on the button of `id`: shows it, or closes it when it already shows.
    #[must_use]
    pub fn press(self, id: AreaId) -> Self {
        if self.overlay == Some(id) {
            self.back()
        } else if self.overlay.is_none() && self.dock == Some(id) {
            Self { dock: None, ..self }
        } else if self.overlay.is_none() && self.main == id {
            self.to_chat()
        } else {
            self.open(id)
        }
    }

    /// Esc: closes the dialog or drawer; with none open, nothing changes.
    #[must_use]
    pub fn back(self) -> Self {
        Self {
            overlay: None,
            ..self
        }
    }

    /// Closes everything but the dock.
    #[must_use]
    pub(super) fn to_chat(self) -> Self {
        Self {
            dock: self.dock,
            ..Self::default()
        }
    }

    /// Closes the dock.
    #[must_use]
    pub(super) fn undock(self) -> Self {
        Self { dock: None, ..self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_opens_over_what_is_open_and_a_second_press_closes_it() {
        let n = Nav::default().open(AreaId::Preview).press(AreaId::Settings);
        assert_eq!(n.main(), AreaId::Preview);
        assert_eq!(n.overlay(), Some(AreaId::Settings));
        assert!(n.main_covered());
        assert_eq!(
            n.press(AreaId::Settings),
            Nav::default().open(AreaId::Preview)
        );
        // An area asking for Settings again (a deep link) never closes it.
        assert_eq!(n.open(AreaId::Settings), n);
    }

    #[test]
    fn one_side_panel_at_a_time_and_a_second_press_closes_it() {
        let n = Nav::default()
            .press(AreaId::KnowledgeFlat)
            .press(AreaId::Preview);
        assert_eq!(n.main(), AreaId::Preview);
        assert_eq!(n.press(AreaId::Preview), Nav::default());
    }

    #[test]
    fn the_dock_outlives_side_panels() {
        let n = Nav::default().open(AreaId::Fleet).open(AreaId::Preview);
        assert_eq!((n.main(), n.dock()), (AreaId::Preview, Some(AreaId::Fleet)));
        assert_eq!(n.to_chat().dock(), Some(AreaId::Fleet));
        assert_eq!(n.press(AreaId::Fleet).dock(), None);
    }

    #[test]
    fn the_sidebar_and_the_shell_change_nothing() {
        let n = Nav::default().open(AreaId::Vault);
        assert_eq!(n.open(AreaId::Shell), n);
        assert_eq!(n.open(AreaId::RepoGit), n);
        assert_eq!(n.back(), Nav::default());
    }
}
