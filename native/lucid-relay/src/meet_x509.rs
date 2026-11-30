// Phase C (ADR-0540): the X.509 the Meet relay reads with Python's `cryptography` (meet_relay.py) and `ssl`
// (getpeercert): certificates, certificate requests and CRLs in DER, their names, subject alternative names, key
// identifiers, validity and serials, and their signatures (AWS-LC). Only what the relay's checks depend on.

use crate::der::tlv;
use crate::meet_json::days_from_civil;

const OID_CN: &[u8] = &[0x55, 0x04, 0x03];
const OID_OU: &[u8] = &[0x55, 0x04, 0x0b];
const OID_EMAIL: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x01];
const OID_EXT_REQ: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x0e];
const OID_SAN: &[u8] = &[0x55, 0x1d, 0x11];
const OID_SKI: &[u8] = &[0x55, 0x1d, 0x0e];
const OID_AKI: &[u8] = &[0x55, 0x1d, 0x23];
const OID_BC: &[u8] = &[0x55, 0x1d, 0x13];
const OID_KU: &[u8] = &[0x55, 0x1d, 0x0f];
const OID_EC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
const OID_P256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
const OID_P384: &[u8] = &[0x2b, 0x81, 0x04, 0x00, 0x22];
const OID_RSA_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];
const OID_ED25519: &[u8] = &[0x2b, 0x65, 0x70];
const OID_ECDSA_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02];
const OID_ECDSA_SHA384: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x03];
const OID_RSA_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b];
const OID_RSA_SHA384: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0c];
const OID_RSA_SHA512: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0d];

const OID_CERT_POLICIES: &[u8] = &[0x55, 0x1d, 0x20];

// DOD-1 section 7: the Lucid Meet certificate policy arc (a UUID OID, X.667) and its policies, dotted.
pub const LUCID_MEET_ARC: &str = "2.25.88988884075912005141779171553634365228";
pub const LUCID_MEET_CP: &str = "2.25.88988884075912005141779171553634365228.1";
pub const LUCID_MEET_CP_GOV: &str = "2.25.88988884075912005141779171553634365228.2";
pub const STD_DEVICE: &str = "2.25.88988884075912005141779171553634365228.1.1";
pub const STD_SERVICE: &str = "2.25.88988884075912005141779171553634365228.1.2";
pub const STD_SEED: &str = "2.25.88988884075912005141779171553634365228.1.3";
pub const GOV_DEVICE: &str = "2.25.88988884075912005141779171553634365228.2.1";
pub const GOV_SERVICE: &str = "2.25.88988884075912005141779171553634365228.2.2";

/// An OBJECT IDENTIFIER's contents as dotted text (arcs of any size, as UUID OIDs need), or None when malformed.
pub fn oid_text(body: &[u8]) -> Option<String> {
    let mut arcs: Vec<u128> = Vec::new();
    let mut n: u128 = 0;
    let mut open = false;
    for &b in body {
        if !open && b == 0x80 {
            return None;
        }
        n = n.checked_mul(128)? | u128::from(b & 0x7f);
        open = b & 0x80 != 0;
        if !open {
            arcs.push(n);
            n = 0;
        }
    }
    if open || arcs.is_empty() {
        return None;
    }
    let first = arcs[0];
    let (a, b) = if first < 40 { (0, first) } else if first < 80 { (1, first - 40) } else { (2, first - 80) };
    let mut out = format!("{a}.{b}");
    for x in &arcs[1..] {
        out.push('.');
        out.push_str(&x.to_string());
    }
    Some(out)
}

