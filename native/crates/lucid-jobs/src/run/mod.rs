// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Goal loops and scheduled runs: `POST /api/goal`, `/api/goal/cancel` and the schedules of
//! `/api/automations`, for the engine to call.
//!
//! # Who owns a run
//!
//! The engine process, never the window and never omp ([`owner`]).
//!
//! - **The window closes.** The run goes on: [`goal::run`] needs nobody who listens. A question
//!   that a chat would put to a person is refused, with or without a window.
//! - **omp ends.** The agent of a run is an omp of its own, started for the run and ended with it.
//!   When it ends early the run ends too: `loop error`, the report is written, the workspace is
//!   free. Nothing restarts it; the memory file lets a person resume.
//! - **The engine ends.** Its lock on the workspace ends with it, and so does its omp, whose pipe
//!   closes. The next claim of the workspace gets the run as [`owner::Interrupted`];
//!   [`goal::close_interrupted`] writes that into the memory file. It is not run again by itself.
//! - **The machine sleeps.** A run keeps its lock and goes on afterwards, or ends with the error
//!   omp reports for its connection. The timer looks at the wall clock after at most
//!   [`timer::SLICE`], so a job that came due meanwhile runs then, once.
//! - **Two engines share the folder.** One holds the lock. The other is refused a run, and its
//!   timer leaves a due job alone, asks again later and then finds it done.
//!
//! # Limits a run keeps
//!
//! A budget is required. omp gets it as its own cap, which holds for every model request of the
//! agent and its sub-agents; the loop starts no turn and asks no checker once it is spent. The
//! agent's tool calls go through the same judge as a chat's ([`omp`]).

pub mod automations;
pub mod goal;
pub mod omp;
pub mod owner;
pub mod proof;
pub mod timer;
