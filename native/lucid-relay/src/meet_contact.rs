// Contact cards (the card a person's app shows when you click someone, as in Teams). Each person may have a profile
// (`title`, `department`) from their organization's identity provider, through the SSO service (`POST
// /v1/sso/c/profiles`), or from an admin (`POST /v1/admin/profile`, the Admin Console's `meet/profile`). Each
// organization has a `contact_card` switch (`POST /v1/admin/organizations/settings`, the console's
// `meet/organizations/settings`), off by default. With it on, `hello`'s `people` entries of the viewer's own
// organization, and the viewer's own `you`, carry `card: {email, org, title?, department?, phone?}` (`phone`: the
// person's Lucid phone line, PH-1 `phone.lines`). Anyone else gets no `card`: email and organization are already their
// `principal` and `org`. Cards are read at hello: a change reaches people at their next hello.
//
// Kept in state.json `ext.contact` (`{v: 1, profiles: {principal: {title?, department?, source: "idp" | "admin",
// at}}, orgs: {org id: {contact_card: true}}}`), so an MR-1 standby gets it with the whole file and the reference
// relay ignores it. A child module of meet_hub: it shares the one lock.

use super::*;

const EXT: &str = "contact";
/// Characters (Unicode scalar values) of a title or department, after trimming.
pub const FIELD_MAX: usize = 128;
/// People in one `POST /v1/sso/c/profiles`.
pub const PROFILES_MAX: usize = 500;
/// Its body: 500 people with both fields at 128 characters, each `\u` escaped (12 bytes for one beyond the BMP).
pub const BODY_MAX: usize = 2 * 1024 * 1024;
const FIELDS: [&str; 2] = ["title", "department"];
pub const SOURCE_IDP: &str = "idp";
pub const SOURCE_ADMIN: &str = "admin";
pub const FIELD_BAD: &str = "title and department must be text of at most 128 characters, without control characters";
pub const PEOPLE_BAD: &str = "people must be a list of at most 500 {principal, title, department}";
pub const NOT_SERVED: &str = "that organization is not one this SSO service serves";
pub const NO_ORG: &str = "there is no such organization";
pub const CARD_BAD: &str = "contact_card must be true or false";

/// A title or department as sent: Ok(None) when absent or null (left as it is), Ok(Some("")) to clear it, else the
/// trimmed text; Err when it is not text, longer than FIELD_MAX or holds a control character.
fn field(v: Option<&Value>) -> Result<Option<String>, ()> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let t = s.trim();
            if pj::char_len(t) > FIELD_MAX || t.chars().any(char::is_control) {
                Err(())
            } else {
                Ok(Some(t.to_string()))
            }
        }
        Some(_) => Err(()),
    }
}

/// The `id` of an organization value ({id, label} or null), "" for none.
fn org_id(org: &Value) -> &str {
    org.get("id").and_then(Value::as_str).unwrap_or_default()
}

impl State {
    fn contact(&self) -> Option<&Obj> {
        as_obj(self.ext.get(EXT))
    }

    fn contact_mut(&mut self) -> &mut Obj {
        // SC-1a: cards are in hello's shared people lists, and no event carries them
        self.people_changed();
        let part = obj_mut(&mut self.ext, EXT);
        if !part.contains_key("v") {
            part.insert("v".into(), Value::from(1));
        }
        part
    }

    /// The person's profile {title?, department?, source, at}, if any.
    pub(super) fn contact_profile(&self, principal: &str) -> Option<&Obj> {
        self.contact().and_then(|c| as_obj(c.get("profiles"))).and_then(|p| as_obj(p.get(principal)))
    }

    /// Whether the organization `org` turned contact cards on.
    pub(super) fn contact_card_on(&self, org: &str) -> bool {
        !org.is_empty() && self.contact().and_then(|c| as_obj(c.get("orgs"))).and_then(|o| as_obj(o.get(org))).is_some_and(|o| o.get("contact_card") == Some(&Value::Bool(true)))
    }

