// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Scheduled jobs on the fleet's agents: `/api/jobs`, for the engine to call.

pub mod arm;
pub mod os_schedule;
pub mod os_task;
pub mod report;
pub mod scheduler;
pub mod store;
