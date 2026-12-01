// Profile photos (contract A): a person's picture, as in Teams or Slack, shown wherever an app would show their
// initials. A person sets or removes their own (`POST /v1/profile/photo {session, jpeg}` or `{session, remove: true}`);
// an admin can take one away (`POST /v1/admin/profile/photo {session, principal, remove: true}`, the Admin Console's
// `meet/profile/photo`). Any device of the relay fetches a current photo by its digest (`GET
// /v1/people/photo?sha256=`, mutual TLS like the other GET routes, and the members' web port); the guest port never
// serves one. `hello`'s `people` entries and `you` carry `photo: "<sha256>"` only when the person has one, and every
// session (the audience of presence) hears `{type: "person", principal, photo: "<sha256>" | null}` when it changes.
//
// A photo is a square JPEG of 64 to 1024 pixels a side and at most 256 KiB, checked by its magic bytes and the size in
// its frame header. The bytes live in state_dir/photos/<sha256>.jpg (in memory without a state folder) and are checked
// against their digest whenever they are read. state.json `ext.photos` holds `{v: 1, people: {principal: sha256},
// unused: {sha256: since}}`: a photo nobody uses any more (and a stray file in the folder) is removed by the upkeep 7
// days after it stopped being used. An MR-1 standby gets the folder with the replica set (meet_cluster.rs SET_DIRS)
// and the map with state.json. A child module of meet_hub: it shares the one lock.

use super::*;
use std::path::Path;

const EXT: &str = "photos";
const DIR: &str = "photos";
/// The JSON body of `POST /v1/profile/photo`: a 256 KiB photo in base64 (about 342 KiB) and the session.
pub const BODY_MAX: usize = 400 * 1024;
pub const BYTES_MAX: usize = 256 * 1024;
pub const SIDE_MIN: u32 = 64;
pub const SIDE_MAX: u32 = 1024;
/// A photo nobody uses stays this long (seconds) before the upkeep removes it.
pub const UNUSED_KEEP: f64 = 7.0 * 86_400.0;
const CACHE: &str = "private, max-age=31536000, immutable";

pub const NOT_JPEG: &str = "a profile photo must be a JPEG image";
pub const TOO_BIG: &str = "a profile photo is at most 256 KiB";
pub const UNREADABLE: &str = "the profile photo is not a readable JPEG image";
pub const JPEG_BAD: &str = "jpeg must be a JPEG image in standard base64";
pub const SAY_WHAT: &str = "send jpeg (a JPEG image in base64) or remove: true";
pub const REMOVE_ONLY: &str = "an admin can only take a photo away: send remove: true";
pub const NOT_A_PERSON: &str = "only a person can have a profile photo";
pub const NO_PHOTO: &str = "no such photo";

/// In memory: where the photos live (state_dir/photos), or the photos themselves without a state folder.
pub struct Photos {
    dir: Option<PathBuf>,
    mem: HashMap<String, Vec<u8>>,
}

impl Photos {
    pub fn new(state_dir: Option<&Path>) -> Photos {
        Photos { dir: state_dir.map(|d| d.join(DIR)), mem: HashMap::new() }
    }
}

/// 64 lower-case hex digits.
fn hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// Contract A's check of a photo's bytes, its first refusal in words: size, type, readability, shape, then sides.
pub fn check(data: &[u8]) -> Result<(), String> {
    if data.len() > BYTES_MAX {
        return Err(TOO_BIG.into());
    }
    if !data.starts_with(&[0xff, 0xd8, 0xff]) {
        return Err(NOT_JPEG.into());
    }
    let (w, h) = crate::meet_brand::jpeg_size(data).ok_or_else(|| UNREADABLE.to_string())?;
    if w != h {
        return Err(format!("a profile photo must be square; this one is {w} by {h} pixels"));
    }
    if !(SIDE_MIN..=SIDE_MAX).contains(&w) {
        return Err(format!("a profile photo is {SIDE_MIN} to {SIDE_MAX} pixels a side; this one is {w} by {h}"));
    }
    Ok(())
}

impl State {
    fn photos_ext(&self) -> Option<&Obj> {
        as_obj(self.ext.get(EXT))
    }

