// MR-1 phase 1 section 2.5 (docs/multi-relay/contract-mr1-phase1.md): the witness that decides which node of a
// two-node cluster may be active. The nodes cannot tell "my peer is down" from "we cannot see each other", so a third
// party holds the answer: one Azure Blob with a `2 x lease_s` lease (the active renews it) and the cluster's epoch in its
// metadata. `witness_file` holds one HTTPS URL with a SAS token for that single blob (read and write only). The SAS
// URL is a secret: it is never logged.

use crate::http_client::{HttpClient, HttpResponse};
use std::path::Path;
use std::time::Duration;

/// The blob lease the active holds and renews: `2 x lease_s`, clamped to what Azure allows (15 to 60 s). The active
/// fences itself `lease_s` after its last renewal, before this lease can expire.
pub fn blob_lease_s(lease_s: u64) -> u64 {
    (2 * lease_s).clamp(15, 60)
}
const API_VERSION: &str = "2023-11-03";
const TIMEOUT: Duration = Duration::from_secs(10);

/// What `HEAD` of the blob says: its `epoch` metadata (0 when unset), whether a lease is held now, and the node that
/// wrote the epoch (`holder` metadata, MR-2a 6.6; None when unset).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlobView {
    pub epoch: u64,
    pub leased: bool,
    pub holder: Option<String>,
}

/// The witness operations the cluster needs; tests use a fake.
pub trait Witness: Send + Sync {
    /// Take the lease with this id. Ok(false): another id holds it (it has not expired).
    fn acquire(&self, lease_id: &str) -> Result<bool, String>;
    /// Renew the lease this id holds. Ok(false): the lease is lost (expired and taken, or never held).
    fn renew(&self, lease_id: &str) -> Result<bool, String>;
    fn release(&self, lease_id: &str) -> Result<(), String>;
    fn read(&self) -> Result<BlobView, String>;
    /// Write `epoch` and the `holder` node into the blob's metadata (one call) under the lease this id holds.
    fn set_term(&self, lease_id: &str, epoch: u64, holder: &str) -> Result<(), String>;
}

/// The witness `witness_file` names: an Azure Blob SAS URL, or (a `lab-witness` build only, MR-2a 6.6) `file:///<path>`
/// of a lease file for the drills.
pub fn open(path: &Path, lease_s: u64) -> Result<std::sync::Arc<dyn Witness>, String> {
    let data = read_private(path).map_err(|e| format!("the witness file: {e}"))?;
    let text = String::from_utf8_lossy(&data);
    if let Some(rest) = text.trim().strip_prefix("file://") {
        #[cfg(feature = "lab-witness")]
        {
            let rest = if cfg!(windows) { rest.trim_start_matches('/') } else { rest };
            return Ok(std::sync::Arc::new(FileWitness::new(std::path::PathBuf::from(rest), lease_s)));
        }
        #[cfg(not(feature = "lab-witness"))]
        {
            let _ = rest;
            return Err(format!("the witness file {} names a lab lease file, which only a lab-witness build takes", path.display()));
        }
    }
    Ok(std::sync::Arc::new(AzureWitness::new(read_url(path)?, lease_s)))
}

/// The lease id of a node: a GUID (as Azure wants it) derived from the cluster and node ids, so a restarted node
/// takes back its own lease at once.
pub fn lease_id(cluster: &str, node: &str) -> String {
    let h = crate::codec::sha256(format!("lucid-meet-cluster-lease\n{cluster}\n{node}").as_bytes());
    let x = crate::codec::hex(&h[..16]);
    format!("{}-{}-{}-{}-{}", &x[..8], &x[8..12], &x[12..16], &x[16..20], &x[20..32])
}

/// A secret of the cluster (the witness URL, the relay-client key): a regular file, never a link, and on Unix open to
/// its owner alone. The file opened is the file checked (no swap between the two looks).
pub fn read_private(path: &Path) -> Result<Vec<u8>, String> {
    let shown = path.display();
    let before = std::fs::symlink_metadata(path).map_err(|e| format!("cannot read {shown}: {e}"))?;
    if !before.file_type().is_file() {
        return Err(format!("{shown} must be a regular file, not a link"));
    }
    let mut f = std::fs::File::open(path).map_err(|e| format!("cannot read {shown}: {e}"))?;
    let meta = f.metadata().map_err(|e| format!("cannot read {shown}: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.ino() != before.ino() || meta.dev() != before.dev() {
            return Err(format!("{shown} was replaced while it was read"));
        }
        if meta.mode() & 0o077 != 0 {
            return Err(format!("{shown} must be readable by the relay alone (mode 0600)"));
        }
    }
    if !meta.is_file() {
        return Err(format!("{shown} must be a regular file, not a link"));
    }
    let mut data = Vec::new();
    std::io::Read::read_to_end(&mut f, &mut data).map_err(|e| format!("cannot read {shown}: {e}"))?;
    Ok(data)
}

