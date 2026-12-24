// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The folder route: an untrusted, write-once layout under `<root>/<user_fp>/`.
//!
//! - `devices/<device>.json`: the device certificate; `devices/<device>.status.json`: its signed status.
//! - `journal/<device>/<seq:08>-<hash16>.seg`: write-once segments, written as `.<name>.tmp` then renamed.
//!   `hash16` is the first 16 hex of SHA-256 of the file; anything else in the folder (temporary files, sync
//!   client conflict copies, renamed files) does not match the exact name pattern and is ignored.
//! - `revoked/<device>.json`: a revocation signed by the root key.
//!
//! Readers verify before they decrypt: name hash, header, signature by the certified device key, and the chain
//! (`seq` contiguous from the reader's cursor, `prev` the SHA-256 of the previous file). A gap or a fork stops that
//! device at its last good segment; nothing is guessed.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use ed25519_dalek::{SigningKey, VerifyingKey};
use lucid_vault::fips_crypto::KEY_LEN;
use serde::{Deserialize, Serialize};

use crate::cert::{DeviceCert, DeviceStatus, Revocation};
use crate::crypto;
use crate::error::{Error, Result};
use crate::keys;
use crate::util::{self, Access, b64, sha256_hex, unb64};

const SEGMENT_KIND: &str = "lucid-mindshare-segment";
const SEGMENT_EXT: &str = ".seg";

/// The folder of one Mind Share: `<root>/<user_fp>`.
#[derive(Debug, Clone)]
pub(crate) struct Folder {
    base: PathBuf,
}

impl Folder {
    /// `<root>/<user_fp>`.
    pub(crate) fn new(root: &Path, user_fp: &str) -> Self {
        Self {
            base: root.join(user_fp),
        }
    }

    /// The Mind Share's folder.
    pub(crate) fn base(&self) -> &Path {
        &self.base
    }

    /// `devices/`.
    pub(crate) fn devices_dir(&self) -> PathBuf {
        self.base.join("devices")
    }

    /// `devices/<device>.json`.
    pub(crate) fn cert_path(&self, device: &str) -> PathBuf {
        self.devices_dir().join(format!("{device}.json"))
    }

    /// `devices/<device>.status.json`.
    pub(crate) fn status_path(&self, device: &str) -> PathBuf {
        self.devices_dir().join(format!("{device}.status.json"))
    }

    /// `journal/<device>/`.
    pub(crate) fn journal_dir(&self, device: &str) -> PathBuf {
        self.base.join("journal").join(device)
    }

    /// `revoked/`.
    pub(crate) fn revoked_dir(&self) -> PathBuf {
        self.base.join("revoked")
    }

    /// `revoked/<device>.json`.
    pub(crate) fn revoked_path(&self, device: &str) -> PathBuf {
        self.revoked_dir().join(format!("{device}.json"))
    }

    /// The device ids that have a certificate file (`<16 hex>.json`).
    pub(crate) fn cert_ids(&self) -> Result<Vec<String>> {
        Ok(util::file_names(&self.devices_dir())?
            .into_iter()
            .filter_map(|name| name.strip_suffix(".json").map(str::to_owned))
            .filter(|id| is_hex16(id))
            .collect())
    }

    /// Reads and verifies `devices/<device>.json` under the root key; returns it with the device's key.
    ///
    /// # Errors
    /// The file is missing, malformed, for another device, or does not verify.
    pub(crate) fn read_cert(&self, device: &str, root_pub: &VerifyingKey) -> Result<(DeviceCert, VerifyingKey)> {
        let path = self.cert_path(device);
        let bytes = fs::read(&path).map_err(Error::io(&path))?;
        let cert: DeviceCert =
            serde_json::from_slice(&bytes).map_err(|_| Error::msg("not a device certificate"))?;
        if cert.device != device {
            return Err(Error::msg("the certificate is for another device"));
        }
        let device_pub = cert.verify(root_pub)?;
        Ok((cert, device_pub))
    }