    fn photos_ext_mut(&mut self) -> &mut Obj {
        let part = obj_mut(&mut self.ext, EXT);
        if !part.contains_key("v") {
            part.insert("v".into(), Value::from(1));
        }
        part
    }

    /// principal -> sha256 of everyone's current photo.
    fn photos_people(&self) -> Option<&Obj> {
        self.photos_ext().and_then(|p| as_obj(p.get("people")))
    }

    /// The sha256 of the person's current photo, if they have one.
    pub(super) fn photo_of(&self, principal: &str) -> Option<&str> {
        self.photos_people().and_then(|p| p.get(principal)).and_then(Value::as_str).filter(|s| hex64(s))
    }

    fn photo_in_use(&self, sha: &str) -> bool {
        self.photos_people().is_some_and(|p| p.values().any(|v| v.as_str() == Some(sha)))
    }

    fn photo_path(&self, sha: &str) -> Option<PathBuf> {
        self.photos.dir.as_ref().map(|d| d.join(format!("{sha}.jpg")))
    }

    /// Keeps a checked photo under its digest (a file already there with those bytes stays as it is).
    fn photo_keep(&mut self, sha: &str, data: &[u8]) -> R<()> {
        let Some(path) = self.photo_path(sha) else {
            self.photos.mem.insert(sha.to_string(), data.to_vec());
            return Ok(());
        };
        if crate::codec::sha256_hex(&crate::meet_tls::read_bytes(&path)) == sha {
            return Ok(());
        }
        crate::meet_tls::write_atomic(&path, data).map_err(|e| E::Internal(format!("cannot keep profile photo {sha}: {e}")))
    }

    /// The photo's bytes, only when they still match their digest.
    fn photo_bytes(&self, sha: &str) -> Option<Vec<u8>> {
        let data = match self.photo_path(sha) {
            Some(path) => crate::meet_tls::read_bytes(&path),
            None => self.photos.mem.get(sha).cloned().unwrap_or_default(),
        };
        if data.is_empty() {
            return None;
        }
        if crate::codec::sha256_hex(&data) != sha {
            log_warn(&format!("profile photo {sha} does not match its digest; not served"));
            return None;
        }
        Some(data)
    }

    fn photo_forget(&mut self, sha: &str) {
        self.photos.mem.remove(sha);
        if let Some(path) = self.photo_path(sha) {
            let _ = std::fs::remove_file(path);
        }
    }

    /// Sets (Some) or clears (None) the person's photo. The photo they leave, once nobody uses it, starts its 7 days
    /// in `unused`. Every session hears `person` when it changed. True when it changed.
    fn photo_set(&mut self, principal: &str, sha: Option<&str>, now: f64) -> bool {
        let before = self.photo_of(principal).map(str::to_string);
        if before.as_deref() == sha {
            return false;
        }
        {
            let people = obj_mut(self.photos_ext_mut(), "people");
            match sha {
                Some(s) => {
                    people.insert(principal.to_string(), Value::from(s));
                }
                None => {
                    people.shift_remove(principal);
                }
            }
        }
        if let Some(s) = sha {
            obj_mut(self.photos_ext_mut(), "unused").shift_remove(s);
        }
        if let Some(old) = before.filter(|old| !self.photo_in_use(old)) {
            obj_mut(self.photos_ext_mut(), "unused").insert(old, f(now));
        }
        self.dirty = true;
        let event = Arc::new(obj([("type", Value::from("person")), ("principal", Value::from(principal)), ("photo", sha.map_or(Value::Null, Value::from))]));
        for s in self.sessions.values_mut() {
            push(&mut s.seq, &mut s.events, &s.bell, &event);
        }
        true
    }