/// The SAS URL in `witness_file`: one `https://` URL with a query (the token), nothing else in the file.
pub fn read_url(path: &Path) -> Result<String, String> {
    let data = read_private(path).map_err(|e| format!("the witness file: {e}"))?;
    let text = String::from_utf8(data).map_err(|_| format!("the witness file {} must hold one https URL with a SAS token", path.display()))?;
    let url = text.trim();
    if !url.starts_with("https://") || !url.contains('?') || url.chars().any(char::is_whitespace) {
        return Err(format!("the witness file {} must hold one https URL with a SAS token", path.display()));
    }
    Ok(url.to_string())
}

/// `url` with `extra` added to its query (a SAS URL already has one, so `&`).
fn with_query(url: &str, extra: &str) -> String {
    if extra.is_empty() {
        url.to_string()
    } else if url.contains('?') {
        format!("{url}&{extra}")
    } else {
        format!("{url}?{extra}")
    }
}

/// The epoch metadata of a `HEAD` answer (Azure answers `x-ms-meta-Epoch`; header names are case-insensitive).
fn epoch_of(r: &HttpResponse) -> u64 {
    r.header("x-ms-meta-epoch").and_then(|v| v.trim().parse().ok()).unwrap_or(0)
}

/// The holder metadata of a `HEAD` answer: a node id, None when unset or not one.
fn holder_of(r: &HttpResponse) -> Option<String> {
    r.header("x-ms-meta-holder").map(str::trim).filter(|h| crate::meet_cluster::word_ok(h)).map(str::to_string)
}

/// The witness over the Azure Blob REST API.
pub struct AzureWitness {
    url: String,
    /// `x-ms-lease-duration` of an acquire, from `blob_lease_s`.
    duration: String,
}

impl AzureWitness {
    pub fn new(url: String, lease_s: u64) -> AzureWitness {
        AzureWitness { url, duration: blob_lease_s(lease_s).to_string() }
    }

    /// One request on a fresh runtime and client: a call every few seconds at most, from plain threads.
    fn call(&self, method: &str, query: &str, headers: &[(&str, &str)]) -> Result<HttpResponse, String> {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
        let url = with_query(&self.url, query);
        let mut all: Vec<(&str, &str)> = vec![("x-ms-version", API_VERSION)];
        if method == "PUT" {
            all.push(("content-length", "0"));
        }
        all.extend_from_slice(headers);
        rt.block_on(async {
            let client = HttpClient::new()?;
            client.send(method, &url, &all, Vec::new(), TIMEOUT).await
        })
        .map_err(|e| format!("the witness did not answer ({e})"))
    }

    fn create(&self) -> Result<(), String> {
        let r = self.call("PUT", "", &[("x-ms-blob-type", "BlockBlob")])?;
        match r.status {
            201 | 200 => Ok(()),
            s => Err(format!("the witness blob could not be created (HTTP {s})")),
        }
    }

    fn lease(&self, action: &str, id_header: &str, lease_id: &str) -> Result<u16, String> {
        let mut h = vec![("x-ms-lease-action", action), (id_header, lease_id)];
        if action == "acquire" {
            h.push(("x-ms-lease-duration", self.duration.as_str()));
        }
        Ok(self.call("PUT", "comp=lease", &h)?.status)
    }
}

impl Witness for AzureWitness {
    fn acquire(&self, lease_id: &str) -> Result<bool, String> {
        let mut status = self.lease("acquire", "x-ms-proposed-lease-id", lease_id)?;
        if status == 404 {
            self.create()?;
            status = self.lease("acquire", "x-ms-proposed-lease-id", lease_id)?;
        }
        match status {
            200 | 201 => Ok(true),
            409 => Ok(false),
            s => Err(format!("the witness refused the lease (HTTP {s})")),
        }
    }

    fn renew(&self, lease_id: &str) -> Result<bool, String> {
        match self.lease("renew", "x-ms-lease-id", lease_id)? {
            200 => Ok(true),
            404 | 409 | 412 => Ok(false),
            s => Err(format!("the witness refused the renewal (HTTP {s})")),
        }
    }

