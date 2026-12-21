// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/overlays.ts - the one list of overlays that own the screen while open: modals, sheets (Save-As and
// import browsers, the definition-of-done sheet), menus, the palette, the coach card and the scrims. Esc in Settings
// leaves them alone, suggestions wait for them, and the update card is held behind them.

export const OPEN_OVERLAY =
  ".popover.show, .modal-ov, .fb, .fb-scrim, .dod-scrim, .ctx-menu, .palette.show, .coach-card, .figma-scrim, .mkt-scrim, .goal-scrim";
