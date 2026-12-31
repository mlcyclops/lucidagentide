// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! How a group of this program changes a setting. When this program owns the group `settings`, it writes
//! `lucid-gui.json` itself. Else the TypeScript engine that it started owns the file (`docs/parity/settings-path.md`):
//! this program then reads the file and sends the owner what it wants changed, over that engine's socket file and with
//! the `settingsToken` of its start line ([`crate::start_line`]). No group changes a secret here, nor a setting that has
//! work done after a change.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use http_body_util::{BodyExt as _, Full, Limited};
use hyper::body::Bytes;
use hyper::client::conn::http1;
use hyper::{Request, header};
use hyper_util::rt::TokioIo;
use lucid_base::port_guard::HealthVerdict;
use lucid_settings::FileError;
use lucid_settings::change::Object;
use lucid_settings::clock::SystemClock;
use lucid_settings::owner::{ROUTE, TOKEN_HEADER};
use lucid_settings::registry::NOTES;
use lucid_settings::sender::{Delivery, NotSaved, Reader, Sender, Transport};
use lucid_settings::settings::SaveError;
use lucid_settings::vault_names::{Secret, Vault, VaultChange, VaultError};
use tokio::runtime::Handle;
use tokio::sync::{Mutex, watch};

use crate::engine::{Engine, EngineState};
use crate::log::log;
use crate::owners::OwnerTable;
use crate::settings::SettingsGroup;
use crate::{health, link};

/// The owner's answer is a result and, at most, a short reason.
const ANSWER_MAX: usize = 64 * 1024;

/// Why a setting was not changed. The text is for the user.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ChangeError {
    /// The owner did not confirm the change.
    #[error(transparent)]
    NotSaved(#[from] NotSaved),
    /// Nothing was sent.
    #[error(transparent)]
    NotSent(#[from] SaveError),
    /// The edit touches a setting of [`NOTES`], which the owner confirms to nobody. Nothing was sent.
    #[error("the setting was not saved: `{0}` is a note that nobody confirms")]
    Note(&'static str),
}

/// The settings, as the groups of this program change them. Its clones are one link: they share the sender.
#[derive(Clone)]
pub struct SettingsLink {
    file: Arc<Path>,
    owner: Owner,
    /// Opened at the first change: the owner has started then and has repaired a damaged file. Held for the whole of a
    /// change.
    sender: Arc<Mutex<Option<Sender>>>,
    /// For a look that does not wait for a change under way. Opened at the first one.
    reader: Arc<std::sync::Mutex<Option<Reader>>>,
    /// The group `settings`, and who owns it now.
    own: Option<(Arc<SettingsGroup>, watch::Receiver<OwnerTable>)>,
}

/// Its token is never printed.
impl fmt::Debug for SettingsLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SettingsLink")
            .field("file", &self.file)
            .finish_non_exhaustive()
    }
}

impl SettingsLink {
    /// `engine` says where the engine is that owns the settings, `token` is the `settingsToken` of its start line and
    /// `file` its settings file ([`crate::workspace::settings_file`]).
    pub fn new(engine: watch::Receiver<EngineState>, token: &str, file: PathBuf) -> Self {
        Self {
            file: file.into(),
            owner: Owner {
                engine,
                token: token.into(),
                unwanted: Arc::default(),
            },
            sender: Arc::default(),
            reader: Arc::default(),
            own: None,
        }
    }

    /// Changes the settings through `settings` for as long as `served` gives that group to this program.
    #[must_use]
    pub fn with_own(
        mut self,
        settings: Arc<SettingsGroup>,
        served: watch::Receiver<OwnerTable>,
    ) -> Self {
        self.own = Some((settings, served));
        self
    }

