# lucid-relay-client: public Rust API (contract between Test and Impl)

Derived from the TS exports in `desktop/` and their behavior. Impl implements exactly these names and
signatures; Test writes tests against them. A needed change goes to the lead first.

Conventions

- Every module is `pub mod <snake>;` in `src/lib.rs`. Errors are per-module enums or a `String` newtype
  implementing `Display` (the `Display` text equals the TS `Error.message` where the TS throws) and
  `std::error::Error`.
- TS `string | null` is `Option<String>`/`Option<&str>`. TS `number` that is an epoch or count is `i64`/`usize`;
  where the TS accepts any float (preview_snapshot, drive_relay_codes timestamps) it is `f64`.
- Async TS (`fetch`, WebCrypto) becomes synchronous code over an injected transport trait (`support::Fetch`);
  no async runtime. Timers and the clock are injected (`support::Clock`). Deferred "microtask" delivery
  (signaling loopback) is an explicit `pump()`.
- Dependencies Test needs in `[dev-dependencies]`: `serde_json` (differential fixtures). Normal deps
  expected: `serde`, `serde_json` (JSON shapes), `sha2` (presence room hash, PBKDF2/JWT), `aes-gcm`, `pbkdf2`,
  `base64`, `rsa` (RS256 verify), `argon2` (store). Impl justifies each in PORTING.md.

## support (extra module, shared transport and clock; no TS original)

```rust
pub type Clock = std::sync::Arc<dyn Fn() -> i64 + Send + Sync>;           // epoch ms
pub fn system_clock() -> Clock;
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HttpRequest { pub method: String /* "GET" default via ::get */, pub url: String,
    pub headers: Vec<(String, String)> /* names lowercase */, pub body: Option<String>, pub timeout_ms: Option<u64>,
    pub max_body_bytes: Option<usize> /* the implementation stops reading there and fails */ }
impl HttpRequest { pub fn get(url: &str) -> Self; }
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HttpResponse { pub status: u16, pub headers: Vec<(String, String)> /* names lowercase */, pub body: String }
impl HttpResponse { pub fn ok(&self) -> bool /* 200..=299 */; pub fn header(&self, name: &str) -> Option<&str>; }
pub trait Fetch { fn fetch(&self, req: &HttpRequest) -> Result<HttpResponse, String>; }   // Err = transport failure
```

