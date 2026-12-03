// SC-1d (contract SC-1 revision 6, sections 2.3 and 3.3; section 12 P2 and P4): the `azure` provider adapter and the
// Azure instance attestation of automatic joins.
//
// Credentials (P4): no stored secret. The relay reads a short-lived OIDC token that the organization's own issuer
// writes to relay.json `azure.token_file` and exchanges it at Microsoft Entra ID for an Azure Resource Manager token of
// a user-assigned managed identity that trusts that issuer and subject (workload identity federation, client
// assertion `urn:ietf:params:oauth:client-assertion-type:jwt-bearer`). The identity holds only the rights of
// deploy/azure (read, resize and delete instances of the named scale sets, and read their instances for joins). A
// refusal (HTTP 400 or 401 from Entra for the assertion, 401 or 403 from ARM) is `ProviderError::Denied`: the
// controller stops automatic mode and the console raises an alert.
//
// Every HTTP exchange goes through `Transport`, so tests use a fake ARM; production uses `Https` (rustls with the
// public roots, 20 s per exchange).
//
// Attestation (2.3, P2): the node asks the relay for a nonce bound to its certificate request key, fetches IMDS
// `/metadata/attested/document?nonce=` (a PKCS #7 SignedData, signed for metadata.azure.com), and joins with it. The
// relay checks the signature and the signer's chain to relay.json `azure.attest_ca` (the issuing CAs and the root;
// the document carries only the leaf), the nonce and the document's validity, then looks the `vmId` up in the policy's
// scale set through ARM: the instance must be in the policy's subscription, scale set and location, running and
// provisioned. Each `vmId` joins once (meet_nodes keeps them).

use parking_lot::Mutex;
use serde_json::{json, Value};
use std::sync::Arc;

use crate::capacity_controller::{Provider, ProviderError};
use crate::capacity_policy::{guid_ok, Policy};
use crate::der::tlv;
use crate::meet_x509::{int_hex, Cert};

pub const ARM_HOST: &str = "management.azure.com";
pub const LOGIN_HOST: &str = "login.microsoftonline.com";
pub const API_VERSION: &str = "2024-07-01";
const SCOPE: &str = "https://management.azure.com/.default";
const ASSERTION_TYPE: &str = "urn:ietf:params:oauth:client-assertion-type:jwt-bearer";
const TIMEOUT: f64 = 20.0;
const TOKEN_FILE_MAX: u64 = 16 * 1024;
/// A token is renewed this long before it ends.
const TOKEN_EARLY: f64 = 300.0;
/// Pages of a scale set's instance list read at most.
const PAGES_MAX: usize = 20;
/// IMDS signing certificate names: the global name or a regional one.
const IMDS_NAME: &str = "metadata.azure.com";
const DOCUMENT_MAX: usize = 32 * 1024;

const OID_SIGNED_DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x02];
const OID_DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x01];
const OID_CONTENT_TYPE: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x03];
const OID_MESSAGE_DIGEST: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x04];
const OID_SHA256: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01];
const OID_SHA384: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02];
const OID_SHA512: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x03];
const OID_RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];
const OID_RSA_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b];
const OID_RSA_SHA384: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0c];
const OID_RSA_SHA512: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0d];
const OID_EC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
const OID_ECDSA_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02];
const OID_ECDSA_SHA384: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x03];
const OID_P256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
const OID_P384: &[u8] = &[0x2b, 0x81, 0x04, 0x00, 0x22];

pub const NOT_AZURE: &str = "the instance document is not signed by Azure";
pub const WRONG_NONCE: &str = "the instance document is not bound to this nonce";
pub const DOCUMENT_OLD: &str = "the instance document has expired";

/// One HTTPS exchange: (status, body).
pub trait Transport: Send + Sync {
    fn send(&self, method: &str, host: &str, path: &str, headers: &[(&str, String)], body: Option<&[u8]>) -> Result<(u16, Vec<u8>), String>;
}

/// The production transport: TLS with the public roots on port 443.
pub struct Https {
    cfg: Arc<rustls::ClientConfig>,
}

impl Https {
    pub fn new() -> Result<Https, String> {
        Ok(Https { cfg: crate::meet_tls::client_config(None, None)? })
    }
}

impl Transport for Https {
    fn send(&self, method: &str, host: &str, path: &str, headers: &[(&str, String)], body: Option<&[u8]>) -> Result<(u16, Vec<u8>), String> {
        crate::meet_tls::https_request(&self.cfg, host, 443, TIMEOUT, method, path, headers, body, &|_| Ok(()))
            .map(|r| (r.status, r.body))
            .map_err(|e| format!("{host} did not answer ({})", e.unwrap_or_else(|x| x)))
    }
}

/// relay.json `azure`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub tenant: String,
    pub client_id: String,
    pub token_file: String,
    pub attest_ca: String,
}

impl Settings {
    pub fn parse(v: &Value) -> Result<Settings, String> {
        let shape = "relay settings: azure must be {tenant, client_id, token_file, attest_ca}";
        let o = v.as_object().ok_or(shape)?;
        if o.len() != 4 || ["tenant", "client_id", "token_file", "attest_ca"].iter().any(|k| !o.get(*k).is_some_and(Value::is_string)) {
            return Err(shape.into());
        }
        let s = |k: &str| o[k].as_str().unwrap_or_default().trim().to_string();
        let out = Settings { tenant: s("tenant"), client_id: s("client_id"), token_file: s("token_file"), attest_ca: s("attest_ca") };
        if !guid_ok(&out.tenant) || !guid_ok(&out.client_id) {
            return Err("relay settings: azure.tenant and azure.client_id must be lower-case ids".into());
        }
        if out.token_file.is_empty() || out.attest_ca.is_empty() {
            return Err(shape.into());
        }
        Ok(out)
    }
}

/// The IMDS signer's trust: the roots and the intermediates of `attest_ca`.
#[derive(Clone, Debug)]
pub struct Trust {
    pub roots: Vec<Cert>,
    pub intermediates: Vec<Cert>,
}

