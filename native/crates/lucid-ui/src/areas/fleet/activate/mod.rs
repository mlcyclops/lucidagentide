// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Bringing an Agent to work: the spin-up walkers over starting lane cards ([`spinup`]), the
//! Agents rail's Take over decisions, wording and busy confirm ([`takeover`]) and the Agent
//! module's Change folder form ([`folder`]).
//!
//! The walkers run inside the Fleet grid. The busy confirm and the folder form are drawn by
//! whoever hosts the Agents rail; until that rail is ported they are reachable as widgets only.

pub mod folder;
pub mod spinup;
pub mod takeover;
