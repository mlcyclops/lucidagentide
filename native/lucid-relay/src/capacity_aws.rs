// SC-1f (contract SC-1 revision 6, sections 2.3 and 3.3; section 12 P2 and P4): the `aws` provider adapter and the AWS
// instance attestation of automatic joins.
//
// Credentials (P4): no stored key. The relay reads the short-lived OIDC token the organization's own issuer writes to
// relay.json `aws.token_file` and exchanges it at AWS STS (`AssumeRoleWithWebIdentity`, an unsigned call, in the AWS
// region of the call) for temporary credentials of the role `aws.role_arn`, which trusts that issuer and subject and
// holds only the rights deploy/aws gives it (set the desired capacity of the named Auto Scaling groups, terminate their
// instances, describe instances). Every Auto Scaling and EC2 call is signed with AWS Signature Version 4. A refusal
// (STS 400, 401 or 403 for the token; 401 or 403 from the APIs) is `ProviderError::Denied`: the controller stops
// automatic mode and the console raises an alert.
//
// Every HTTP exchange goes through `capacity_azure::Transport`, so tests use a fake AWS; production uses its `Https`.
//
// Attestation (2.3, P2). An EC2 instance identity document carries no nonce, so a node joins with two proofs:
// 1. the identity document and its `rsa2048` PKCS #7 signature (both from IMDSv2), checked against AWS's public RSA
//    certificate for the region (relay.json `aws.attest_ca`): the account, region and instance id, signed by AWS;
// 2. an STS `GetCallerIdentity` request the node signs with its instance profile's temporary credentials (IMDSv2),
//    with the relay's nonce in the signed header `x-lucid-join-nonce`. The relay sends that request to STS in the
//    document's region itself; STS answers only when the signature over the nonce is good and less than 15 minutes
//    old, with the caller `arn:aws:sts::<account>:assumed-role/<role>/<instance id>`. EC2 names an instance profile's
//    session after its instance, and the node role (relay.json `aws.node_role`) trusts only ec2.amazonaws.com, so
//    only a process on that instance can make this proof, and only for this nonce, which the relay bound to the key
//    of the node's certificate request (meet_nodes).
// Then EC2 `DescribeInstances` with the relay's own credentials: the instance is in the policy's account and region,
// running, and a member of the policy's Auto Scaling group for the role (its `aws:autoscaling:groupName` tag, which only
// Auto Scaling sets). Each instance joins once (meet_nodes keeps them).

use parking_lot::Mutex;
use std::sync::Arc;

use crate::capacity_azure::{form_escape, read_token_file, Transport, OUT_OF_TIME};
use crate::capacity_controller::{Provider, ProviderError};
use crate::capacity_policy::{aws_account_ok, aws_region_ok, Policy};
use crate::meet_x509::Cert;

const ASG_VERSION: &str = "2011-01-01";
const EC2_VERSION: &str = "2016-11-15";
const STS_VERSION: &str = "2011-06-15";
const FORM: &str = "application/x-www-form-urlencoded; charset=utf-8";
/// Temporary credentials are renewed this long before they end.
const CREDS_EARLY: f64 = 300.0;
const SESSION_NAME: &str = "lucid-relay-capacity";
/// The node's GetCallerIdentity carries the relay's nonce in this signed header.
pub const NONCE_HEADER: &str = "x-lucid-join-nonce";
/// The headers a node's proof signs, exactly these.
pub const PROOF_SIGNED: &str = "content-type;host;x-amz-date;x-amz-security-token;x-lucid-join-nonce";
pub const PROOF_BODY: &str = "Action=GetCallerIdentity&Version=2011-06-15";
/// STS accepts a signature for 15 minutes; the relay asks no more.
const PROOF_SKEW: i64 = 900;
const DOCUMENT_MAX: usize = 16 * 1024;
const TOKEN_MAX: usize = 8 * 1024;

pub const NOT_AWS: &str = "the instance identity document is not signed by AWS";
pub const PROOF_BAD: &str = "the instance's proof of the join nonce does not verify";
pub const WRONG_ROLE: &str = "the proof is not from the node role of this instance";

/// relay.json `aws`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub role_arn: String,
    pub token_file: String,
    pub attest_ca: String,
    pub node_role: String,
}

/// `arn:<aws or aws-us-gov>:iam::<account>:role/<path and name>`.
fn role_arn_ok(s: &str) -> bool {
    let p: Vec<&str> = s.splitn(6, ':').collect();
    p.len() == 6
        && p[0] == "arn"
        && matches!(p[1], "aws" | "aws-us-gov")
        && p[2] == "iam"
        && p[3].is_empty()
        && aws_account_ok(p[4])
        && p[5].strip_prefix("role/").is_some_and(|n| (1..=512).contains(&n.len()) && n.bytes().all(|c| c.is_ascii_alphanumeric() || b"+=,.@_-/".contains(&c)))
}

/// An IAM role name: 1 to 64 of letters, digits and `+=,.@_-`.
fn role_name_ok(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphanumeric() || b"+=,.@_-".contains(&c))
}

impl Settings {
    pub fn parse(v: &serde_json::Value) -> Result<Settings, String> {
        let shape = "relay settings: aws must be {role_arn, token_file, attest_ca, node_role}";
        let o = v.as_object().ok_or(shape)?;
        if o.len() != 4 || ["role_arn", "token_file", "attest_ca", "node_role"].iter().any(|k| !o.get(*k).is_some_and(serde_json::Value::is_string)) {
            return Err(shape.into());
        }
        let s = |k: &str| o[k].as_str().unwrap_or_default().trim().to_string();
        let out = Settings { role_arn: s("role_arn"), token_file: s("token_file"), attest_ca: s("attest_ca"), node_role: s("node_role") };
        if !role_arn_ok(&out.role_arn) {
            return Err("relay settings: aws.role_arn must be an IAM role ARN (arn:aws:iam::<account>:role/<name>)".into());
        }
        if !role_name_ok(&out.node_role) {
            return Err("relay settings: aws.node_role must be the IAM role name of the nodes' instance profile".into());
        }
        if out.token_file.is_empty() || out.attest_ca.is_empty() {
            return Err(shape.into());
        }
        Ok(out)
    }

    /// The ARN partition of the role (`aws` or `aws-us-gov`).
    pub fn partition(&self) -> &str {
        self.role_arn.split(':').nth(1).unwrap_or("aws")
    }
}

/// AWS's public certificates for the instance identity documents' RSA-2048 signature (relay.json `aws.attest_ca`).
pub fn certs_from_pem(pem: &[u8]) -> Result<Vec<Cert>, String> {
    let certs: Vec<Cert> = crate::meet_x509::pem_blocks(pem, "CERTIFICATE").iter().filter_map(|(_, der)| Cert::from_der(der)).collect();
    if certs.is_empty() {
        return Err("relay settings: aws.attest_ca must hold AWS's public certificate of each region's instance identity signature".into());
    }
    Ok(certs)
}