/// A dotted OID as OBJECT IDENTIFIER contents, or None when it is not one.
pub fn oid_body(dotted: &str) -> Option<Vec<u8>> {
    let arcs: Vec<u128> = dotted.split('.').map(|p| if p.is_empty() || (p.len() > 1 && p.starts_with('0')) { None } else { p.parse().ok() }).collect::<Option<_>>()?;
    if arcs.len() < 2 || arcs[0] > 2 || (arcs[0] < 2 && arcs[1] >= 40) {
        return None;
    }
    let mut out = Vec::new();
    let first = arcs[0].checked_mul(40)?.checked_add(arcs[1])?;
    for mut x in std::iter::once(first).chain(arcs[2..].iter().copied()) {
        let mut chunk = vec![(x & 0x7f) as u8];
        x >>= 7;
        while x > 0 {
            chunk.push((x & 0x7f) as u8 | 0x80);
            x >>= 7;
        }
        chunk.reverse();
        out.extend(chunk);
    }
    Some(out)
}

/// The policy identifiers of a certificatePolicies extension value, dotted.
fn parse_policies(ext_value: &[u8]) -> Option<Vec<String>> {
    let (seq, _) = item(ext_value)?;
    items(seq.value)?
        .into_iter()
        .map(|info| {
            let f = items(info.value)?;
            let o = f.first().filter(|o| o.tag == 0x06)?;
            oid_text(o.value)
        })
        .collect()
}

/// The certificatePolicies OIDs (dotted) of a certificate DER; empty without the extension or when it does not read.
pub fn cert_policy_oids(der: &[u8]) -> Vec<String> {
    Cert::from_der(der).map(|c| c.policies).unwrap_or_default()
}

/// DOD-1 2: the card a government device certificate was enrolled with: the SHA-256 (64 lower-case hex) its SAN URI
/// `urn:lucid-meet:card:<hex>` names, or None.
pub fn card_sha256(cert: &Cert) -> Option<String> {
    cert.names
        .uris
        .iter()
        .filter_map(|u| u.strip_prefix("urn:lucid-meet:card:"))
        .find(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
        .map(str::to_owned)
}

/// One TLV with its full encoding.
struct Item<'a> {
    tag: u8,
    value: &'a [u8],
    raw: &'a [u8],
}

fn item(d: &[u8]) -> Option<(Item<'_>, &[u8])> {
    let t = tlv(d)?;
    let used = d.len() - t.rest.len();
    Some((Item { tag: t.tag, value: t.value, raw: &d[..used] }, t.rest))
}

/// Every TLV inside a constructed value.
fn items(mut d: &[u8]) -> Option<Vec<Item<'_>>> {
    let mut out = Vec::new();
    while !d.is_empty() {
        let (i, rest) = item(d)?;
        out.push(i);
        d = rest;
    }
    Some(out)
}

/// The names and alternative names a certificate or request carries.
#[derive(Default, Clone, Debug)]
pub struct Names {
    /// (attribute OID, text) in order, every RDN flattened.
    pub subject: Vec<(Vec<u8>, String)>,
    pub emails: Vec<String>,
    pub uris: Vec<String>,
    /// SAN DNS names (the Admin Console checks its certificate and the relay's against them).
    pub dns: Vec<String>,
}

impl Names {
    fn attrs(&self, oid: &[u8]) -> Vec<String> {
        self.subject.iter().filter(|(o, _)| o == oid).map(|(_, v)| v.clone()).collect()
    }
    pub fn cns(&self) -> Vec<String> {
        self.attrs(OID_CN)
    }
    pub fn ous(&self) -> Vec<String> {
        self.attrs(OID_OU)
    }
    pub fn subject_emails(&self) -> Vec<String> {
        self.attrs(OID_EMAIL)
    }
}

fn string_value(i: &Item) -> String {
    match i.tag {
        // BMPString: UTF-16BE
        0x1e => {
            let units: Vec<u16> = i.value.chunks(2).map(|c| u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)])).collect();
            String::from_utf16_lossy(&units)
        }
        // UniversalString: UTF-32BE
        0x1c => i.value.chunks(4).filter(|c| c.len() == 4).map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]])).filter_map(char::from_u32).collect(),
        _ => String::from_utf8_lossy(i.value).into_owned(),
    }
}