impl Trust {
    pub fn from_pem(pem: &[u8]) -> Result<Trust, String> {
        let certs: Vec<Cert> = crate::meet_x509::pem_blocks(pem, "CERTIFICATE").iter().filter_map(|(_, der)| Cert::from_der(der)).collect();
        let (roots, intermediates): (Vec<Cert>, Vec<Cert>) = certs.into_iter().filter(|c| c.ca).partition(|c| c.subject == c.issuer);
        if roots.is_empty() {
            return Err("relay settings: azure.attest_ca must hold the root of the IMDS signing certificate".into());
        }
        Ok(Trust { roots, intermediates })
    }
}

/// One instance of a scale set as ARM lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Vm {
    /// The instance's resource id (`<scale set>/virtualMachines/<instanceId>`).
    pub id: String,
    pub instance_id: String,
    pub vm_id: String,
    pub location: String,
    pub running: bool,
    pub provisioned: bool,
}

/// The ARM lookup an attested join needs (tests use a fake).
pub trait VmLookup: Send + Sync {
    fn find_vm(&self, scale_set: &str, vm_id: &str) -> Result<Option<Vm>, ProviderError>;
}

/// The Azure Resource Manager client with its federated credential.
pub struct Arm {
    settings: Settings,
    transport: Arc<dyn Transport>,
    token: Mutex<Option<(String, f64)>>,
}

/// RFC 3986 percent-encoding of everything but the unreserved characters (forms, and AWS Signature Version 4).
pub(crate) fn form_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The federated OIDC token the organization's issuer keeps in `path` (trimmed): Denied when it cannot be read, is
/// empty or larger than 16 KB (the identity cannot sign in without it). The AWS and Google Cloud adapters read theirs
/// the same way.
pub(crate) fn read_token_file(path: &str) -> Result<String, ProviderError> {
    let unreadable = |e: std::io::Error| ProviderError::Denied(format!("the federated token file cannot be read ({e})"));
    let size = std::fs::metadata(path).map(|m| m.len()).map_err(unreadable)?;
    if size == 0 || size > TOKEN_FILE_MAX {
        return Err(ProviderError::Denied("the federated token file is empty or too large".into()));
    }
    let token = std::fs::read_to_string(path).map_err(unreadable)?.trim().to_string();
    if token.is_empty() {
        return Err(ProviderError::Denied("the federated token file is empty or too large".into()));
    }
    Ok(token)
}

/// A short reason from an Azure error body (`error.code`, else `error_codes`/`error`), for alerts and audit.
fn azure_reason(status: u16, body: &[u8]) -> String {
    let v: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let code = v.get("error").and_then(|e| e.get("code").and_then(Value::as_str).or_else(|| e.as_str())).unwrap_or("");
    let code: String = code.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')).take(80).collect();
    if code.is_empty() {
        format!("{status}")
    } else {
        format!("{status} {code}")
    }
}

impl Arm {
    pub fn new(settings: Settings, transport: Arc<dyn Transport>) -> Arm {
        Arm { settings, transport, token: Mutex::new(None) }
    }

    /// An ARM access token (cached until TOKEN_EARLY before it ends), from the federated assertion in `token_file`.
    fn access_token(&self, now: f64) -> Result<String, ProviderError> {
        if let Some((t, until)) = self.token.lock().as_ref() {
            if now < *until {
                return Ok(t.clone());
            }
        }
        let assertion = read_token_file(&self.settings.token_file)?;
        let body = format!(
            "grant_type=client_credentials&client_id={}&scope={}&client_assertion_type={}&client_assertion={}",
            form_escape(&self.settings.client_id),
            form_escape(SCOPE),
            form_escape(ASSERTION_TYPE),
            form_escape(assertion.trim())
        );
        let path = format!("/{}/oauth2/v2.0/token", self.settings.tenant);
        let headers = [("Content-Type", "application/x-www-form-urlencoded".to_string()), ("Accept", "application/json".to_string())];
        let (status, answer) = self.transport.send("POST", LOGIN_HOST, &path, &headers, Some(body.as_bytes())).map_err(ProviderError::Failed)?;
        if matches!(status, 400 | 401 | 403) {
            return Err(ProviderError::Denied(format!("Microsoft Entra ID refused the federated token ({})", azure_reason(status, &answer))));
        }
        if status != 200 {
            return Err(ProviderError::Failed(format!("Microsoft Entra ID answered {status}")));
        }
        let v: Value = serde_json::from_slice(&answer).map_err(|_| ProviderError::Failed("Microsoft Entra ID's answer is not JSON".into()))?;
        let token = v.get("access_token").and_then(Value::as_str).filter(|t| !t.is_empty()).ok_or_else(|| ProviderError::Failed("Microsoft Entra ID answered no access token".into()))?;
        let life = v.get("expires_in").and_then(|e| e.as_f64().or_else(|| e.as_str().and_then(|s| s.parse().ok()))).unwrap_or(600.0);
        *self.token.lock() = Some((token.to_string(), now + (life - TOKEN_EARLY).max(30.0)));
        Ok(token.to_string())
    }