    /// The card `viewer` sees of `person` ({email, org (its label), title?, department?, phone?}): only when both are
    /// in the same organization and it turned contact cards on. `viewer == person` is the viewer's own card.
    pub(super) fn contact_card(&self, viewer: &str, person: &str) -> Option<Value> {
        // FE-1p 2.3: the effective org (typed labels keep today's cards until resolved; a mapped id reads as its
        // signed id, whose setting the map moved)
        let org = self.effective_org(person);
        let id = org_id(&org);
        if id.is_empty() || !self.contact_card_on(id) || self.effective_org_id(viewer) != id {
            return None;
        }
        let mut card = obj([("email", Value::from(person)), ("org", org.get("label").cloned().unwrap_or(Value::Null))]);
        if let Some(p) = self.contact_profile(person) {
            for k in FIELDS {
                if let Some(Value::String(t)) = p.get(k) {
                    card.insert(k.into(), Value::from(t.clone()));
                }
            }
        }
        if let Some(line) = self.phone_line_of(person) {
            card.insert("phone".into(), Value::from(line));
        }
        Some(Value::Object(card))
    }

    /// Sets `principal`'s fields from `source` (None: left as it is; "": cleared); a profile left with neither field
    /// goes. The identity provider wins: its values replace an admin's, and an admin's later change stands until the
    /// provider sends that person again. True when the stored profile changed.
    fn contact_put(&mut self, principal: &str, title: Option<String>, department: Option<String>, source: &str, now: f64) -> bool {
        let before = self.contact_profile(principal).cloned();
        let mut next = Obj::new();
        for (k, sent) in [("title", title), ("department", department)] {
            match sent {
                None => {
                    if let Some(v) = before.as_ref().and_then(|b| b.get(k)) {
                        next.insert(k.into(), v.clone());
                    }
                }
                Some(t) if t.is_empty() => {}
                Some(t) => {
                    next.insert(k.into(), Value::from(t));
                }
            }
        }
        if next.is_empty() {
            if before.is_none() {
                return false;
            }
            obj_mut(self.contact_mut(), "profiles").shift_remove(principal);
        } else {
            let same = before.as_ref().is_some_and(|b| FIELDS.iter().all(|k| b.get(*k) == next.get(*k)) && pj::text_of(b, "source") == source);
            if same {
                return false;
            }
            next.insert("source".into(), Value::from(source));
            next.insert("at".into(), f(now));
            obj_mut(self.contact_mut(), "profiles").insert(principal.to_string(), Value::Object(next));
        }
        self.dirty = true;
        true
    }

    /// Takes a person out of the profiles (an admin's `remove: true`). True when there was one.
    fn contact_remove(&mut self, principal: &str) -> bool {
        if self.contact_profile(principal).is_none() {
            return false;
        }
        obj_mut(self.contact_mut(), "profiles").shift_remove(principal);
        self.dirty = true;
        true
    }

    /// FE-1p 3.3: the org ids that have a contact card setting, in stored order.
    pub(super) fn contact_ids(&self) -> Vec<String> {
        self.contact().and_then(|c| as_obj(c.get("orgs"))).map(|o| o.keys().cloned().collect()).unwrap_or_default()
    }

    /// FE-1p 3.3: the contact card setting kept for an org id, if any.
    pub(super) fn contact_setting(&self, org: &str) -> Option<Value> {
        self.contact().and_then(|c| as_obj(c.get("orgs"))).and_then(|o| o.get(org)).cloned()
    }

    /// FE-1p 3.3 step 3: the setting keyed `typed` moves to `signed` (the caller checked that a setting already there
    /// is the same); `None` (a drop) deletes it. True when there was one.
    pub(super) fn contact_map(&mut self, typed: &str, signed: Option<&str>) -> bool {
        let Some(setting) = self.contact_setting(typed) else { return false };
        let orgs = obj_mut(self.contact_mut(), "orgs");
        orgs.shift_remove(typed);
        if let Some(to) = signed {
            if !orgs.contains_key(to) {
                orgs.insert(to.to_string(), setting);
            }
        }
        self.dirty = true;
        true
    }