// ── Signature Version 4 ───────────────────────────────────────────────────────────────────────────────────────

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    use aws_lc_rs::hmac;
    hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), data).as_ref().to_vec()
}

/// `YYYYMMDDTHHMMSSZ` of a unix time.
pub fn amz_date(secs: i64) -> String {
    let (y, m, d) = crate::meet_json::civil(secs.div_euclid(86_400));
    let t = secs.rem_euclid(86_400);
    format!("{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z", t / 3600, t / 60 % 60, t % 60)
}

/// The unix time of an `YYYYMMDDTHHMMSSZ`.
fn amz_time(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() != 16 || b[8] != b'T' || b[15] != b'Z' || !s[..8].bytes().chain(s[9..15].bytes()).all(|c| c.is_ascii_digit()) {
        return None;
    }
    let n = |r: std::ops::Range<usize>| s[r].parse::<i64>().ok();
    let (y, mo, d, h, mi, sec) = (n(0..4)?, n(4..6)?, n(6..8)?, n(9..11)?, n(11..13)?, n(13..15)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || sec > 60 {
        return None;
    }
    Some(crate::meet_json::days_from_civil(y, mo as u32, d as u32) * 86_400 + h * 3600 + mi * 60 + sec)
}

/// AWS Signature Version 4 (`AWS4-HMAC-SHA256`): the Authorization header of a request with `headers` (lower-case
/// names; `host` among them), all of them signed.
#[allow(clippy::too_many_arguments)]
pub fn sigv4(method: &str, path: &str, query: &str, headers: &[(&str, &str)], body: &[u8], region: &str, service: &str, key_id: &str, secret: &str, amz_date: &str) -> String {
    let mut h: Vec<(String, String)> = headers.iter().map(|(k, v)| (k.to_ascii_lowercase(), v.split_whitespace().collect::<Vec<_>>().join(" "))).collect();
    h.sort();
    let signed = h.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(";");
    let canonical_headers: String = h.iter().map(|(k, v)| format!("{k}:{v}\n")).collect();
    let canonical = format!("{method}\n{path}\n{query}\n{canonical_headers}\n{signed}\n{}", crate::codec::sha256_hex(body));
    let day = &amz_date[..8.min(amz_date.len())];
    let scope = format!("{day}/{region}/{service}/aws4_request");
    let to_sign = format!("AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}", crate::codec::sha256_hex(canonical.as_bytes()));
    let k = hmac(format!("AWS4{secret}").as_bytes(), day.as_bytes());
    let k = hmac(&k, region.as_bytes());
    let k = hmac(&k, service.as_bytes());
    let k = hmac(&k, b"aws4_request");
    let signature = crate::codec::hex(&hmac(&k, to_sign.as_bytes()));
    format!("AWS4-HMAC-SHA256 Credential={key_id}/{scope}, SignedHeaders={signed}, Signature={signature}")
}

// ── the query APIs' XML ───────────────────────────────────────────────────────────────────────────────────────

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// The inner text of each `<tag>...</tag>` in `xml`, in order (AWS writes these tags without attributes; blocks of one
/// name do not nest in the parts read here).
fn xml_blocks<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
    let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find(&open) {
        let after = &rest[i + open.len()..];
        let Some(j) = after.find(&close) else { break };
        out.push(&after[..j]);
        rest = &after[j + close.len()..];
    }
    out
}

/// The first `<tag>` text, unescaped and trimmed.
fn xml_text(xml: &str, tag: &str) -> Option<String> {
    xml_blocks(xml, tag).first().map(|t| unescape(t.trim()))
}

/// A short reason from an AWS error body (`<Code>`), for alerts and audit.
fn aws_reason(status: u16, body: &str) -> String {
    let code: String = xml_text(body, "Code").unwrap_or_default().chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')).take(80).collect();
    if code.is_empty() {
        format!("{status}")
    } else {
        format!("{status} {code}")
    }
}

// ── the client ────────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Clone)]
struct Creds {
    key_id: String,
    secret: String,
    token: String,
    until: f64,
}

/// One EC2 instance as DescribeInstances answers it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instance {
    pub id: String,
    /// The reservation's owner.
    pub account: String,
    pub zone: String,
    /// `pending`, `running`, `stopping`, `stopped`, `shutting-down` or `terminated`.
    pub state: String,
    /// The Auto Scaling group (`aws:autoscaling:groupName`); "" for none.
    pub group: String,
}

/// A node's STS GetCallerIdentity request, signed with its instance profile's credentials over the relay's nonce:
/// the `X-Amz-Date`, `X-Amz-Security-Token` and `Authorization` it signed with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proof {
    pub date: String,
    pub token: String,
    pub authorization: String,
}

/// An EC2 instance id.
pub fn instance_id_ok(s: &str) -> bool {
    s.strip_prefix("i-").is_some_and(|h| matches!(h.len(), 8 | 17) && h.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)))
}

/// The AWS client with its federated credentials.
pub struct Aws {
    settings: Settings,
    transport: Arc<dyn Transport>,
    creds: Mutex<Option<Creds>>,
}