    /// Publishes a certificate and creates the device's journal folder.
    pub(crate) fn publish_cert(&self, cert: &DeviceCert) -> Result<()> {
        util::ensure_dir(&self.devices_dir())?;
        util::ensure_dir(&self.journal_dir(&cert.device))?;
        util::ensure_dir(&self.revoked_dir())?;
        let bytes = serde_json::to_vec_pretty(cert).map_err(|e| Error::msg(format!("certificate encode: {e}")))?;
        util::atomic_write(&self.cert_path(&cert.device), &bytes, Access::Shared)
    }

    /// The device's signed status, when present and valid.
    pub(crate) fn read_status(&self, device: &str, user: &str, device_pub: &VerifyingKey) -> Option<DeviceStatus> {
        let bytes = fs::read(self.status_path(device)).ok()?;
        let status: DeviceStatus = serde_json::from_slice(&bytes).ok()?;
        status.verify(user, device, device_pub).ok()?;
        Some(status)
    }

    /// Writes this device's status.
    pub(crate) fn write_status(&self, status: &DeviceStatus) -> Result<()> {
        util::ensure_dir(&self.devices_dir())?;
        let bytes = serde_json::to_vec_pretty(status).map_err(|e| Error::msg(format!("status encode: {e}")))?;
        util::atomic_write(&self.status_path(&status.device), &bytes, Access::Shared)
    }

    /// The device's revocation `cut_seq`, `None` when it is not revoked.
    ///
    /// # Errors
    /// A revocation file is present but malformed or not signed by the root key (it is then not applied).
    pub(crate) fn revocation(&self, device: &str, root_pub: &VerifyingKey) -> Result<Option<u64>> {
        let path = self.revoked_path(device);
        let Some(bytes) = util::read_optional(&path)? else {
            return Ok(None);
        };
        let revocation: Revocation =
            serde_json::from_slice(&bytes).map_err(|_| Error::msg(format!("{} is not a revocation", path.display())))?;
        revocation
            .verify(root_pub, device)
            .map_err(|_| Error::msg(format!("{} is not signed by this Mind Share's root key", path.display())))?;
        Ok(Some(revocation.cut_seq))
    }

    /// Writes a revocation (refusing to replace one).
    pub(crate) fn write_revocation(&self, revocation: &Revocation) -> Result<()> {
        let path = self.revoked_path(&revocation.device);
        if path.exists() {
            return Err(Error::msg(format!("{} already exists", path.display())));
        }
        util::ensure_dir(&self.revoked_dir())?;
        let bytes = serde_json::to_vec_pretty(revocation).map_err(|e| Error::msg(format!("revocation encode: {e}")))?;
        util::atomic_write(&path, &bytes, Access::Shared)
    }
}

/// Exactly 16 lowercase hex digits.
pub(crate) fn is_hex16(text: &str) -> bool {
    text.len() == 16 && text.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// A segment file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Segment {
    pub(crate) v: u32,
    pub(crate) kind: String,
    pub(crate) user: String,
    pub(crate) device: String,
    pub(crate) seq: u64,
    pub(crate) prev: String,
    pub(crate) created: String,
    pub(crate) epoch: u32,
    pub(crate) iv: String,
    pub(crate) ct: String,
    pub(crate) sig: String,
}

/// A sealed segment ready to publish: its file name and bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SealedSegment {
    pub(crate) name: String,
    pub(crate) bytes: Vec<u8>,
    /// SHA-256 of `bytes` (hex): the next segment's `prev`.
    pub(crate) hash: String,
}

/// What a segment is sealed with.
pub(crate) struct Author<'a> {
    pub(crate) user: &'a str,
    pub(crate) device: &'a str,
    pub(crate) device_key: &'a SigningKey,
    pub(crate) mind_key: &'a [u8; KEY_LEN],
}