    /// The settings as they are in the file, without their secrets. Blocks.
    ///
    /// # Errors
    /// The file cannot be read.
    pub fn values(&self) -> Result<Object, FileError> {
        let mut reader = self.reader.lock().unwrap_or_else(PoisonError::into_inner);
        let reader = match &mut *reader {
            Some(open) => open,
            none => none.insert(Reader::open(
                &*self.file,
                Arc::new(NoVault),
                Arc::new(|line: &str| log(format_args!("settings: {line}"))),
            )?),
        };
        Ok(reader.load()?.values)
    }

    /// Makes `edit` on the settings as they are in the file, sends the owner what that changed and waits until it has
    /// confirmed it. Only then may a caller act on a security setting, or say that it is saved. An `edit` that changes
    /// nothing sends nothing. One change runs at a time, so each builds on the one before. A caller that stops waiting
    /// while its change still waits for the one before makes none; once its change has begun, it goes on without the
    /// caller. The runtime needs worker threads.
    ///
    /// # Errors
    /// The setting was not saved, or that is not known.
    pub async fn change(
        &self,
        edit: impl FnOnce(&mut Object) + Send + 'static,
    ) -> Result<(), ChangeError> {
        self.change_unless(Arc::default(), edit).await
    }

    /// [`Self::change`], of which nothing is sent any more once `unwanted` is set: a caller that stops waiting sets it,
    /// and the change then does not land later.
    pub(crate) async fn change_unless(
        &self,
        unwanted: Arc<AtomicBool>,
        edit: impl FnOnce(&mut Object) + Send + 'static,
    ) -> Result<(), ChangeError> {
        if let Some((own, _)) = self
            .own
            .as_ref()
            .filter(|(_, served)| served.borrow().is_ours("settings"))
        {
            let own = Arc::clone(own);
            let done = tokio::task::spawn_blocking(move || {
                own.change(|values| {
                    if !unwanted.load(Ordering::SeqCst) {
                        edit(values);
                    }
                })
            });
            return done
                .await
                .unwrap_or_else(|e| std::panic::resume_unwind(e.into_panic()))
                .map_err(ChangeError::NotSent);
        }
        let mut sender = Arc::clone(&self.sender).lock_owned().await;
        // One change runs at a time, so what the transport sends now is this one.
        *self
            .owner
            .unwanted
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = unwanted;
        let (file, owner) = (Arc::clone(&self.file), self.owner.clone());
        let runtime = Handle::current();
        // The sender reads the file and waits for its own threads.
        let done = tokio::task::spawn_blocking(move || {
            let sender = match &mut *sender {
                Some(open) => open,
                none => none.insert(
                    Sender::open(
                        &*file,
                        Arc::new(SystemClock::default()),
                        Arc::new(NoVault),
                        Box::new(OverSocket { owner, runtime }),
                        // No group reads a setting from its environment.
                        Box::new(|| {}),
                        Arc::new(|line: &str| log(format_args!("settings: {line}"))),
                    )
                    .map_err(SaveError::from)?,
                ),
            };
            let mut settings = sender.load().map_err(SaveError::from)?;
            let notes: Vec<_> = NOTES
                .iter()
                .map(|key| settings.values.get(*key).cloned())
                .collect();
            edit(&mut settings.values);
            // The sender would queue a note and confirm it to nobody.
            for (key, before) in NOTES.iter().zip(notes) {
                if settings.values.get(*key) != before.as_ref() {
                    return Err(ChangeError::Note(key));
                }
            }
            Ok(sender.save(settings)?.wait()?)
        });
        done.await
            .unwrap_or_else(|e| std::panic::resume_unwind(e.into_panic()))
    }
}

/// The engine that owns the settings.
#[derive(Clone)]
struct Owner {
    engine: watch::Receiver<EngineState>,
    token: Arc<str>,
    /// Set when the change under way must not be sent any more.
    unwanted: Arc<std::sync::Mutex<Arc<AtomicBool>>>,
}