impl Aws {
    pub fn new(settings: Settings, transport: Arc<dyn Transport>) -> Aws {
        Aws { settings, transport, creds: Mutex::new(None) }
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Temporary credentials of `role_arn` (cached until CREDS_EARLY before they end), from the federated token in
    /// `token_file`, at the STS endpoint of `region`.
    fn credentials(&self, region: &str, now: f64) -> Result<Creds, ProviderError> {
        if let Some(c) = self.creds.lock().as_ref().filter(|c| now < c.until) {
            return Ok(c.clone());
        }
        let token = read_token_file(&self.settings.token_file)?;
        let body = format!(
            "Action=AssumeRoleWithWebIdentity&Version={STS_VERSION}&RoleArn={}&RoleSessionName={SESSION_NAME}&DurationSeconds=3600&WebIdentityToken={}",
            form_escape(&self.settings.role_arn),
            form_escape(&token)
        );
        let host = format!("sts.{region}.amazonaws.com");
        let (status, answer) = self.transport.send("POST", &host, "/", &[("Content-Type", FORM.to_string())], Some(body.as_bytes())).map_err(ProviderError::Failed)?;
        let text = String::from_utf8_lossy(&answer);
        if matches!(status, 400 | 401 | 403) {
            return Err(ProviderError::Denied(format!("AWS STS refused the federated token ({})", aws_reason(status, &text))));
        }
        if status != 200 {
            return Err(ProviderError::Failed(format!("AWS STS answered {}", aws_reason(status, &text))));
        }
        let field = |t: &str| xml_text(&text, t).filter(|v| !v.is_empty()).ok_or_else(|| ProviderError::Failed("AWS STS answered no credentials".into()));
        let ends = xml_text(&text, "Expiration").and_then(|e| crate::meet_json::from_iso(&e)).unwrap_or(now + 900.0);
        let c = Creds { key_id: field("AccessKeyId")?, secret: field("SecretAccessKey")?, token: field("SessionToken")?, until: (ends - CREDS_EARLY).max(now + 30.0) };
        *self.creds.lock() = Some(c.clone());
        Ok(c)
    }

    /// One signed query API call (`Action` and its parameters as a form) to `<service>.<region>.amazonaws.com`: the
    /// answer's XML. 401 and 403 are Denied (and drop the credentials, as an expired token does).
    pub fn call(&self, service: &str, region: &str, params: &[(&str, &str)]) -> Result<String, ProviderError> {
        let now = crate::meet_json::now();
        let c = self.credentials(region, now)?;
        let body: String = params.iter().map(|(k, v)| format!("{}={}", form_escape(k), form_escape(v))).collect::<Vec<_>>().join("&");
        let host = format!("{service}.{region}.amazonaws.com");
        let date = amz_date(now as i64);
        let signed = [("content-type", FORM), ("host", host.as_str()), ("x-amz-date", date.as_str()), ("x-amz-security-token", c.token.as_str())];
        let authorization = sigv4("POST", "/", "", &signed, body.as_bytes(), region, service, &c.key_id, &c.secret, &date);
        let headers = [("Content-Type", FORM.to_string()), ("X-Amz-Date", date.clone()), ("X-Amz-Security-Token", c.token.clone()), ("Authorization", authorization)];
        let (status, answer) = self.transport.send("POST", &host, "/", &headers, Some(body.as_bytes())).map_err(ProviderError::Failed)?;
        let text = String::from_utf8_lossy(&answer).into_owned();
        match status {
            200 => Ok(text),
            401 | 403 => {
                *self.creds.lock() = None;
                Err(ProviderError::Denied(format!("AWS refused access ({})", aws_reason(status, &text))))
            }
            _ => {
                let reason = aws_reason(status, &text);
                if reason.ends_with("ExpiredToken") || reason.ends_with("InvalidClientTokenId") {
                    *self.creds.lock() = None;
                }
                Err(ProviderError::Failed(format!("AWS answered {reason}")))
            }
        }
    }

    /// Set an Auto Scaling group's desired capacity (its cooldown not honored: the controller keeps its own).
    pub fn set_desired_capacity(&self, region: &str, group: &str, count: u32) -> Result<(), ProviderError> {
        let n = count.to_string();
        self.call("autoscaling", region, &[("Action", "SetDesiredCapacity"), ("Version", ASG_VERSION), ("AutoScalingGroupName", group), ("DesiredCapacity", &n), ("HonorCooldown", "false")]).map(|_| ())
    }

    /// Terminate one instance of its Auto Scaling group, the group's desired capacity one lower.
    pub fn terminate(&self, region: &str, instance_id: &str) -> Result<(), ProviderError> {
        self.call("autoscaling", region, &[("Action", "TerminateInstanceInAutoScalingGroup"), ("Version", ASG_VERSION), ("InstanceId", instance_id), ("ShouldDecrementDesiredCapacity", "true")]).map(|_| ())
    }

    /// The instance as EC2 describes it; None when EC2 knows no such instance.
    pub fn find_instance(&self, region: &str, instance_id: &str) -> Result<Option<Instance>, ProviderError> {
        let xml = match self.call("ec2", region, &[("Action", "DescribeInstances"), ("Version", EC2_VERSION), ("InstanceId.1", instance_id)]) {
            Ok(x) => x,
            Err(ProviderError::Failed(w)) if w.contains("InvalidInstanceID") => return Ok(None),
            Err(e) => return Err(e),
        };
        if xml_text(&xml, "instanceId").as_deref() != Some(instance_id) {
            return Ok(None);
        }
        let mut group = String::new();
        for set in xml_blocks(&xml, "tagSet") {
            for item in xml_blocks(set, "item") {
                if xml_text(item, "key").as_deref() == Some("aws:autoscaling:groupName") {
                    group = xml_text(item, "value").unwrap_or_default();
                }
            }
        }
        Ok(Some(Instance {
            id: instance_id.to_string(),
            account: xml_text(&xml, "ownerId").unwrap_or_default(),
            zone: xml_blocks(&xml, "placement").first().and_then(|p| xml_text(p, "availabilityZone")).unwrap_or_default(),
            state: xml_blocks(&xml, "instanceState").first().and_then(|s| xml_text(s, "name")).unwrap_or_default(),
            group,
        }))
    }

    /// Send a node's signed GetCallerIdentity to STS in `region` with `nonce` in its header: the caller's ARN, or None
    /// when STS refuses it (a signature that does not cover this nonce, an old or tampered one).
    pub fn caller(&self, region: &str, proof: &Proof, nonce: &str) -> Result<Option<String>, ProviderError> {
        let host = format!("sts.{region}.amazonaws.com");
        let headers = [
            ("Content-Type", FORM.to_string()),
            ("X-Amz-Date", proof.date.clone()),
            ("X-Amz-Security-Token", proof.token.clone()),
            (NONCE_HEADER, nonce.to_string()),
            ("Authorization", proof.authorization.clone()),
        ];
        let (status, answer) = self.transport.send("POST", &host, "/", &headers, Some(PROOF_BODY.as_bytes())).map_err(ProviderError::Failed)?;
        match status {
            200 => Ok(xml_text(&String::from_utf8_lossy(&answer), "Arn")),
            400 | 401 | 403 => Ok(None),
            _ => Err(ProviderError::Failed(format!("AWS STS answered {}", aws_reason(status, &String::from_utf8_lossy(&answer))))),
        }
    }
}

/// The `aws` adapter (3.3): the policy's Auto Scaling group of each region and pool. With a `deadline`, a call past it
/// is not made (the controller's tick has its own time budget).
pub struct Adapter<'a> {
    pub aws: &'a Aws,
    pub policy: &'a Policy,
    pub deadline: Option<std::time::Instant>,
}

impl Adapter<'_> {
    /// The AWS region and the group of `role` in `region`.
    fn group(&self, region: &str, role: &str) -> Result<(&str, &str), ProviderError> {
        if self.deadline.is_some_and(|d| std::time::Instant::now() >= d) {
            return Err(ProviderError::Failed(OUT_OF_TIME.into()));
        }
        let a = self.policy.regions.get(region).and_then(|r| r.aws()).ok_or_else(|| ProviderError::Failed(format!("the policy names no AWS provider in {region}")))?;
        let g = a.groups.get(role).ok_or_else(|| ProviderError::Failed(format!("the policy names no {role} Auto Scaling group in {region}")))?;
        Ok((a.region.as_str(), g.as_str()))
    }
}