    fn release(&self, lease_id: &str) -> Result<(), String> {
        match self.lease("release", "x-ms-lease-id", lease_id)? {
            200 | 409 | 412 => Ok(()),
            s => Err(format!("the witness refused the release (HTTP {s})")),
        }
    }

    fn read(&self) -> Result<BlobView, String> {
        let r = self.call("HEAD", "", &[])?;
        match r.status {
            200 => Ok(BlobView { epoch: epoch_of(&r), leased: r.header("x-ms-lease-state") == Some("leased"), holder: holder_of(&r) }),
            404 => {
                self.create()?;
                Ok(BlobView { epoch: 0, leased: false, holder: None })
            }
            s => Err(format!("the witness blob could not be read (HTTP {s})")),
        }
    }

    fn set_term(&self, lease_id: &str, epoch: u64, holder: &str) -> Result<(), String> {
        let n = epoch.to_string();
        // Set Blob Metadata replaces the whole set: both values in the one call
        let r = self.call("PUT", "comp=metadata", &[("x-ms-meta-epoch", n.as_str()), ("x-ms-meta-holder", holder), ("x-ms-lease-id", lease_id)])?;
        match r.status {
            200 => Ok(()),
            s => Err(format!("the witness refused the epoch (HTTP {s})")),
        }
    }
}

// MR-2a 6.6: the lab drills' witness. Never in a production build: with the release profile or `fips` it does not
// compile, and its marker lets the release artifact scan reject any binary that carries it.
#[cfg(all(feature = "lab-witness", any(not(debug_assertions), feature = "fips")))]
compile_error!("the lab-witness feature replaces the witness by a local file: never build it with the release profile or the fips feature");

/// The marker the release artifact scan rejects: in every `lab-witness` binary, in none other.
#[cfg(feature = "lab-witness")]
#[used]
static LAB_WITNESS_MARKER: [u8; 17] = *b"lucid-lab-witness";

/// The witness as one JSON file `{"epoch", "holder", "lease": {"id", "until"} | null}` on a folder every lab node
/// reaches, changed only under an exclusive lock on `<file>.lock`. `until` is wall seconds: the drill's nodes share one
/// host clock.
#[cfg(feature = "lab-witness")]
pub struct FileWitness {
    path: std::path::PathBuf,
    lease_len: f64,
    clock: Box<dyn Fn() -> f64 + Send + Sync>,
}

#[cfg(feature = "lab-witness")]
impl FileWitness {
    pub fn new(path: std::path::PathBuf, lease_s: u64) -> FileWitness {
        // Read the marker so no linker drops it.
        let _ = std::hint::black_box(&LAB_WITNESS_MARKER).first();
        crate::meet::log_warn("cluster: the witness is a lab lease file (lab-witness build). Not for production.");
        FileWitness { path, lease_len: blob_lease_s(lease_s) as f64, clock: Box::new(crate::meet_json::now) }
    }

    #[cfg(test)]
    fn with_clock(path: std::path::PathBuf, lease_s: u64, clock: Box<dyn Fn() -> f64 + Send + Sync>) -> FileWitness {
        FileWitness { clock, ..FileWitness::new(path, lease_s) }
    }