fn parse_name(value: &[u8], out: &mut Vec<(Vec<u8>, String)>) -> Option<()> {
    for rdn in items(value)? {
        for atv in items(rdn.value)? {
            let parts = items(atv.value)?;
            let (oid, val) = (parts.first()?, parts.get(1)?);
            out.push((oid.value.to_vec(), string_value(val)));
        }
    }
    Some(())
}

fn parse_san(ext_value: &[u8], names: &mut Names) -> Option<()> {
    let (seq, _) = item(ext_value)?;
    for gn in items(seq.value)? {
        let text = String::from_utf8_lossy(gn.value).into_owned();
        match gn.tag {
            0x81 => names.emails.push(text),
            0x86 => names.uris.push(text),
            0x82 => names.dns.push(text),
            _ => {}
        }
    }
    Some(())
}

/// A DER time (UTCTime or GeneralizedTime, `Z`) as unix seconds.
fn parse_time(i: &Item) -> Option<i64> {
    let t = std::str::from_utf8(i.value).ok()?;
    let t = t.strip_suffix('Z')?;
    let (year, rest) = match i.tag {
        0x17 => {
            let yy: i64 = t.get(0..2)?.parse().ok()?;
            (if yy >= 50 { 1900 + yy } else { 2000 + yy }, t.get(2..)?)
        }
        0x18 => (t.get(0..4)?.parse().ok()?, t.get(4..)?),
        _ => return None,
    };
    let n = |a: usize| -> Option<i64> { rest.get(a..a + 2)?.parse().ok() };
    let (mo, d, h, mi) = (n(0)?, n(2)?, n(4)?, n(6)?);
    let sec = if rest.len() >= 10 { n(8)? } else { 0 };
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return None;
    }
    Some(days_from_civil(year, mo as u32, d as u32) * 86_400 + h * 3600 + mi * 60 + sec)
}

/// A positive INTEGER as Python's format(n, "x").
pub fn int_hex(value: &[u8]) -> String {
    let h = crate::codec::hex(value);
    let t = h.trim_start_matches('0');
    if t.is_empty() { "0".into() } else { t.into() }
}

/// What a signature check needs: the signed bytes, the algorithm and the signature.
#[derive(Clone, Debug)]
pub struct Signed {
    pub tbs: Vec<u8>,
    alg: Vec<u8>,
    sig: Vec<u8>,
}

fn signed(der: &[u8]) -> Option<(Signed, Item<'_>)> {
    let (outer, _) = item(der)?;
    if outer.tag != 0x30 {
        return None;
    }
    let parts = items(outer.value)?;
    let (tbs, alg, sig) = (parts.first()?, parts.get(1)?, parts.get(2)?);
    let alg_oid = items(alg.value)?.first()?.value.to_vec();
    let sig_bytes = sig.value.get(1..)?.to_vec();
    let tbs_item = Item { tag: tbs.tag, value: tbs.value, raw: tbs.raw };
    Some((Signed { tbs: tbs.raw.to_vec(), alg: alg_oid, sig: sig_bytes }, tbs_item))
}

/// A SubjectPublicKeyInfo's algorithm (and curve) and key bytes.
fn spki_parts(spki: &[u8]) -> Option<(Vec<u8>, Vec<u8>, Vec<u8>)> {
    let (seq, _) = item(spki)?;
    let parts = items(seq.value)?;
    let alg = items(parts.first()?.value)?;
    let oid = alg.first()?.value.to_vec();
    let param = alg.get(1).map(|p| p.value.to_vec()).unwrap_or_default();
    let key = parts.get(1)?.value.get(1..)?.to_vec();
    Some((oid, param, key))
}

