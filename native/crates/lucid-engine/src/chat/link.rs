// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The TypeScript engine has the settings, the folders and the shared sessions, and has to know which session the chat
//! is in. This program keeps one question open to it (`desktop/outside_chat.ts`): it says how the chat stands, and gets
//! what that engine wants of it. It asks again at once when the chat changed.

use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use lucid_session::turn_life::{Chat, Held, Keep, MASTER, Note};
use tokio::sync::Notify;
use tokio::task::{JoinHandle, spawn_blocking};
use tokio::time::sleep;

use super::config::Chosen;
use super::host::Host;
use crate::internal::{ChatState, Done, Want, Wanted, What};
use crate::log::log;

/// After a question that failed.
const AGAIN: Duration = Duration::from_millis(500);
/// Of a message, for who else writes in the folder.
const TASK_CHARS: usize = 200;

/// The chat's side of it.
#[derive(Debug, Default)]
pub(super) struct Link {
    changed: Notify,
    /// What the user asked for last.
    task: Mutex<String>,
    asks: Mutex<Option<JoinHandle<()>>>,
    /// Its end ends the watch over the agent.
    watch: Mutex<Option<Sender<()>>>,
    /// A person has the agent started again.
    pub(super) by_person: AtomicBool,
}

fn locked<T>(of: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What was wanted last, by the engine that said so.
#[derive(Default)]
struct Seen {
    from: String,
    last: u64,
    held: bool,
}

impl Seen {
    fn let_free(&mut self, chat: &Chat) {
        if std::mem::take(&mut self.held) {
            log(format_args!("chat: the folder is not held any more"));
            chat.hold(Held::No);
        }
    }
}

impl Host {
    /// Another session is open, or a turn began or ended.
    pub(super) fn chat_changed(&self) {
        self.link.changed.notify_one();
    }

    pub(super) fn works_on(&self, text: &str) {
        let words: Vec<&str> = text.split_whitespace().collect();
        *locked(&self.link.task) = words.join(" ").chars().take(TASK_CHARS).collect();
    }

    /// Keeps the question open until [`unlink`](Self::unlink).
    pub(super) fn link(&self, chat: &Chat) {
        let watched = chat.clone();
        let (host, chat) = (self.clone(), chat.clone());
        let asks = self.launcher.runtime().spawn(async move {
            let (mut done, mut seen) = (Vec::new(), Seen::default());
            loop {
                let state = host.stands(&chat);
                let asked = tokio::select! {
                    asked = host.launcher.calls().chat_sync(&state, &done) => asked,
                    // The next question ends this one there.
                    () = host.link.changed.notified() => continue,
                };
                let Ok(Wanted { from, wants }) = asked else {
                    // Whoever moved the folder is gone.
                    seen.let_free(&chat);
                    sleep(AGAIN).await;
                    continue;
                };
                done.clear();
                if from != seen.from {
                    seen.let_free(&chat);
                    seen = Seen {
                        from,
                        ..Seen::default()
                    };
                }
                for Want { n, what } in wants {
                    if n <= seen.last {
                        continue;
                    }
                    seen.last = n;
                    match what {
                        What::Hold => seen.held = true,
                        What::Free => seen.held = false,
                        _ => {}
                    }
                    let (host, chat) = (host.clone(), chat.clone());
                    let ok = spawn_blocking(move || host.carry_out(&chat, what)).await;
                    done.push(Done {
                        n,
                        ok: ok.unwrap_or(false),
                    });
                }
            }
        });
        *locked(&self.link.asks) = Some(asks);
        let (watch, over) = channel();
        *locked(&self.link.watch) = Some(watch);
        self.watch(&watched, over);
    }

    pub(super) fn unlink(&self) {
        if let Some(asks) = locked(&self.link.asks).take() {
            asks.abort();
        }
        locked(&self.link.watch).take();
    }

    fn stands(&self, chat: &Chat) -> ChatState {
        // The lock ends here: one taken within the expression below holds to its end.
        let (model, full_auto) = {
            let lists = self.lists();
            (lists.model(), lists.chosen == Chosen::FullAuto)
        };
        ChatState {
            session_id: chat.session(),
            started_at: chat
                .status(None, None)
                .filter(|turn| turn.running)
                .map(|turn| turn.started_at),
            task: locked(&self.link.task).clone(),
            model,
            full_auto,
            guest_goal: self.approvals.guest_goal(),
        }
    }

    /// Blocks, for a turn that is stopped too.
    fn carry_out(&self, chat: &Chat, what: What) -> bool {
        match what {
            What::Restart => {
                self.forget_lists();
                return chat.let_go(Keep::Nothing);
            }
            What::Keep => {
                self.forget_lists();
                return chat.let_go(Keep::Session);
            }
            What::New => chat.new_session(),
            What::Hold => {
                chat.hold(Held::Yes);
                if !chat.let_go(Keep::Nothing) {
                    chat.hold(Held::No);
                    return false;
                }
            }
            What::Free => chat.hold(Held::No),
            What::Note { text, guest } => {
                return chat.notes().add(MASTER, Note { text, guest }).is_ok();
            }
        }
        true
    }
}