impl Provider for Adapter<'_> {
    fn set_desired_count(&self, region: &str, role: &str, count: u32) -> Result<(), ProviderError> {
        let (aws_region, group) = self.group(region, role)?;
        self.aws.set_desired_capacity(aws_region, group, count)
    }

    /// `instance` is `<Auto Scaling group>/<instance id>` as the join recorded it; the group must be the policy's.
    fn delete_instance(&self, region: &str, role: &str, instance: &str) -> Result<(), ProviderError> {
        let (aws_region, group) = self.group(region, role)?;
        let id = instance.split_once('/').filter(|(g, id)| *g == group && instance_id_ok(id)).map(|(_, id)| id).ok_or_else(|| ProviderError::Failed(format!("{instance} is not an instance of {group}")))?;
        self.aws.terminate(aws_region, id)
    }

    fn serves(&self, region: &str) -> bool {
        self.policy.regions.get(region).is_some_and(|r| r.aws().is_some())
    }
}

// ── the attestation ───────────────────────────────────────────────────────────────────────────────────────────

/// What a verified instance identity document says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub account: String,
    pub region: String,
    pub instance_id: String,
}

fn push_len(out: &mut Vec<u8>, n: usize) {
    if n < 0x80 {
        out.push(n as u8);
    } else {
        let bytes: Vec<u8> = n.to_be_bytes().iter().copied().skip_while(|b| *b == 0).collect();
        out.push(0x80 | bytes.len() as u8);
        out.extend(bytes);
    }
}

fn ber_one(d: &[u8], depth: usize) -> Option<(Vec<u8>, &[u8])> {
    if depth > 32 {
        return None;
    }
    let (&tag, d) = d.split_first()?;
    if tag & 0x1f == 0x1f {
        return None;
    }
    let (&l0, mut d) = d.split_first()?;
    let constructed = tag & 0x20 != 0;
    let mut value = Vec::new();
    let rest: &[u8];
    if l0 == 0x80 {
        if !constructed {
            return None;
        }
        loop {
            if let Some(r) = d.strip_prefix(&[0u8, 0][..]) {
                rest = r;
                break;
            }
            let (child, r) = ber_one(d, depth + 1)?;
            value.extend(child);
            d = r;
        }
    } else {
        let len = if l0 < 0x80 {
            l0 as usize
        } else {
            let n = (l0 & 0x7f) as usize;
            if n == 0 || n > 4 || d.len() < n {
                return None;
            }
            let l = d[..n].iter().fold(0usize, |a, b| (a << 8) | *b as usize);
            d = &d[n..];
            l
        };
        if d.len() < len {
            return None;
        }
        let (body, r) = d.split_at(len);
        rest = r;
        if constructed {
            let mut b = body;
            while !b.is_empty() {
                let (child, r) = ber_one(b, depth + 1)?;
                value.extend(child);
                b = r;
            }
        } else {
            value.extend_from_slice(body);
        }
    }
    let mut out = vec![tag];
    push_len(&mut out, value.len());
    out.extend(value);
    Some((out, rest))
}

/// BER with indefinite lengths (as the PKCS #7 IMDS serves is written) to definite, minimal lengths; primitive contents
/// are kept byte for byte, so DER parts (the signed attributes) stay as they were signed.
pub(crate) fn ber_to_der(d: &[u8]) -> Option<Vec<u8>> {
    let (out, rest) = ber_one(d, 0)?;
    rest.is_empty().then_some(out)
}

/// Verify an instance identity document: `document` (the document's bytes, base64) against `pkcs7` (IMDS's
/// `rsa2048`, base64 without the PEM lines), signed by one of `certs`, the region's public certificate pinned in
/// relay.json `aws.attest_ca` (a self-signed certificate AWS publishes; its key is what is trusted). The content the
/// PKCS #7 carries, when it carries one, is the document read.
pub fn verify_document(document_b64: &str, pkcs7_b64: &str, certs: &[Cert], now: i64) -> Result<Identity, String> {
    if document_b64.len() > DOCUMENT_MAX * 2 || pkcs7_b64.len() > DOCUMENT_MAX * 2 {
        return Err(NOT_AWS.into());
    }
    let compact = |s: &str| -> String { s.chars().filter(|c| !c.is_ascii_whitespace()).collect() };
    let document = crate::meet_json::b64_strict(&compact(document_b64)).ok_or(NOT_AWS)?;
    let ber = crate::meet_json::b64_strict(&compact(pkcs7_b64)).ok_or(NOT_AWS)?;
    let der = ber_to_der(&ber).ok_or(NOT_AWS)?;
    let (content, signer, _) = crate::capacity_azure::pkcs7_signed(&der, Some(&document), certs).ok_or(NOT_AWS)?;
    if !certs.iter().any(|c| c.spki == signer.spki) {
        return Err(NOT_AWS.into());
    }
    let doc: serde_json::Value = serde_json::from_slice(&content).map_err(|_| NOT_AWS.to_string())?;
    let text = |k: &str| doc.get(k).and_then(serde_json::Value::as_str).unwrap_or_default().to_string();
    let id = Identity { account: text("accountId"), region: text("region"), instance_id: text("instanceId") };
    if !aws_account_ok(&id.account) || !aws_region_ok(&id.region) || !instance_id_ok(&id.instance_id) {
        return Err(NOT_AWS.into());
    }
    // pendingTime: when the instance last started; never in the future
    let pending = doc.get("pendingTime").and_then(serde_json::Value::as_str).and_then(crate::meet_json::from_iso).ok_or(NOT_AWS)?;
    if pending > (now + 300) as f64 {
        return Err(NOT_AWS.into());
    }
    Ok(id)
}

/// The shape of a node's proof before it is sent to STS: an `AWS4-HMAC-SHA256` authorization for STS in `region`,
/// dated `date` (within 15 minutes of `now`), signing exactly PROOF_SIGNED.
pub fn check_proof(proof: &Proof, region: &str, now: i64) -> Result<(), String> {
    let bad = || PROOF_BAD.to_string();
    let t = amz_time(&proof.date).ok_or_else(bad)?;
    if (t - now).abs() > PROOF_SKEW {
        return Err(bad());
    }
    if proof.token.is_empty() || proof.token.len() > TOKEN_MAX || !proof.token.bytes().all(|c| c.is_ascii_graphic()) {
        return Err(bad());
    }
    let rest = proof.authorization.strip_prefix("AWS4-HMAC-SHA256 ").ok_or_else(bad)?;
    let mut credential = None;
    let mut signed = None;
    let mut signature = None;
    for part in rest.split(',') {
        let (k, v) = part.trim().split_once('=').ok_or_else(bad)?;
        match k {
            "Credential" => credential = Some(v),
            "SignedHeaders" => signed = Some(v),
            "Signature" => signature = Some(v),
            _ => return Err(bad()),
        }
    }
    let scope: Vec<&str> = credential.ok_or_else(bad)?.split('/').collect();
    let key_ok = |k: &str| (16..=128).contains(&k.len()) && k.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
    if scope.len() != 5 || !key_ok(scope[0]) || scope[1] != &proof.date[..8] || scope[2] != region || scope[3] != "sts" || scope[4] != "aws4_request" {
        return Err(bad());
    }
    if signed != Some(PROOF_SIGNED) || !signature.is_some_and(|s| crate::codec::lower_hex_ok(s, 64)) {
        return Err(bad());
    }
    Ok(())
}