impl Signed {
    /// True when the key in `spki` (DER) signed these bytes.
    pub fn verified_by(&self, spki: &[u8]) -> bool {
        use aws_lc_rs::signature::{self as sig, UnparsedPublicKey};
        let Some((kind, param, key)) = spki_parts(spki) else { return false };
        let alg: &'static dyn sig::VerificationAlgorithm = if kind == OID_EC_KEY {
            match (param.as_slice(), self.alg.as_slice()) {
                // DOD-1 6: the hash follows the signing key's curve
                (OID_P256, OID_ECDSA_SHA256) => &sig::ECDSA_P256_SHA256_ASN1,
                (OID_P384, OID_ECDSA_SHA384) => &sig::ECDSA_P384_SHA384_ASN1,
                _ => return false,
            }
        } else if kind == OID_RSA_KEY {
            match self.alg.as_slice() {
                OID_RSA_SHA256 => &sig::RSA_PKCS1_2048_8192_SHA256,
                OID_RSA_SHA384 => &sig::RSA_PKCS1_2048_8192_SHA384,
                OID_RSA_SHA512 => &sig::RSA_PKCS1_2048_8192_SHA512,
                _ => return false,
            }
        } else if kind == OID_ED25519 && self.alg == OID_ED25519 {
            &sig::ED25519
        } else {
            return false;
        };
        UnparsedPublicKey::new(alg, &key).verify(&self.tbs, &self.sig).is_ok()
    }
}

/// True when the EC key in `spki` (DER) made `sig` (DER ECDSA) over `data` with the hash of its curve (DOD-1 6): a
/// P-256 key with SHA-256 (`public_key().verify(sig, data, ec.ECDSA(hashes.SHA256()))`), a P-384 key (a government
/// root) with SHA-384.
pub fn ecdsa_sha256_verified(spki: &[u8], data: &[u8], sig: &[u8]) -> bool {
    use aws_lc_rs::signature::{self as s, UnparsedPublicKey};
    let Some((kind, param, key)) = spki_parts(spki) else { return false };
    if kind != OID_EC_KEY {
        return false;
    }
    let alg: &'static s::EcdsaVerificationAlgorithm = match param.as_slice() {
        OID_P256 => &s::ECDSA_P256_SHA256_ASN1,
        OID_P384 => &s::ECDSA_P384_SHA384_ASN1,
        _ => return false,
    };
    UnparsedPublicKey::new(alg, &key).verify(data, sig).is_ok()
}

/// A certificate.
#[derive(Clone, Debug)]
pub struct Cert {
    pub serial: String,
    pub issuer: Vec<u8>,
    pub subject: Vec<u8>,
    pub names: Names,
    pub not_before: i64,
    pub not_after: i64,
    pub spki: Vec<u8>,
    pub ski: Option<Vec<u8>>,
    pub aki: Option<Vec<u8>>,
    /// BasicConstraints `ca` (false without the extension).
    pub ca: bool,
    /// BasicConstraints `pathLenConstraint` (None without one).
    pub path_len: Option<i64>,
    /// KeyUsage `keyCertSign` (None without the extension).
    pub key_cert_sign: Option<bool>,
    /// certificatePolicies policy identifiers, dotted (DOD-1 section 7; empty without the extension).
    pub policies: Vec<String>,
    pub signed: Signed,
}

impl Cert {
    /// Whether the certificate asserts the policy `oid` (dotted).
    pub fn has_policy(&self, oid: &str) -> bool {
        self.policies.iter().any(|p| p == oid)
    }

