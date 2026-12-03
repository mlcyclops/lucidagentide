// SC-1f (contract SC-1 revision 6, sections 2.3 and 3.3; section 12 P2 and P4): the `gcp` provider adapter and the
// Google Cloud instance attestation of automatic joins.
//
// Credentials (P4): no key file. The relay reads the short-lived OIDC token the organization's own issuer writes to
// relay.json `gcp.token_file`, exchanges it at the Security Token Service (`sts.googleapis.com/v1/token`, workload
// identity federation, the pool provider `gcp.audience`) for a federated token, and with that impersonates the service
// account `gcp.service_account` (`iamcredentials.googleapis.com ... :generateAccessToken`), which holds only the rights
// deploy/gcp gives it (resize and delete instances of the named managed instance groups, list their instances, read
// instances). A refusal (STS 400, 401 or 403 for the token; 401 or 403 from IAM credentials or Compute Engine) is
// `ProviderError::Denied`: the controller stops automatic mode and the console raises an alert.
//
// Every HTTP exchange goes through `capacity_azure::Transport`, so tests use a fake Google; production uses its `Https`.
//
// Attestation (2.3, P2): the node asks the metadata server for its instance identity token with the audience
// `<nodes_public>/v1/nodes/join?nonce=<nonce>` and `format=full` (a JWT signed by Google, RS256, with the instance's
// project, zone, id and name under `google.compute_engine`, which only the metadata server of that instance issues).
// The relay checks the signature against Google's published keys (`www.googleapis.com/oauth2/v3/certs`), the issuer,
// the audience (its own nonce URL: the nonce, bound to the key of the node's certificate request, cannot be moved to
// another token), the token's time, the policy's project and region, then reads the instance through Compute Engine
// (`instances.get`: running, the same id) and the policy's managed instance group for the role
// (`listManagedInstances`: a member). Each instance id joins once (meet_nodes keeps them).

use parking_lot::Mutex;
use serde_json::{json, Value};
use std::sync::Arc;

use crate::capacity_azure::{form_escape, read_token_file, Transport, OUT_OF_TIME};
use crate::capacity_controller::{Provider, ProviderError};
use crate::capacity_policy::{gce_name_ok, gcp_project_ok, gcp_zone_in, Policy};

pub const STS_HOST: &str = "sts.googleapis.com";
pub const IAM_HOST: &str = "iamcredentials.googleapis.com";
pub const COMPUTE_HOST: &str = "compute.googleapis.com";
pub const KEYS_HOST: &str = "www.googleapis.com";
pub const KEYS_PATH: &str = "/oauth2/v3/certs";
const SCOPE: &str = "https://www.googleapis.com/auth/cloud-platform";
/// A token is renewed this long before it ends.
const TOKEN_EARLY: f64 = 300.0;
/// Google's keys are read again after an hour, or for a key id not seen (at most once a minute).
const KEYS_FOR: f64 = 3600.0;
const KEYS_AGAIN: f64 = 60.0;
/// Pages of a group's instance list read at most.
const PAGES_MAX: usize = 20;
/// The metadata server's identity tokens last one hour.
const TOKEN_LIFE_MAX: i64 = 3600 + 300;

pub const NOT_GOOGLE: &str = "the instance identity token is not signed by Google";
pub const WRONG_AUDIENCE: &str = "the instance identity token is not for this relay's join nonce";
pub const TOKEN_OLD: &str = "the instance identity token has expired";
pub const NOT_GCE: &str = "the instance identity token names no Compute Engine instance (format=full)";

/// relay.json `gcp`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub audience: String,
    pub service_account: String,
    pub token_file: String,
}

/// `//iam.googleapis.com/projects/<number>/locations/global/workloadIdentityPools/<pool>/providers/<provider>`.
fn audience_ok(s: &str) -> bool {
    let p: Vec<&str> = s.split('/').collect();
    let id_ok = |x: &str| (4..=32).contains(&x.len()) && x.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-');
    p.len() == 11
        && p[0].is_empty()
        && p[1].is_empty()
        && p[2] == "iam.googleapis.com"
        && p[3] == "projects"
        && (1..=20).contains(&p[4].len())
        && p[4].bytes().all(|c| c.is_ascii_digit())
        && p[5] == "locations"
        && p[6] == "global"
        && p[7] == "workloadIdentityPools"
        && id_ok(p[8])
        && p[9] == "providers"
        && id_ok(p[10])
}

/// `<name>@<project>.iam.gserviceaccount.com`.
fn service_account_ok(s: &str) -> bool {
    s.split_once('@').is_some_and(|(name, domain)| {
        (6..=30).contains(&name.len()) && name.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-') && domain.strip_suffix(".iam.gserviceaccount.com").is_some_and(gcp_project_ok)
    })
}