    /// Turns the organization's contact cards on or off. True when it changed.
    fn contact_set_card(&mut self, org: &str, on: bool) -> bool {
        if self.contact_card_on(org) == on {
            return false;
        }
        let orgs = obj_mut(self.contact_mut(), "orgs");
        if on {
            orgs.insert(org.to_string(), Value::Object(obj([("contact_card", Value::Bool(true))])));
        } else {
            orgs.shift_remove(org);
        }
        self.dirty = true;
        true
    }
}

impl Hub {
    /// `GET /v1/admin/profiles`: `{profiles: {principal: {title?, department?, source, at}}}`.
    pub fn admin_profiles(&self, session: &str, who: &Identity) -> R<Obj> {
        let st = self.st.lock();
        st.check_admin(session, who)?;
        let profiles = st.contact().and_then(|c| as_obj(c.get("profiles"))).cloned().unwrap_or_default();
        Ok(obj([("profiles", Value::Object(profiles))]))
    }

    /// `POST /v1/admin/profile {session, principal, title?, department?, remove?}`: an admin sets a person's title or
    /// department (source `admin`; "" clears a field, an absent one is left as it is) or takes the profile out
    /// (`remove: true`). Answers `{ok, principal, profile}` (null when there is none). The identity provider wins: its
    /// next value for the person replaces the admin's.
    pub fn admin_set_profile(&self, session: &str, who: &Identity, principal: Body, title: Body, department: Body, remove: Body) -> R<Obj> {
        let mut st = self.st.lock();
        let r = (|| -> R<(Obj, String, bool)> {
            st.check_admin(session, who)?;
            let principal = m::principal(principal);
            if principal.is_empty() {
                return bad("name the person (principal)");
            }
            let remove = m::flag(remove, "remove")?;
            let changed = if remove {
                st.contact_remove(&principal)
            } else {
                let title = field(title).or_else(|_| bad(FIELD_BAD))?;
                let department = field(department).or_else(|_| bad(FIELD_BAD))?;
                st.contact_put(&principal, title, department, SOURCE_ADMIN, pj::now())
            };
            let profile = st.contact_profile(&principal).cloned().map(Value::Object).unwrap_or(Value::Null);
            Ok((obj([("ok", Value::Bool(true)), ("principal", Value::from(principal.clone())), ("profile", profile)]), principal, changed))
        })();
        drop(st);
        let (out, principal, changed) = r?;
        log_info(&format!("profile principal={principal} by={} source=admin changed={}", who.principal, if changed { "True" } else { "False" }));
        Ok(out)
    }

    /// `POST /v1/admin/organizations/settings {session, org, contact_card}`: an admin turns an organization's contact
    /// cards on or off (an organization someone belongs to). Answers the organizations list as `GET
    /// /v1/admin/organizations` does, with `ok`.
    pub fn admin_org_settings(&self, session: &str, who: &Identity, org: Body, contact_card: Body) -> R<Obj> {
        let mut st = self.st.lock();
        let r = (|| -> R<(Obj, String, bool)> {
            st.check_admin(session, who)?;
            let org = pj::str_or(org).trim().to_string();
            let on = match contact_card {
                Some(Value::Bool(b)) => *b,
                _ => return bad(CARD_BAD),
            };
            let list = Self::org_list(&st);
            let known = list.get("organizations").and_then(Value::as_array).is_some_and(|a| a.iter().any(|o| org_id(o) == org));
            if org.is_empty() || !known {
                return Err(E::NotFound(NO_ORG.into()));
            }
            st.contact_set_card(&org, on);
            Ok((with(&Self::org_list(&st), obj([("ok", Value::Bool(true))])), org, on))
        })();
        drop(st);
        let (out, org, on) = r?;
        log_info(&format!("organization_settings org={} by={} contact_card={}", kv(&org), who.principal, if on { "True" } else { "False" }));
        Ok(out)
    }