impl Segment {
    /// The canonical header bytes the signature covers: `v|kind|user|device|seq|prev|created|epoch|iv|ct`.
    fn header_bytes(&self) -> Vec<u8> {
        format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            self.v, self.kind, self.user, self.device, self.seq, self.prev, self.created, self.epoch, self.iv, self.ct
        )
        .into_bytes()
    }

    fn aad(user: &str, device: &str, seq: u64, prev: &str) -> Vec<u8> {
        format!("lucid-mindshare/v1|{user}|{device}|{seq}|{prev}").into_bytes()
    }

    /// Encrypts `payload` under the mind key and signs the header with the device key.
    pub(crate) fn seal(author: &Author<'_>, seq: u64, prev: &str, created: &str, payload: &[u8]) -> Result<SealedSegment> {
        let aad = Self::aad(author.user, author.device, seq, prev);
        let sealed = crypto::seal(author.mind_key, payload, &aad)?;
        let mut segment = Self {
            v: 1,
            kind: SEGMENT_KIND.to_owned(),
            user: author.user.to_owned(),
            device: author.device.to_owned(),
            seq,
            prev: prev.to_owned(),
            created: created.to_owned(),
            epoch: 0,
            iv: b64(&sealed.iv),
            ct: b64(&sealed.joined()),
            sig: String::new(),
        };
        segment.sig = keys::sign(author.device_key, &segment.header_bytes());
        let bytes = serde_json::to_vec(&segment).map_err(|e| Error::msg(format!("segment encode: {e}")))?;
        let hash = sha256_hex(&bytes);
        Ok(SealedSegment {
            name: format!("{seq:08}-{}{SEGMENT_EXT}", &hash[..16]),
            bytes,
            hash,
        })
    }

    /// Checks the header and the signature (no decryption).
    fn verify(&self, user: &str, device: &str, seq: u64, device_pub: &VerifyingKey) -> Result<()> {
        if self.v != 1 || self.kind != SEGMENT_KIND || self.epoch != 0 {
            return Err(Error::msg("not a v1 epoch-0 segment"));
        }
        if self.user != user || self.device != device || self.seq != seq {
            return Err(Error::msg("the segment's header does not match its place"));
        }
        if !((self.prev.is_empty() && seq == 1) || (self.prev.len() == 64 && seq > 1)) {
            return Err(Error::msg("the segment's prev hash is malformed"));
        }
        keys::verify(device_pub, &self.header_bytes(), &self.sig)
    }

    /// Decrypts the payload with the mind key.
    pub(crate) fn open(&self, mind_key: &[u8; KEY_LEN]) -> Result<Vec<u8>> {
        let iv = unb64(&self.iv, "segment iv")?;
        let blob = unb64(&self.ct, "segment ct")?;
        crypto::open_joined(mind_key, &iv, &blob, &Self::aad(&self.user, &self.device, self.seq, &self.prev))
    }
}

/// `<seq:08>-<hash16>.seg`, exactly; anything else is not a segment.
pub(crate) fn parse_segment_name(name: &str) -> Option<(u64, &str)> {
    let stem = name.strip_suffix(SEGMENT_EXT)?;
    let (seq, hash) = stem.split_once('-')?;
    if seq.len() != 8 || !seq.bytes().all(|c| c.is_ascii_digit()) || !is_hex16(hash) {
        return None;
    }
    let seq: u64 = seq.parse().ok()?;
    (seq >= 1).then_some((seq, hash))
}

/// Writes a segment into the journal: `.<name>.tmp`, then a rename. Write-once: an existing file of the same name
/// (same content, by the name hash) is left as it is.
pub(crate) fn publish(dir: &Path, segment: &SealedSegment) -> Result<()> {
    let path = dir.join(&segment.name);
    if path.exists() {
        return Ok(());
    }
    util::ensure_dir(dir)?;
    util::atomic_write(&path, &segment.bytes, Access::Shared)
}