impl Owner {
    /// Sends `body` once to `engine`, on a connection of its own. `out` is set before the first byte of it can go out.
    async fn post(&self, engine: &Engine, body: &str, out: &AtomicBool) -> Delivery {
        // One that somebody else started cannot prove itself and is sent no token.
        let Some(who) = engine.identity() else {
            return Delivery::NotReached;
        };
        let request = Request::post(ROUTE)
            .header(header::HOST, format!("127.0.0.1:{}", who.public_port))
            .header(header::CONTENT_TYPE, "application/json")
            .header(TOKEN_HEADER, &*self.token)
            .body(Full::new(Bytes::copy_from_slice(body.as_bytes())));
        let Ok(request) = request else {
            return Delivery::NotReached;
        };
        let Ok((stream, listener)) = link::connect(&engine.place).await else {
            return Delivery::NotReached;
        };
        if !engine.runs().await || !engine.is(listener) {
            return Delivery::NotReached;
        }
        let Ok((mut sender, connection)) = http1::handshake(TokioIo::new(stream)).await else {
            return Delivery::NotReached;
        };
        let exchange = async {
            // As on every connection: nothing before the engine has proven itself.
            let proven = health::verdict(&mut sender, Full::default(), &who).await;
            if proven != Some(HealthVerdict::Ours) || sender.ready().await.is_err() {
                return Delivery::NotReached;
            }
            out.store(true, Ordering::Relaxed);
            let response = match sender.try_send_request(request).await {
                Ok(response) => response,
                // A request that is given back has not gone out.
                Err(e) if e.message().is_some() => return Delivery::NotReached,
                Err(_) => return Delivery::NoAnswer,
            };
            let status = response.status().as_u16();
            match Limited::new(response.into_body(), ANSWER_MAX)
                .collect()
                .await
            {
                Ok(body) => Delivery::Answer {
                    status,
                    body: body.to_bytes().into(),
                },
                Err(_) => Delivery::NoAnswer,
            }
        };
        tokio::pin!(exchange);
        // The connection has to be driven while the answer is read; its own end says nothing the answer does not.
        tokio::select! {
            delivery = &mut exchange => delivery,
            _ = connection => exchange.await,
        }
    }
}

/// The sender's way to the owner: the socket file of the engine this program started.
struct OverSocket {
    owner: Owner,
    /// Of the program. The sender calls from a thread of its own.
    runtime: Handle,
}

impl Transport for OverSocket {
    fn send(&self, body: &str, timeout: Duration) -> Delivery {
        // Nothing is sent while no proven engine is up. Looked at before the runtime is used: at the end of the program
        // there may be none. The copy of the engine counts as a request on its way until this returns.
        let unwanted = self
            .owner
            .unwanted
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if unwanted.load(Ordering::SeqCst) {
            return Delivery::NotReached;
        }
        drop(unwanted);
        let engine = match &*self.owner.engine.borrow() {
            EngineState::Up(engine) => engine.clone(),
            EngineState::Down(_) => return Delivery::NotReached,
        };
        let out = AtomicBool::new(false);
        let delivery = self.runtime.block_on(async {
            tokio::time::timeout(timeout, self.owner.post(&engine, body, &out)).await
        });
        delivery.unwrap_or_else(|_| {
            if out.load(Ordering::Relaxed) {
                Delivery::NoAnswer
            } else {
                Delivery::NotReached
            }
        })
    }
}

/// No secret is read or written: the settings are read without the vault, and the sender refuses a change of one.
pub(crate) struct NoVault;

impl Vault for NoVault {
    fn read(&self) -> Result<BTreeMap<String, Secret>, VaultError> {
        Ok(BTreeMap::new())
    }

    fn write(&self, _: &[(String, Option<Secret>)]) -> Result<(), VaultError> {
        Err(VaultError("this program changes no secret".to_owned()))
    }

    fn update(&self, _: &mut VaultChange<'_>) -> Result<(), VaultError> {
        Err(VaultError("this program changes no secret".to_owned()))
    }
}