    /// `POST /v1/sso/c/profiles {org, people: [{principal, title?, department?}]}` (at most 500): the SSO service sends
    /// what the organization's identity provider says of people's titles and departments (source `idp`; "" clears a
    /// field, an absent one is left as it is). Only for an organization its certificate names (403 otherwise); a person
    /// whose organization on this relay is not `org`, or whose title or department breaks the rules, is skipped.
    /// Answers `{ok, set, skipped: [principal]}` (`set`: the people taken, changed or not).
    pub fn sso_profiles(&self, who: &Identity, org: Body, people: Body) -> R<Obj> {
        if who.kind != "sso" {
            return forbidden(pc::SSO_ONLY);
        }
        let org = pj::str_or(org);
        if org.is_empty() || !who.orgs.contains(&org) {
            return forbidden(NOT_SERVED);
        }
        let list = match people {
            Some(Value::Array(list)) if list.len() <= PROFILES_MAX && list.iter().all(Value::is_object) => list,
            _ => return bad(PEOPLE_BAD),
        };
        let now = pj::now();
        let mut set = 0usize;
        let mut skipped: Vec<Value> = Vec::new();
        {
            let mut st = self.st.lock();
            for p in list.iter().filter_map(Value::as_object) {
                let principal = m::principal(p.get("principal"));
                let ours = !principal.is_empty() && st.effective_org_id(&principal) == org;
                match (field(p.get("title")), field(p.get("department"))) {
                    (Ok(title), Ok(department)) if ours => {
                        st.contact_put(&principal, title, department, SOURCE_IDP, now);
                        set += 1;
                    }
                    _ => skipped.push(Value::from(principal)),
                }
            }
        }
        log_info(&format!("sso_profiles org={} set={set} skipped={}", kv(&org), skipped.len()));
        Ok(obj([("ok", Value::Bool(true)), ("set", Value::from(set)), ("skipped", Value::Array(skipped))]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const LINE: &str = "+19415550100";

    fn person(p: &str) -> Identity {
        Identity { principal: p.into(), name: p.to_uppercase(), device: "aaaaaaaaaaaaaaaa".into(), cert_pem: format!("-----BEGIN CERTIFICATE-----\n{p}\n-----END CERTIFICATE-----\n"), ..Default::default() }
    }

    fn sso(orgs: &[&str]) -> Identity {
        Identity { kind: "sso".into(), orgs: orgs.iter().map(|o| o.to_string()).collect(), ..person("sso@x") }
    }

    /// ann (admin) and ben in acme, cy in beta, dee in none; everyone has said hello once.
    fn hub() -> (Hub, String) {
        let h = Hub::new(None, &["ann@x".to_string()], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()));
        {
            let mut st = h.st.lock();
            for (p, id, label) in [("ann@x", "acme", "Acme"), ("ben@x", "acme", "Acme"), ("cy@x", "beta", "Beta")] {
                st.organizations.insert(p.into(), json!({"id": id, "label": label}));
            }
        }
        for p in ["ben@x", "cy@x", "dee@x"] {
            h.hello(&person(p), "", &Obj::new()).unwrap();
        }
        let sid = h.hello(&person("ann@x"), "", &Obj::new()).unwrap()["session"].as_str().unwrap().to_string();
        (h, sid)
    }

    /// A hello from the viewer's second device (the admin's session on the first one stays): `you` and `people`.
    fn people(h: &Hub, viewer: &str) -> (Obj, IndexMap<String, Obj>) {
        let reply = h.hello(&Identity { device: "bbbbbbbbbbbbbbbb".into(), ..person(viewer) }, "", &Obj::new()).unwrap();
        let list = reply["people"].as_array().unwrap().iter().map(|p| (p["principal"].as_str().unwrap().to_string(), p.as_object().unwrap().clone())).collect();
        (reply["you"].as_object().unwrap().clone(), list)
    }

    fn refusal<T>(r: R<T>) -> String {
        match r {
            Ok(_) => "ok".into(),
            Err(e) => e.message(),
        }
    }

    #[test]
    fn a_card_only_inside_the_viewers_own_organization_with_the_switch_on() {
        let (h, sid) = hub();
        let ann = person("ann@x");
        // off by default: nobody has a card, and the organizations list says so
        let (you, list) = people(&h, "ann@x");
        assert!(!you.contains_key("card") && list.values().all(|p| !p.contains_key("card")));
        assert_eq!(h.admin_organizations(&sid, &ann).unwrap()["organizations"], json!([{"id": "acme", "label": "Acme", "contact_card": false}, {"id": "beta", "label": "Beta", "contact_card": false}]));
        h.admin_set_profile(&sid, &ann, Some(&json!("ben@x")), Some(&json!("  Engineer ")), Some(&json!("R&D")), None).unwrap();
        h.admin_set_profile(&sid, &ann, Some(&json!("cy@x")), Some(&json!("Spy")), None, None).unwrap();
        let out = h.admin_org_settings(&sid, &ann, Some(&json!("acme")), Some(&json!(true))).unwrap();
        assert_eq!(out["organizations"][0], json!({"id": "acme", "label": "Acme", "contact_card": true}));
        assert_eq!(out["organizations"][1]["contact_card"], json!(false));
        // same org and on: a card; another org, no org: none
        let (you, list) = people(&h, "ann@x");
        assert_eq!(list["ben@x"]["card"], json!({"email": "ben@x", "org": "Acme", "title": "Engineer", "department": "R&D"}));
        assert!(!list["cy@x"].contains_key("card") && !list["dee@x"].contains_key("card"));
        assert_eq!(you["card"], json!({"email": "ann@x", "org": "Acme"}));
        // a viewer in another organization never sees acme's cards, even with beta's on too
        h.admin_org_settings(&sid, &ann, Some(&json!("beta")), Some(&json!(true))).unwrap();
        let (you, list) = people(&h, "cy@x");
        assert!(!list["ben@x"].contains_key("card") && !list["ann@x"].contains_key("card"));
        assert_eq!(you["card"], json!({"email": "cy@x", "org": "Beta", "title": "Spy"}));
        // a viewer with no organization sees no cards
        let (you, list) = people(&h, "dee@x");
        assert!(!you.contains_key("card") && list.values().all(|p| !p.contains_key("card")));
        // off again: gone
        h.admin_org_settings(&sid, &ann, Some(&json!("acme")), Some(&json!(false))).unwrap();
        assert!(!people(&h, "ann@x").1["ben@x"].contains_key("card"));
        assert!(!h.st.lock().contact_card_on("acme"));
        // refusals: a non-admin, an unknown org, a non-boolean switch
        let ben_sid = h.hello(&person("ben@x"), "", &Obj::new()).unwrap()["session"].as_str().unwrap().to_string();
        assert_eq!(refusal(h.admin_org_settings(&ben_sid, &person("ben@x"), Some(&json!("acme")), Some(&json!(true)))), "only the person who issues certificates can do that");
        assert_eq!(refusal(h.admin_org_settings(&sid, &ann, Some(&json!("zeta")), Some(&json!(true)))), NO_ORG);
        assert_eq!(refusal(h.admin_org_settings(&sid, &ann, Some(&json!("acme")), Some(&json!("on")))), CARD_BAD);
        assert_eq!(refusal(h.admin_set_profile(&ben_sid, &person("ben@x"), Some(&json!("ben@x")), Some(&json!("Boss")), None, None)), "only the person who issues certificates can do that");
    }

    #[test]
    fn the_phone_is_on_the_card_only_when_a_line_is_assigned() {
        let (h, sid) = hub();
        let ann = person("ann@x");
        h.admin_org_settings(&sid, &ann, Some(&json!("acme")), Some(&json!(true))).unwrap();
        assert!(!people(&h, "ann@x").1["ben@x"]["card"].as_object().unwrap().contains_key("phone"));
        h.st.lock().phone_test_line(LINE, "ben@x");
        assert_eq!(people(&h, "ann@x").1["ben@x"]["card"], json!({"email": "ben@x", "org": "Acme", "phone": LINE}));
        assert!(!people(&h, "ann@x").0["card"].as_object().unwrap().contains_key("phone"));
    }

    #[test]
    fn admin_profiles_are_checked_cleared_and_removed() {
        let (h, sid) = hub();
        let ann = person("ann@x");
        let set = |t: Value, d: Option<Value>| h.admin_set_profile(&sid, &ann, Some(&json!("Ben@X ")), Some(&t), d.as_ref(), None);
        let out = set(json!("Engineer"), Some(json!("R&D"))).unwrap();
        assert_eq!((out["principal"].clone(), out["profile"]["title"].clone(), out["profile"]["source"].clone()), (json!("ben@x"), json!("Engineer"), json!("admin")));
        // absent leaves a field, "" clears it
        assert_eq!(h.admin_set_profile(&sid, &ann, Some(&json!("ben@x")), None, Some(&json!("Sales")), None).unwrap()["profile"]["title"], json!("Engineer"));
        assert!(!set(json!(""), None).unwrap()["profile"].as_object().unwrap().contains_key("title"));
        for bad in [json!("x".repeat(FIELD_MAX + 1)), json!("a\nb"), json!("tab\there"), json!(7)] {
            assert_eq!(refusal(set(bad.clone(), None)), FIELD_BAD, "{bad}");
        }
        assert!(set(json!("é".repeat(FIELD_MAX)), None).is_ok(), "128 characters, not bytes");
        assert_eq!(refusal(h.admin_set_profile(&sid, &ann, None, Some(&json!("X")), None, None)), "name the person (principal)");
        let out = h.admin_set_profile(&sid, &ann, Some(&json!("ben@x")), None, None, Some(&json!(true))).unwrap();
        assert_eq!(out["profile"], Value::Null);
        assert_eq!(h.admin_profiles(&sid, &ann).unwrap()["profiles"], json!({}));
        // clearing both fields takes the profile out too
        set(json!("Engineer"), None).unwrap();
        assert_eq!(set(json!(""), Some(json!(""))).unwrap()["profile"], Value::Null);
    }

    #[test]
    fn the_identity_provider_sets_only_its_own_organizations_people_and_wins() {
        let (h, sid) = hub();
        let ann = person("ann@x");
        h.admin_set_profile(&sid, &ann, Some(&json!("ben@x")), Some(&json!("Admin title")), Some(&json!("Ops")), None).unwrap();
        let people = json!([{"principal": "BEN@x", "title": "Engineer"}, {"principal": "cy@x", "title": "Spy"}, {"principal": "dee@x", "title": "X"}, {"principal": "ann@x", "title": "x".repeat(FIELD_MAX + 1)}, {"principal": "", "title": "Y"}]);
        let out = h.sso_profiles(&sso(&["acme"]), Some(&json!("acme")), Some(&people)).unwrap();
        assert_eq!(Value::Object(out), json!({"ok": true, "set": 1, "skipped": ["cy@x", "dee@x", "ann@x", ""]}));
        let profiles = h.admin_profiles(&sid, &ann).unwrap()["profiles"].clone();
        // the provider's title replaced the admin's; the department it did not send stays
        assert_eq!((profiles["ben@x"]["title"].clone(), profiles["ben@x"]["department"].clone(), profiles["ben@x"]["source"].clone()), (json!("Engineer"), json!("Ops"), json!("idp")));
        assert!(profiles.get("cy@x").is_none() && profiles.get("dee@x").is_none() && profiles.get("ann@x").is_none());
        // "" clears
        h.sso_profiles(&sso(&["acme"]), Some(&json!("acme")), Some(&json!([{"principal": "ben@x", "department": ""}]))).unwrap();
        assert!(h.admin_profiles(&sid, &ann).unwrap()["profiles"]["ben@x"].get("department").is_none());
        // a certificate without the org, a person's certificate, a bad list
        assert_eq!(refusal(h.sso_profiles(&sso(&["beta"]), Some(&json!("acme")), Some(&json!([{"principal": "ben@x", "title": "Z"}])))), NOT_SERVED);
        assert_eq!(refusal(h.sso_profiles(&person("ben@x"), Some(&json!("acme")), Some(&json!([])))), pc::SSO_ONLY);
        let many = Value::Array((0..=PROFILES_MAX).map(|i| json!({"principal": format!("p{i}@x")})).collect());
        assert_eq!(refusal(h.sso_profiles(&sso(&["acme"]), Some(&json!("acme")), Some(&many))), PEOPLE_BAD);
        assert_eq!(refusal(h.sso_profiles(&sso(&["acme"]), Some(&json!("acme")), Some(&json!(["ben@x"])))), PEOPLE_BAD);
        assert_eq!(refusal(h.sso_profiles(&sso(&["acme"]), Some(&json!("acme")), None)), PEOPLE_BAD);
        assert_eq!(h.admin_profiles(&sid, &ann).unwrap()["profiles"]["ben@x"]["title"], json!("Engineer"));
    }

    #[test]
    fn kept_in_state_ext_contact_across_a_restart() {
        let dir = std::env::temp_dir().join(format!("lucid-contact-{}", pj::token_hex(6)));
        std::fs::create_dir_all(&dir).unwrap();
        let ann = person("ann@x");
        let open = || {
            let h = Hub::new(Some(dir.clone()), &["ann@x".to_string()], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()));
            h.st.lock().organizations.insert("ann@x".into(), json!({"id": "acme", "label": "Acme"}));
            h
        };
        let h = open();
        let sid = h.hello(&ann, "", &Obj::new()).unwrap()["session"].as_str().unwrap().to_string();
        h.admin_org_settings(&sid, &ann, Some(&json!("acme")), Some(&json!(true))).unwrap();
        h.admin_set_profile(&sid, &ann, Some(&json!("ann@x")), Some(&json!("Founder")), None, None).unwrap();
        let saved: Value = serde_json::from_str(&h.st.lock().snapshot()).unwrap();
        assert_eq!(saved["ext"]["contact"]["orgs"], json!({"acme": {"contact_card": true}}));
        assert_eq!(saved["ext"]["contact"]["profiles"]["ann@x"]["title"], json!("Founder"));
        std::fs::write(dir.join(STATE_FILE), h.st.lock().snapshot()).unwrap();
        let h = open();
        assert_eq!(people(&h, "ann@x").0["card"], json!({"email": "ann@x", "org": "Acme", "title": "Founder"}));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fe1p_a_map_moves_the_contact_card_setting_and_a_drop_deletes_it() {
        let (h, sid) = hub();
        let ann = person("ann@x");
        h.admin_org_settings(&sid, &ann, Some(&json!("acme")), Some(&json!(true))).unwrap();
        let mut st = h.st.lock();
        // nothing keyed by the typed id: nothing moves
        assert!(!st.contact_map("beta", Some("beta-inc")));
        assert_eq!(st.contact_ids(), vec!["acme".to_string()]);
        assert!(st.contact_map("acme", Some("acme-inc")));
        assert_eq!(st.contact_ids(), vec!["acme-inc".to_string()]);
        assert!(st.contact_card_on("acme-inc") && !st.contact_card_on("acme"));
        assert_eq!(st.contact_setting("acme-inc"), Some(json!({"contact_card": true})));
        // a drop deletes it
        assert!(st.contact_map("acme-inc", None));
        assert!(st.contact_ids().is_empty() && st.contact_setting("acme-inc").is_none());
    }

    #[test]
    fn fe1p_cards_follow_the_effective_org() {
        let (h, sid) = hub();
        let ann = person("ann@x");
        h.admin_org_settings(&sid, &ann, Some(&json!("acme")), Some(&json!(true))).unwrap();
        // typed labels keep today's cards during migration (FE-1p 2.3 rule 3)
        assert_eq!(people(&h, "ann@x").1["ben@x"]["card"], json!({"email": "ben@x", "org": "Acme"}));
        assert_eq!(people(&h, "ann@x").1["ben@x"]["org"], json!({"id": "acme", "label": "Acme", "signed": false}));
    }
}