impl Settings {
    pub fn parse(v: &Value) -> Result<Settings, String> {
        let shape = "relay settings: gcp must be {audience, service_account, token_file}";
        let o = v.as_object().ok_or(shape)?;
        if o.len() != 3 || ["audience", "service_account", "token_file"].iter().any(|k| !o.get(*k).is_some_and(Value::is_string)) {
            return Err(shape.into());
        }
        let s = |k: &str| o[k].as_str().unwrap_or_default().trim().to_string();
        let out = Settings { audience: s("audience"), service_account: s("service_account"), token_file: s("token_file") };
        if !audience_ok(&out.audience) {
            return Err("relay settings: gcp.audience must be the workload identity pool provider (//iam.googleapis.com/projects/<number>/locations/global/workloadIdentityPools/<pool>/providers/<provider>)".into());
        }
        if !service_account_ok(&out.service_account) {
            return Err("relay settings: gcp.service_account must be a service account email (<name>@<project>.iam.gserviceaccount.com)".into());
        }
        if out.token_file.is_empty() {
            return Err(shape.into());
        }
        Ok(out)
    }
}

/// A short reason from a Google error body (`error.status`, else `error`), for alerts and audit.
fn google_reason(status: u16, body: &[u8]) -> String {
    let v: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let code = v.get("error").and_then(|e| e.get("status").and_then(Value::as_str).or_else(|| e.as_str())).unwrap_or("");
    let code: String = code.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')).take(80).collect();
    if code.is_empty() {
        format!("{status}")
    } else {
        format!("{status} {code}")
    }
}

/// One Compute Engine instance as `instances.get` answers it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instance {
    /// The instance id (decimal).
    pub id: String,
    pub name: String,
    /// The zone's name (the last part of its URL).
    pub zone: String,
    /// `PROVISIONING`, `STAGING`, `RUNNING`, `STOPPING`, `STOPPED`, `SUSPENDED` or `TERMINATED`.
    pub status: String,
}

/// The Google Cloud client with its federated credentials and Google's token keys.
pub struct Google {
    settings: Settings,
    transport: Arc<dyn Transport>,
    token: Mutex<Option<(String, f64)>>,
    /// Google's signing keys (JWKS `keys`) and when they were read.
    keys: Mutex<(Vec<Value>, f64)>,
}

impl Google {
    pub fn new(settings: Settings, transport: Arc<dyn Transport>) -> Google {
        Google { settings, transport, token: Mutex::new(None), keys: Mutex::new((Vec::new(), f64::NEG_INFINITY)) }
    }

    /// An access token of the service account (cached until TOKEN_EARLY before it ends): the federated token from
    /// STS, then the service account's token from IAM credentials.
    fn access_token(&self, now: f64) -> Result<String, ProviderError> {
        if let Some((t, until)) = self.token.lock().as_ref() {
            if now < *until {
                return Ok(t.clone());
            }
        }
        let subject = read_token_file(&self.settings.token_file)?;
        let body = format!(
            "grant_type={}&audience={}&scope={}&requested_token_type={}&subject_token_type={}&subject_token={}",
            form_escape("urn:ietf:params:oauth:grant-type:token-exchange"),
            form_escape(&self.settings.audience),
            form_escape(SCOPE),
            form_escape("urn:ietf:params:oauth:token-type:access_token"),
            form_escape("urn:ietf:params:oauth:token-type:jwt"),
            form_escape(&subject)
        );
        let headers = [("Content-Type", "application/x-www-form-urlencoded".to_string()), ("Accept", "application/json".to_string())];
        let (status, answer) = self.transport.send("POST", STS_HOST, "/v1/token", &headers, Some(body.as_bytes())).map_err(ProviderError::Failed)?;
        if matches!(status, 400 | 401 | 403) {
            return Err(ProviderError::Denied(format!("Google Cloud STS refused the federated token ({})", google_reason(status, &answer))));
        }
        if status != 200 {
            return Err(ProviderError::Failed(format!("Google Cloud STS answered {}", google_reason(status, &answer))));
        }
        let v: Value = serde_json::from_slice(&answer).unwrap_or(Value::Null);
        let federated = v.get("access_token").and_then(Value::as_str).filter(|t| !t.is_empty()).ok_or_else(|| ProviderError::Failed("Google Cloud STS answered no access token".into()))?;
        let path = format!("/v1/projects/-/serviceAccounts/{}:generateAccessToken", form_escape(&self.settings.service_account));
        let ask = json!({"scope": [SCOPE], "lifetime": "3600s"}).to_string();
        let headers = [("Authorization", format!("Bearer {federated}")), ("Content-Type", "application/json".to_string()), ("Accept", "application/json".to_string())];
        let (status, answer) = self.transport.send("POST", IAM_HOST, &path, &headers, Some(ask.as_bytes())).map_err(ProviderError::Failed)?;
        if matches!(status, 401 | 403) {
            return Err(ProviderError::Denied(format!("Google Cloud refused to impersonate {} ({})", self.settings.service_account, google_reason(status, &answer))));
        }
        if status != 200 {
            return Err(ProviderError::Failed(format!("Google Cloud IAM credentials answered {}", google_reason(status, &answer))));
        }
        let v: Value = serde_json::from_slice(&answer).unwrap_or(Value::Null);
        let token = v.get("accessToken").and_then(Value::as_str).filter(|t| !t.is_empty()).ok_or_else(|| ProviderError::Failed("Google Cloud IAM credentials answered no access token".into()))?;
        let ends = v.get("expireTime").and_then(Value::as_str).and_then(crate::meet_json::from_iso).unwrap_or(now + 600.0);
        *self.token.lock() = Some((token.to_string(), (ends - TOKEN_EARLY).max(now + 30.0)));
        Ok(token.to_string())
    }

