// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The chat gets another owner while LUCID runs. The one that had it ends its turn and its omp, and the conversation
//! goes on with the other.
//!
//! The TypeScript engine lives only between two such changes, so it finds the session in the file both keep it in; this
//! program asks that engine before it ends.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lucid_session::turn_life::{LastSession, read_last_session, write_last_session};

use super::beside::locked;
use super::config::Lists;
use super::routes::ChatGroup;
use crate::internal::OpenChat;
use crate::log::log;
use crate::owners::OwnerTable;

/// For the engine to say which session it has. Without it the chat begins anew.
const SAYS: Duration = Duration::from_secs(2);

/// Whose the chat is.
#[derive(Default)]
pub(super) enum Whose {
    /// No engine has started yet.
    #[default]
    Nobodys,
    /// This program has it.
    Ours,
    /// The TypeScript engine has it, and had this open when it was asked.
    Theirs(Option<OpenChat>),
}

impl ChatGroup {
    /// The TypeScript engine is about to end for a change of owners.
    pub(crate) async fn engine_ends(&self) {
        if !matches!(*locked(&self.whose), Whose::Theirs(_)) {
            return;
        }
        let calls = self.host.launcher.calls();
        let open = match tokio::time::timeout(SAYS, calls.open_chat()).await {
            Ok(Ok(open)) => Some(open),
            Ok(Err(e)) => {
                log(format_args!(
                    "chat: the other engine did not name its session: {e}"
                ));
                None
            }
            Err(_) => {
                log(format_args!(
                    "chat: the other engine did not name its session in time"
                ));
                None
            }
        };
        if let Whose::Theirs(has) = &mut *locked(&self.whose) {
            *has = open;
        }
    }

    /// No TypeScript engine runs, and the next one starts with these owners. Blocks until the one that loses the chat has
    /// ended its agent.
    pub(crate) fn engine_starts(&self, owners: &OwnerTable) {
        let ours = owners.is_ours("chat");
        let before = {
            let mut whose = locked(&self.whose);
            let now = if ours {
                Whose::Ours
            } else {
                Whose::Theirs(None)
            };
            std::mem::replace(&mut *whose, now)
        };
        match before {
            Whose::Ours if !ours => self.leave(),
            Whose::Theirs(open) if ours => self.come(open),
            _ => {}
        }
    }

    /// What is asked of this chat from now on finds it closed.
    fn leave(&self) {
        let Some(chat) = locked(&self.open).clone() else {
            return;
        };
        self.host.unlink();
        let Some(session) = chat.hand_over() else {
            log(format_args!("chat: there is no session to hand over"));
            return;
        };
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let last = LastSession {
            session,
            cwd: self.host.launcher.last().0.to_string_lossy().into_owned(),
            at: now.unwrap_or_default().as_secs_f64() * 1000.0,
            handed_over: Some(self.host.lists().ui().to_owned()),
        };
        if !write_last_session(&self.files.last_session, &last) {
            log(format_args!("chat: the session could not be handed over"));
        }
    }

    /// The session is the one the other engine had, or the one this program handed over to an engine that never came.
    fn come(&self, open: Option<OpenChat>) {
        let mut slot = locked(&self.open);
        *self.host.lists() = Lists::default();
        let chat = self.begin();
        let left = || {
            let last = read_last_session(&self.files.last_session)?;
            Some((last.session, last.handed_over?))
        };
        let of = open
            .filter(|open| open.stored)
            .and_then(|open| Some((open.session_id?, open.ui)))
            .or_else(left);
        if let Some((session, ui)) = of {
            log(format_args!(
                "chat: goes on with the session of the other engine"
            ));
            self.host.lists().goes_on(&session, &ui);
            chat.take_over(&session);
        }
        *slot = Some(chat);
    }
}