    /// One ARM request; 401 and 403 are Denied (a 401 also drops the cached token).
    pub fn request(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, ProviderError> {
        let token = self.access_token(crate::meet_json::now())?;
        let bytes = body.map(|b| b.to_string().into_bytes());
        let mut headers = vec![("Authorization", format!("Bearer {token}")), ("Accept", "application/json".to_string())];
        if bytes.is_some() {
            headers.push(("Content-Type", "application/json".to_string()));
        }
        let (status, answer) = self.transport.send(method, ARM_HOST, path, &headers, bytes.as_deref()).map_err(ProviderError::Failed)?;
        match status {
            200..=204 => Ok(serde_json::from_slice(&answer).unwrap_or(Value::Null)),
            401 | 403 => {
                if status == 401 {
                    *self.token.lock() = None;
                }
                Err(ProviderError::Denied(format!("Azure refused access ({})", azure_reason(status, &answer))))
            }
            _ => Err(ProviderError::Failed(format!("Azure answered {}", azure_reason(status, &answer)))),
        }
    }

    /// Set a scale set's desired count (`sku.capacity`).
    pub fn set_capacity(&self, scale_set: &str, count: u32) -> Result<(), ProviderError> {
        self.request("PATCH", &format!("{scale_set}?api-version={API_VERSION}"), Some(&json!({"sku": {"capacity": count}}))).map(|_| ())
    }

    /// Delete one instance of a scale set (its capacity drops by one).
    pub fn delete_instance(&self, scale_set: &str, instance_id: &str) -> Result<(), ProviderError> {
        self.request("POST", &format!("{scale_set}/delete?api-version={API_VERSION}"), Some(&json!({"instanceIds": [instance_id]}))).map(|_| ())
    }
}

impl VmLookup for Arm {
    /// The scale set's instance whose `vmId` is `vm_id`, with its power state (the list with `instanceView`).
    fn find_vm(&self, scale_set: &str, vm_id: &str) -> Result<Option<Vm>, ProviderError> {
        let mut path = format!("{scale_set}/virtualMachines?api-version={API_VERSION}&%24expand=instanceView");
        for _ in 0..PAGES_MAX {
            let page = self.request("GET", &path, None)?;
            for v in page.get("value").and_then(Value::as_array).into_iter().flatten() {
                let p = &v["properties"];
                if p.get("vmId").and_then(Value::as_str).is_some_and(|id| id.eq_ignore_ascii_case(vm_id)) {
                    let statuses = p["instanceView"]["statuses"].as_array().cloned().unwrap_or_default();
                    let code = |c: &str| statuses.iter().any(|s| s.get("code").and_then(Value::as_str) == Some(c));
                    return Ok(Some(Vm {
                        id: v.get("id").and_then(Value::as_str).unwrap_or_default().to_string(),
                        instance_id: v.get("instanceId").and_then(Value::as_str).unwrap_or_default().to_string(),
                        vm_id: vm_id.to_lowercase(),
                        location: v.get("location").and_then(Value::as_str).unwrap_or_default().to_string(),
                        running: code("PowerState/running"),
                        provisioned: p.get("provisioningState").and_then(Value::as_str) == Some("Succeeded"),
                    }));
                }
            }
            match page.get("nextLink").and_then(Value::as_str) {
                Some(next) => {
                    path = next.strip_prefix(&format!("https://{ARM_HOST}")).filter(|p| p.starts_with('/')).ok_or_else(|| ProviderError::Failed("Azure's nextLink is not on management.azure.com".into()))?.to_string();
                }
                None => return Ok(None),
            }
        }
        Err(ProviderError::Failed("the scale set lists too many instances".into()))
    }
}

/// The `azure` adapter (3.3): the policy's scale set of each region and pool. With a `deadline`, a call past it is
/// not made (the controller's tick has its own time budget; the pool tries again at its next tick).
pub struct Adapter<'a> {
    pub arm: &'a Arm,
    pub policy: &'a Policy,
    pub deadline: Option<std::time::Instant>,
}

pub const OUT_OF_TIME: &str = "the controller's tick ran out of time; it tries again at the next one";

impl Adapter<'_> {
    fn scale_set(&self, region: &str, role: &str) -> Result<&str, ProviderError> {
        if self.deadline.is_some_and(|d| std::time::Instant::now() >= d) {
            return Err(ProviderError::Failed(OUT_OF_TIME.into()));
        }
        self.policy.regions.get(region).and_then(|r| r.scale_set(role)).ok_or_else(|| ProviderError::Failed(format!("the policy names no {role} scale set in {region}")))
    }
}

impl Provider for Adapter<'_> {
    fn set_desired_count(&self, region: &str, role: &str, count: u32) -> Result<(), ProviderError> {
        self.arm.set_capacity(self.scale_set(region, role)?, count)
    }

    /// `instance` is the scale set VM's resource id; it must be an instance of the policy's scale set.
    fn delete_instance(&self, region: &str, role: &str, instance: &str) -> Result<(), ProviderError> {
        let set = self.scale_set(region, role)?;
        let id = instance
            .rsplit_once("/virtualMachines/")
            .filter(|(s, id)| s.eq_ignore_ascii_case(set) && !id.is_empty() && id.bytes().all(|c| c.is_ascii_digit()))
            .map(|(_, id)| id)
            .ok_or_else(|| ProviderError::Failed(format!("{instance} is not an instance of {set}")))?;
        self.arm.delete_instance(set, id)
    }

    fn serves(&self, region: &str) -> bool {
        self.policy.regions.get(region).is_some_and(|r| r.azure().is_some())
    }
}

// ── the IMDS attested document ─────────────────────────────────────────────────────────────────────────────

/// What an attested document says, once its signature, chain and nonce are checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attested {
    pub vm_id: String,
    pub subscription: String,
}

struct Part<'a> {
    tag: u8,
    value: &'a [u8],
    raw: &'a [u8],
}

fn parts(mut d: &[u8]) -> Option<Vec<Part<'_>>> {
    let mut out = Vec::new();
    while !d.is_empty() {
        let t = tlv(d)?;
        let raw = &d[..d.len() - t.rest.len()];
        out.push(Part { tag: t.tag, value: t.value, raw });
        d = t.rest;
    }
    Some(out)
}

fn one(d: &[u8]) -> Option<Part<'_>> {
    let t = tlv(d)?;
    t.rest.is_empty().then(|| Part { tag: t.tag, value: t.value, raw: d })
}

/// The first OID of an AlgorithmIdentifier.
fn alg_oid(p: &Part) -> Option<Vec<u8>> {
    (p.tag == 0x30).then(|| parts(p.value)).flatten()?.first().filter(|o| o.tag == 0x06).map(|o| o.value.to_vec())
}