    /// The photos kept now: the files of the photos folder, or the ones in memory.
    fn photos_kept(&self) -> Vec<String> {
        match &self.photos.dir {
            Some(dir) => std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".jpg")).filter(|s| hex64(s)).map(str::to_string))
                .collect(),
            None => self.photos.mem.keys().cloned().collect(),
        }
    }

    /// The upkeep's sweep (the periodic prune and the one at load): a kept photo nobody uses joins `unused` (a stray
    /// file too), one used again leaves it, and one unused for UNUSED_KEEP is removed.
    pub(super) fn photos_prune(&mut self, now: f64) {
        let in_use: HashSet<String> = self.photos_people().map(|p| p.values().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
        let mut unused = self.photos_ext().and_then(|p| as_obj(p.get("unused"))).cloned().unwrap_or_default();
        let before = unused.clone();
        for sha in self.photos_kept() {
            if !in_use.contains(&sha) && !unused.contains_key(&sha) {
                unused.insert(sha, f(now));
            }
        }
        let mut unused: Obj = unused.into_iter().filter(|(sha, _)| !in_use.contains(sha)).collect();
        let due: Vec<String> = unused.iter().filter(|(_, at)| at.as_f64().is_none_or(|at| at + UNUSED_KEEP <= now)).map(|(sha, _)| sha.clone()).collect();
        for sha in &due {
            if hex64(sha) {
                self.photo_forget(sha);
            }
            unused.shift_remove(sha);
        }
        if unused != before {
            self.photos_ext_mut().insert("unused".into(), Value::Object(unused));
            self.dirty = true;
        }
        if !due.is_empty() {
            log_info(&format!("profile_photos removed={}", due.len()));
        }
    }
}

impl Hub {
    /// `POST /v1/profile/photo {session, jpeg}` or `{session, remove: true}`: the caller's own photo, a square JPEG of
    /// 64 to 1024 pixels a side and at most 256 KiB (base64), or none. Answers `{ok, photo}` (its sha256, or null).
    pub fn profile_photo(&self, session: &str, who: &Identity, jpeg: Body, remove: Body) -> R<Obj> {
        {
            let st = self.st.lock();
            st.session(session, who)?;
        }
        if who.guest || who.connector || who.is_service() || who.is_console() {
            return forbidden(NOT_A_PERSON);
        }
        let remove = m::flag(remove, "remove")?;
        let photo = if remove {
            None
        } else {
            let data = match jpeg {
                Some(Value::String(t)) => pj::b64_strict(t),
                None | Some(Value::Null) => return bad(SAY_WHAT),
                _ => None,
            };
            let Some(data) = data else { return bad(JPEG_BAD) };
            check(&data).or_else(bad)?;
            Some((crate::codec::sha256_hex(&data), data))
        };
        let mut st = self.st.lock();
        let r = (|| -> R<bool> {
            st.session(session, who)?;
            if let Some((sha, data)) = &photo {
                st.photo_keep(sha, data)?;
            }
            Ok(st.photo_set(&who.principal, photo.as_ref().map(|(sha, _)| sha.as_str()), pj::now()))
        })();
        drop(st);
        self.wake();
        let changed = r?;
        let sha = photo.as_ref().map(|(sha, _)| sha.clone());
        log_info(&format!(
            "profile_photo principal={} photo={} bytes={} changed={}",
            who.principal,
            sha.as_deref().unwrap_or("none"),
            photo.as_ref().map_or(0, |(_, d)| d.len()),
            if changed { "True" } else { "False" }
        ));
        Ok(obj([("ok", Value::Bool(true)), ("photo", sha.map_or(Value::Null, Value::from))]))
    }

    /// `POST /v1/admin/profile/photo {session, principal, remove: true}`: an admin takes a person's photo away (people
    /// set their own). Answers `{ok, principal, photo: null, removed}` (`removed`: they had one).
    pub fn admin_remove_photo(&self, session: &str, who: &Identity, principal: Body, remove: Body) -> R<Obj> {
        let mut st = self.st.lock();
        let r = (|| -> R<(String, bool)> {
            st.check_admin(session, who)?;
            let principal = m::principal(principal);
            if principal.is_empty() {
                return bad("name the person (principal)");
            }
            if !m::flag(remove, "remove")? {
                return bad(REMOVE_ONLY);
            }
            let removed = st.photo_set(&principal, None, pj::now());
            Ok((principal, removed))
        })();
        drop(st);
        self.wake();
        let (principal, removed) = r?;
        log_info(&format!("profile_photo principal={principal} by={} source=admin removed={}", who.principal, if removed { "True" } else { "False" }));
        Ok(obj([("ok", Value::Bool(true)), ("principal", Value::from(principal)), ("photo", Value::Null), ("removed", Value::Bool(removed))]))
    }

