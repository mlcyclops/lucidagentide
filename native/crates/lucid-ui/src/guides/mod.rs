// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Provider plan guides (parity PLAY-011..015, PLAY-679..833), the logic shared by the Settings
//! provider cards and the provider hub. The guides themselves are the static pages in
//! `desktop/renderer/guides/`, served by the engine (`/api/guides`, `/api/preview/serve`) and shown
//! by the Preview area's web view.

pub mod external;
pub mod link;
pub mod open;