    /// One Compute Engine request (`path` under `/compute/v1/`); 401 and 403 are Denied (a 401 also drops the token).
    /// None for 404.
    pub fn request(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Option<Value>, ProviderError> {
        let token = self.access_token(crate::meet_json::now())?;
        // a POST without a body still says so (Content-Length: 0)
        let bytes = body.map(|b| b.to_string().into_bytes()).or_else(|| (method == "POST").then(Vec::new));
        let mut headers = vec![("Authorization", format!("Bearer {token}")), ("Accept", "application/json".to_string())];
        if body.is_some() {
            headers.push(("Content-Type", "application/json".to_string()));
        }
        let (status, answer) = self.transport.send(method, COMPUTE_HOST, &format!("/compute/v1/{path}"), &headers, bytes.as_deref()).map_err(ProviderError::Failed)?;
        match status {
            200..=204 => Ok(Some(serde_json::from_slice(&answer).unwrap_or(Value::Null))),
            404 => Ok(None),
            401 | 403 => {
                if status == 401 {
                    *self.token.lock() = None;
                }
                Err(ProviderError::Denied(format!("Google Cloud refused access ({})", google_reason(status, &answer))))
            }
            _ => Err(ProviderError::Failed(format!("Google Cloud answered {}", google_reason(status, &answer)))),
        }
    }

    /// Resize a managed instance group (`group`: its path as the policy names it).
    pub fn resize(&self, group: &str, count: u32) -> Result<(), ProviderError> {
        self.request("POST", &format!("{group}/resize?size={count}"), None)?.map(|_| ()).ok_or_else(|| ProviderError::Failed(format!("Google Cloud knows no group {group}")))
    }

    /// Delete one instance of a managed instance group (its target size drops by one); `instance` is
    /// `zones/<zone>/instances/<name>`.
    pub fn delete_instance(&self, group: &str, instance: &str) -> Result<(), ProviderError> {
        self.request("POST", &format!("{group}/deleteInstances"), Some(&json!({"instances": [instance]})))?.map(|_| ()).ok_or_else(|| ProviderError::Failed(format!("Google Cloud knows no group {group}")))
    }

    /// `instances.get`; None when there is no such instance.
    pub fn find_instance(&self, project: &str, zone: &str, name: &str) -> Result<Option<Instance>, ProviderError> {
        let Some(v) = self.request("GET", &format!("projects/{project}/zones/{zone}/instances/{name}"), None)? else { return Ok(None) };
        let text = |k: &str| v.get(k).and_then(|x| x.as_str().map(str::to_string).or_else(|| x.as_u64().map(|n| n.to_string()))).unwrap_or_default();
        Ok(Some(Instance { id: text("id"), name: text("name"), zone: text("zone").rsplit('/').next().unwrap_or_default().to_string(), status: text("status") }))
    }

    /// Whether the group lists the instance `id` among its managed instances (`listManagedInstances`, every page).
    pub fn group_has(&self, group: &str, id: &str) -> Result<bool, ProviderError> {
        let mut path = format!("{group}/listManagedInstances?maxResults=500");
        for _ in 0..PAGES_MAX {
            let Some(page) = self.request("POST", &path, None)? else { return Ok(false) };
            let listed = page.get("managedInstances").and_then(Value::as_array).into_iter().flatten().any(|m| m.get("id").and_then(|x| x.as_str().map(str::to_string).or_else(|| x.as_u64().map(|n| n.to_string()))).as_deref() == Some(id));
            if listed {
                return Ok(true);
            }
            match page.get("nextPageToken").and_then(Value::as_str).filter(|t| !t.is_empty()) {
                Some(next) => path = format!("{group}/listManagedInstances?maxResults=500&pageToken={}", form_escape(next)),
                None => return Ok(false),
            }
        }
        Err(ProviderError::Failed("the managed instance group lists too many instances".into()))
    }

    /// Google's token signing keys, read again after KEYS_FOR or when `kid` is not among them (at most once a minute).
    pub fn keys(&self, kid: &str, now: f64) -> Result<Vec<Value>, ProviderError> {
        {
            let k = self.keys.lock();
            let known = k.0.iter().any(|j| j.get("kid").and_then(Value::as_str) == Some(kid));
            if (known && now < k.1 + KEYS_FOR) || now < k.1 + KEYS_AGAIN {
                return Ok(k.0.clone());
            }
        }
        let (status, answer) = self.transport.send("GET", KEYS_HOST, KEYS_PATH, &[("Accept", "application/json".to_string())], None).map_err(ProviderError::Failed)?;
        if status != 200 {
            return Err(ProviderError::Failed(format!("Google's token keys answered {status}")));
        }
        let v: Value = serde_json::from_slice(&answer).map_err(|_| ProviderError::Failed("Google's token keys are not JSON".into()))?;
        let keys = v.get("keys").and_then(Value::as_array).cloned().unwrap_or_default();
        *self.keys.lock() = (keys.clone(), now);
        Ok(keys)
    }
}

/// The `gcp` adapter (3.3): the policy's managed instance group of each region and pool. With a `deadline`, a call past
/// it is not made (the controller's tick has its own time budget).
pub struct Adapter<'a> {
    pub google: &'a Google,
    pub policy: &'a Policy,
    pub deadline: Option<std::time::Instant>,
}