    /// Everyone's current photo, principal -> sha256 (the Admin Console's People page).
    pub fn admin_photos(&self, session: &str, who: &Identity) -> R<Obj> {
        let st = self.st.lock();
        st.check_admin(session, who)?;
        Ok(st.photos_people().cloned().unwrap_or_default())
    }

    /// `GET /v1/people/photo?sha256=`: a current photo's bytes and the answer's headers; 404 for a digest that is
    /// nobody's current photo (or whose bytes no longer match it).
    pub fn people_photo(&self, sha: &str) -> R<parity::EmojiFile> {
        let gone = || E::NotFound(NO_PHOTO.into());
        let data = {
            let st = self.st.lock();
            if !hex64(sha) || !st.photo_in_use(sha) {
                return Err(gone());
            }
            st.photo_bytes(sha).ok_or_else(gone)?
        };
        let headers = vec![
            ("Content-Type", "image/jpeg".to_string()),
            ("Content-Length", data.len().to_string()),
            ("Cache-Control", CACHE.to_string()),
            ("X-Content-Type-Options", "nosniff".to_string()),
            ("Content-Security-Policy", "default-src 'none'".to_string()),
        ];
        Ok((headers, data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A JPEG header of `w` by `h` (SOI, APP0, SOF0; the checks read no further), with `pad` bytes of `tag` after it
    /// so different photos have different digests.
    fn jpeg(w: u16, h: u16, tag: u8, pad: usize) -> Vec<u8> {
        let mut b = vec![0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10];
        b.extend_from_slice(b"JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00");
        b.extend_from_slice(&[0xff, 0xc0, 0x00, 0x11, 0x08]);
        b.extend_from_slice(&h.to_be_bytes());
        b.extend_from_slice(&w.to_be_bytes());
        b.extend_from_slice(&[3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        b.extend(std::iter::repeat_n(tag, pad));
        b.extend_from_slice(&[0xff, 0xd9]);
        b
    }

    fn b64(b: &[u8]) -> Value {
        Value::from(pj::b64(b))
    }

    fn person(p: &str, device: &str) -> Identity {
        Identity { principal: p.into(), name: p.to_uppercase(), device: device.into(), ..Default::default() }
    }

    fn sid(h: &Hub, w: &Identity) -> String {
        h.hello(w, "", &Obj::new()).unwrap()["session"].as_str().unwrap().to_string()
    }

    /// ann (admin) and ben, each with a session.
    fn hub(dir: Option<PathBuf>) -> (Hub, String, String) {
        let h = Hub::new(dir, &["ann@x".to_string()], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()));
        let ben = sid(&h, &person("ben@x", "bbbbbbbbbbbbbbbb"));
        let ann = sid(&h, &person("ann@x", "aaaaaaaaaaaaaaaa"));
        (h, ann, ben)
    }

    fn refusal<T>(r: R<T>) -> String {
        match r {
            Ok(_) => "ok".into(),
            Err(e) => e.message(),
        }
    }

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lucid-photos-{}", pj::token_hex(6)));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// What a new hello (from another device of `viewer`) says: `you` and the people by principal.
    fn hello_of(h: &Hub, viewer: &str) -> (Obj, HashMap<String, Obj>) {
        let reply = h.hello(&person(viewer, "cccccccccccccccc"), "", &Obj::new()).unwrap();
        let people = reply["people"].as_array().unwrap().iter().map(|p| (p["principal"].as_str().unwrap().to_string(), p.as_object().unwrap().clone())).collect();
        (reply["you"].as_object().unwrap().clone(), people)
    }

    fn person_events(h: &Hub, session: &str, w: &Identity) -> Vec<Value> {
        h.inbox(session, w, 0, 0.0).unwrap()["events"].as_array().unwrap().iter().filter(|e| e["type"] == json!("person")).map(|e| json!({"principal": e["principal"], "photo": e["photo"]})).collect()
    }

    #[test]
    fn uploads_are_checked_by_magic_bytes_size_and_frame_header() {
        let (h, _, ben_sid) = hub(None);
        let ben = person("ben@x", "bbbbbbbbbbbbbbbb");
        let up = |data: &[u8]| refusal(h.profile_photo(&ben_sid, &ben, Some(&b64(data)), None));
        // a PNG, text, nothing readable after the JPEG magic, too big
        let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x02\x00\x00\x00\x02\x00\x08\x06\x00\x00\x00".to_vec();
        assert_eq!(up(&png), NOT_JPEG);
        assert_eq!(up(b"<svg xmlns='http://www.w3.org/2000/svg'/>"), NOT_JPEG);
        assert_eq!(up(&[0xff, 0xd8, 0xff, 0xd9]), UNREADABLE);
        assert_eq!(up(&jpeg(512, 512, 7, BYTES_MAX)), TOO_BIG);
        // not square, too small, too large
        assert_eq!(up(&jpeg(512, 384, 7, 10)), "a profile photo must be square; this one is 512 by 384 pixels");
        assert_eq!(up(&jpeg(63, 63, 7, 10)), "a profile photo is 64 to 1024 pixels a side; this one is 63 by 63");
        assert_eq!(up(&jpeg(1025, 1025, 7, 10)), "a profile photo is 64 to 1024 pixels a side; this one is 1025 by 1025");
        // not base64, not text, nothing to do
        assert_eq!(refusal(h.profile_photo(&ben_sid, &ben, Some(&json!("not base64!")), None)), JPEG_BAD);
        assert_eq!(refusal(h.profile_photo(&ben_sid, &ben, Some(&json!(7)), None)), JPEG_BAD);
        assert_eq!(refusal(h.profile_photo(&ben_sid, &ben, None, None)), SAY_WHAT);
        assert_eq!(refusal(h.profile_photo(&ben_sid, &ben, None, Some(&json!("yes")))), "remove must be true or false");
        // another person's session
        let ann = person("ann@x", "aaaaaaaaaaaaaaaa");
        assert_eq!(refusal(h.profile_photo(&ben_sid, &ann, Some(&b64(&jpeg(512, 512, 1, 10))), None)), "that session belongs to someone else");
        // the edges are fine: 64 and 1024 pixels, exactly 256 KiB
        for (side, pad) in [(64, 10), (1024, 10)] {
            assert_eq!(up(&jpeg(side, side, 1, pad)), "ok", "{side}");
        }
        let edge = jpeg(512, 512, 2, 0);
        let exact = jpeg(512, 512, 2, BYTES_MAX - edge.len());
        assert_eq!(exact.len(), BYTES_MAX);
        assert_eq!(up(&exact), "ok");
        assert!(h.st.lock().photos_people().is_some_and(|p| p.len() == 1), "refusals keep nothing");
    }

    #[test]
    fn hello_carries_a_photo_only_when_set_and_everyone_hears_the_change() {
        let (h, ann_sid, ben_sid) = hub(None);
        let (ann, ben) = (person("ann@x", "aaaaaaaaaaaaaaaa"), person("ben@x", "bbbbbbbbbbbbbbbb"));
        let (you, people) = hello_of(&h, "ann@x");
        assert!(!you.contains_key("photo") && people.values().all(|p| !p.contains_key("photo")));
        let photo = jpeg(512, 512, 3, 100);
        let sha = crate::codec::sha256_hex(&photo);
        assert_eq!(Value::Object(h.profile_photo(&ben_sid, &ben, Some(&b64(&photo)), None).unwrap()), json!({"ok": true, "photo": sha}));
        let (you, people) = hello_of(&h, "ann@x");
        assert_eq!(people["ben@x"]["photo"], json!(sha));
        assert!(!you.contains_key("photo"));
        assert_eq!(hello_of(&h, "ben@x").0["photo"], json!(sha), "their own `you`");
        // every session hears it, the person's own included; setting the same photo again says nothing
        assert_eq!(person_events(&h, &ann_sid, &ann), [json!({"principal": "ben@x", "photo": sha})]);
        assert_eq!(person_events(&h, &ben_sid, &ben), [json!({"principal": "ben@x", "photo": sha})]);
        h.profile_photo(&ben_sid, &ben, Some(&b64(&photo)), None).unwrap();
        assert_eq!(person_events(&h, &ann_sid, &ann).len(), 1);
        // the bytes, as served
        let (headers, body) = h.people_photo(&sha).unwrap();
        assert_eq!(body, photo);
        let header = |k: &str| headers.iter().find(|(n, _)| *n == k).map(|(_, v)| v.clone()).unwrap();
        assert_eq!(header("Content-Type"), "image/jpeg");
        assert_eq!(header("Cache-Control"), "private, max-age=31536000, immutable");
        assert_eq!(header("X-Content-Type-Options"), "nosniff");
        assert_eq!(header("Content-Security-Policy"), "default-src 'none'");
        assert_eq!(header("Content-Length"), photo.len().to_string());
        // removed: gone from hello, null to everyone, 404
        assert_eq!(Value::Object(h.profile_photo(&ben_sid, &ben, None, Some(&json!(true))).unwrap()), json!({"ok": true, "photo": null}));
        assert!(!hello_of(&h, "ann@x").1["ben@x"].contains_key("photo"));
        assert_eq!(person_events(&h, &ann_sid, &ann)[1], json!({"principal": "ben@x", "photo": null}));
        assert_eq!(refusal(h.people_photo(&sha)), NO_PHOTO);
    }

    #[test]
    fn get_is_404_for_unknown_malformed_replaced_and_damaged_photos() {
        let dir = temp_dir();
        let (h, _, ben_sid) = hub(Some(dir.clone()));
        let ben = person("ben@x", "bbbbbbbbbbbbbbbb");
        assert_eq!(refusal(h.people_photo(&"0".repeat(64))), NO_PHOTO);
        assert_eq!(refusal(h.people_photo("../state.json")), NO_PHOTO);
        let (one, two) = (jpeg(256, 256, 1, 50), jpeg(256, 256, 2, 50));
        let (sha1, sha2) = (crate::codec::sha256_hex(&one), crate::codec::sha256_hex(&two));
        h.profile_photo(&ben_sid, &ben, Some(&b64(&one)), None).unwrap();
        assert!(dir.join("photos").join(format!("{sha1}.jpg")).is_file());
        assert_eq!(refusal(h.people_photo(&sha1.to_uppercase())), NO_PHOTO);
        h.profile_photo(&ben_sid, &ben, Some(&b64(&two)), None).unwrap();
        assert_eq!(refusal(h.people_photo(&sha1)), NO_PHOTO, "not anyone's current photo, though its file is still kept");
        assert!(dir.join("photos").join(format!("{sha1}.jpg")).is_file());
        assert_eq!(h.people_photo(&sha2).unwrap().1, two);
        // bytes that no longer match their digest are never served
        std::fs::write(dir.join("photos").join(format!("{sha2}.jpg")), b"damaged").unwrap();
        assert_eq!(refusal(h.people_photo(&sha2)), NO_PHOTO);
        // the same photo again writes it back
        h.profile_photo(&ben_sid, &ben, Some(&b64(&two)), None).unwrap();
        assert_eq!(h.people_photo(&sha2).unwrap().1, two);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_upkeep_removes_unused_photos_after_7_days_and_keeps_used_ones() {
        let dir = temp_dir();
        let (h, ann_sid, ben_sid) = hub(Some(dir.clone()));
        let (ann, ben) = (person("ann@x", "aaaaaaaaaaaaaaaa"), person("ben@x", "bbbbbbbbbbbbbbbb"));
        let photos = dir.join("photos");
        let (one, two) = (jpeg(128, 128, 1, 20), jpeg(128, 128, 2, 20));
        let (sha1, sha2) = (crate::codec::sha256_hex(&one), crate::codec::sha256_hex(&two));
        let file = |sha: &str| photos.join(format!("{sha}.jpg"));
        // ann and ben share photo one; ben moves to two: one is still ann's, so nothing is unused
        h.profile_photo(&ann_sid, &ann, Some(&b64(&one)), None).unwrap();
        h.profile_photo(&ben_sid, &ben, Some(&b64(&one)), None).unwrap();
        h.profile_photo(&ben_sid, &ben, Some(&b64(&two)), None).unwrap();
        let stray = "c".repeat(64);
        std::fs::write(file(&stray), b"left by a crash").unwrap();
        let now = pj::now();
        h.st.lock().photos_prune(now + 30.0 * 86_400.0);
        assert!(file(&sha1).is_file() && file(&sha2).is_file(), "photos in use stay, however old");
        assert!(file(&stray).is_file(), "a stray file starts its 7 days now");
        // ann removes hers: one is unused from now, removed only after 7 days
        h.profile_photo(&ann_sid, &ann, None, Some(&json!(true))).unwrap();
        let unused_at = |sha: &str| h.st.lock().photos_ext().and_then(|p| as_obj(p.get("unused"))).and_then(|u| u.get(sha)).and_then(Value::as_f64);
        let at = unused_at(&sha1).expect("one is unused");
        assert!(at >= now);
        h.st.lock().photos_prune(at + UNUSED_KEEP - 60.0);
        assert!(file(&sha1).is_file());
        h.st.lock().photos_prune(at + UNUSED_KEEP);
        assert!(!file(&sha1).exists() && unused_at(&sha1).is_none());
        assert!(file(&sha2).is_file(), "ben's photo stays");
        h.st.lock().photos_prune(now + 30.0 * 86_400.0 + UNUSED_KEEP);
        assert!(!file(&stray).exists());
        // a photo used again within its 7 days leaves `unused`
        h.profile_photo(&ben_sid, &ben, None, Some(&json!(true))).unwrap();
        assert!(unused_at(&sha2).is_some());
        h.profile_photo(&ann_sid, &ann, Some(&b64(&two)), None).unwrap();
        assert!(unused_at(&sha2).is_none());
        h.st.lock().photos_prune(pj::now() + 10.0 * UNUSED_KEEP);
        assert!(file(&sha2).is_file());
        // kept in state.json ext.photos, and back after a restart
        let saved: Value = serde_json::from_str(&h.st.lock().snapshot()).unwrap();
        assert_eq!(saved["ext"]["photos"]["people"], json!({"ann@x": sha2}));
        std::fs::write(dir.join(STATE_FILE), h.st.lock().snapshot()).unwrap();
        drop(h);
        let h = Hub::new(Some(dir.clone()), &["ann@x".to_string()], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()));
        assert_eq!(h.people_photo(&sha2).unwrap().1, two);
        assert_eq!(hello_of(&h, "ben@x").1["ann@x"]["photo"], json!(sha2));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_admin_takes_a_photo_away_and_everyone_hears_it() {
        let (h, ann_sid, ben_sid) = hub(None);
        let (ann, ben) = (person("ann@x", "aaaaaaaaaaaaaaaa"), person("ben@x", "bbbbbbbbbbbbbbbb"));
        let photo = jpeg(300, 300, 9, 10);
        let sha = crate::codec::sha256_hex(&photo);
        h.profile_photo(&ben_sid, &ben, Some(&b64(&photo)), None).unwrap();
        assert_eq!(h.admin_photos(&ann_sid, &ann).unwrap(), obj([("ben@x", Value::from(sha.clone()))]));
        // only an admin, only remove: true, a named person
        assert_eq!(refusal(h.admin_remove_photo(&ben_sid, &ben, Some(&json!("ben@x")), Some(&json!(true)))), "only the person who issues certificates can do that");
        assert_eq!(refusal(h.admin_photos(&ben_sid, &ben)), "only the person who issues certificates can do that");
        assert_eq!(refusal(h.admin_remove_photo(&ann_sid, &ann, Some(&json!("ben@x")), None)), REMOVE_ONLY);
        assert_eq!(refusal(h.admin_remove_photo(&ann_sid, &ann, None, Some(&json!(true)))), "name the person (principal)");
        let out = h.admin_remove_photo(&ann_sid, &ann, Some(&json!(" Ben@X ")), Some(&json!(true))).unwrap();
        assert_eq!(Value::Object(out), json!({"ok": true, "principal": "ben@x", "photo": null, "removed": true}));
        assert_eq!(refusal(h.people_photo(&sha)), NO_PHOTO);
        assert!(!hello_of(&h, "ann@x").1["ben@x"].contains_key("photo"));
        assert_eq!(person_events(&h, &ben_sid, &ben), [json!({"principal": "ben@x", "photo": sha}), json!({"principal": "ben@x", "photo": null})]);
        // again: nothing to remove, nothing said
        assert_eq!(h.admin_remove_photo(&ann_sid, &ann, Some(&json!("ben@x")), Some(&json!(true))).unwrap()["removed"], json!(false));
        assert_eq!(person_events(&h, &ann_sid, &ann).len(), 2);
    }
}