/// The caller STS answered for an instance profile session of `node_role` on `instance_id` in `account`.
pub fn caller_ok(arn: &str, partition: &str, account: &str, node_role: &str, instance_id: &str) -> bool {
    arn == format!("arn:{partition}:sts::{account}:assumed-role/{node_role}/{instance_id}")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::capacity_policy::tests::{clouds, ACCOUNT};
    use crate::meet_tls::testpki::{Ca, Key};
    use std::collections::VecDeque;

    pub(crate) const INSTANCE: &str = "i-0123456789abcdef0";
    /// The instance role's temporary credentials the fake STS knows.
    pub(crate) const NODE_KEY: &str = "ASIAEXAMPLENODEKEY01";
    pub(crate) const NODE_SECRET: &str = "nodeSecretKeyExampleOnly/0123456789abcd";
    pub(crate) const NODE_TOKEN: &str = "IQoJb3JpZ2luX2VjEXAMPLESESSIONTOKEN";

    /// The AWS Signature Version 4 test suite's `get-vanilla` case.
    #[test]
    fn sigv4_matches_the_aws_test_suite() {
        let auth = sigv4("GET", "/", "", &[("host", "example.amazonaws.com"), ("x-amz-date", "20150830T123600Z")], b"", "us-east-1", "service", "AKIDEXAMPLE", "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY", "20150830T123600Z");
        assert_eq!(auth, "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/service/aws4_request, SignedHeaders=host;x-amz-date, Signature=5fa00fa31553b73ebf1942676e86291e8372ff2a2260956d9b8aae1d763fbf31");
        assert_eq!(amz_date(1_440_938_160), "20150830T123600Z");
        assert_eq!(amz_time("20150830T123600Z"), Some(1_440_938_160));
    }

    /// A fake AWS: canned (status, body) answers in order; every request kept with its headers.
    #[derive(Default)]
    pub(crate) struct FakeAws {
        pub answers: Mutex<VecDeque<(u16, String)>>,
        pub requests: Mutex<Vec<(String, String, Vec<(String, String)>, String)>>,
    }

    impl Transport for FakeAws {
        fn send(&self, method: &str, host: &str, _path: &str, headers: &[(&str, String)], body: Option<&[u8]>) -> Result<(u16, Vec<u8>), String> {
            let h = headers.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
            self.requests.lock().push((method.into(), host.into(), h, String::from_utf8_lossy(body.unwrap_or_default()).into_owned()));
            let (status, answer) = self.answers.lock().pop_front().ok_or("no canned answer")?;
            Ok((status, answer.into_bytes()))
        }
    }

    pub(crate) fn settings() -> Settings {
        let dir = crate::meet_tls::testpki::dir("aws");
        let token = dir.join("token");
        std::fs::write(&token, "eyJhbGciOiJSUzI1NiJ9.e30.sig\n").unwrap();
        Settings { role_arn: format!("arn:aws:iam::{ACCOUNT}:role/lucid-capacity"), token_file: token.to_string_lossy().into_owned(), attest_ca: "aws.pem".into(), node_role: "lucid-node".into() }
    }

    pub(crate) fn sts_answer() -> (u16, String) {
        (200, "<AssumeRoleWithWebIdentityResponse xmlns=\"https://sts.amazonaws.com/doc/2011-06-15/\"><AssumeRoleWithWebIdentityResult><Credentials><AccessKeyId>ASIARELAYKEY00000001</AccessKeyId><SecretAccessKey>relaySecret</SecretAccessKey><SessionToken>relayToken</SessionToken><Expiration>2099-01-01T00:00:00Z</Expiration></Credentials></AssumeRoleWithWebIdentityResult></AssumeRoleWithWebIdentityResponse>".into())
    }

    pub(crate) fn describe(id: &str, account: &str, zone: &str, state: &str, group: &str) -> (u16, String) {
        (200, format!("<DescribeInstancesResponse><reservationSet><item><reservationId>r-0abc</reservationId><ownerId>{account}</ownerId><groupSet/><instancesSet><item><instanceId>{id}</instanceId><imageId>ami-1</imageId><instanceState><code>16</code><name>{state}</name></instanceState><placement><availabilityZone>{zone}</availabilityZone><tenancy>default</tenancy></placement><networkInterfaceSet><item><networkInterfaceId>eni-1</networkInterfaceId><status>in-use</status></item></networkInterfaceSet><tagSet><item><key>Name</key><value>media</value></item><item><key>aws:autoscaling:groupName</key><value>{group}</value></item></tagSet></item></instancesSet></item></reservationSet></DescribeInstancesResponse>"))
    }

    fn header<'a>(h: &'a [(String, String)], k: &str) -> &'a str {
        h.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.as_str()).unwrap_or("")
    }

    #[test]
    fn the_adapter_sets_the_desired_capacity_and_terminates_with_a_federated_role() {
        let fake = Arc::new(FakeAws::default());
        fake.answers.lock().extend([sts_answer(), (200, "<SetDesiredCapacityResponse/>".into()), (200, "<TerminateInstanceInAutoScalingGroupResponse/>".into())]);
        let aws = Aws::new(settings(), fake.clone());
        let policy = crate::capacity_policy::check(&clouds(1_800_000_000)).unwrap();
        let a = Adapter { aws: &aws, policy: &policy, deadline: None };
        assert!(a.serves("us-west") && !a.serves("us-east") && !a.serves("us-central"));
        a.set_desired_count("us-west", "media", 5).unwrap();
        a.delete_instance("us-west", "media", &format!("lucid-us-west-media/{INSTANCE}")).unwrap();
        let reqs = fake.requests.lock().clone();
        // the federated token, no stored key, at STS in the policy's AWS region
        let (m, host, h, body) = &reqs[0];
        assert_eq!((m.as_str(), host.as_str()), ("POST", "sts.us-west-2.amazonaws.com"));
        assert!(body.starts_with("Action=AssumeRoleWithWebIdentity&Version=2011-06-15&RoleArn=arn%3Aaws%3Aiam%3A%3A123456789012%3Arole%2Flucid-capacity"), "{body}");
        assert!(body.ends_with("&WebIdentityToken=eyJhbGciOiJSUzI1NiJ9.e30.sig") && header(h, "Authorization").is_empty(), "{body}");
        // SetDesiredCapacity, signed for autoscaling in us-west-2 with the session token
        let (_, host, h, body) = &reqs[1];
        assert_eq!((host.as_str(), body.as_str()), ("autoscaling.us-west-2.amazonaws.com", "Action=SetDesiredCapacity&Version=2011-01-01&AutoScalingGroupName=lucid-us-west-media&DesiredCapacity=5&HonorCooldown=false"));
        let date = header(h, "X-Amz-Date");
        assert!(header(h, "Authorization").starts_with(&format!("AWS4-HMAC-SHA256 Credential=ASIARELAYKEY00000001/{}/us-west-2/autoscaling/aws4_request, SignedHeaders=content-type;host;x-amz-date;x-amz-security-token, Signature=", &date[..8])), "{h:?}");
        assert_eq!(header(h, "X-Amz-Security-Token"), "relayToken");
        // the signature is the one AWS computes over what was sent
        let want = sigv4("POST", "/", "", &[("content-type", FORM), ("host", host.as_str()), ("x-amz-date", date), ("x-amz-security-token", "relayToken")], body.as_bytes(), "us-west-2", "autoscaling", "ASIARELAYKEY00000001", "relaySecret", date);
        assert_eq!(header(h, "Authorization"), want);
        // the drained node's instance, the group's capacity one lower
        assert_eq!(reqs[2].3, format!("Action=TerminateInstanceInAutoScalingGroup&Version=2011-01-01&InstanceId={INSTANCE}&ShouldDecrementDesiredCapacity=true"));
        assert_eq!(reqs.len(), 3, "the credentials are cached");
        // an instance of another group, or not an instance id, is refused before any call
        assert!(matches!(a.delete_instance("us-west", "media", &format!("lucid-us-west-turn/{INSTANCE}")), Err(ProviderError::Failed(_))));
        assert!(matches!(a.delete_instance("us-west", "media", "lucid-us-west-media/i-xyz"), Err(ProviderError::Failed(_))));
        let late = Adapter { aws: &aws, policy: &policy, deadline: Some(std::time::Instant::now()) };
        assert_eq!(late.set_desired_count("us-west", "media", 6), Err(ProviderError::Failed(OUT_OF_TIME.into())));
        assert_eq!(fake.requests.lock().len(), 3);
    }

    #[test]
    fn refused_access_is_denied() {
        // the API refuses: denied, and the credentials are dropped
        let fake = Arc::new(FakeAws::default());
        fake.answers.lock().extend([sts_answer(), (403, "<ErrorResponse><Error><Type>Sender</Type><Code>AccessDenied</Code><Message>no</Message></Error></ErrorResponse>".into()), sts_answer(), (200, "<ok/>".into())]);
        let aws = Aws::new(settings(), fake.clone());
        assert_eq!(aws.set_desired_capacity("us-west-2", "g", 3), Err(ProviderError::Denied("AWS refused access (403 AccessDenied)".into())));
        aws.set_desired_capacity("us-west-2", "g", 3).unwrap();
        assert!(fake.requests.lock()[2].1.starts_with("sts."), "new credentials after a refusal");
        // STS refuses the federated token: denied
        let fake = Arc::new(FakeAws::default());
        fake.answers.lock().push_back((400, "<ErrorResponse><Error><Code>InvalidIdentityToken</Code></Error></ErrorResponse>".into()));
        assert_eq!(Aws::new(settings(), fake).set_desired_capacity("us-west-2", "g", 3), Err(ProviderError::Denied("AWS STS refused the federated token (400 InvalidIdentityToken)".into())));
        // a 500 is a failure
        let fake = Arc::new(FakeAws::default());
        fake.answers.lock().extend([sts_answer(), (500, "<Response><Errors><Error><Code>InternalError</Code></Error></Errors></Response>".into())]);
        assert_eq!(Aws::new(settings(), fake).terminate("us-west-2", INSTANCE), Err(ProviderError::Failed("AWS answered 500 InternalError".into())));
        // no token file: denied, nothing sent
        let fake = Arc::new(FakeAws::default());
        let mut s = settings();
        s.token_file = "/nonexistent/lucid-aws-token".into();
        assert!(matches!(Aws::new(s, fake.clone()).set_desired_capacity("us-west-2", "g", 3), Err(ProviderError::Denied(_))));
        assert!(fake.requests.lock().is_empty());
    }

    /// The controller scales an AWS pool in through the adapter: it drains the node, then removes it and terminates
    /// its instance with the group's capacity one lower.
    #[test]
    fn the_controller_drains_then_terminates_through_the_adapter() {
        use crate::capacity_controller::{Audit, Controller, Fleet, Input, Row};
        use serde_json::Value;
        #[derive(Default)]
        struct Book(Mutex<Vec<String>>);
        impl Fleet for Book {
            fn drain(&self, node: &str, _: f64) -> Result<(), String> {
                self.0.lock().push(format!("drain {node}"));
                Ok(())
            }
            fn remove(&self, node: &str) -> Result<(), String> {
                self.0.lock().push(format!("remove {node}"));
                Ok(())
            }
        }
        impl Audit for Book {
            fn audit(&self, action: &str, target: &str, _: Value) {
                self.0.lock().push(format!("{action} {target}"));
            }
        }
        let fake = Arc::new(FakeAws::default());
        let aws = Aws::new(settings(), fake.clone());
        let policy = crate::capacity_policy::check(&clouds(1_800_000_000)).unwrap();
        let a = Adapter { aws: &aws, policy: &policy, deadline: None };
        let row = |id: &str, role: &str, state: &str, load: f64, rooms: f64| Row { id: id.into(), role: role.into(), region: "us-west".into(), state: state.into(), load: Some(load), rooms: Some(rooms), instance: format!("lucid-us-west-{role}/i-0000000000000000{}", &id[1..]), stopped: false };
        let mut rows = vec![row("m1", "media", "serving", 0.1, 3.0), row("m2", "media", "serving", 0.1, 1.0), row("m3", "media", "serving", 0.1, 2.0), row("t1", "turn", "serving", 0.0, 0.0)];
        let (fleet, log) = (Book::default(), Book::default());
        let mut c = Controller::new(None);
        let t0 = 1_800_000_000.0;
        for m in 0..=30 {
            c.tick(&Input { policy: Some(&policy), rows: &rows, license_relays: 10, now: t0 + f64::from(m) * 60.0 }, &fleet, Some(&a), &log);
        }
        assert_eq!(*fleet.0.lock(), ["drain m2"], "the node with the fewest rooms drains first");
        assert!(fake.requests.lock().is_empty(), "nothing is terminated while it drains");
        rows[1].state = "draining".into();
        rows[1].rooms = Some(0.0);
        fake.answers.lock().extend([sts_answer(), (200, "<TerminateInstanceInAutoScalingGroupResponse/>".into())]);
        c.tick(&Input { policy: Some(&policy), rows: &rows, license_relays: 10, now: t0 + 31.0 * 60.0 }, &fleet, Some(&a), &log);
        assert_eq!(*fleet.0.lock(), ["drain m2", "remove m2"]);
        let reqs = fake.requests.lock().clone();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[1].3, "Action=TerminateInstanceInAutoScalingGroup&Version=2011-01-01&InstanceId=i-00000000000000002&ShouldDecrementDesiredCapacity=true");
        assert!(log.0.lock().iter().any(|l| l == "capacity.remove us-west/media"), "{:?}", log.0.lock());
        // a refusal stops automatic mode in that region
        let fake = Arc::new(FakeAws::default());
        fake.answers.lock().extend([sts_answer(), (403, "<ErrorResponse><Error><Code>AccessDenied</Code></Error></ErrorResponse>".into())]);
        let aws = Aws::new(settings(), fake.clone());
        let a = Adapter { aws: &aws, policy: &policy, deadline: None };
        let mut c = Controller::new(None);
        c.tick(&Input { policy: Some(&policy), rows: &[], license_relays: 10, now: t0 }, &fleet, Some(&a), &log);
        assert!(c.attention().iter().any(|(k, v)| *k == "capacity-denied" && v["region"] == "us-west" && v["reason"] == "AWS refused access (403 AccessDenied)"), "{:?}", c.attention());
        c.tick(&Input { policy: Some(&policy), rows: &[], license_relays: 10, now: t0 + 700.0 }, &fleet, Some(&a), &log);
        assert_eq!(fake.requests.lock().len(), 2, "no call while stopped");
    }

    /// A stand-in for AWS's public certificate of a region (a self-signed certificate; AWS signs with RSA, this key is
    /// P-256: the signature check is the same PKCS #7 path).
    pub(crate) struct AwsSigner {
        pub ca: Ca,
    }

    impl AwsSigner {
        pub(crate) fn new() -> AwsSigner {
            AwsSigner { ca: Ca::new("Test Amazon Web Services LLC") }
        }

        pub(crate) fn certs(&self) -> Vec<Cert> {
            certs_from_pem(self.ca.pem().as_bytes()).unwrap()
        }

        /// (document base64, rsa2048 base64) as IMDS serves them: the PKCS #7 in BER with indefinite outer lengths,
        /// without the signer's certificate, carrying the document.
        pub(crate) fn sign(&self, doc: &serde_json::Value, key: &Key) -> (String, String) {
            let content = serde_json::to_vec_pretty(doc).unwrap();
            let der = crate::capacity_azure::tests::signed_data(&content, key, &self.ca.der, false, true);
            // ContentInfo SEQUENCE { OID, [0] { SignedData } } with indefinite lengths
            let info = crate::der::tlv(&der).unwrap();
            let oid = crate::der::tlv(info.value).unwrap();
            let wrapped = crate::der::tlv(oid.rest).unwrap();
            let oid_raw = &info.value[..info.value.len() - oid.rest.len()];
            let ber = [&[0x30, 0x80][..], oid_raw, &[0xa0, 0x80], wrapped.value, &[0, 0, 0, 0]].concat();
            (crate::meet_json::b64(&content), crate::meet_json::b64(&ber))
        }
    }

    pub(crate) fn document(account: &str, region: &str, id: &str, now: i64) -> serde_json::Value {
        serde_json::json!({"accountId": account, "architecture": "x86_64", "availabilityZone": format!("{region}a"), "imageId": "ami-0abc", "instanceId": id,
            "instanceType": "c6i.2xlarge", "pendingTime": crate::meet_json::iso_utc(now - 60).replace("+00:00", "Z"), "privateIp": "10.50.1.4", "region": region, "version": "2017-09-30"})
    }

    #[test]
    fn identity_documents_verify_against_the_pinned_certificate() {
        let now = crate::meet_json::now() as i64;
        let aws = AwsSigner::new();
        let (doc, sig) = aws.sign(&document(ACCOUNT, "us-west-2", INSTANCE, now), &aws.ca.key);
        assert_eq!(verify_document(&doc, &sig, &aws.certs(), now), Ok(Identity { account: ACCOUNT.into(), region: "us-west-2".into(), instance_id: INSTANCE.into() }));
        // signed by another key under the same certificate's name, or a certificate not pinned
        let (_, forged) = aws.sign(&document(ACCOUNT, "us-west-2", INSTANCE, now), &Key::new());
        assert_eq!(verify_document(&doc, &forged, &aws.certs(), now), Err(NOT_AWS.into()));
        let other = AwsSigner::new();
        let (d2, s2) = other.sign(&document(ACCOUNT, "us-west-2", INSTANCE, now), &other.ca.key);
        assert_eq!(verify_document(&d2, &s2, &aws.certs(), now), Err(NOT_AWS.into()));
        // a changed byte of the carried document fails the digest
        let mut ber = crate::meet_json::b64_strict(&sig).unwrap();
        let at = ber.windows(INSTANCE.len()).position(|w| w == INSTANCE.as_bytes()).unwrap();
        ber[at + 2] = b'f';
        assert_eq!(verify_document(&doc, &crate::meet_json::b64(&ber), &aws.certs(), now), Err(NOT_AWS.into()));
        // an instance that started in the future, or a document without the fields
        let (d3, s3) = aws.sign(&document(ACCOUNT, "us-west-2", INSTANCE, now + 3600), &aws.ca.key);
        assert_eq!(verify_document(&d3, &s3, &aws.certs(), now), Err(NOT_AWS.into()));
        let (d4, s4) = aws.sign(&serde_json::json!({"instanceId": INSTANCE}), &aws.ca.key);
        assert_eq!(verify_document(&d4, &s4, &aws.certs(), now), Err(NOT_AWS.into()));
        assert!(certs_from_pem(b"nothing").is_err());
        // DER as it is, and a detached signature with the document beside it
        let der = crate::capacity_azure::tests::signed_data(&serde_json::to_vec(&document(ACCOUNT, "us-west-2", INSTANCE, now)).unwrap(), &aws.ca.key, &aws.ca.der, false, false);
        let detached_doc = crate::meet_json::b64(&serde_json::to_vec(&document(ACCOUNT, "us-west-2", INSTANCE, now)).unwrap());
        assert!(verify_document(&detached_doc, &crate::meet_json::b64(&der), &aws.certs(), now).is_ok());
        assert_eq!(ber_to_der(&[0x30, 0x80, 0x02, 0x01, 0x05, 0, 0]), Some(vec![0x30, 0x03, 0x02, 0x01, 0x05]));
        assert_eq!(ber_to_der(&[0x04, 0x80, 0, 0]), None, "a primitive element has no indefinite length");
    }

    /// A node's proof for `nonce`, signed with the instance role's credentials at `now`.
    pub(crate) fn proof(nonce: &str, region: &str, now: i64) -> Proof {
        let date = amz_date(now);
        let host = format!("sts.{region}.amazonaws.com");
        let signed = [("content-type", FORM), ("host", host.as_str()), ("x-amz-date", date.as_str()), ("x-amz-security-token", NODE_TOKEN), (NONCE_HEADER, nonce)];
        let authorization = sigv4("POST", "/", "", &signed, PROOF_BODY.as_bytes(), region, "sts", NODE_KEY, NODE_SECRET, &date);
        Proof { date, token: NODE_TOKEN.into(), authorization }
    }

    #[test]
    fn proofs_are_checked_before_they_go_to_sts() {
        let now = 1_800_000_000;
        let good = proof("0123456789", "us-west-2", now);
        assert_eq!(check_proof(&good, "us-west-2", now), Ok(()));
        assert_eq!(check_proof(&good, "us-east-1", now), Err(PROOF_BAD.into()), "signed for another region");
        assert_eq!(check_proof(&good, "us-west-2", now + 901), Err(PROOF_BAD.into()), "older than STS takes");
        let mut fewer = good.clone();
        fewer.authorization = fewer.authorization.replace(PROOF_SIGNED, "content-type;host;x-amz-date;x-amz-security-token");
        assert_eq!(check_proof(&fewer, "us-west-2", now), Err(PROOF_BAD.into()), "the nonce header must be signed");
        let mut other = good.clone();
        other.authorization = other.authorization.replace("/sts/", "/iam/");
        assert_eq!(check_proof(&other, "us-west-2", now), Err(PROOF_BAD.into()));
        let mut newline = good;
        newline.token.push('\n');
        assert_eq!(check_proof(&newline, "us-west-2", now), Err(PROOF_BAD.into()));
        assert!(caller_ok(&format!("arn:aws:sts::{ACCOUNT}:assumed-role/lucid-node/{INSTANCE}"), "aws", ACCOUNT, "lucid-node", INSTANCE));
        assert!(!caller_ok(&format!("arn:aws:sts::{ACCOUNT}:assumed-role/admin/{INSTANCE}"), "aws", ACCOUNT, "lucid-node", INSTANCE));
    }

    /// The relay sends the node's proof to STS exactly: the nonce header, the node's date, token and authorization.
    #[test]
    fn the_caller_lookup_forwards_the_proof_and_reads_the_arn() {
        let fake = Arc::new(FakeAws::default());
        let arn = format!("arn:aws:sts::{ACCOUNT}:assumed-role/lucid-node/{INSTANCE}");
        fake.answers.lock().extend([
            (200, format!("<GetCallerIdentityResponse><GetCallerIdentityResult><Arn>{arn}</Arn><UserId>AROAEXAMPLE:{INSTANCE}</UserId><Account>{ACCOUNT}</Account></GetCallerIdentityResult></GetCallerIdentityResponse>")),
            (403, "<ErrorResponse><Error><Code>SignatureDoesNotMatch</Code></Error></ErrorResponse>".into()),
            (503, "<ErrorResponse><Error><Code>ServiceUnavailable</Code></Error></ErrorResponse>".into()),
        ]);
        let aws = Aws::new(settings(), fake.clone());
        let p = proof("0123456789", "us-west-2", 1_800_000_000);
        assert_eq!(aws.caller("us-west-2", &p, "0123456789"), Ok(Some(arn)));
        let (m, host, h, body) = fake.requests.lock()[0].clone();
        assert_eq!((m.as_str(), host.as_str(), body.as_str()), ("POST", "sts.us-west-2.amazonaws.com", PROOF_BODY));
        assert_eq!((header(&h, "X-Lucid-Join-Nonce"), header(&h, "Authorization"), header(&h, "X-Amz-Security-Token")), ("0123456789", p.authorization.as_str(), NODE_TOKEN));
        assert_eq!(aws.caller("us-west-2", &p, "0123456789"), Ok(None));
        assert!(matches!(aws.caller("us-west-2", &p, "0123456789"), Err(ProviderError::Failed(_))));
    }

    #[test]
    fn describe_instances_reads_state_zone_owner_and_group() {
        let fake = Arc::new(FakeAws::default());
        fake.answers.lock().extend([sts_answer(), describe(INSTANCE, ACCOUNT, "us-west-2b", "running", "lucid-us-west-media"), (400, "<Response><Errors><Error><Code>InvalidInstanceID.NotFound</Code></Error></Errors></Response>".into())]);
        let aws = Aws::new(settings(), fake.clone());
        let i = aws.find_instance("us-west-2", INSTANCE).unwrap().unwrap();
        assert_eq!(i, Instance { id: INSTANCE.into(), account: ACCOUNT.into(), zone: "us-west-2b".into(), state: "running".into(), group: "lucid-us-west-media".into() });
        assert_eq!(fake.requests.lock()[1].3, format!("Action=DescribeInstances&Version=2016-11-15&InstanceId.1={INSTANCE}"));
        assert_eq!(aws.find_instance("us-west-2", INSTANCE), Ok(None));
    }

    #[test]
    fn settings_are_checked() {
        let ok = serde_json::json!({"role_arn": format!("arn:aws:iam::{ACCOUNT}:role/lucid/lucid-capacity"), "token_file": "/run/lucid/aws-token", "attest_ca": "/etc/lucid-meet/aws-identity.pem", "node_role": "lucid-node"});
        let s = Settings::parse(&ok).unwrap();
        assert_eq!(s.partition(), "aws");
        for bad in [
            serde_json::json!({"role_arn": "arn:aws:iam::1:role/x", "token_file": "a", "attest_ca": "b", "node_role": "n"}),
            serde_json::json!({"role_arn": format!("arn:aws:iam::{ACCOUNT}:user/x"), "token_file": "a", "attest_ca": "b", "node_role": "n"}),
            serde_json::json!({"role_arn": format!("arn:aws:iam::{ACCOUNT}:role/x"), "token_file": "a", "attest_ca": "b", "node_role": "n", "secret_access_key": "s"}),
            serde_json::json!({"role_arn": format!("arn:aws:iam::{ACCOUNT}:role/x"), "token_file": "a", "attest_ca": "b", "node_role": "bad role"}),
        ] {
            assert!(Settings::parse(&bad).is_err(), "{bad}");
        }
        assert!(instance_id_ok("i-0123abcd") && instance_id_ok(INSTANCE) && !instance_id_ok("i-0123ABCD") && !instance_id_ok("vol-0123abcd"));
    }
}