impl Adapter<'_> {
    /// The policy's project, region and group of `role` in `region`.
    fn group(&self, region: &str, role: &str) -> Result<(&str, &str, &str), ProviderError> {
        if self.deadline.is_some_and(|d| std::time::Instant::now() >= d) {
            return Err(ProviderError::Failed(OUT_OF_TIME.into()));
        }
        let g = self.policy.regions.get(region).and_then(|r| r.gcp()).ok_or_else(|| ProviderError::Failed(format!("the policy names no Google Cloud provider in {region}")))?;
        let group = g.groups.get(role).ok_or_else(|| ProviderError::Failed(format!("the policy names no {role} managed instance group in {region}")))?;
        Ok((g.project.as_str(), g.region.as_str(), group.as_str()))
    }
}

impl Provider for Adapter<'_> {
    fn set_desired_count(&self, region: &str, role: &str, count: u32) -> Result<(), ProviderError> {
        let (_, _, group) = self.group(region, role)?;
        self.google.resize(group, count)
    }

    /// `instance` is `projects/<project>/zones/<zone>/instances/<name>` as the join recorded it: in the policy's
    /// project and a zone of the group (a zonal group's own zone, a regional group's region).
    fn delete_instance(&self, region: &str, role: &str, instance: &str) -> Result<(), ProviderError> {
        let (project, gregion, group) = self.group(region, role)?;
        let p: Vec<&str> = instance.split('/').collect();
        let zone_ok = |z: &str| match group.split('/').nth(2) {
            Some("zones") => group.split('/').nth(3) == Some(z),
            _ => gcp_zone_in(z, gregion),
        };
        if p.len() != 6 || p[0] != "projects" || p[1] != project || p[2] != "zones" || !zone_ok(p[3]) || p[4] != "instances" || !gce_name_ok(p[5]) {
            return Err(ProviderError::Failed(format!("{instance} is not an instance of {group}")));
        }
        self.google.delete_instance(group, &format!("zones/{}/instances/{}", p[3], p[5]))
    }

    fn serves(&self, region: &str) -> bool {
        self.policy.regions.get(region).is_some_and(|r| r.gcp().is_some())
    }
}

// ── the instance identity token ───────────────────────────────────────────────────────────────────────────────

/// What a verified instance identity token says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub project: String,
    pub zone: String,
    pub instance_id: String,
    pub instance_name: String,
}

/// The audience a node asks its identity token for: the relay's nonce URL.
pub fn audience(nodes_public: &str, nonce: &str) -> String {
    format!("{}/v1/nodes/join?nonce={nonce}", nodes_public.trim_end_matches('/'))
}