    pub fn from_der(der: &[u8]) -> Option<Cert> {
        let (signed, tbs) = signed(der)?;
        let mut parts = items(tbs.value)?.into_iter().peekable();
        if parts.peek()?.tag == 0xa0 {
            parts.next();
        }
        let serial = parts.next()?;
        let _alg = parts.next()?;
        let issuer = parts.next()?;
        let validity = items(parts.next()?.value)?;
        let subject = parts.next()?;
        let spki = parts.next()?;
        if serial.tag != 0x02 || issuer.tag != 0x30 || subject.tag != 0x30 || spki.tag != 0x30 {
            return None;
        }
        let mut names = Names::default();
        parse_name(subject.value, &mut names.subject)?;
        let (mut ski, mut aki, mut ca, mut path_len, mut key_cert_sign) = (None, None, false, None, None);
        let mut policies = Vec::new();
        for rest in parts {
            if rest.tag != 0xa3 {
                continue;
            }
            let (exts, _) = item(rest.value)?;
            for ext in items(exts.value)? {
                let fields = items(ext.value)?;
                let oid = fields.first()?.value;
                let value = fields.last()?.value;
                if oid == OID_SAN {
                    parse_san(value, &mut names)?;
                } else if oid == OID_SKI {
                    ski = Some(item(value)?.0.value.to_vec());
                } else if oid == OID_AKI {
                    let (seq, _) = item(value)?;
                    aki = items(seq.value)?.into_iter().find(|i| i.tag == 0x80).map(|i| i.value.to_vec());
                } else if oid == OID_BC {
                    let (seq, _) = item(value)?;
                    let parts = items(seq.value)?;
                    ca = parts.first().is_some_and(|b| b.tag == 0x01 && b.value.iter().any(|&x| x != 0));
                    path_len = parts.iter().find(|i| i.tag == 0x02).map(|i| i.value.iter().fold(0i64, |n, b| (n << 8) | i64::from(*b)));
                } else if oid == OID_KU {
                    let (bits, _) = item(value)?;
                    key_cert_sign = Some(bits.value.get(1).is_some_and(|b| b & 0x04 != 0));
                } else if oid == OID_CERT_POLICIES {
                    policies = parse_policies(value)?;
                }
            }
        }
        Some(Cert {
            serial: int_hex(serial.value),
            issuer: issuer.raw.to_vec(),
            subject: subject.raw.to_vec(),
            names,
            not_before: parse_time(validity.first()?)?,
            not_after: parse_time(validity.get(1)?)?,
            spki: spki.raw.to_vec(),
            ski,
            aki,
            ca,
            path_len,
            key_cert_sign,
            policies,
            signed,
        })
    }

    /// The first CERTIFICATE in a PEM text.
    pub fn from_pem(pem: &str) -> Option<Cert> {
        Cert::from_der(&pem_blocks(pem.as_bytes(), "CERTIFICATE").into_iter().next()?.1)
    }

    /// verify_directly_issued_by: the issuer's name and its key's signature.
    pub fn issued_by(&self, issuer: &Cert) -> bool {
        self.issuer == issuer.subject && self.signed.verified_by(&issuer.spki)
    }

    /// Valid at unix time `now`.
    pub fn valid_at(&self, now: i64) -> bool {
        self.not_before <= now && now <= self.not_after
    }

    /// meet_pki.verify_chain: issued by `root` directly, or by one CA of `chain` (pathLen 0, keyCertSign) that the
    /// root issued and the root's pathLen allows; every certificate valid now.
    pub fn verify_chain(&self, chain: &[Cert], root: &Cert, now: i64) -> bool {
        if !self.valid_at(now) || !root.valid_at(now) || !root.ca {
            return false;
        }
        if self.issued_by(root) {
            return true;
        }
        chain.iter().any(|inter| {
            inter.spki != root.spki
                && inter.ca
                && inter.path_len == Some(0)
                && inter.valid_at(now)
                && root.path_len.is_none_or(|n| n >= 1)
                && inter.key_cert_sign == Some(true)
                && inter.issued_by(root)
                && self.issued_by(inter)
        })
    }

    /// meet_pki.issued_directly_by_root: the AuthorityKeyIdentifier is the root's SubjectKeyIdentifier (or,
    /// lacking those, the root's key verifies the signature).
    pub fn issued_directly_by_root(&self, root: &Cert) -> bool {
        if let (Some(aki), Some(ski)) = (&self.aki, &root.ski) {
            return aki == ski && self.issued_by(root);
        }
        self.issued_by(root)
    }
}

/// A certificate request.
#[derive(Clone, Debug)]
pub struct Csr {
    pub names: Names,
    pub spki: Vec<u8>,
    pub signed: Signed,
}