/// Where a reader is in one device's chain.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Cursor {
    pub(crate) seq: u64,
    pub(crate) hash: String,
}

/// Why a device's chain stopped before its newest file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Hold {
    /// No valid segment `expected`, but later ones exist.
    Gap { expected: u64 },
    /// Two valid segments claim `seq`, or the one there does not chain from the previous one.
    Fork { seq: u64 },
}

impl Hold {
    /// The warning line.
    pub(crate) fn describe(&self, device: &str) -> String {
        match self {
            Self::Gap { expected } => format!(
                "device {device}: segment {expected} is missing or invalid; holding at the last good segment"
            ),
            Self::Fork { seq } => format!(
                "device {device}: the chain forks at segment {seq}; holding at the last good segment"
            ),
        }
    }
}

/// A verified (not yet decrypted) segment.
#[derive(Debug, Clone)]
pub(crate) struct Verified {
    pub(crate) segment: Segment,
    /// SHA-256 of the file (hex).
    pub(crate) hash: String,
}

/// A device's chain from a cursor: the verified segments in order, why it stopped early (if it did), and
/// warnings about files that were ignored.
#[derive(Debug, Clone, Default)]
pub(crate) struct Walk {
    pub(crate) segments: Vec<Verified>,
    pub(crate) hold: Option<Hold>,
    pub(crate) ignored: Vec<String>,
}

/// One device's journal and the keys to check it.
pub(crate) struct Chain<'a> {
    pub(crate) dir: &'a Path,
    pub(crate) user: &'a str,
    pub(crate) device: &'a str,
    pub(crate) device_pub: &'a VerifyingKey,
}