/// An OCTET STRING's bytes, primitive or constructed (definite lengths).
fn octets(p: &Part) -> Option<Vec<u8>> {
    match p.tag {
        0x04 => Some(p.value.to_vec()),
        0x24 => {
            let mut out = Vec::new();
            for c in parts(p.value)? {
                out.extend(octets(&c)?);
            }
            Some(out)
        }
        _ => None,
    }
}

fn digest(oid: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    use aws_lc_rs::digest as d;
    let alg = match oid {
        OID_SHA256 => &d::SHA256,
        OID_SHA384 => &d::SHA384,
        OID_SHA512 => &d::SHA512,
        _ => return None,
    };
    Some(d::digest(alg, data).as_ref().to_vec())
}

/// A signer's signature over `data` with its digest and signature algorithms (RSA PKCS #1 v1.5 with SHA-2, as Azure
/// signs; ECDSA with the hash of its curve).
fn signature_ok(spki: &[u8], digest_oid: &[u8], sig_oid: &[u8], data: &[u8], sig: &[u8]) -> bool {
    use aws_lc_rs::signature::{self as s, UnparsedPublicKey};
    let Some(seq) = one(spki).filter(|p| p.tag == 0x30) else { return false };
    let Some(f) = parts(seq.value) else { return false };
    let (Some(alg), Some(key)) = (f.first(), f.get(1)) else { return false };
    let Some(a) = parts(alg.value) else { return false };
    let kind = a.first().map(|o| o.value).unwrap_or_default();
    let param = a.get(1).map(|o| o.value).unwrap_or_default();
    let Some(bits) = key.value.get(1..) else { return false };
    let alg: &'static dyn s::VerificationAlgorithm = if kind == OID_RSA {
        match (sig_oid, digest_oid) {
            (OID_RSA | OID_RSA_SHA256, OID_SHA256) => &s::RSA_PKCS1_2048_8192_SHA256,
            (OID_RSA | OID_RSA_SHA384, OID_SHA384) => &s::RSA_PKCS1_2048_8192_SHA384,
            (OID_RSA | OID_RSA_SHA512, OID_SHA512) => &s::RSA_PKCS1_2048_8192_SHA512,
            _ => return false,
        }
    } else if kind == OID_EC_KEY {
        match (param, sig_oid, digest_oid) {
            (OID_P256, OID_ECDSA_SHA256 | OID_EC_KEY, OID_SHA256) => &s::ECDSA_P256_SHA256_ASN1,
            (OID_P384, OID_ECDSA_SHA384 | OID_EC_KEY, OID_SHA384) => &s::ECDSA_P384_SHA384_ASN1,
            _ => return false,
        }
    } else {
        return false;
    };
    UnparsedPublicKey::new(alg, bits).verify(data, sig).is_ok()
}

/// A PKCS #7 SignedData (DER) whose one signer's signature over its content verifies: (the content, the signer's
/// certificate, the certificates the SignedData carries). `detached` is the content when the SignedData carries none
/// (content it carries is what was signed, and wins); the signer's certificate is one the SignedData carries or
/// one of `known`. Whom the signer is, and its chain, are the caller's to check. SC-1f's AWS identity documents use it
/// too.
pub(crate) fn pkcs7_signed(der: &[u8], detached: Option<&[u8]>, known: &[Cert]) -> Option<(Vec<u8>, Cert, Vec<Cert>)> {
    let info = one(der).filter(|p| p.tag == 0x30)?;
    let f = parts(info.value)?;
    if f.len() != 2 || f[0].tag != 0x06 || f[0].value != OID_SIGNED_DATA || f[1].tag != 0xa0 {
        return None;
    }
    let sd = one(f[1].value).filter(|p| p.tag == 0x30)?;
    let s = parts(sd.value)?;
    // version, digestAlgorithms, encapContentInfo, [0] certificates, [1] crls, signerInfos
    let encap = s.get(2).filter(|p| p.tag == 0x30)?;
    let e = parts(encap.value)?;
    if e.first().map(|o| o.value) != Some(OID_DATA) {
        return None;
    }
    let content = match (e.get(1), detached) {
        (Some(explicit), _) => octets(&one(explicit.value).filter(|_| explicit.tag == 0xa0)?)?,
        (None, Some(d)) => d.to_vec(),
        (None, None) => return None,
    };
    let certs: Vec<Cert> = s.iter().find(|p| p.tag == 0xa0).map(|p| parts(p.value).unwrap_or_default().iter().filter_map(|c| Cert::from_der(c.raw)).collect()).unwrap_or_default();
    let signers = s.last().filter(|p| p.tag == 0x31).and_then(|p| parts(p.value))?;
    let [signer] = signers.as_slice() else { return None };
    let si = parts(signer.value)?;
    // version, sid, digestAlgorithm, [0] signedAttrs?, signatureAlgorithm, signature, [1] unsignedAttrs?
    let sid = si.get(1)?;
    let named_digest = si.get(2).and_then(alg_oid)?;
    // Azure's IMDS names the digest with the signature algorithm (sha256WithRSAEncryption); its hash is the digest.
    let digest_oid: &[u8] = match named_digest.as_slice() {
        OID_RSA_SHA256 | OID_ECDSA_SHA256 => OID_SHA256,
        OID_RSA_SHA384 | OID_ECDSA_SHA384 => OID_SHA384,
        OID_RSA_SHA512 => OID_SHA512,
        other => other,
    };
    let (attrs, rest) = match si.get(3) {
        Some(p) if p.tag == 0xa0 => (Some(p), &si[4..]),
        _ => (None, si.get(3..).unwrap_or_default()),
    };
    let sig_oid = rest.first().and_then(alg_oid)?;
    let sig = rest.get(1).filter(|p| p.tag == 0x04).map(|p| p.value)?;
    let leaf = match sid.tag {
        0x30 => {
            let ias = parts(sid.value)?;
            let (issuer, serial) = (ias.first()?, ias.get(1).filter(|p| p.tag == 0x02)?);
            certs.iter().chain(known).find(|c| c.issuer == issuer.raw && c.serial == int_hex(serial.value))
        }
        0x80 => certs.iter().chain(known).find(|c| c.ski.as_deref() == Some(sid.value)),
        _ => None,
    }?
    .clone();
    let signed_data: Vec<u8> = match attrs {
        Some(a) => {
            let mut has_digest = false;
            for attr in parts(a.value)? {
                let ap = parts(attr.value)?;
                let (oid, values) = (ap.first()?.value, ap.get(1)?);
                let value = one(values.value)?;
                if oid == OID_MESSAGE_DIGEST {
                    if value.tag != 0x04 || Some(value.value.to_vec()) != digest(digest_oid, &content) {
                        return None;
                    }
                    has_digest = true;
                } else if oid == OID_CONTENT_TYPE && (value.tag != 0x06 || value.value != OID_DATA) {
                    return None;
                }
            }
            if !has_digest {
                return None;
            }
            // the signature covers the attributes as an explicit SET OF
            let mut d = a.raw.to_vec();
            d[0] = 0x31;
            d
        }
        None => content.clone(),
    };
    signature_ok(&leaf.spki, digest_oid, &sig_oid, &signed_data, sig).then_some((content, leaf, certs))
}