## browser_keys

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum KeyModifier { Control, Alt, Shift, Meta }  // TS order
impl KeyModifier { pub fn as_str(self) -> &'static str }                 // "control"|"alt"|"shift"|"meta"
#[derive(Debug, Clone, PartialEq, Eq)] pub struct KeyCombo { pub key_code: String, pub modifiers: Vec<KeyModifier> }
pub fn supported_key_names() -> Vec<String>;
pub fn parse_key_combo(input: &str) -> Result<KeyCombo, String>;          // Err(message) = TS { error }
```

## cli_forwarder

```rust
pub const FORWARDER_MARKER: &str = "rem LUCID-CLI-FORWARDER";
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum ForwarderOutcome { Written, Current, Foreign, NoTarget, Failed }
impl ForwarderOutcome { pub fn as_str(self) -> &'static str }            // "written"|"current"|"foreign"|"no-target"|"failed"
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum ForwarderAction { Write, Current, Foreign }
pub fn forwarder_script(target: &str) -> String;
pub fn forwarder_action(existing: Option<&str>, wanted: &str) -> ForwarderAction;
pub fn install_cli_forwarder(local_app_data: &std::path::Path, resources_path: &std::path::Path) -> ForwarderOutcome;
```

## device_stt_policy

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum LocalStatus { Available, Downloadable, Downloading, Unavailable, Unknown }
#[derive(Debug, Clone, PartialEq, Eq)] pub struct SttCapability { pub supported: bool, pub local_provable: bool, pub local_status: LocalStatus, pub reason: Option<String> }
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct HostPosture { pub cui: bool, pub lockdown: bool }
#[derive(Debug, Clone, PartialEq, Eq)] pub enum SttDecision { DeviceLocal { note: String }, InstallFirst { note: String }, DeviceCloud { warn: String }, Host { reason: String } }
impl SttDecision { pub fn mode(&self) -> &'static str }                  // "device-local"|"install-first"|"device-cloud"|"host"
pub fn is_strict(posture: HostPosture) -> bool;
pub fn decide_stt_mode(cap: &SttCapability, posture: HostPosture) -> SttDecision;
```

## drive_file

```rust
pub const DRIVE_FILE_SCOPE: &str = "https://www.googleapis.com/auth/drive.file";
#[derive(Debug, Clone, PartialEq, Eq)] pub struct DriveError(pub String);   // Display == TS message e.g. "drive list failed (500)"
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum ShareRole { Reader, Writer }
pub fn find_relay_file(token: &str, name: &str, f: &dyn Fetch) -> Result<Option<String>, DriveError>;
pub fn create_relay_file(token: &str, name: &str, content: &str, f: &dyn Fetch) -> Result<String, DriveError>;
pub fn read_relay_file(token: &str, file_id: &str, f: &dyn Fetch) -> Result<String, DriveError>;
pub fn update_relay_file(token: &str, file_id: &str, content: &str, f: &dyn Fetch) -> Result<(), DriveError>;
pub fn share_relay_file(token: &str, file_id: &str, email: &str, f: &dyn Fetch, role: ShareRole) -> Result<(), DriveError>;
pub fn ensure_relay_file(token: &str, name: &str, initial_content: &str, f: &dyn Fetch) -> Result<String, DriveError>;
```
Transport `Err(e)` from `Fetch` maps to `DriveError(e)` (the TS fetch rejection propagates). `url` for requests is
byte-identical to the TS (`encodeURIComponent` rules). Multipart boundary is `lucidrelay` + random base36; tests
match it by prefix.

## drive_relay_codes

```rust
pub const RELAY_FILE_NAME: &str = "lucid_relay_codes";
pub const DEFAULT_CODE_TTL_MS: f64 = 43_200_000.0;
#[derive(Debug, Clone, PartialEq)] pub struct RelayCode { pub ts: f64, pub room_id: String, pub expiry_ms: f64, pub link: String, pub edit: bool }
#[derive(Debug, Clone, Default)] pub struct ReconnectOpts { pub allow_edit: bool, pub full_link: Option<String>, pub view_link: Option<String>, pub last_was_edit: bool }
#[derive(Debug, Clone, PartialEq, Eq)] pub struct ReconnectLink { pub link: String, pub edit: bool }
pub fn choose_reconnect_link(opts: &ReconnectOpts) -> Option<ReconnectLink>;
pub fn build_code(link: &str, edit: bool, room_id: &str, now: f64, ttl_ms: f64) -> RelayCode;
pub fn append_code(codes: &[RelayCode], code: RelayCode, cap: usize) -> Vec<RelayCode>;   // TS default cap 20: pub const MAX_CODES: usize = 20
pub fn latest_valid_code(codes: &[RelayCode], now: f64) -> Option<RelayCode>;
pub fn parse_codes(value: &serde_json::Value) -> Vec<RelayCode>;
pub fn build_file_content(codes: &[RelayCode], pin: Option<&str>) -> String;
pub fn read_file_content(text: &str, pin: Option<&str>) -> Option<Vec<RelayCode>>;
pub fn file_is_encrypted(text: &str) -> bool;
#[derive(Debug, Clone, PartialEq, Eq)] pub enum ReconnectResolution { Ok { link: String, edit: bool }, Locked, BadPin, Expired, Empty }
pub fn resolve_reconnect(text: &str, pin: Option<&str>, now: f64) -> ReconnectResolution;
```
`pin: Some("")` behaves like TS falsy pin (treated as no pin). Envelope: base64(v=1 | salt16 | iv12 | AES-256-GCM ct),
PBKDF2-HMAC-SHA256 210000 iterations. Encryption is random (salt, iv), so tests check round trips, and
decryption of a TS-produced fixture blob (`tests/fixtures/drive_envelope.json`, made by gen.ts) proves interop.
JSON field names in the file body and in each code: `ts, roomId, expiryMs, link, edit`.

## fleet_status

```rust
pub const LANE_STATUS_ORDER: [&str; 8];                     // same order as TS
pub fn lane_status_word(status: &str) -> Option<&'static str>;     // LANE_STATUS_WORDS lookup
pub fn lane_is_attention(status: &str) -> bool;                    // LANE_ATTENTION
#[derive(Debug, Clone, Default)] pub struct DisplayLane { pub status: String, pub stuck: bool, pub liveness_state: Option<String> }
pub fn display_status(lane: &DisplayLane) -> String;
#[derive(Debug, Clone, PartialEq, Eq)] pub struct StuckLane { pub id: String, pub status: String, pub liveness_state: Option<String> }
#[derive(Debug, Clone, PartialEq, Eq)] pub struct NewlyStuck { pub now: std::collections::BTreeSet<String>, pub fresh: Vec<StuckLane> }
pub fn newly_stuck(before: &std::collections::HashSet<String>, lanes: &[StuckLane]) -> NewlyStuck;
#[derive(Debug, Clone, PartialEq, Eq)] pub struct LaneStatusCount { pub status: String, pub count: usize, pub names: Vec<String>, pub attention: bool }
#[derive(Debug, Clone, PartialEq, Eq)] pub struct LaneRollup { pub counts: Vec<LaneStatusCount>, pub attention: bool, pub busy: bool, pub summary: String, pub lines: Vec<String> }
#[derive(Debug, Clone, Default)] pub struct RollupLane { pub status: String, pub name: Option<String>, pub id: Option<String> }
pub fn lane_rollup(lanes: &[RollupLane]) -> LaneRollup;
```
`name`/`id` empty string counts as missing (TS `||`). Unknown statuses follow the known ones in first-seen order.

## link

```rust
pub const ROOM_KEY_BYTES: usize = 32; pub const WRITE_TOKEN_BYTES: usize = 16;
#[derive(Debug, Clone, PartialEq, Eq)] pub struct LinkError(pub String);   // Display == TS message
#[derive(Debug, Clone, PartialEq, Eq)] pub struct ParsedShareLink { pub room_id: String, pub key: Vec<u8>, pub write_token: Option<Vec<u8>>, pub relay: Option<String> }
pub fn generate_room_id() -> String;                                      // 22 chars base64url of 16 random bytes
pub fn format_share_link(room_id: &str, key: &[u8], write_token: Option<&[u8]>) -> Result<String, LinkError>;
pub fn format_browser_link(relay_http_base: &str, bare_link: &str) -> String;
pub fn format_relay_link(relay_ws_base: &str, room_id: &str, key: &[u8], write_token: Option<&[u8]>) -> Result<String, LinkError>;
pub fn format_pwa_link(pwa_base: &str, room_id: &str, key: &[u8], write_token: Option<&[u8]>) -> Result<String, LinkError>;
#[derive(Debug, Clone, PartialEq, Eq)] pub struct RelayBases { pub ws_base: String, pub http_base: String, pub pwa_base: Option<String> }
#[derive(Debug, Clone, PartialEq, Eq)] pub struct RoomLinks { pub full_link: String, pub view_link: String, pub browser_link: String, pub browser_view_link: String }
pub fn mint_room_links(relay: &RelayBases, room_id: &str, key: &[u8], write_token: &[u8], allow_edit: bool) -> Result<RoomLinks, LinkError>;
pub fn parse_share_link(input: &str) -> Result<ParsedShareLink, LinkError>;
```
`pwa_base: Some("")` behaves like TS falsy. Trailing `/` runs are stripped as in TS. Error message for bad base64
is not compared with the TS message (atob's DOMException text is runtime specific); only Err-ness is.
`mint_room_links` passes the 16-byte write token as is (the TS validates length in `format_share_link`).

## net_addrs

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum BindKind { Loopback, Lan, Vpn, Other }
impl BindKind { pub fn as_str(self) -> &'static str }
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum IpFamily { V4, V6 }
impl IpFamily { pub fn as_str(self) -> &'static str }                     // "IPv4"|"IPv6"
#[derive(Debug, Clone, PartialEq, Eq)] pub struct BindAddress { pub address: String, pub family: IpFamily, pub kind: BindKind, pub label: String }
#[derive(Debug, Clone, PartialEq, Eq)] pub struct RawIface { pub address: String, pub family: String /* "IPv4","IPv6","4","6" */, pub internal: bool }
pub fn classify_bind_addresses(ifaces: &[(String, Vec<RawIface>)]) -> Vec<BindAddress>;   // slice order == Object.entries order
pub fn with_loopback_fallback(list: Vec<BindAddress>) -> Vec<BindAddress>;   // the pure tail of localBindAddresses: unshift 127.0.0.1 when absent
```
`local_bind_addresses()` (reads the OS) is not ported: std has no interface enumeration.

## preview_snapshot

```rust
pub const MAX_SNAPSHOT_EDGE: f64 = 1280.0;
#[derive(Debug, Clone, Copy, PartialEq)] pub struct Size { pub w: f64, pub h: f64 }
pub fn fit_within(w: f64, h: f64, max: f64) -> Size;                       // JS Math.round (half up toward +inf)
#[derive(Debug, Clone, Copy, PartialEq)] pub struct NormPoint { pub x: f64, pub y: f64 }
#[derive(Debug, Clone, Copy, PartialEq)] pub struct Rect { pub left: f64, pub top: f64, pub width: f64, pub height: f64 }
pub fn to_norm_point(client_x: f64, client_y: f64, rect: Rect) -> NormPoint;
pub fn pen_width_for(w: f64) -> f64;
```

## qr

```rust
pub const FORMAT_M: [u32; 8];
pub fn gf_multiply(a: u8, b: u8) -> u8;
pub fn rs_generator(degree: usize) -> Vec<u8>;
pub fn rs_encode(data: &[u8], ec_len: usize) -> Vec<u8>;
#[derive(Debug, Clone, PartialEq, Eq)] pub struct QrMatrix { pub version: usize, pub size: usize, pub modules: Vec<Vec<bool>> }
#[derive(Debug, Clone, PartialEq, Eq)] pub struct QrError(pub String);     // Display == TS message
pub fn encode_qr(text: &str) -> Result<QrMatrix, QrError>;
#[derive(Debug, Clone, PartialEq, Eq)] pub struct QrSvgOptions { pub margin: usize, pub dark: String, pub light: Option<String> }
impl Default for QrSvgOptions { /* margin 4, dark "#000", light Some("#fff") */ }
pub fn qr_svg(text: &str, opts: &QrSvgOptions) -> Result<String, QrError>;   // light None == TS null (transparent)
```

## relay_auth

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthVerdict { Ok { uid: String, email: String, premium: bool, admin: bool }, Refused { code: u16 /* 4401|4403 */, reason: String } }
#[derive(Debug, Clone)] pub struct Jwt { pub header: serde_json::Map<String, serde_json::Value>, pub payload: serde_json::Map<String, serde_json::Value>, pub signed_input: Vec<u8>, pub signature: Vec<u8> }
pub fn decode_jwt(token: &str) -> Option<Jwt>;                             // None = TS null (3 parts, base64url JSON objects)
pub fn admission_decision(payload: &serde_json::Map<String, serde_json::Value>, allowed_emails: &[String]) -> AuthVerdict;
#[derive(Clone)] pub struct FirebaseVerifierConfig { pub project_id: String, pub allowed_emails: Vec<String>, pub jwks_url: Option<String>,
    pub now: Option<Clock>, pub jwks_ttl_ms: Option<i64> /* default 3_600_000 */, pub clock_skew_sec: Option<i64> /* default 60 */ }
pub struct FirebaseVerifier { /* private */ }
impl FirebaseVerifier { pub fn new(cfg: FirebaseVerifierConfig, fetch: Box<dyn Fetch>) -> Self;
    pub fn verify(&mut self, token: &str) -> AuthVerdict; }                 // never panics; every failure is Refused (fail-closed)
pub struct RelayAuthGate { pub verifier: FirebaseVerifier, pub deadline_ms: Option<f64>, pub max_rooms_per_user: Option<u32>,
    pub max_connects_per_minute: Option<u32>, pub reclaim_grace_ms: Option<f64> }
pub struct AuthFromEnv { pub auth: Option<RelayAuthGate>, pub summary: String }
#[derive(Debug, Clone, PartialEq, Eq)] pub struct AuthEnvError(pub String);   // Display == TS message
pub fn auth_from_env(env: &std::collections::HashMap<String, String>, fetch: Box<dyn Fetch>) -> Result<AuthFromEnv, AuthEnvError>;
```
`allowed_emails` in the config are trimmed/lowercased/empties dropped by `new` (as TS). Refusal reasons are
byte-identical to the TS strings; an RSA/JWK import failure yields `verification unavailable: <msg>` (message text
not compared). JWKS cache semantics (max-age, 60 s refetch floor for unknown kid, ttl fallback) are as TS.
The WebSocket gate tests in `relay_auth_gate.test.ts` exercise `relay_server`/`CollabSocket` (other crate): not ported.

## relay_presence

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum RelayPresenceRole { Host, Guest }
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum RelayPresenceActivity { Heartbeat, Binary }
#[derive(Debug, Clone, PartialEq, Eq)] pub struct RelayPresencePrincipal { pub uid: String, pub email: String, pub admin: bool, pub premium: bool, pub effective_premium: bool, pub user_agent: String }
pub trait RelayPresenceHooks {
    fn host_started(&mut self, room_id: &str, host: &RelayPresencePrincipal);
    fn host_reclaimed(&mut self, room_id: &str, host: &RelayPresencePrincipal);
    fn host_grace(&mut self, room_id: &str);
    fn host_closed(&mut self, room_id: &str);
    fn guest_joined(&mut self, room_id: &str, peer_id: u32, guest: &RelayPresencePrincipal);
    fn guest_left(&mut self, room_id: &str, peer_id: u32);
    fn activity(&mut self, room_id: &str, role: RelayPresenceRole, peer_id: u32, kind: RelayPresenceActivity);
    fn flush(&mut self) {}
}
pub type OnLog = Box<dyn FnMut(&str, Option<&serde_json::Value>)>;
pub struct FirestoreRelayPresenceConfig { pub project_id: String, pub database_id: Option<String>, pub retention_days: Option<f64>,
    pub max_pending_rooms: Option<usize>, pub activity_throttle_ms: Option<f64>, pub request_timeout_ms: Option<f64>,
    pub metadata_token_url: Option<String>, pub firestore_url: Option<String>, pub now: Option<Clock>, pub on_log: Option<OnLog> }
#[derive(Debug, Clone, PartialEq, Eq)] pub struct PresenceError(pub String);   // Display == TS message
pub struct FirestoreRelayPresence { /* private */ }
impl FirestoreRelayPresence { pub fn new(config: FirestoreRelayPresenceConfig, fetch: Box<dyn Fetch>) -> Result<Self, PresenceError>; }
impl RelayPresenceHooks for FirestoreRelayPresence { /* flush drains the queue synchronously */ }
pub fn hash_relay_room_id(room_id: &str) -> String;                        // "sha256:" + lowercase hex
pub struct RelayPresenceEnvResult { pub presence: Option<FirestoreRelayPresence>, pub summary: String }
pub fn relay_presence_from_env(env: &std::collections::HashMap<String, String>, fetch: Box<dyn Fetch>, on_log: Option<OnLog>) -> Result<RelayPresenceEnvResult, PresenceError>;
```
Deliberate deviation: the TS starts draining on a microtask after each hook; Rust enqueues on each hook and drains
inside `flush()` (also when the queue reaches `max_pending_rooms`, oldest dropped and counted as TS does). Every
write is a `PATCH` to the same URL, headers and body as the TS; the 5 s abort becomes `HttpRequest.timeout_ms`.
Write failures never surface to the hook caller (fail-soft); they are counted and reported through `on_log`.

## relay_token_cache

```rust
pub struct RelayTokenCache { /* private */ }
impl RelayTokenCache { pub fn new(now: Option<Clock>, skew_ms: Option<i64>) -> Self;   // skew default 60_000
    pub fn set(&mut self, token: &str, expires_at: i64); pub fn clear(&mut self);
    pub fn get(&self) -> Option<String>; pub fn present(&self) -> bool; }
```

## share_awareness

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct ShareCounts { pub view: i64, pub edit: i64 }
pub fn access_counts(access: &[Option<&str>]) -> ShareCounts;             // "edit" counts as edit, everything else view
pub fn build_share_awareness(counts: Option<ShareCounts>) -> Option<String>;
```

## signaling

```rust
#[derive(Debug, Clone, PartialEq, Eq)] pub struct SdpDescription { pub kind: String /* TS "type" */, pub sdp: String }
#[derive(Debug, Clone, PartialEq, Eq, Default)] pub struct IceCandidate { pub candidate: String, pub sdp_mid: Option<String>, pub sdp_m_line_index: Option<i64>, pub username_fragment: Option<String> }
#[derive(Debug, Clone, PartialEq, Eq)] pub enum SignalMessage { Sdp(SdpDescription), Ice(IceCandidate), Bye }
pub fn is_sdp(m: &SignalMessage) -> bool; pub fn is_ice(m: &SignalMessage) -> bool;
pub trait SignalingChannel { fn send(&mut self, msg: SignalMessage); fn on_message(&mut self, cb: Box<dyn FnMut(SignalMessage)>); fn close(&mut self); }
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum Side { A, B }
pub struct LoopbackSignaling { /* Rc<RefCell<..>> inside; Clone shares state */ }
impl LoopbackSignaling { pub fn new() -> Self; pub fn endpoint(&self, side: Side) -> LoopbackEndpoint;
    pub fn pump(&self) -> usize; /* delivers queued messages in FIFO order (the "microtasks"), skipping any queued after close; returns delivered count */ }
pub struct LoopbackEndpoint; impl SignalingChannel for LoopbackEndpoint {}
pub struct RelaySignaling { /* private */ }
impl RelaySignaling { pub fn new(send_signal: Box<dyn FnMut(&SignalMessage, u32)>, target_peer: u32) -> Self; pub fn peer(&self) -> u32;
    pub fn deliver(&mut self, msg: SignalMessage); }
impl SignalingChannel for RelaySignaling {}
```
`send` on loopback enqueues only when the peer callback is registered at send time (TS captures `peer` at send time);
at `pump` time a closed channel drops the message.

## store (controller/store.ts)

```rust
pub const SPOKE_NODE_RE_DOC: &str = "^n_[0-9a-f]{32}$";                    // doc only; use is_spoke_node(&str)
pub const PAIRING_LANES_MAX: usize = 8;
pub fn is_spoke_node(s: &str) -> bool;
pub fn is_pairing_name(s: &str) -> bool;                                  // PAIRING_NAME_RE
pub fn is_lane_count(n: i64) -> bool;                                     // 1..=8
#[derive(Debug, Clone, PartialEq, Eq)] pub struct Crl { pub version: u64, pub serials: Vec<String>, pub next_update: Option<u64> }
#[derive(Debug, Clone, PartialEq, Eq)] pub struct RemotePolicy { pub root: String, pub approval_hours: u32, pub off_task: bool, pub crl: Crl, pub presence_required: bool }
pub fn is_remote_policy(p: &RemotePolicy) -> bool;                        // root /^[A-Za-z0-9_-]{40,400}$/, hours 1..=24, crl.version/next_update <= 2^53-1
#[derive(Debug, Clone, PartialEq, Eq)] pub struct Pairing { pub id: String, pub name: String, pub workspace: String, pub hash: String, pub created_at: String,
    pub lanes: Vec<String>, pub read_only: bool, pub remote: Option<RemotePolicy>, pub max_lanes: Option<u32>, pub spoke_node: Option<String>,
    pub extra: serde_json::Map<String, serde_json::Value> /* unknown file fields, written back after the known ones */ }
pub struct PairOptions { pub remote: Option<RemotePolicy>, pub max_lanes: Option<i64>, pub spoke_node: Option<String>, pub read_only: bool }   // Default
pub struct Paired { pub pairing: Pairing, pub token: String }
pub struct PairingStore { /* private */ }
impl PairingStore {
    pub fn open(file: &std::path::Path) -> Self;                          // never fails; sets broken()
    pub fn broken(&self) -> Option<&str>;                                 // "pairing store is malformed" | "pairing store unreadable: <msg>"
    pub fn pair(&mut self, name: &str, workspace: &str, opts: PairOptions) -> Result<Paired, String>;   // Err(message) == TS { ok:false, error }
    pub fn unpair(&mut self, name: &str) -> Result<Option<Pairing>, String>;   // Err(io message) when the save fails
    pub fn verify(&self, token: Option<&str>) -> Option<Pairing>;
    pub fn add_lane(&mut self, pairing_id: &str, lane_id: &str) -> Result<(), String>;
    pub fn remove_lane(&mut self, pairing_id: &str, lane_id: &str) -> Result<(), String>;
    pub fn retain_lanes(&mut self, keep: &std::collections::HashSet<String>) -> Result<(), String>;
    pub fn by_id(&self, pairing_id: &str) -> Option<&Pairing>;
    pub fn pairing_for_lane(&self, lane_id: &str) -> Option<&Pairing>;
    pub fn advance_crl(&mut self, pairing_id: &str, crl: &Crl) -> Result<(), String>;
}
```
Token `lucidctl_<16 hex>_<43 base64url>`; `hash` is an Argon2id PHC string (Bun.password compatible, so a hash made by
Bun verifies in Rust and the reverse). The store file is `{"pairings":[...]}` pretty-printed with 2 spaces plus a
trailing newline, mode 0o600 for the file and 0o700 for new directories (unix), written via `<file>.tmp-<pid>` then
rename. JSON field names are the TS ones (`createdAt, readOnly, maxLanes, spokeNode, remote.approvalHours,
remote.offTask, remote.crl.{version,serials,nextUpdate}, remote.presence: "required"`); optional fields are omitted when absent.
Save failures: `pair` returns `Err(<fs message>)` (the TS would throw); the other mutators ignore a failed save. Noted in PORTING.md.

## headed_browser_reveal

```rust
pub const HEADED_PROFILE_MARK: &str = "omp.browser.headed.profile";
pub const REVEAL_INTERVAL_MS: u64 = 1500;
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct TopWindow { pub hwnd: u64, pub pid: u32, pub visible: bool, pub titled: bool }
pub fn is_headed_omp_browser(command_line: &str) -> bool;
pub fn windows_to_reveal(windows: &[TopWindow], is_headed: &dyn Fn(u32) -> bool, shown: &std::collections::HashSet<u64>) -> Vec<u64>;
```
Not ported: `HeadedBrowserRevealer`, the user32/kernel32/ntdll FFI (bun:ffi, Windows only, timers).