    /// One change of the lease file under its lock: `f` gets the current value (empty when there is none) and the time,
    /// and the value it leaves is written whole when it changed.
    fn locked<T>(&self, f: impl FnOnce(&mut serde_json::Value, f64) -> T) -> Result<T, String> {
        let mut lock_path = self.path.clone().into_os_string();
        lock_path.push(".lock");
        let deadline = std::time::Instant::now() + TIMEOUT;
        let _lock = loop {
            match crate::server::file_lock(std::path::Path::new(&lock_path)) {
                Ok(l) => break l,
                Err(_) if std::time::Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
                Err(e) => return Err(format!("the witness did not answer ({e})")),
            }
        };
        let mut v: serde_json::Value = match std::fs::read(&self.path) {
            Ok(d) => serde_json::from_slice(&d).map_err(|e| format!("the witness file is damaged ({e})"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::json!({"epoch": 0, "holder": null, "lease": null}),
            Err(e) => return Err(format!("the witness did not answer ({e})")),
        };
        let before = v.clone();
        let out = f(&mut v, (self.clock)());
        if v != before {
            crate::meet_cluster::write_synced(&self.path, crate::meet_json::dumps(&v).as_bytes()).map_err(|e| format!("the witness did not answer ({e})"))?;
        }
        Ok(out)
    }
}

/// The live lease of a lease file value: its holder id and expiry, when one has not expired.
#[cfg(feature = "lab-witness")]
fn live_lease(v: &serde_json::Value, now: f64) -> Option<(String, f64)> {
    let l = v.get("lease")?;
    let until = l.get("until")?.as_f64()?;
    (until > now).then(|| Some((l.get("id")?.as_str()?.to_string(), until))).flatten()
}

#[cfg(feature = "lab-witness")]
impl Witness for FileWitness {
    fn acquire(&self, lease_id: &str) -> Result<bool, String> {
        let len = self.lease_len;
        self.locked(|v, now| {
            if live_lease(v, now).is_some_and(|(h, _)| h != lease_id) {
                return false;
            }
            v["lease"] = serde_json::json!({"id": lease_id, "until": now + len});
            true
        })
    }

    fn renew(&self, lease_id: &str) -> Result<bool, String> {
        let len = self.lease_len;
        self.locked(|v, now| {
            if !live_lease(v, now).is_some_and(|(h, _)| h == lease_id) {
                return false;
            }
            v["lease"]["until"] = serde_json::json!(now + len);
            true
        })
    }

    fn release(&self, lease_id: &str) -> Result<(), String> {
        self.locked(|v, _| {
            if v.get("lease").and_then(|l| l.get("id")).and_then(serde_json::Value::as_str) == Some(lease_id) {
                v["lease"] = serde_json::Value::Null;
            }
        })
    }

    fn read(&self) -> Result<BlobView, String> {
        self.locked(|v, now| BlobView {
            epoch: v.get("epoch").and_then(serde_json::Value::as_u64).unwrap_or(0),
            leased: live_lease(v, now).is_some(),
            holder: v.get("holder").and_then(serde_json::Value::as_str).map(str::to_string),
        })
    }

    fn set_term(&self, lease_id: &str, epoch: u64, holder: &str) -> Result<(), String> {
        self.locked(|v, now| {
            if !live_lease(v, now).is_some_and(|(h, _)| h == lease_id) {
                return Err("the witness refused the epoch (the lease is not held)".to_string());
            }
            v["epoch"] = serde_json::json!(epoch);
            v["holder"] = serde_json::json!(holder);
            Ok(())
        })?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_holder_is_written_with_the_epoch() {
        // the shared fake (meet_cluster::testkit) keeps the holder beside the epoch, as the Azure metadata call does
        let blob = crate::meet_cluster::testkit::Blob::new(20.0);
        let w = crate::meet_cluster::testkit::FakeWitness::new(blob.clone());
        assert_eq!(w.read().unwrap(), BlobView { epoch: 0, leased: false, holder: None });
        assert!(w.set_term("a", 3, "lab").is_err(), "no lease, no metadata");
        assert!(w.acquire("a").unwrap());
        w.set_term("a", 3, "lab").unwrap();
        assert_eq!(w.read().unwrap(), BlobView { epoch: 3, leased: true, holder: Some("lab".into()) });
    }

    #[cfg(feature = "lab-witness")]
    #[test]
    fn the_lab_file_witness_leases_renews_expires_and_keeps_the_term() {
        use std::sync::Arc;
        let d = crate::meet_tls::testpki::dir("file-witness");
        let path = d.join("lease.json");
        let clock = Arc::new(parking_lot::Mutex::new(1000.0f64));
        let mk = |c: &Arc<parking_lot::Mutex<f64>>| {
            let c = c.clone();
            FileWitness::with_clock(path.clone(), 10, Box::new(move || *c.lock()))
        };
        let (a, b) = (mk(&clock), mk(&clock));
        assert_eq!(a.read().unwrap(), BlobView { epoch: 0, leased: false, holder: None });
        assert!(a.acquire("id-a").unwrap());
        assert!(!b.acquire("id-b").unwrap(), "held by a");
        assert!(a.acquire("id-a").unwrap(), "a takes back its own lease");
        assert!(b.set_term("id-b", 2, "b").is_err());
        a.set_term("id-a", 2, "a").unwrap();
        assert_eq!(b.read().unwrap(), BlobView { epoch: 2, leased: true, holder: Some("a".into()) });
        // renewal moves the expiry (20 s lease for lease_s 10)
        *clock.lock() = 1015.0;
        assert!(a.renew("id-a").unwrap());
        assert!(!b.renew("id-b").unwrap());
        *clock.lock() = 1034.0;
        assert!(!b.acquire("id-b").unwrap(), "renewed at 1015, held until 1035");
        // expiry: the other node acquires, the old holder cannot renew
        *clock.lock() = 1036.0;
        assert!(!b.read().unwrap().leased);
        assert!(b.acquire("id-b").unwrap());
        assert!(!a.renew("id-a").unwrap());
        b.set_term("id-b", 3, "b").unwrap();
        assert_eq!(a.read().unwrap(), BlobView { epoch: 3, leased: true, holder: Some("b".into()) });
        // release frees it at once; a release by another id changes nothing
        a.release("id-a").unwrap();
        assert!(a.read().unwrap().leased);
        b.release("id-b").unwrap();
        assert!(!a.read().unwrap().leased);
        assert!(a.acquire("id-a").unwrap());
        // `witness_file` naming the lease file opens this witness
        let url = d.join("w.url");
        std::fs::write(&url, format!("file://{}", if cfg!(windows) { format!("/{}", path.display()) } else { path.display().to_string() })).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&url, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        // it runs on the wall clock, so the fake-clock lease above has long expired for it; the term is the file's
        let real = open(&url, 10).unwrap();
        let view = real.read().unwrap();
        assert_eq!((view.epoch, view.holder.as_deref(), view.leased), (3, Some("b"), false));
        assert!(real.acquire("id-real").unwrap());
        assert!(real.read().unwrap().leased);
        real.set_term("id-real", 4, "c").unwrap();
        assert_eq!(real.read().unwrap(), BlobView { epoch: 4, leased: true, holder: Some("c".into()) });
    }

    #[cfg(not(feature = "lab-witness"))]
    #[test]
    fn a_lab_lease_file_is_refused_without_the_lab_build() {
        let d = crate::meet_tls::testpki::dir("file-witness-off");
        let url = d.join("w.url");
        std::fs::write(&url, "file:///tmp/lease.json").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&url, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        assert!(open(&url, 10).err().unwrap().contains("lab-witness"));
    }

    #[test]
    fn lease_ids_are_guids_per_node() {
        let a = lease_id("emertins-meet", "lab");
        assert_eq!(a.len(), 36);
        assert_eq!(a.split('-').map(str::len).collect::<Vec<_>>(), vec![8, 4, 4, 4, 12]);
        assert!(a.bytes().all(|c| c == b'-' || c.is_ascii_hexdigit()));
        assert_eq!(a, lease_id("emertins-meet", "lab"));
        assert_ne!(a, lease_id("emertins-meet", "azure"));
        assert_ne!(a, lease_id("other", "lab"));
    }

    #[test]
    fn the_blob_lease_is_twice_lease_s_within_azure_bounds() {
        assert_eq!(blob_lease_s(10), 20);
        assert_eq!(blob_lease_s(25), 50);
        assert_eq!(blob_lease_s(30), 60);
        assert_eq!(blob_lease_s(50), 60);
        assert_eq!(blob_lease_s(5), 15);
        for lease_s in 10..=50 {
            assert!(lease_s < blob_lease_s(lease_s), "the active fences before the lease can expire");
        }
        assert_eq!(AzureWitness::new("https://h/b?sig=1".into(), 10).duration, "20");
    }

    #[test]
    fn the_sas_url_keeps_its_query() {
        let sas = "https://x.blob.core.windows.net/c/lease?sv=2022&sig=abc";
        assert_eq!(with_query(sas, "comp=lease"), format!("{sas}&comp=lease"));
        assert_eq!(with_query(sas, ""), sas);
        assert_eq!(with_query("https://h/b", "comp=metadata"), "https://h/b?comp=metadata");
        let d = crate::meet_tls::testpki::dir("witness");
        let f = d.join("w.url");
        std::fs::write(&f, format!("{sas}\n")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o640)).unwrap();
            assert!(read_url(&f).unwrap_err().contains("mode 0600"));
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600)).unwrap();
            std::os::unix::fs::symlink(&f, d.join("link.url")).unwrap();
            assert!(read_url(&d.join("link.url")).unwrap_err().contains("not a link"));
        }
        assert!(read_url(&d).unwrap_err().contains("regular file"), "a folder is refused");
        assert_eq!(read_url(&f).unwrap(), sas);
        for bad in ["http://x/b?sig=1", "https://x/b", "https://x/b?a=1 https://y"] {
            std::fs::write(&f, bad).unwrap();
            assert!(read_url(&f).is_err(), "{bad}");
        }
        assert!(read_url(&d.join("absent")).is_err());
    }
}