impl Csr {
    pub fn from_der(der: &[u8]) -> Option<Csr> {
        let (signed, info) = signed(der)?;
        let parts = items(info.value)?;
        let subject = parts.get(1)?;
        let spki = parts.get(2)?;
        let mut names = Names::default();
        parse_name(subject.value, &mut names.subject)?;
        if let Some(attrs) = parts.get(3).filter(|a| a.tag == 0xa0) {
            for attr in items(attrs.value)? {
                let fields = items(attr.value)?;
                if fields.first()?.value != OID_EXT_REQ {
                    continue;
                }
                for set in items(fields.get(1)?.value)? {
                    for ext in items(set.value)? {
                        let f = items(ext.value)?;
                        if f.first()?.value == OID_SAN {
                            parse_san(f.last()?.value, &mut names)?;
                        }
                    }
                }
            }
        }
        Some(Csr { names, spki: spki.raw.to_vec(), signed })
    }

    /// The certificate request's own signature verifies.
    pub fn signature_valid(&self) -> bool {
        self.signed.verified_by(&self.spki)
    }
}

/// A certificate revocation list.
#[derive(Clone, Debug)]
pub struct Crl {
    pub issuer: Vec<u8>,
    pub issuer_cn: Option<String>,
    pub issuer_text: String,
    pub this_update: i64,
    pub next_update: Option<i64>,
    pub serials: Vec<String>,
    pub signed: Signed,
}

impl Crl {
    pub fn from_der(der: &[u8]) -> Option<Crl> {
        let (signed, tbs) = signed(der)?;
        let mut parts = items(tbs.value)?.into_iter().peekable();
        if parts.peek()?.tag == 0x02 {
            parts.next();
        }
        let _alg = parts.next()?;
        let issuer = parts.next()?;
        let this_update = parse_time(&parts.next()?)?;
        let mut next_update = None;
        let mut serials = Vec::new();
        for p in parts {
            match p.tag {
                0x17 | 0x18 => next_update = Some(parse_time(&p)?),
                0x30 => {
                    for entry in items(p.value)? {
                        let f = items(entry.value)?;
                        serials.push(int_hex(f.first()?.value));
                    }
                }
                _ => {}
            }
        }
        let mut attrs = Vec::new();
        parse_name(issuer.value, &mut attrs)?;
        let issuer_cn = attrs.iter().find(|(o, _)| o == OID_CN).map(|(_, v)| v.clone());
        let issuer_text = rfc4514(&attrs);
        Some(Crl { issuer: issuer.raw.to_vec(), issuer_cn, issuer_text, this_update, next_update, serials, signed })
    }

    pub fn from_pem(pem: &[u8]) -> Option<Crl> {
        Crl::from_der(&pem_blocks(pem, "X509 CRL").into_iter().next()?.1)
    }

    pub fn signature_valid(&self, spki: &[u8]) -> bool {
        self.signed.verified_by(spki)
    }
}