/// Verify an instance identity token (`format=full`) for `audience` at `now` against Google's `keys` (JWKS).
pub fn verify_identity_token(token: &str, audience: &str, keys: &[Value], now: i64) -> Result<Identity, String> {
    use crate::api_token::{parse_jwk, parse_jws, verify_signature, Alg};
    let jws = parse_jws(token.trim()).ok_or(NOT_GOOGLE)?;
    if jws.header.get("alg").and_then(Value::as_str) != Some("RS256") {
        return Err(NOT_GOOGLE.into());
    }
    let kid = jws.header.get("kid").and_then(Value::as_str).ok_or(NOT_GOOGLE)?;
    let key = keys.iter().find(|k| k.get("kid").and_then(Value::as_str) == Some(kid)).and_then(|k| parse_jwk(k, 2048)).ok_or(NOT_GOOGLE)?;
    if !verify_signature(&key, Alg::Rs256, jws.signing_input.as_bytes(), &jws.signature) {
        return Err(NOT_GOOGLE.into());
    }
    let c = &jws.claims;
    if !matches!(c.get("iss").and_then(Value::as_str), Some("https://accounts.google.com" | "accounts.google.com")) {
        return Err(NOT_GOOGLE.into());
    }
    if c.get("aud").and_then(Value::as_str) != Some(audience) {
        return Err(WRONG_AUDIENCE.into());
    }
    let (iat, exp) = (c.get("iat").and_then(Value::as_i64).ok_or(NOT_GOOGLE)?, c.get("exp").and_then(Value::as_i64).ok_or(NOT_GOOGLE)?);
    if now >= exp || iat > now + 300 || exp - iat > TOKEN_LIFE_MAX {
        return Err(TOKEN_OLD.into());
    }
    let gce = c.get("google").and_then(|g| g.get("compute_engine")).ok_or(NOT_GCE)?;
    let text = |k: &str| gce.get(k).and_then(|x| x.as_str().map(str::to_string).or_else(|| x.as_u64().map(|n| n.to_string()))).unwrap_or_default();
    let id = Identity { project: text("project_id"), zone: text("zone"), instance_id: text("instance_id"), instance_name: text("instance_name") };
    if !gcp_project_ok(&id.project) || id.zone.is_empty() || !gce_name_ok(&id.instance_name) || id.instance_id.is_empty() || !id.instance_id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(NOT_GCE.into());
    }
    Ok(id)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::api_entra::testkey::Key;
    use crate::capacity_policy::tests::{clouds, mig, PROJECT};
    use std::collections::VecDeque;

    pub(crate) const INSTANCE_ID: &str = "4567890123456789012";
    pub(crate) const INSTANCE_NAME: &str = "lucid-us-central-media-x7k2";
    pub(crate) const PUBLIC: &str = "https://relay.example.org:8445";

    /// A fake Google: canned (status, body) answers in order; every request kept as (method, host, path, headers, body).
    #[derive(Default)]
    pub(crate) struct FakeGoogle {
        pub answers: Mutex<VecDeque<(u16, Value)>>,
        pub requests: Mutex<Vec<(String, String, String, Vec<(String, String)>, String)>>,
    }

    impl Transport for FakeGoogle {
        fn send(&self, method: &str, host: &str, path: &str, headers: &[(&str, String)], body: Option<&[u8]>) -> Result<(u16, Vec<u8>), String> {
            let h = headers.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
            self.requests.lock().push((method.into(), host.into(), path.into(), h, String::from_utf8_lossy(body.unwrap_or_default()).into_owned()));
            let (status, answer) = self.answers.lock().pop_front().ok_or("no canned answer")?;
            Ok((status, answer.to_string().into_bytes()))
        }
    }

    pub(crate) fn settings() -> Settings {
        let dir = crate::meet_tls::testpki::dir("gcp");
        let token = dir.join("token");
        std::fs::write(&token, "eyJhbGciOiJSUzI1NiJ9.e30.sig\n").unwrap();
        Settings {
            audience: "//iam.googleapis.com/projects/123456789/locations/global/workloadIdentityPools/lucid-relay/providers/acme-issuer".into(),
            service_account: format!("lucid-capacity@{PROJECT}.iam.gserviceaccount.com"),
            token_file: token.to_string_lossy().into_owned(),
        }
    }

    /// STS's and IAM credentials' answers, in order.
    pub(crate) fn token_answers() -> [(u16, Value); 2] {
        [
            (200, json!({"access_token": "federated", "issued_token_type": "urn:ietf:params:oauth:token-type:access_token", "token_type": "Bearer", "expires_in": 3600})),
            (200, json!({"accessToken": "sa-token", "expireTime": "2099-01-01T00:00:00Z"})),
        ]
    }

    pub(crate) fn instance(id: &str, status: &str) -> (u16, Value) {
        (200, json!({"kind": "compute#instance", "id": id, "name": INSTANCE_NAME, "zone": format!("https://www.googleapis.com/compute/v1/projects/{PROJECT}/zones/us-east1-b"), "status": status}))
    }

    pub(crate) fn managed(ids: &[&str], next: Option<&str>) -> (u16, Value) {
        let list: Vec<Value> = ids.iter().map(|id| json!({"instance": format!("https://www.googleapis.com/compute/v1/projects/{PROJECT}/zones/us-east1-b/instances/n{id}"), "id": id, "instanceStatus": "RUNNING", "currentAction": "NONE"})).collect();
        match next {
            Some(t) => (200, json!({"managedInstances": list, "nextPageToken": t})),
            None => (200, json!({"managedInstances": list})),
        }
    }

    fn header<'a>(h: &'a [(String, String)], k: &str) -> &'a str {
        h.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.as_str()).unwrap_or("")
    }

    #[test]
    fn the_adapter_resizes_and_deletes_with_a_federated_service_account() {
        let fake = Arc::new(FakeGoogle::default());
        fake.answers.lock().extend(token_answers());
        fake.answers.lock().extend([(200, json!({"kind": "compute#operation"})), (200, json!({"kind": "compute#operation"}))]);
        let google = Google::new(settings(), fake.clone());
        let policy = crate::capacity_policy::check(&clouds(1_800_000_000)).unwrap();
        let a = Adapter { google: &google, policy: &policy, deadline: None };
        assert!(a.serves("us-central") && !a.serves("us-west") && !a.serves("us-east"));
        a.set_desired_count("us-central", "media", 4).unwrap();
        a.delete_instance("us-central", "media", &format!("projects/{PROJECT}/zones/us-east1-b/instances/{INSTANCE_NAME}")).unwrap();
        let reqs = fake.requests.lock().clone();
        // the token exchange: the federated token from the file, no key
        let (m, host, path, h, body) = &reqs[0];
        assert_eq!((m.as_str(), host.as_str(), path.as_str()), ("POST", STS_HOST, "/v1/token"));
        assert!(body.contains("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Atoken-exchange") && body.contains("subject_token=eyJhbGciOiJSUzI1NiJ9.e30.sig") && body.contains("audience=%2F%2Fiam.googleapis.com%2Fprojects%2F123456789%2F"), "{body}");
        assert!(header(h, "Authorization").is_empty());
        // the service account impersonated with the federated token
        let (_, host, path, h, body) = &reqs[1];
        assert_eq!((host.as_str(), path.as_str()), (IAM_HOST, format!("/v1/projects/-/serviceAccounts/lucid-capacity%40{PROJECT}.iam.gserviceaccount.com:generateAccessToken").as_str()));
        assert_eq!((header(h, "Authorization"), serde_json::from_str::<Value>(body).unwrap()), ("Bearer federated", json!({"scope": [SCOPE], "lifetime": "3600s"})));
        // resize, then deleteInstances (the target size one lower), with the service account's token
        let (m, host, path, h, body) = &reqs[2];
        assert_eq!((m.as_str(), host.as_str(), path.clone(), header(h, "Authorization"), body.as_str()), ("POST", COMPUTE_HOST, format!("/compute/v1/{}/resize?size=4", mig("lucid-us-central-media")), "Bearer sa-token", ""));
        let (_, _, path, _, body) = &reqs[3];
        assert_eq!(path.clone(), format!("/compute/v1/{}/deleteInstances", mig("lucid-us-central-media")));
        assert_eq!(serde_json::from_str::<Value>(body).unwrap(), json!({"instances": [format!("zones/us-east1-b/instances/{INSTANCE_NAME}")]}));
        assert_eq!(reqs.len(), 4, "the token is cached");
        // an instance in another project or region is refused before any call
        assert!(matches!(a.delete_instance("us-central", "media", &format!("projects/other-project/zones/us-east1-b/instances/{INSTANCE_NAME}")), Err(ProviderError::Failed(_))));
        assert!(matches!(a.delete_instance("us-central", "media", &format!("projects/{PROJECT}/zones/us-west1-b/instances/{INSTANCE_NAME}")), Err(ProviderError::Failed(_))));
        let late = Adapter { google: &google, policy: &policy, deadline: Some(std::time::Instant::now()) };
        assert_eq!(late.set_desired_count("us-central", "media", 5), Err(ProviderError::Failed(OUT_OF_TIME.into())));
        assert_eq!(fake.requests.lock().len(), 4);
    }

    #[test]
    fn refused_access_is_denied() {
        // Compute Engine refuses: denied
        let fake = Arc::new(FakeGoogle::default());
        fake.answers.lock().extend(token_answers());
        fake.answers.lock().push_back((403, json!({"error": {"code": 403, "message": "Required 'compute.instanceGroupManagers.update' permission", "status": "PERMISSION_DENIED"}})));
        assert_eq!(Google::new(settings(), fake).resize(&mig("m"), 3), Err(ProviderError::Denied("Google Cloud refused access (403 PERMISSION_DENIED)".into())));
        // STS refuses the federated token: denied
        let fake = Arc::new(FakeGoogle::default());
        fake.answers.lock().push_back((400, json!({"error": "invalid_grant", "error_description": "The audience in the token does not match"})));
        assert_eq!(Google::new(settings(), fake).resize(&mig("m"), 3), Err(ProviderError::Denied("Google Cloud STS refused the federated token (400 invalid_grant)".into())));
        // the service account cannot be impersonated: denied
        let fake = Arc::new(FakeGoogle::default());
        fake.answers.lock().extend([token_answers()[0].clone(), (403, json!({"error": {"code": 403, "status": "PERMISSION_DENIED"}}))]);
        assert_eq!(Google::new(settings(), fake).resize(&mig("m"), 3), Err(ProviderError::Denied(format!("Google Cloud refused to impersonate lucid-capacity@{PROJECT}.iam.gserviceaccount.com (403 PERMISSION_DENIED)"))));
        // a 500 is a failure
        let fake = Arc::new(FakeGoogle::default());
        fake.answers.lock().extend(token_answers());
        fake.answers.lock().push_back((500, json!({"error": {"code": 500, "status": "INTERNAL"}})));
        assert_eq!(Google::new(settings(), fake).resize(&mig("m"), 3), Err(ProviderError::Failed("Google Cloud answered 500 INTERNAL".into())));
        // no token file: denied, nothing sent
        let fake = Arc::new(FakeGoogle::default());
        let mut s = settings();
        s.token_file = "/nonexistent/lucid-gcp-token".into();
        assert!(matches!(Google::new(s, fake.clone()).resize(&mig("m"), 3), Err(ProviderError::Denied(_))));
        assert!(fake.requests.lock().is_empty());
    }

    /// The controller scales a Google Cloud pool in through the adapter: drain first, then deleteInstances.
    #[test]
    fn the_controller_drains_then_deletes_through_the_adapter() {
        use crate::capacity_controller::{Audit, Controller, Fleet, Input, Row};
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
        let fake = Arc::new(FakeGoogle::default());
        let google = Google::new(settings(), fake.clone());
        let policy = crate::capacity_policy::check(&clouds(1_800_000_000)).unwrap();
        let a = Adapter { google: &google, policy: &policy, deadline: None };
        let row = |id: &str, role: &str, state: &str, rooms: f64| Row { id: id.into(), role: role.into(), region: "us-central".into(), state: state.into(), load: Some(0.1), rooms: Some(rooms), instance: format!("projects/{PROJECT}/zones/us-east1-c/instances/{id}"), stopped: false };
        let mut rows = vec![row("m1", "media", "serving", 3.0), row("m2", "media", "serving", 1.0), row("m3", "media", "serving", 2.0), row("t1", "turn", "serving", 0.0)];
        // the one TURN node idle, so its pool (at its minimum) stays as it is
        rows[3].load = Some(0.0);
        let (fleet, log) = (Book::default(), Book::default());
        let mut c = Controller::new(None);
        let t0 = 1_800_000_000.0;
        for m in 0..=30 {
            c.tick(&Input { policy: Some(&policy), rows: &rows, license_relays: 10, now: t0 + f64::from(m) * 60.0 }, &fleet, Some(&a), &log);
        }
        assert_eq!(*fleet.0.lock(), ["drain m2"]);
        assert!(fake.requests.lock().is_empty());
        rows[1].state = "draining".into();
        rows[1].rooms = Some(0.0);
        fake.answers.lock().extend(token_answers());
        fake.answers.lock().push_back((200, json!({"kind": "compute#operation"})));
        c.tick(&Input { policy: Some(&policy), rows: &rows, license_relays: 10, now: t0 + 31.0 * 60.0 }, &fleet, Some(&a), &log);
        assert_eq!(*fleet.0.lock(), ["drain m2", "remove m2"]);
        let reqs = fake.requests.lock().clone();
        assert_eq!(reqs.len(), 3);
        assert_eq!(serde_json::from_str::<Value>(&reqs[2].4).unwrap(), json!({"instances": ["zones/us-east1-c/instances/m2"]}));
        // a refusal stops automatic mode in that region
        let fake = Arc::new(FakeGoogle::default());
        fake.answers.lock().extend(token_answers());
        fake.answers.lock().push_back((403, json!({"error": {"code": 403, "status": "PERMISSION_DENIED"}})));
        let google = Google::new(settings(), fake.clone());
        let a = Adapter { google: &google, policy: &policy, deadline: None };
        let mut c = Controller::new(None);
        c.tick(&Input { policy: Some(&policy), rows: &[], license_relays: 10, now: t0 }, &fleet, Some(&a), &log);
        assert!(c.attention().iter().any(|(k, v)| *k == "capacity-denied" && v["region"] == "us-central" && v["reason"] == "Google Cloud refused access (403 PERMISSION_DENIED)"), "{:?}", c.attention());
        c.tick(&Input { policy: Some(&policy), rows: &[], license_relays: 10, now: t0 + 700.0 }, &fleet, Some(&a), &log);
        assert_eq!(fake.requests.lock().len(), 3, "no call while stopped");
    }

    #[test]
    fn instances_and_group_members_are_read_with_pages() {
        let fake = Arc::new(FakeGoogle::default());
        fake.answers.lock().extend(token_answers());
        fake.answers.lock().extend([instance(INSTANCE_ID, "RUNNING"), (404, json!({"error": {"code": 404, "status": "NOT_FOUND"}})), managed(&["1", "2"], Some("page2")), managed(&[INSTANCE_ID], None), managed(&["3"], None)]);
        let google = Google::new(settings(), fake.clone());
        let i = google.find_instance(PROJECT, "us-east1-b", INSTANCE_NAME).unwrap().unwrap();
        assert_eq!(i, Instance { id: INSTANCE_ID.into(), name: INSTANCE_NAME.into(), zone: "us-east1-b".into(), status: "RUNNING".into() });
        assert_eq!(google.find_instance(PROJECT, "us-east1-b", "gone").unwrap(), None);
        assert!(google.group_has(&mig("g"), INSTANCE_ID).unwrap());
        assert!(fake.requests.lock()[5].2.ends_with("listManagedInstances?maxResults=500&pageToken=page2"));
        assert!(!google.group_has(&mig("g"), INSTANCE_ID).unwrap());
    }

    /// An identity token as the metadata server issues it (`format=full`), signed by `key`.
    pub(crate) fn token(key: &Key, aud: &str, project: &str, zone: &str, id: &str, now: i64) -> String {
        let claims = json!({"aud": aud, "azp": "117", "email": format!("lucid-node@{PROJECT}.iam.gserviceaccount.com"), "email_verified": true, "exp": now + 3540, "iat": now - 60,
            "iss": "https://accounts.google.com", "sub": "117",
            "google": {"compute_engine": {"instance_creation_timestamp": now - 120, "instance_id": id, "instance_name": INSTANCE_NAME, "project_id": project, "project_number": 123456789, "zone": zone}}});
        key.sign(&json!({"alg": "RS256", "kid": key.kid, "typ": "JWT"}), &claims)
    }

    #[test]
    fn identity_tokens_verify_against_googles_keys() {
        let now = 1_800_000_000;
        let google = Key::new("g1");
        let keys = vec![google.jwk()];
        let aud = audience(&format!("{PUBLIC}/"), "0123456789");
        assert_eq!(aud, format!("{PUBLIC}/v1/nodes/join?nonce=0123456789"));
        let good = token(&google, &aud, PROJECT, "us-east1-b", INSTANCE_ID, now);
        assert_eq!(verify_identity_token(&good, &aud, &keys, now), Ok(Identity { project: PROJECT.into(), zone: "us-east1-b".into(), instance_id: INSTANCE_ID.into(), instance_name: INSTANCE_NAME.into() }));
        assert_eq!(verify_identity_token(&good, &audience(PUBLIC, "9999999999"), &keys, now), Err(WRONG_AUDIENCE.into()));
        assert_eq!(verify_identity_token(&good, &aud, &keys, now + 3600), Err(TOKEN_OLD.into()));
        // another signer under Google's key id, or a key Google does not publish
        let forger = Key::new("g1");
        assert_eq!(verify_identity_token(&token(&forger, &aud, PROJECT, "us-east1-b", INSTANCE_ID, now), &aud, &keys, now), Err(NOT_GOOGLE.into()));
        assert_eq!(verify_identity_token(&token(&Key::new("g2"), &aud, PROJECT, "us-east1-b", INSTANCE_ID, now), &aud, &keys, now), Err(NOT_GOOGLE.into()));
        // a token without the instance (format=standard)
        let standard = google.sign(&json!({"alg": "RS256", "kid": "g1"}), &json!({"aud": aud, "iss": "https://accounts.google.com", "iat": now, "exp": now + 3600, "sub": "1"}));
        assert_eq!(verify_identity_token(&standard, &aud, &keys, now), Err(NOT_GCE.into()));
        // another issuer
        let other = google.sign(&json!({"alg": "RS256", "kid": "g1"}), &json!({"aud": aud, "iss": "https://evil.example", "iat": now, "exp": now + 3600}));
        assert_eq!(verify_identity_token(&other, &aud, &keys, now), Err(NOT_GOOGLE.into()));
    }

    #[test]
    fn googles_keys_are_cached_and_read_again_for_a_new_key_id() {
        let fake = Arc::new(FakeGoogle::default());
        let k1 = Key::new("k1");
        let k2 = Key::new("k2");
        fake.answers.lock().extend([(200, json!({"keys": [k1.jwk()]})), (200, json!({"keys": [k1.jwk(), k2.jwk()]}))]);
        let google = Google::new(settings(), fake.clone());
        assert_eq!(google.keys("k1", 1000.0).unwrap().len(), 1);
        assert_eq!(google.keys("k1", 2000.0).unwrap().len(), 1);
        assert_eq!(fake.requests.lock().len(), 1, "cached for an hour");
        assert_eq!(google.keys("k2", 1030.0).unwrap().len(), 1, "a new key id waits a minute after the last read");
        assert_eq!(google.keys("k2", 2100.0).unwrap().len(), 2);
        let second = fake.requests.lock()[1].clone();
        assert_eq!((second.1.as_str(), second.2.as_str()), (KEYS_HOST, KEYS_PATH));
    }

    #[test]
    fn settings_are_checked() {
        let s = settings();
        let ok = json!({"audience": s.audience, "service_account": s.service_account, "token_file": "/run/lucid/gcp-token"});
        assert!(Settings::parse(&ok).is_ok());
        for bad in [
            json!({"audience": "//iam.googleapis.com/projects/x/locations/global/workloadIdentityPools/p/providers/q", "service_account": s.service_account, "token_file": "a"}),
            json!({"audience": s.audience, "service_account": "someone@example.com", "token_file": "a"}),
            json!({"audience": s.audience, "service_account": s.service_account, "token_file": "a", "private_key": "k"}),
        ] {
            assert!(Settings::parse(&bad).is_err(), "{bad}");
        }
    }
}
