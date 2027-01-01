// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The chat gets another owner while LUCID runs. The one that had it ends its turn and its omp, and the conversation
//! goes on with the other.
//!
//! The TypeScript engine lives only between two such changes, so it finds the session in the file both keep it in; this
//! program asks that engine before it ends.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lucid_session::turn_life::{
    Chat, LastSession, MASTER, Note, read_last_session, write_last_session,
};

use super::beside::locked;
use super::config::Lists;
use super::routes::ChatGroup;
use crate::internal::{OpenChat, WaitingNote};
use crate::log::log;
use crate::owners::OwnerTable;
use crate::start_line::LeftChat;

/// For the engine to say which session it has. Without it the chat begins anew.
const SAYS: Duration = Duration::from_secs(2);

/// For the user, when it did not.
const LOST: &str = "Another part of LUCID runs the chat now and could not take over what was open before, nor a message that still waited for the agent. This message starts a new chat session, and the agent asks before each tool: choose the mode again.";

const NOTE_LOST: &str = "A message that waited for the agent was lost when another part of LUCID took over the chat. Send it again.";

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
    /// The TypeScript engine has it, and did not say what was open.
    Unsaid,
}

impl ChatGroup {
    /// Whether a turn runs, `None` while another engine has the chat.
    pub(crate) fn at_work(&self) -> Option<bool> {
        if !matches!(*locked(&self.whose), Whose::Ours) {
            return None;
        }
        let open = locked(&self.open).clone();
        Some(open.is_some_and(|chat| chat.status(None, None).is_some_and(|turn| turn.running)))
    }

    /// The TypeScript engine is about to end for a change of owners.
    pub(crate) async fn engine_ends(&self) {
        if !matches!(*locked(&self.whose), Whose::Theirs(_)) {
            return;
        }
        let calls = self.host.launcher.calls();
        let said = match tokio::time::timeout(SAYS, calls.open_chat()).await {
            Ok(Ok(open)) => Whose::Theirs(Some(open)),
            Ok(Err(e)) => {
                log(format_args!(
                    "chat: the other engine did not name its session: {e}"
                ));
                Whose::Unsaid
            }
            Err(_) => {
                log(format_args!(
                    "chat: the other engine did not name its session in time"
                ));
                Whose::Unsaid
            }
        };
        *locked(&self.whose) = said;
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
            Whose::Unsaid if ours => self.come(None),
            _ => {}
        }
    }

    /// What is asked of this chat from now on finds it closed.
    fn leave(&self) {
        let Some(chat) = locked(&self.open).clone() else {
            return;
        };
        self.host.unlink();
        let session = chat.hand_over();
        self.hand_notes(&chat);
        let mode = self.host.lists().ui();
        // The mode goes over without a session too, and one that does not get there is told to the user.
        *locked(&self.left) = Some(LeftChat {
            mode,
            session: session.is_some() || chat.session().is_some(),
        });
        let Some(session) = session else {
            log(format_args!("chat: there is no session to hand over"));
            return;
        };
        let launcher = &self.host.launcher;
        let folder = launcher.chosen_folder();
        let folder = folder.unwrap_or_else(|| launcher.last().0);
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let last = LastSession {
            session,
            // No agent may have started here since the session came.
            cwd: folder.to_string_lossy().into_owned(),
            at: now.unwrap_or_default().as_secs_f64() * 1000.0,
            handed_over: Some(mode.to_owned()),
        };
        if !write_last_session(&self.files.last_session, &last) {
            log(format_args!("chat: the session could not be handed over"));
        }
    }

    /// The notes that wait go to the next engine as soon as it runs.
    fn hand_notes(&self, chat: &Chat) {
        let waiting = chat.notes().drain(MASTER);
        let calls = self.host.launcher.calls().clone();
        self.host.launcher.runtime().spawn(async move {
            for Note { text, guest } in waiting {
                if let Err(e) = calls.hand_note(&WaitingNote { text, guest }).await {
                    log(format_args!("chat: a waiting note is lost: {e}"));
                }
            }
        });
    }

    /// The session is the one the other engine had, or the one this program handed over to an engine that never came.
    fn come(&self, open: Option<OpenChat>) {
        *locked(&self.left) = None;
        let mut slot = locked(&self.open);
        *self.host.lists() = Lists::default();
        let chat = self.begin();
        let (open, waiting) = open.map_or_else(Default::default, |mut open| {
            let waiting = std::mem::take(&mut open.notes);
            (Some(open), waiting)
        });
        for WaitingNote { text, guest } in waiting {
            if let Err(e) = chat.notes().add(MASTER, Note { text, guest }) {
                log(format_args!("chat: a waiting note is lost: {e}"));
                chat.tell_next(NOTE_LOST);
            }
        }
        let left = || {
            let last = read_last_session(&self.files.last_session)?;
            Some((last.session, last.handed_over?))
        };
        let of = match open {
            Some(open) => {
                let stored = open.session_id.filter(|_| open.stored);
                Some((stored.unwrap_or_default(), open.ui))
            }
            None => left(),
        };
        // Nobody knows which mode it was: the narrowest one a message can go to.
        let (session, ui) = of.unwrap_or_else(|| {
            chat.tell_next(LOST);
            (String::new(), "ask".to_owned())
        });
        self.host.lists().goes_on(&session, &ui);
        if session.is_empty() {
            chat.stand_in();
        } else {
            log(format_args!(
                "chat: goes on with the session of the other engine"
            ));
            chat.take_over(&session);
        }
        *slot = Some(chat);
    }
}