/// Name.rfc4514_string() for the attributes a CA name carries (reversed order, short names).
fn rfc4514(attrs: &[(Vec<u8>, String)]) -> String {
    attrs
        .iter()
        .rev()
        .map(|(oid, v)| {
            let key = match oid.as_slice() {
                OID_CN => "CN".to_string(),
                OID_OU => "OU".to_string(),
                [0x55, 0x04, 0x0a] => "O".to_string(),
                [0x55, 0x04, 0x06] => "C".to_string(),
                [0x55, 0x04, 0x07] => "L".to_string(),
                [0x55, 0x04, 0x08] => "ST".to_string(),
                _ => "1.2.840.113549.1.9.1".to_string(),
            };
            format!("{key}={v}")
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// `-----BEGIN (KIND)-----\s+(.*?)-----END \1-----` blocks (meet_relay._PEM_RE): (the block re-terminated with a
/// newline, the decoded DER) for every block of `kind`.
pub fn pem_blocks(data: &[u8], kind: &str) -> Vec<(Vec<u8>, Vec<u8>)> {
    let text = String::from_utf8_lossy(data);
    let mut out = Vec::new();
    let mut rest: &str = &text;
    while let Some(i) = rest.find("-----BEGIN ") {
        let after = &rest[i + 11..];
        let Some(j) = after.find("-----") else { break };
        let label = &after[..j];
        if label.is_empty() || !label.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b' ') {
            rest = &rest[i + 11..];
            continue;
        }
        let body_start = &after[j + 5..];
        if !body_start.starts_with(|c: char| c.is_whitespace()) {
            rest = &rest[i + 11..];
            continue;
        }
        let end = format!("-----END {label}-----");
        let Some(k) = body_start.find(&end) else {
            rest = &rest[i + 11..];
            continue;
        };
        let body = &body_start[..k];
        if label == kind {
            let block = format!("-----BEGIN {label}-----{}{end}", body);
            let b64: String = body.chars().filter(|c| !c.is_whitespace()).collect();
            let der = crate::meet_json::b64_strict(&b64).unwrap_or_default();
            out.push((format!("{}\n", block.trim()).into_bytes(), der));
        }
        rest = &body_start[k + end.len()..];
    }
    out
}

/// ssl.DER_cert_to_PEM_cert.
pub fn der_to_pem(der: &[u8]) -> String {
    let b = crate::meet_json::b64(der);
    let mut out = String::from("-----BEGIN CERTIFICATE-----\n");
    for chunk in b.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(chunk).unwrap_or_default());
        out.push('\n');
    }
    out.push_str("-----END CERTIFICATE-----\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pem_blocks_find_each_kind() {
        let text = b"x\n-----BEGIN X509 CRL-----\nYWJj\n-----END X509 CRL-----\n-----BEGIN CERTIFICATE-----\nZGVm\n-----END CERTIFICATE-----\n";
        let crls = pem_blocks(text, "X509 CRL");
        assert_eq!(crls.len(), 1);
        assert_eq!(crls[0].1, b"abc");
        assert_eq!(crls[0].0, b"-----BEGIN X509 CRL-----\nYWJj\n-----END X509 CRL-----\n");
        assert_eq!(pem_blocks(text, "CERTIFICATE")[0].1, b"def");
    }

    #[test]
    fn serials_and_pem() {
        assert_eq!(int_hex(&[0x00, 0x1a, 0x2b]), "1a2b");
        assert_eq!(int_hex(&[0x00]), "0");
        assert!(der_to_pem(b"abc").starts_with("-----BEGIN CERTIFICATE-----\nYWJj\n-----END"));
    }

    /// DOD-1 7: the UUID arc round-trips (its second arc needs 128 bits) and malformed OIDs are refused.
    #[test]
    fn policy_oids_round_trip() {
        for o in [LUCID_MEET_CP, LUCID_MEET_CP_GOV, STD_DEVICE, STD_SERVICE, STD_SEED, GOV_DEVICE, GOV_SERVICE, "2.16.840.1.101.2.1.11.42", "1.2.840.10045.4.3.3"] {
            assert_eq!(oid_text(&oid_body(o).unwrap()).as_deref(), Some(o));
        }
        assert_eq!(oid_body("1.2.840.10045.4.3.3").unwrap(), OID_ECDSA_SHA384);
        for bad in ["", "3.1", "1.40", "1", "1..2", "1.02"] {
            assert!(oid_body(bad).is_none(), "{bad}");
        }
        assert!(oid_text(&[0x2a, 0x86]).is_none() && oid_text(&[0x2a, 0x80, 0x01]).is_none());
    }

    /// DOD-1 6 and 7: a P-384 root (SHA-384) certifies directly; its policies read back; a root without the
    /// extension has none; ECDSA over data verifies by the key's curve.
    #[test]
    fn p384_roots_verify_and_policies_read() {
        use crate::fleet_x509::{meet_issue, meet_test_ca_with, Curve, Key, MeetProfile, MeetSpec, DAY_MS};
        let t = 1_800_000_000_000;
        let root_key = Key::generate(Curve::P384).unwrap();
        let root_der = meet_test_ca_with(&root_key, "Lucid Meet CA", Some(1), t - DAY_MS, t + 400 * DAY_MS, &[LUCID_MEET_CP_GOV]);
        let root = Cert::from_der(&root_der).unwrap();
        assert_eq!(root.policies, vec![LUCID_MEET_CP_GOV.to_owned()]);
        assert_eq!(cert_policy_oids(&root_der), root.policies);
        assert!(root.has_policy(LUCID_MEET_CP_GOV) && !root.has_policy(GOV_DEVICE));
        let leaf_key = Key::generate(Curve::P256).unwrap();
        let profile = MeetProfile::SignerClient;
        let leaf_der = meet_issue(&MeetSpec { profile: &profile, serial: &[7], not_before_ms: t, not_after_ms: t + DAY_MS, spki: &leaf_key.spki(), ca_der: &root_der }, &root_key).unwrap();
        let leaf = Cert::from_der(&leaf_der).unwrap();
        assert!(leaf.verify_chain(&[], &root, t / 1000 + 60));
        assert_eq!(leaf.policies, vec![GOV_SERVICE.to_owned()]);
        let plain = meet_test_ca_with(&Key::generate(Curve::P256).unwrap(), "Old CA", Some(0), t - DAY_MS, t + DAY_MS, &[]);
        assert!(cert_policy_oids(&plain).is_empty());
        assert!(cert_policy_oids(b"not a certificate").is_empty());
        let data = b"signed bytes";
        assert!(ecdsa_sha256_verified(&root.spki, data, &root_key.sign(data).unwrap()));
        assert!(ecdsa_sha256_verified(&leaf_key.spki(), data, &leaf_key.sign(data).unwrap()));
        assert!(!ecdsa_sha256_verified(&root.spki, b"other bytes", &root_key.sign(data).unwrap()));
    }

    /// The shared DOD-1 vectors (`tests/vectors/dod_profile_v1.json` of the Meeting Hub, copied byte for byte):
    /// policy OIDs, card hashes, chains with the hash of each signer's curve, and the certifiable key curves.
    #[test]
    fn the_dod_profile_vectors() {
        let path = format!("{}/tests/dod_profile_v1.json", env!("CARGO_MANIFEST_DIR"));
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e} (copy it from the Meeting Hub repository's tests/vectors/)"));
        let doc: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(doc["now"], "2026-11-28T12:00:00Z");
        let now = 1_795_867_200;
        let s = |v: &serde_json::Value| v.as_str().unwrap().to_owned();
        let mut seen = 0;
        for c in doc["cases"].as_array().unwrap() {
            let name = s(&c["name"]);
            match c["kind"].as_str().unwrap() {
                "cert" => {
                    let cert = Cert::from_pem(&s(&c["pem"])).unwrap();
                    let want: Vec<String> = c["policy_oids"].as_array().unwrap().iter().map(s).collect();
                    assert_eq!(cert.policies, want, "{name}");
                    assert_eq!(card_sha256(&cert), c["card_sha256"].as_str().map(str::to_owned), "{name}");
                    assert_eq!(cert.has_policy(GOV_DEVICE), c["is_government_device"].as_bool().unwrap(), "{name}");
                }
                "chain" => {
                    let root = Cert::from_pem(&s(&c["root_pem"])).unwrap();
                    let inter = Cert::from_pem(&s(&c["chain_pem"])).unwrap();
                    let leaf = Cert::from_pem(&s(&c["leaf_pem"])).unwrap();
                    assert_eq!(leaf.verify_chain(&[inter], &root, now), c["valid"].as_bool().unwrap(), "{name}");
                }
                "leaf_key" => {
                    let spki = pem_blocks(s(&c["public_key_pem"]).as_bytes(), "PUBLIC KEY").into_iter().next().unwrap().1;
                    assert_eq!(crate::fleet_x509::spki_curve(&spki).is_some(), c["accepted"].as_bool().unwrap(), "{name}");
                    if !c["error"].is_null() {
                        assert_eq!(c["error"], crate::fleet_x509::ONLY_P256_P384, "{name}");
                    }
                }
                _ => continue,
            }
            seen += 1;
        }
        assert!(seen >= 30, "the vectors hold the cert, chain and key cases");
    }
}