impl Chain<'_> {
    /// Walks the chain after `from`, up to `cut_seq` when the device is revoked.
    ///
    /// # Errors
    /// The journal folder exists but cannot be listed.
    pub(crate) fn walk(&self, from: &Cursor, cut_seq: Option<u64>) -> Result<Walk> {
        let mut walk = Walk::default();
        let mut by_seq: BTreeMap<u64, Vec<Verified>> = BTreeMap::new();
        for name in util::file_names(self.dir)? {
            let Some((seq, hash16)) = parse_segment_name(&name) else {
                continue;
            };
            if seq <= from.seq || cut_seq.is_some_and(|cut| seq > cut) {
                continue;
            }
            match self.check_file(&name, seq, hash16) {
                Ok(verified) => by_seq.entry(seq).or_default().push(verified),
                Err(why) => walk.ignored.push(format!("ignored {}/{name}: {why}", self.device)),
            }
        }
        let (mut expected, mut prev) = (from.seq + 1, from.hash.clone());
        while let Some(found) = by_seq.remove(&expected) {
            if found.len() > 1 || found[0].segment.prev != prev {
                walk.hold = Some(Hold::Fork { seq: expected });
                return Ok(walk);
            }
            let verified = found.into_iter().next().expect("one segment");
            prev.clone_from(&verified.hash);
            walk.segments.push(verified);
            expected += 1;
        }
        if by_seq.keys().any(|&seq| seq > expected) {
            walk.hold = Some(Hold::Gap { expected });
        }
        Ok(walk)
    }

    fn check_file(&self, name: &str, seq: u64, hash16: &str) -> Result<Verified> {
        let path = self.dir.join(name);
        let bytes = fs::read(&path).map_err(Error::io(&path))?;
        let hash = sha256_hex(&bytes);
        if &hash[..16] != hash16 {
            return Err(Error::msg("the file's hash does not match its name"));
        }
        let segment: Segment =
            serde_json::from_slice(&bytes).map_err(|_| Error::msg("not a segment"))?;
        segment.verify(self.user, self.device, seq, self.device_pub)?;
        Ok(Verified { segment, hash })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::new_device_key;

    struct Fixture {
        dir: tempfile::TempDir,
        key: SigningKey,
        mind: [u8; 32],
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                dir: tempfile::tempdir().unwrap(),
                key: new_device_key().unwrap(),
                mind: crypto::random::<32>().unwrap(),
            }
        }

        fn author(&self) -> Author<'_> {
            Author {
                user: "aaaaaaaaaaaaaaaa",
                device: "bbbbbbbbbbbbbbbb",
                device_key: &self.key,
                mind_key: &self.mind,
            }
        }

        fn chain(&self) -> (VerifyingKey, PathBuf) {
            (self.key.verifying_key(), self.dir.path().to_path_buf())
        }

        /// Seals and publishes `count` chained segments; returns them.
        fn write(&self, count: u64) -> Vec<SealedSegment> {
            let mut prev = String::new();
            let mut out = Vec::new();
            for seq in 1..=count {
                let segment = Segment::seal(&self.author(), seq, &prev, "2026-12-23T00:00:00.000Z", format!("payload {seq}").as_bytes()).unwrap();
                publish(self.dir.path(), &segment).unwrap();
                prev.clone_from(&segment.hash);
                out.push(segment);
            }
            out
        }

        fn walk(&self) -> Walk {
            let (key, dir) = self.chain();
            Chain { dir: &dir, user: "aaaaaaaaaaaaaaaa", device: "bbbbbbbbbbbbbbbb", device_pub: &key }
                .walk(&Cursor::default(), None)
                .unwrap()
        }
    }

    #[test]
    fn seal_verify_open_round_trip() {
        let fx = Fixture::new();
        let written = fx.write(3);
        let walk = fx.walk();
        assert_eq!(walk.hold, None);
        assert_eq!(walk.segments.len(), 3);
        assert_eq!(walk.segments[2].hash, written[2].hash);
        assert_eq!(walk.segments[1].segment.open(&fx.mind).unwrap(), b"payload 2");
        assert!(walk.segments[1].segment.open(&[9u8; 32]).is_err(), "another mind key does not open it");
    }

    #[test]
    fn a_cursor_resumes_after_the_last_applied_segment() {
        let fx = Fixture::new();
        let written = fx.write(3);
        let (key, dir) = fx.chain();
        let chain = Chain { dir: &dir, user: "aaaaaaaaaaaaaaaa", device: "bbbbbbbbbbbbbbbb", device_pub: &key };
        let walk = chain.walk(&Cursor { seq: 2, hash: written[1].hash.clone() }, None).unwrap();
        assert_eq!(walk.segments.len(), 1);
        assert_eq!(walk.segments[0].segment.seq, 3);
        let cut = chain.walk(&Cursor::default(), Some(1)).unwrap();
        assert_eq!(cut.segments.len(), 1, "a revocation's cut_seq stops the chain");
        assert_eq!(cut.hold, None);
    }

    fn tamper(fx: &Fixture, segment: &SealedSegment, change: &dyn Fn(&mut Segment)) {
        let path = fx.dir.path().join(&segment.name);
        let mut parsed: Segment = serde_json::from_slice(&segment.bytes).unwrap();
        change(&mut parsed);
        let bytes = serde_json::to_vec(&parsed).unwrap();
        // Keep the name pattern valid with the new hash, so only the signature can catch it.
        fs::remove_file(path).unwrap();
        let name = format!("{:08}-{}.seg", parsed.seq, &sha256_hex(&bytes)[..16]);
        fs::write(fx.dir.path().join(name), bytes).unwrap();
    }

    #[test]
    fn tampered_ct_sig_or_header_is_rejected_and_holds_the_chain() {
        type Change = Box<dyn Fn(&mut Segment)>;
        let flip = |text: &mut String| {
            let mut raw = unb64(text, "x").unwrap();
            raw[0] ^= 1;
            *text = b64(&raw);
        };
        let cases: [(&str, Change); 3] = [
            ("ct", Box::new(move |s: &mut Segment| flip(&mut s.ct))),
            ("sig", Box::new(move |s: &mut Segment| flip(&mut s.sig))),
            ("header", Box::new(|s: &mut Segment| s.created = "2030-01-01T00:00:00.000Z".to_owned())),
        ];
        for (what, change) in cases {
            let fx = Fixture::new();
            let written = fx.write(3);
            tamper(&fx, &written[1], change.as_ref());
            let walk = fx.walk();
            assert_eq!(walk.segments.len(), 1, "{what}: only segment 1 is good");
            assert_eq!(walk.hold, Some(Hold::Gap { expected: 2 }), "{what}");
            assert_eq!(walk.ignored.len(), 1, "{what}");
        }
    }

    #[test]
    fn a_name_hash_mismatch_is_ignored() {
        let fx = Fixture::new();
        let written = fx.write(2);
        let path = fx.dir.path().join(&written[1].name);
        let mut bytes = fs::read(&path).unwrap();
        let last = bytes.len() - 2;
        bytes[last] ^= 1;
        fs::write(path, bytes).unwrap();
        let walk = fx.walk();
        assert_eq!(walk.segments.len(), 1);
        assert_eq!(walk.hold, None, "nothing valid after it: the chain simply ends");
        assert!(walk.ignored[0].contains("hash does not match"));
    }

    #[test]
    fn conflict_copies_and_temporary_files_are_ignored() {
        let fx = Fixture::new();
        let written = fx.write(2);
        let stem = written[1].name.trim_end_matches(".seg").to_owned();
        for copy in [format!("{stem} (1).seg"), format!("{stem}-DESKTOP-PC.seg"), format!(".{}.tmp", written[1].name), format!("{stem}.seg.tmp")] {
            fs::write(fx.dir.path().join(copy), &written[1].bytes).unwrap();
        }
        let walk = fx.walk();
        assert_eq!(walk.segments.len(), 2);
        assert_eq!(walk.hold, None);
        assert_eq!(walk.ignored, Vec::<String>::new());
        assert_eq!(parse_segment_name("00000001-0123456789abcdef.seg"), Some((1, "0123456789abcdef")));
        assert_eq!(parse_segment_name("00000000-0123456789abcdef.seg"), None);
        assert_eq!(parse_segment_name("00000001-0123456789ABCDEF.seg"), None);
    }

    #[test]
    fn a_gap_holds_at_the_last_good_segment() {
        let fx = Fixture::new();
        let written = fx.write(4);
        fs::remove_file(fx.dir.path().join(&written[1].name)).unwrap();
        let walk = fx.walk();
        assert_eq!(walk.segments.len(), 1);
        assert_eq!(walk.hold, Some(Hold::Gap { expected: 2 }));
    }

    #[test]
    fn a_fork_holds_at_the_last_good_segment() {
        let fx = Fixture::new();
        let written = fx.write(2);
        // A second, validly signed segment 2 from the same device with other content.
        let other = Segment::seal(&fx.author(), 2, &written[0].hash, "2026-12-24T00:00:00.000Z", b"other").unwrap();
        publish(fx.dir.path(), &other).unwrap();
        let walk = fx.walk();
        assert_eq!(walk.segments.len(), 1);
        assert_eq!(walk.hold, Some(Hold::Fork { seq: 2 }));
        // A segment 2 that chains from another history is a fork as well.
        let fx = Fixture::new();
        let written = fx.write(1);
        let stray = Segment::seal(&fx.author(), 2, &"0".repeat(64), "2026-12-24T00:00:00.000Z", b"stray").unwrap();
        publish(fx.dir.path(), &stray).unwrap();
        let walk = fx.walk();
        assert_eq!(walk.segments.len(), 1);
        assert_eq!(walk.segments[0].hash, written[0].hash);
        assert_eq!(walk.hold, Some(Hold::Fork { seq: 2 }));
    }
}
