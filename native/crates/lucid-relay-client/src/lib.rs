// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-relay-client`: the relay client, a port of engine modules under `desktop/` that do not touch omp; `docs/parity/modules.md` lists which top-level `desktop/*.ts` files it replaces (ADR-R001). Porting notes: PORTING.md.

pub mod answer_chips;
pub mod browser_keys;
pub mod cli_forwarder;
pub mod crypto;
pub mod device_stt_policy;
pub mod direct_share;
pub mod drive_file;
pub mod drive_relay_codes;
pub mod fanout_host;
pub mod fleet_status;
pub mod frames;
pub mod guest;
pub mod headed_browser_reveal;
pub mod host;
pub mod lane_transcript;
pub mod linediff;
pub mod link;
pub mod manager;
pub mod memory_relay;
pub mod net_addrs;
pub mod netdiag;
pub mod prefer_p2p;
pub mod preview_snapshot;
pub mod pwa_history;
pub mod qr;
pub mod relay_auth;
pub mod relay_client;
pub mod relay_policy;
pub mod relay_presence;
pub mod relay_token_cache;
pub mod remote_entitlement;
pub mod share_awareness;
pub mod signaling;
pub mod store;
pub mod support;
pub mod sync_state;
pub mod tool_describe;
pub mod turn_journal;
pub mod webrtc_coordinator;
