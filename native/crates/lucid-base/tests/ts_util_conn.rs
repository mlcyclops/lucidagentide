// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ported from `desktop/util_conn.test.ts`: one #[test] per TS test, same order.

use lucid_base::util_conn::{CompletionPath, completion_path, needs_chat_yield};

#[test]
fn ts_util_conn_a_ready_dedicated_connection_the_dedicated_path_true_concurrency() {
    assert_eq!(completion_path(true), CompletionPath::Dedicated);
    assert_eq!(completion_path(true).as_str(), "dedicated");
}

#[test]
fn ts_util_conn_no_dedicated_connection_the_shared_connection_fallback_fail_safe_today_s_behavior()
{
    assert_eq!(completion_path(false), CompletionPath::SharedFallback);
    assert_eq!(completion_path(false).as_str(), "shared-fallback");
}

#[test]
fn ts_util_conn_only_the_shared_fallback_yields_to_a_live_chat_turn_the_dedicated_path_never_does()
{
    assert!(needs_chat_yield(CompletionPath::SharedFallback));
    assert!(!needs_chat_yield(CompletionPath::Dedicated));
}