/// The signed content of a PKCS #7 SignedData whose one signer chains to `trust` and is the IMDS signing name.
fn signed_content(der: &[u8], trust: &Trust, now: i64) -> Result<Vec<u8>, String> {
    let (content, leaf, certs) = pkcs7_signed(der, None, &[]).ok_or(NOT_AZURE)?;
    let named = leaf.names.dns.iter().any(|n| n == IMDS_NAME || n.strip_suffix(IMDS_NAME).is_some_and(|p| p.ends_with('.') && p.len() > 1));
    let chain: Vec<&Cert> = certs.iter().filter(|c| c.ca).chain(trust.intermediates.iter()).collect();
    if !named || !chains(&leaf, &chain, &trust.roots, now) {
        return Err(NOT_AZURE.into());
    }
    Ok(content)
}

/// A CA that may sign at `now`: CA true, keyCertSign when it says, in date.
fn may_sign(ca: &Cert, now: i64) -> bool {
    ca.ca && ca.key_cert_sign != Some(false) && ca.valid_at(now)
}

/// The IMDS signer chains to a root of `attest_ca`: directly, or through one issuing CA (Azure's TLS issuing CAs sit
/// right under the root).
fn chains(leaf: &Cert, intermediates: &[&Cert], roots: &[Cert], now: i64) -> bool {
    if leaf.ca || !leaf.valid_at(now) {
        return false;
    }
    roots.iter().filter(|r| may_sign(r, now)).any(|root| leaf.issued_by(root) || (root.path_len.is_none_or(|n| n >= 1) && intermediates.iter().any(|i| i.spki != root.spki && may_sign(i, now) && i.issued_by(root) && leaf.issued_by(i))))
}

/// IMDS's `timeStamp` time: `MM/dd/yy HH:mm:ss -0000` (UTC), as unix seconds.
fn imds_time(s: &str) -> Option<i64> {
    let (date, rest) = s.trim().split_once(' ')?;
    let (time, zone) = rest.split_once(' ').unwrap_or((rest, "-0000"));
    if !matches!(zone, "-0000" | "+0000") {
        return None;
    }
    let d: Vec<u32> = date.split('/').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let t: Vec<i64> = time.split(':').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let ([mo, day, yy], [h, mi, sec]) = (d.as_slice(), t.as_slice()) else { return None };
    if !(1..=12).contains(mo) || !(1..=31).contains(day) || *h > 23 || *mi > 59 || *sec > 60 {
        return None;
    }
    let year = 2000 + i64::from(*yy % 100);
    Some(crate::meet_json::days_from_civil(year, *mo, *day) * 86_400 + h * 3600 + mi * 60 + sec)
}

