// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/collab/crypto.ts`: the end-to-end seal of collaboration frames, `[12B IV][AES-256-GCM
//! ciphertext + tag]`, and the relay's `[4B big-endian peer id][sealed]` envelope. The room key lives in the
//! invite link only, so the relay sees opaque bytes.

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};

use crate::frames::Frame;
use crate::link::{ROOM_KEY_BYTES, WRITE_TOKEN_BYTES};
use crate::relay_client::Role;
use crate::relay_policy::{DialAddress, HostUrl, RelayUrl};

pub(crate) const IV_LENGTH: usize = 12;

/// Length of the plaintext peer id in front of a sealed payload.
pub const ENVELOPE_HEADER_LENGTH: usize = 4;

/// Why a seal, open or key import failed. The text carries no key material.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of failures here")]
pub enum CryptoError {
    /// The room key is not [`ROOM_KEY_BYTES`] long.
    KeySize(usize),
    /// The sealed buffer cannot hold an IV and a ciphertext.
    TooShort,
    /// Wrong key or tampered bytes.
    Auth,
    /// The sealed message is larger than the other end reads.
    TooLong,
    /// The OS random generator failed, or the cipher refused the input.
    Unavailable,
}

impl std::fmt::Display for CryptoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::KeySize(got) => {
                write!(f, "room key must be {ROOM_KEY_BYTES} bytes, got {got}")
            }
            Self::TooShort => f.write_str("sealed frame too short"),
            Self::Auth => f.write_str("frame does not authenticate under this room key"),
            Self::TooLong => f.write_str("message too large to send"),
            Self::Unavailable => f.write_str("encryption unavailable"),
        }
    }
}

impl std::error::Error for CryptoError {}

/// An imported room key. The bytes cannot be read back.
#[derive(Clone)]
pub struct RoomKey(Aes256Gcm);

impl std::fmt::Debug for RoomKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RoomKey")
    }
}

impl RoomKey {
    /// Imports raw room-key bytes.
    ///
    /// # Errors
    ///
    /// [`CryptoError::KeySize`] unless `raw` is [`ROOM_KEY_BYTES`] long.
    pub fn import(raw: &[u8]) -> Result<Self, CryptoError> {
        Aes256Gcm::new_from_slice(raw)
            .map(Self)
            .map_err(|_| CryptoError::KeySize(raw.len()))
    }
}

/// The room key of one share, made for it. Every share needs a fresh one: a host remembers what it has taken only as
/// long as its share runs. So a host takes no other key than this, which cannot be copied or made from bytes, and
/// which starting the share uses up.
pub struct ShareKey {
    key: RoomKey,
    raw: [u8; ROOM_KEY_BYTES],
}

impl std::fmt::Debug for ShareKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ShareKey")
    }
}

impl ShareKey {
    /// A fresh key.
    ///
    /// # Errors
    ///
    /// [`CryptoError::Unavailable`] when the OS random generator fails.
    pub fn generate() -> Result<Self, CryptoError> {
        let raw = generate_room_key()?;
        Ok(Self {
            key: RoomKey::import(&raw)?,
            raw,
        })
    }

    /// The secret for the invite link.
    #[must_use]
    pub fn link_bytes(&self) -> &[u8; ROOM_KEY_BYTES] {
        &self.raw
    }
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for super::RoomKey {}
    impl Sealed for super::ShareKey {}
}

/// The key of one end of a share. Its type says which end: a host has a [`ShareKey`], a guest the [`RoomKey`] from
/// the link.
pub trait EndKey: sealed::Sealed {
    /// The end.
    const ROLE: Role;
    /// What this end dials: a host only a room on a relay it may host through.
    type Address: DialAddress;
    /// The key itself.
    fn into_room_key(self) -> RoomKey;
}

impl EndKey for ShareKey {
    const ROLE: Role = Role::Host;
    type Address = HostUrl;
    fn into_room_key(self) -> RoomKey {
        self.key
    }
}

impl EndKey for RoomKey {
    const ROLE: Role = Role::Guest;
    type Address = RelayUrl;
    fn into_room_key(self) -> RoomKey {
        self
    }
}

fn random<const N: usize>() -> Result<[u8; N], CryptoError> {
    let mut bytes = [0; N];
    getrandom::getrandom(&mut bytes).map_err(|_| CryptoError::Unavailable)?;
    Ok(bytes)
}

/// Fresh room-key bytes, the secret carried in the link fragment. A share takes a [`ShareKey`].
///
/// # Errors
///
/// [`CryptoError::Unavailable`] when the OS random generator fails.
pub fn generate_room_key() -> Result<[u8; ROOM_KEY_BYTES], CryptoError> {
    random()
}

/// A fresh write token, present only in a full link.
///
/// # Errors
///
/// [`CryptoError::Unavailable`] when the OS random generator fails.
pub fn generate_write_token() -> Result<[u8; WRITE_TOKEN_BYTES], CryptoError> {
    random()
}

/// Seals `frame` under a fresh random IV.
///
/// # Errors
///
/// [`CryptoError::Unavailable`] when no IV can be drawn: nothing is ever sent in clear.
pub fn seal(key: &RoomKey, frame: &Frame) -> Result<Vec<u8>, CryptoError> {
    let plaintext = frame.to_json().to_string();
    let iv: [u8; IV_LENGTH] = random()?;
    let ciphertext = key
        .0
        .encrypt(Nonce::from_slice(&iv), plaintext.as_bytes())
        .map_err(|_| CryptoError::Unavailable)?;
    let mut out = Vec::with_capacity(IV_LENGTH + ciphertext.len());
    out.extend_from_slice(&iv);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// The inverse of [`seal`]: the authenticated plaintext bytes.
///
/// # Errors
///
/// [`CryptoError::TooShort`] or [`CryptoError::Auth`].
pub fn open(key: &RoomKey, data: &[u8]) -> Result<Vec<u8>, CryptoError> {
    if data.len() <= IV_LENGTH {
        return Err(CryptoError::TooShort);
    }
    let (iv, ciphertext) = data.split_at(IV_LENGTH);
    key.0
        .decrypt(Nonce::from_slice(iv), ciphertext)
        .map_err(|_| CryptoError::Auth)
}

/// Puts the peer id in front of a sealed payload.
#[must_use]
pub fn pack_envelope(peer_id: u32, sealed: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(ENVELOPE_HEADER_LENGTH + sealed.len());
    out.extend_from_slice(&peer_id.to_be_bytes());
    out.extend_from_slice(sealed);
    out
}

/// Splits a wire envelope into the peer id and the sealed payload; `None` when shorter than the header.
#[must_use]
pub fn unpack_envelope(buf: &[u8]) -> Option<(u32, &[u8])> {
    let (header, sealed) = buf.split_first_chunk::<ENVELOPE_HEADER_LENGTH>()?;
    Some((u32::from_be_bytes(*header), sealed))
}