/// Verify an IMDS attested document (`signature` of the IMDS answer, base64 PKCS #7) for `nonce` at `now`.
pub fn verify_document(document_b64: &str, nonce: &str, trust: &Trust, now: i64) -> Result<Attested, String> {
    if document_b64.len() > DOCUMENT_MAX * 2 {
        return Err(NOT_AZURE.into());
    }
    let compact: String = document_b64.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let der = crate::meet_json::b64_strict(&compact).ok_or(NOT_AZURE)?;
    let content = signed_content(&der, trust, now)?;
    let doc: Value = serde_json::from_slice(&content).map_err(|_| NOT_AZURE.to_string())?;
    if doc.get("nonce").and_then(Value::as_str) != Some(nonce) {
        return Err(WRONG_NONCE.into());
    }
    let ts = &doc["timeStamp"];
    let created = ts.get("createdOn").and_then(Value::as_str).and_then(imds_time).ok_or(NOT_AZURE)?;
    let expires = ts.get("expiresOn").and_then(Value::as_str).and_then(imds_time).ok_or(NOT_AZURE)?;
    if now > expires || created > now + 300 {
        return Err(DOCUMENT_OLD.into());
    }
    let vm_id = doc.get("vmId").and_then(Value::as_str).filter(|v| v.len() == 36).ok_or(NOT_AZURE)?.to_lowercase();
    let subscription = doc.get("subscriptionId").and_then(Value::as_str).ok_or(NOT_AZURE)?.to_lowercase();
    Ok(Attested { vm_id, subscription })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::capacity_policy::tests::{scale_set, SUB};
    use crate::meet_tls::testpki::{tlv as t, Ca, Key};
    use std::collections::VecDeque;

    pub(crate) const VM: &str = "a1b2c3d4-0000-4000-8000-00000000abcd";

    /// IMDS's time format.
    pub(crate) fn imds(secs: i64) -> String {
        let (y, m, d) = crate::meet_json::civil(secs.div_euclid(86_400));
        let s = secs.rem_euclid(86_400);
        format!("{m:02}/{d:02}/{:02} {:02}:{:02}:{:02} -0000", y % 100, s / 3600, s / 60 % 60, s % 60)
    }

    /// A test CA standing in for Azure's: a root, an issuing CA with pathLen 0 and a metadata.azure.com signer.
    pub(crate) struct AzureCa {
        pub root: Ca,
        pub issuing: Ca,
        pub signer: Key,
        pub leaf: Vec<u8>,
    }

    impl AzureCa {
        pub(crate) fn new() -> AzureCa {
            let now = crate::meet_json::now() as i64;
            let root = Ca::new("Test Azure Root G2");
            let issuing = root.sub("Test Azure TLS Issuing CA", now - 86_400, now + 365 * 86_400);
            let signer = Key::new();
            let leaf = issuing.leaf(&[0x31, 0x07], IMDS_NAME, None, &[], &signer, false);
            AzureCa { root, issuing, signer, leaf }
        }

        pub(crate) fn trust(&self) -> Trust {
            Trust::from_pem(format!("{}{}", self.root.pem(), self.issuing.pem()).as_bytes()).unwrap()
        }

        /// The base64 PKCS #7 IMDS would answer: SignedData over `doc` with signed attributes, signed by `key`
        /// (with `cert` named as the signer).
        pub(crate) fn document_by(&self, doc: &Value, key: &Key, cert: &[u8]) -> String {
            crate::meet_json::b64(&signed_data(&serde_json::to_vec(doc).unwrap(), key, cert, true, true))
        }

        pub(crate) fn document(&self, doc: &Value) -> String {
            self.document_by(doc, &self.signer, &self.leaf)
        }
    }

    /// A PKCS #7 SignedData (DER) over `content` with signed attributes, signed by `key` with `cert` named as the
    /// signer; `cert` carried in it when `embed`, `content` carried when `attached`.
    pub(crate) fn signed_data(content: &[u8], key: &Key, cert: &[u8], embed: bool, attached: bool) -> Vec<u8> {
        signed_data_as(content, &|d| key.sign(d), cert, &t(0x30, &t(0x06, OID_SHA256)), &t(0x30, &t(0x06, OID_ECDSA_SHA256)), embed, attached)
    }

    /// `signed_data` signed by `sign` (over the SHA-256 message digest attribute), the SignerInfo naming `digest_alg`
    /// and `sig_alg` (DER AlgorithmIdentifiers) and the SignedData's digestAlgorithms listing `digest_alg`.
    fn signed_data_as(content: &[u8], sign: &dyn Fn(&[u8]) -> Vec<u8>, cert: &[u8], digest_alg: &[u8], sig_alg: &[u8], embed: bool, attached: bool) -> Vec<u8> {
        let c = Cert::from_der(cert).unwrap();
        let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, content);
        let attrs = [t(0x30, &[t(0x06, OID_CONTENT_TYPE), t(0x31, &t(0x06, OID_DATA))].concat()), t(0x30, &[t(0x06, OID_MESSAGE_DIGEST), t(0x31, &t(0x04, digest.as_ref()))].concat())].concat();
        let sig = sign(&t(0x31, &attrs));
        // the serial's INTEGER: Cert keeps it as hex without leading zeros
        let even = if c.serial.len() % 2 == 1 { format!("0{}", c.serial) } else { c.serial.clone() };
        let mut sbytes = crate::fleet_wire::unhex(&even).unwrap();
        if sbytes[0] & 0x80 != 0 {
            sbytes.insert(0, 0);
        }
        let signer_info = t(0x30, &[t(0x02, &[1]), t(0x30, &[c.issuer.clone(), t(0x02, &sbytes)].concat()), digest_alg.to_vec(), t(0xa0, &attrs), sig_alg.to_vec(), t(0x04, &sig)].concat());
        let encap = if attached { t(0x30, &[t(0x06, OID_DATA), t(0xa0, &t(0x04, content))].concat()) } else { t(0x30, &t(0x06, OID_DATA)) };
        let certs = if embed { t(0xa0, cert) } else { Vec::new() };
        let signed = t(0x30, &[t(0x02, &[1]), t(0x31, digest_alg), encap, certs, t(0x31, &signer_info)].concat());
        t(0x30, &[t(0x06, OID_SIGNED_DATA), t(0xa0, &signed)].concat())
    }

    pub(crate) fn doc(nonce: &str, vm: &str, sub: &str, now: i64) -> Value {
        json!({"licenseType": "", "nonce": nonce, "plan": {"name": "", "product": "", "publisher": ""}, "sku": "22_04-lts-gen2",
            "subscriptionId": sub, "timeStamp": {"createdOn": imds(now - 5), "expiresOn": imds(now + 6 * 3600)}, "vmId": vm})
    }

    #[test]
    fn a_good_document_verifies_and_bad_ones_are_refused() {
        let now = crate::meet_json::now() as i64;
        let az = AzureCa::new();
        let trust = az.trust();
        let good = az.document(&doc("0123456789", VM, SUB, now));
        assert_eq!(verify_document(&good, "0123456789", &trust, now), Ok(Attested { vm_id: VM.into(), subscription: SUB.into() }));
        // another nonce
        assert_eq!(verify_document(&good, "9999999999", &trust, now), Err(WRONG_NONCE.into()));
        // expired
        assert_eq!(verify_document(&good, "0123456789", &trust, now + 7 * 3600), Err(DOCUMENT_OLD.into()));
        // signed by a key that is not the certificate's
        let forged = az.document_by(&doc("0123456789", VM, SUB, now), &Key::new(), &az.leaf);
        assert_eq!(verify_document(&forged, "0123456789", &trust, now), Err(NOT_AZURE.into()));
        // a signer of another CA, named metadata.azure.com
        let other = AzureCa::new();
        assert_eq!(verify_document(&other.document(&doc("0123456789", VM, SUB, now)), "0123456789", &trust, now), Err(NOT_AZURE.into()));
        // the right CA but another name
        let key = Key::new();
        let wrong_name = az.issuing.leaf(&[0x31, 0x08], "metadata.azure.com.evil.test", None, &[], &key, false);
        assert_eq!(verify_document(&az.document_by(&doc("0123456789", VM, SUB, now), &key, &wrong_name), "0123456789", &trust, now), Err(NOT_AZURE.into()));
        // a regional signer name passes
        let regional = az.issuing.leaf(&[0x31, 0x09], "eastus.metadata.azure.com", None, &[], &key, false);
        assert!(verify_document(&az.document_by(&doc("0123456789", VM, SUB, now), &key, &regional), "0123456789", &trust, now).is_ok());
        // a changed content byte fails the message digest
        let mut der = crate::meet_json::b64_strict(&good).unwrap();
        let at = der.windows(VM.len()).position(|w| w == VM.as_bytes()).unwrap();
        der[at] = b'b';
        assert_eq!(verify_document(&crate::meet_json::b64(&der), "0123456789", &trust, now), Err(NOT_AZURE.into()));
        // without the issuing CA in attest_ca the chain does not reach the root
        let root_only = Trust::from_pem(az.root.pem().as_bytes()).unwrap();
        assert_eq!(verify_document(&good, "0123456789", &root_only, now), Err(NOT_AZURE.into()));
        assert!(Trust::from_pem(az.issuing.pem().as_bytes()).is_err(), "attest_ca needs the root");
        assert_eq!(imds_time("11/30/20 21:19:24 -0000"), Some(1_606_771_164));
    }

    /// The layout of a real IMDS document (SC-1d Azure run): an RSA signer whose SignerInfo names its digest
    /// algorithm with the signature OID sha256WithRSAEncryption (NULL parameters), signatureAlgorithm rsaEncryption.
    #[test]
    fn a_document_in_azures_real_layout_verifies() {
        let now = crate::meet_json::now() as i64;
        let az = AzureCa::new();
        let trust = az.trust();
        let rsa = crate::fleet_x509::RsaKey::generate_3072().unwrap();
        let leaf = az.issuing.leaf_spki(&[0x31, 0x0a], IMDS_NAME, None, &[], &rsa.spki(), false, now - 3600, now + 90 * 86_400);
        let content = serde_json::to_vec(&doc("0123456789", VM, SUB, now)).unwrap();
        let alg = |oid: &[u8]| t(0x30, &[t(0x06, oid), t(0x05, &[])].concat());
        let sign = |d: &[u8]| rsa.sign(d).unwrap();
        let ok = Ok(Attested { vm_id: VM.into(), subscription: SUB.into() });
        for sig_alg in [OID_RSA, OID_RSA_SHA256] {
            let real = signed_data_as(&content, &sign, &leaf, &alg(OID_RSA_SHA256), &alg(sig_alg), true, true);
            assert_eq!(verify_document(&crate::meet_json::b64(&real), "0123456789", &trust, now), ok);
        }
        // the plain SHA-256 OID with the same RSA signer
        let plain = signed_data_as(&content, &sign, &leaf, &alg(OID_SHA256), &alg(OID_RSA), true, true);
        assert_eq!(verify_document(&crate::meet_json::b64(&plain), "0123456789", &trust, now), ok);
        // a digest algorithm naming another hash than the message digest's is still refused
        let other = signed_data_as(&content, &sign, &leaf, &alg(OID_RSA_SHA384), &alg(OID_RSA), true, true);
        assert_eq!(verify_document(&crate::meet_json::b64(&other), "0123456789", &trust, now), Err(NOT_AZURE.into()));
    }

    /// A fake ARM: canned answers in order, every request recorded.
    #[derive(Default)]
    pub(crate) struct FakeArm {
        pub answers: Mutex<VecDeque<(u16, Value)>>,
        pub requests: Mutex<Vec<(String, String, String, Option<Value>)>>,
    }

    impl Transport for FakeArm {
        fn send(&self, method: &str, host: &str, path: &str, _headers: &[(&str, String)], body: Option<&[u8]>) -> Result<(u16, Vec<u8>), String> {
            let body = body.map(|b| serde_json::from_slice(b).unwrap_or_else(|_| Value::from(String::from_utf8_lossy(b).into_owned())));
            self.requests.lock().push((method.into(), host.into(), path.into(), body));
            let (status, answer) = self.answers.lock().pop_front().ok_or("no canned answer")?;
            Ok((status, answer.to_string().into_bytes()))
        }
    }

    pub(crate) fn arm(fake: Arc<FakeArm>) -> Arm {
        let dir = crate::meet_tls::testpki::dir("azure");
        let token = dir.join("token");
        std::fs::write(&token, "eyJhbGciOiJSUzI1NiJ9.e30.sig\n").unwrap();
        let s = Settings { tenant: SUB.into(), client_id: "11111111-2222-3333-4444-555555555555".into(), token_file: token.to_string_lossy().into_owned(), attest_ca: "ca.pem".into() };
        Arm::new(s, fake)
    }

    pub(crate) fn token_answer() -> (u16, Value) {
        (200, json!({"token_type": "Bearer", "expires_in": 3599, "access_token": "arm-token"}))
    }

    pub(crate) fn vm_list(vm: &str, location: &str, power: &str) -> (u16, Value) {
        let set = scale_set("lucid-media-us-east");
        (200, json!({"value": [
            {"id": format!("{set}/virtualMachines/0"), "instanceId": "0", "location": location, "properties": {"vmId": "ffffffff-0000-4000-8000-000000000000", "provisioningState": "Succeeded", "instanceView": {"statuses": [{"code": "PowerState/running"}]}}},
            {"id": format!("{set}/virtualMachines/3"), "instanceId": "3", "location": location, "properties": {"vmId": vm, "provisioningState": "Succeeded", "instanceView": {"statuses": [{"code": "ProvisioningState/succeeded"}, {"code": power}]}}}]}))
    }

    #[test]
    fn the_adapter_resizes_and_deletes_through_arm_with_a_federated_token() {
        let fake = Arc::new(FakeArm::default());
        fake.answers.lock().extend([token_answer(), (200, json!({})), (202, Value::Null)]);
        let arm = arm(fake.clone());
        let policy = crate::capacity_policy::check(&crate::capacity_policy::tests::example(1_800_000_000)).unwrap();
        let a = Adapter { arm: &arm, policy: &policy, deadline: None };
        a.set_desired_count("us-east", "media", 5).unwrap();
        let set = scale_set("lucid-media-us-east");
        a.delete_instance("us-east", "media", &format!("{set}/virtualMachines/3")).unwrap();
        let reqs = fake.requests.lock().clone();
        // the token exchange: the assertion from the file, no secret
        let (m, host, path, body) = &reqs[0];
        assert_eq!((m.as_str(), host.as_str(), path.as_str()), ("POST", LOGIN_HOST, format!("/{SUB}/oauth2/v2.0/token").as_str()));
        let form = body.as_ref().unwrap().as_str().unwrap();
        assert!(form.contains("client_assertion=eyJhbGciOiJSUzI1NiJ9.e30.sig") && form.contains("client_assertion_type=urn%3Aietf%3Aparams%3Aoauth%3Aclient-assertion-type%3Ajwt-bearer"));
        assert!(form.contains("scope=https%3A%2F%2Fmanagement.azure.com%2F.default") && !form.contains("client_secret"));
        assert_eq!(reqs[1], ("PATCH".into(), ARM_HOST.into(), format!("{set}?api-version={API_VERSION}"), Some(json!({"sku": {"capacity": 5}}))));
        assert_eq!(reqs[2], ("POST".into(), ARM_HOST.into(), format!("{set}/delete?api-version={API_VERSION}"), Some(json!({"instanceIds": ["3"]}))));
        assert_eq!(reqs.len(), 3, "the token is cached");
        // an instance of another scale set is refused before any call
        assert!(matches!(a.delete_instance("us-east", "media", &format!("{}/virtualMachines/3", scale_set("other"))), Err(ProviderError::Failed(_))));
        assert!(matches!(a.set_desired_count("eu-onprem", "media", 2), Err(ProviderError::Failed(_))), "a manual region names no scale set");
        // past the tick's deadline no call goes out
        let late = Adapter { arm: &arm, policy: &policy, deadline: Some(std::time::Instant::now()) };
        assert_eq!(late.set_desired_count("us-east", "media", 6), Err(ProviderError::Failed(OUT_OF_TIME.into())));
        assert_eq!(fake.requests.lock().len(), 3);
    }

    #[test]
    fn refused_access_is_denied() {
        // ARM 403: denied
        let fake = Arc::new(FakeArm::default());
        fake.answers.lock().extend([token_answer(), (403, json!({"error": {"code": "AuthorizationFailed", "message": "no"}}))]);
        assert_eq!(arm(fake).set_capacity(&scale_set("s"), 3), Err(ProviderError::Denied("Azure refused access (403 AuthorizationFailed)".into())));
        // Entra refuses the federated token: denied
        let fake = Arc::new(FakeArm::default());
        fake.answers.lock().push_back((400, json!({"error": "invalid_client", "error_codes": [70021]})));
        assert_eq!(arm(fake).set_capacity(&scale_set("s"), 3), Err(ProviderError::Denied("Microsoft Entra ID refused the federated token (400 invalid_client)".into())));
        // a 500 is a failure, not a denial
        let fake = Arc::new(FakeArm::default());
        fake.answers.lock().extend([token_answer(), (500, json!({"error": {"code": "InternalError"}}))]);
        assert_eq!(arm(fake).set_capacity(&scale_set("s"), 3), Err(ProviderError::Failed("Azure answered 500 InternalError".into())));
        // no token file: denied, and nothing is sent
        let fake = Arc::new(FakeArm::default());
        let mut a = arm(fake.clone());
        a.settings.token_file = "/nonexistent/lucid-token".into();
        assert!(matches!(a.set_capacity(&scale_set("s"), 3), Err(ProviderError::Denied(_))));
        assert!(fake.requests.lock().is_empty());
    }

    #[test]
    fn find_vm_reads_power_state_and_follows_pages() {
        let fake = Arc::new(FakeArm::default());
        let set = scale_set("lucid-media-us-east");
        fake.answers.lock().extend([token_answer(), (200, json!({"value": [], "nextLink": format!("https://{ARM_HOST}{set}/virtualMachines?api-version={API_VERSION}&%24skiptoken=x")})), vm_list(VM, "eastus", "PowerState/running")]);
        let arm = arm(fake.clone());
        let vm = arm.find_vm(&set, VM).unwrap().unwrap();
        assert_eq!((vm.instance_id.as_str(), vm.location.as_str(), vm.running, vm.provisioned), ("3", "eastus", true, true));
        assert_eq!(vm.id, format!("{set}/virtualMachines/3"));
        assert!(fake.requests.lock()[1].2.contains("%24expand=instanceView"));
        assert!(fake.requests.lock()[2].2.contains("%24skiptoken=x"));
        fake.answers.lock().push_back(vm_list(VM, "eastus", "PowerState/deallocated"));
        assert!(!arm.find_vm(&set, VM).unwrap().unwrap().running);
        fake.answers.lock().push_back(vm_list("ffffffff-1111-4000-8000-000000000000", "eastus", "PowerState/running"));
        assert_eq!(arm.find_vm(&set, VM).unwrap(), None);
    }

    #[test]
    fn settings_are_checked() {
        let ok = json!({"tenant": SUB, "client_id": SUB, "token_file": "/run/lucid/azure-token", "attest_ca": "/etc/lucid-meet/azure-attest-ca.pem"});
        assert!(Settings::parse(&ok).is_ok());
        for bad in [json!({"tenant": SUB}), json!({"tenant": "x", "client_id": SUB, "token_file": "a", "attest_ca": "b"}), json!({"tenant": SUB, "client_id": SUB, "token_file": "a", "attest_ca": "b", "client_secret": "s"})] {
            assert!(Settings::parse(&bad).is_err(), "{bad}");
        }
    }
}
