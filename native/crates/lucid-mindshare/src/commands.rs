// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The commands: `init`, `join`, `sync`, `devices`, `status` and `revoke`.
//!
//! `init`, `join`, `sync` and `revoke` unlock the knowledge graph (the device secrets are sealed under its key).
//! `devices` and `status` read only public files and work without it. Only `sync` writes the store, and only
//! while the LUCID app is not running.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::Write;
use std::path::{Path, PathBuf};

use ed25519_dalek::VerifyingKey;
use lucid_vault::fips_crypto::KEY_LEN;

use crate::cert::{DEVICE_KINDS, DeviceCert, DeviceInfo, DeviceStatus, Revocation};
use crate::cli::Context;
use crate::code::RecoveryCode;
use crate::devices;
use crate::error::{Error, Result};
use crate::guard::{AppState, lucid_app_state};
use crate::journal::{self, Author, Chain, Cursor, Folder, Segment};
use crate::keys::{self, Identity};
use crate::local::{self, DeviceFile, Home, Secrets, State};
use crate::records::{self, MergeReport, Record, Snowflake, Stamp};
use crate::store::{Graph, Store};
use crate::util::{self, Access};

/// Whether `sync` changes anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Run {
    /// Show what would be exported and merged; write nothing.
    DryRun,
    Apply,
}

/// Whether `sync` respects the running-app guard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Guard {
    Respect,
    /// `--force`: write even if LUCID seems to run.
    Force,
}

/// How `devices` prints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    Table,
    Json,
}

/// What `init` and `join` say about the new device.
#[derive(Debug, Clone)]
pub(crate) struct Enroll {
    pub(crate) name: String,
    pub(crate) folder: Option<PathBuf>,
    pub(crate) kind: Option<String>,
}

fn say(out: &mut dyn Write, line: &str) -> Result<()> {
    writeln!(out, "{line}").map_err(|e| Error::Io("stdout".to_owned(), e))
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// The passphrase: `LUCID_KG_PASSPHRASE`, else a no-echo prompt on the terminal.
fn passphrase(ctx: &Context) -> Result<String> {
    if let Some(given) = &ctx.passphrase {
        return Ok(given.clone());
    }
    rpassword::prompt_password("LUCID knowledge graph passphrase: ").map_err(|e| {
        Error::msg(format!(
            "no passphrase: set LUCID_KG_PASSPHRASE or run in a terminal ({e})"
        ))
    })
}

/// The recovery code: `LUCID_MINDSHARE_CODE`, else a no-echo prompt.
fn recovery_code(ctx: &Context) -> Result<RecoveryCode> {
    let text = match &ctx.code {
        Some(given) => given.clone(),
        None => rpassword::prompt_password("Recovery code: ").map_err(|e| {
            Error::msg(format!(
                "no recovery code: set LUCID_MINDSHARE_CODE or run in a terminal ({e})"
            ))
        })?,
    };
    RecoveryCode::parse(&text)
}

/// `--folder`, else the `OneDrive` default: macOS `~/Library/CloudStorage/OneDrive-Personal/LucidMindShare`,
/// Windows `%OneDriveConsumer%` or `%OneDrive%` plus `\LucidMindShare`. Always absolute.
fn folder_root(given: Option<&Path>) -> Result<PathBuf> {
    let root = given.map_or_else(default_folder, |path| Ok(path.to_path_buf()))?;
    std::path::absolute(&root).map_err(Error::io(&root))
}

fn default_folder() -> Result<PathBuf> {
    let onedrive = if cfg!(windows) {
        std::env::var_os("OneDriveConsumer")
            .filter(|v| !v.is_empty())
            .or_else(|| std::env::var_os("OneDrive").filter(|v| !v.is_empty()))
            .map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(|home| PathBuf::from(home).join("Library/CloudStorage/OneDrive-Personal"))
    } else {
        None
    };
    onedrive
        .filter(|base| base.is_dir())
        .map(|base| base.join("LucidMindShare"))
        .ok_or_else(|| Error::msg("no OneDrive folder found on this machine; pass --folder <dir>"))
}

fn device_kind(given: Option<&str>) -> Result<String> {
    let kind = given.unwrap_or(if cfg!(target_os = "macos") { "laptop" } else { "desktop" });
    if DEVICE_KINDS.contains(&kind) {
        Ok(kind.to_owned())
    } else {
        Err(Error::msg(format!("--kind must be one of {}", DEVICE_KINDS.join(", "))))
    }
}

fn device_name(given: &str) -> Result<String> {
    let name = given.trim();
    if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err(Error::msg("--name must be 1 to 64 printable characters"));
    }
    Ok(name.to_owned())
}

fn refuse_if_enrolled(home: &Home) -> Result<()> {
    match DeviceFile::load(home)? {
        Some(device) => Err(Error::msg(format!(
            "this machine is already in a Mind Share as \"{}\" ({}); see {}",
            device.name,
            device.device,
            home.device_path().display()
        ))),
        None => Ok(()),
    }
}

/// An unlocked device: its files, secrets, store, state and folder.
struct Session {
    home: Home,
    device: DeviceFile,
    secrets: Secrets,
    seal_key: [u8; KEY_LEN],
    store: Store,
    state: State,
    folder: Folder,
    root_pub: VerifyingKey,
}

/// What the other devices' journals hold for this device.
#[derive(Default)]
struct Gathered {
    records: Vec<Record>,
    cursors: Vec<(String, Cursor)>,
    sources: BTreeSet<String>,
    warnings: Vec<String>,
}

impl Session {
    /// Unlocks this machine's device (asks for the passphrase).
    fn open(ctx: &Context) -> Result<Self> {
        let home = Home::new(&ctx.omp_home);
        let device = DeviceFile::require(&home)?;
        let store = Store::open(&ctx.omp_home, &passphrase(ctx)?)?;
        Self::with(home, device, store, None)
    }

    fn with(home: Home, device: DeviceFile, store: Store, state: Option<State>) -> Result<Self> {
        let seal_key = keys::device_seal_key(store.vmk())?;
        let secrets = device.unseal(&seal_key)?;
        let root_pub = device.root_pub()?;
        device.cert.verify(&root_pub)?;
        let state = match state {
            Some(state) => state,
            None => State::load(&home, &device.device, &seal_key)?,
        };
        let folder = Folder::new(&device.folder(), &device.user);
        Ok(Self {
            home,
            device,
            secrets,
            seal_key,
            store,
            state,
            folder,
            root_pub,
        })
    }

    fn author(&self) -> Author<'_> {
        Author {
            user: &self.device.user,
            device: &self.device.device,
            device_key: &self.secrets.device_key,
            mind_key: &self.secrets.mind_key,
        }
    }

    fn save_state(&self) -> Result<()> {
        self.state.save(&self.home, &self.device.device, &self.seal_key)
    }

    /// Publishes the outbox's committed segments (`seq` within the saved state) and drops the rest: a segment
    /// whose state never got saved was not exported, and its records go into the next segment instead.
    fn flush_outbox(&self) -> Result<()> {
        let dir = self.folder.journal_dir(&self.device.device);
        for segment in local::outbox_list(&self.home)? {
            let committed = journal::parse_segment_name(&segment.name).is_some_and(|(seq, _)| seq <= self.state.seq);
            if committed {
                journal::publish(&dir, &segment)?;
            }
            local::outbox_done(&self.home, &segment.name)?;
        }
        Ok(())
    }

    /// Exports what changed since the last export as one new segment (none when nothing changed): sealed into the
    /// local outbox, committed in the state, then published. Rewrites this device's status. Returns the record count.
    fn export(&mut self) -> Result<usize> {
        self.flush_outbox()?;
        let now = util::now_iso();
        let plan = records::plan_export(&self.store.graph, &self.state, &self.device.device, &now);
        if !plan.records.is_empty() {
            let payload = records::encode_payload(&plan.records)?;
            let seq = self.state.seq + 1;
            let sealed = Segment::seal(&self.author(), seq, &self.state.prev_hash, &now, &payload)?;
            local::outbox_put(&self.home, &sealed)?;
            self.state.seq = seq;
            self.state.prev_hash = sealed.hash;
            plan.settle(&mut self.state);
            self.save_state()?;
            self.flush_outbox()?;
        }
        self.publish_status()?;
        Ok(plan.records.len())
    }

    /// Facts this device exported as its own (not imported).
    fn own_facts(&self) -> u64 {
        let n = self
            .state
            .exported
            .iter()
            .filter(|(sid, exported)| exported.link.is_none() && !self.state.known.contains_key(*sid))
            .count();
        u64::try_from(n).unwrap_or(u64::MAX)
    }

    fn publish_status(&self) -> Result<()> {
        let status = DeviceStatus::issue(
            &self.secrets.device_key,
            &self.device.user,
            &util::now_iso(),
            self.state.seq,
            self.own_facts(),
        );
        self.folder.write_status(&status)
    }

    /// Reads every other certified device's journal from this device's cursor: verify, then decrypt. A device
    /// with a gap, a fork, a segment that does not decrypt or an invalid revocation file is held at its last
    /// good segment (or entirely) with a warning.
    fn gather(&self) -> Result<Gathered> {
        let mut out = Gathered::default();
        let own = &self.device.device;
        match self.folder.revocation(own, &self.root_pub) {
            Ok(Some(_)) => out
                .warnings
                .push("this machine has been revoked: other machines no longer apply its new facts".to_owned()),
            Ok(None) => {}
            Err(e) => out.warnings.push(e.to_string()),
        }
        for id in self.folder.cert_ids()? {
            if id == *own {
                continue;
            }
            let (cert, device_pub) = match self.folder.read_cert(&id, &self.root_pub) {
                Ok(found) => found,
                Err(e) => {
                    out.warnings.push(format!("ignored devices/{id}.json: {e}"));
                    continue;
                }
            };
            let cut = match self.folder.revocation(&id, &self.root_pub) {
                Ok(cut) => cut,
                Err(e) => {
                    out.warnings.push(format!("{e}; holding device {} ({id})", cert.name));
                    continue;
                }
            };
            let start = self.state.cursors.get(&id).cloned().unwrap_or_default();
            let dir = self.folder.journal_dir(&id);
            let walk = Chain {
                dir: &dir,
                user: &self.device.user,
                device: &id,
                device_pub: &device_pub,
            }
            .walk(&start, cut)?;
            out.warnings.extend(walk.ignored);
            if let Some(hold) = &walk.hold {
                out.warnings.push(hold.describe(&format!("{} ({id})", cert.name)));
            }
            let mut cursor = start.clone();
            for verified in walk.segments {
                let seq = verified.segment.seq;
                let opened = verified
                    .segment
                    .open(&self.secrets.mind_key)
                    .and_then(|plain| records::decode_payload(&plain));
                let found = match opened {
                    Ok(found) => found,
                    Err(e) => {
                        out.warnings.push(format!(
                            "device {} ({id}): segment {seq} cannot be read ({e}); holding at the last good segment",
                            cert.name
                        ));
                        break;
                    }
                };
                if !found.is_empty() {
                    out.sources.insert(cert.name.clone());
                }
                out.records.extend(found);
                cursor = Cursor {
                    seq,
                    hash: verified.hash,
                };
            }
            if cursor != start {
                out.cursors.push((id, cursor));
            }
        }
        Ok(out)
    }
}

/// Creates the device key and certificate, publishes the certificate and writes `device.json`.
fn enroll_device(home: &Home, store: &Store, identity: &Identity, root: &Path, enroll: &Enroll) -> Result<DeviceFile> {
    let folder = Folder::new(root, &identity.user_fp());
    let device_key = keys::new_device_key()?;
    let info = DeviceInfo {
        name: device_name(&enroll.name)?,
        device_kind: device_kind(enroll.kind.as_deref())?,
        os: std::env::consts::OS.to_owned(),
        arch: std::env::consts::ARCH.to_owned(),
    };
    let cert = DeviceCert::issue(&identity.root, &device_key.verifying_key(), &info, &util::now_iso());
    folder.publish_cert(&cert)?;
    let seal_key = keys::device_seal_key(store.vmk())?;
    let secrets = Secrets {
        device_key,
        mind_key: identity.mind,
    };
    let device = DeviceFile::create(cert, root, &identity.root_pub(), &secrets, &seal_key)?;
    local::outbox_clear(home)?;
    device.save(home)?;
    Ok(device)
}

fn show_code(out: &mut dyn Write, code: &RecoveryCode) -> Result<()> {
    say(out, &format!("Recovery code: {}", code.display()))?;
    say(
        out,
        "Write this down; it restores your mind on a new machine and adds machines. It is not shown again.",
    )
}

/// `init`: the first device of a new Mind Share.
pub(crate) fn init(ctx: &Context, enroll: &Enroll, code_out: Option<&Path>, out: &mut dyn Write) -> Result<()> {
    let home = Home::new(&ctx.omp_home);
    refuse_if_enrolled(&home)?;
    device_name(&enroll.name)?;
    device_kind(enroll.kind.as_deref())?;
    if let Some(path) = code_out
        && path.exists()
    {
        return Err(Error::msg(format!(
            "{} already exists; pick a new file for the recovery code",
            path.display()
        )));
    }
    let store = Store::open(&ctx.omp_home, &passphrase(ctx)?)?;
    let root = folder_root(enroll.folder.as_deref())?;
    let code = RecoveryCode::generate()?;
    let identity = Identity::from_code(&code)?;
    let device = enroll_device(&home, &store, &identity, &root, enroll)?;
    // Shown before anything else can fail: without it the Mind Share cannot add machines or be restored.
    if let Some(path) = code_out {
        match util::write_new(path, format!("{}\n", code.display()).as_bytes(), Access::Private) {
            Ok(()) => say(
                out,
                &format!(
                    "Recovery code written to {}; copy it somewhere safe off this machine, then delete the file.",
                    path.display()
                ),
            )?,
            Err(e) => {
                say(out, &format!("Could not write the recovery code to {} ({e}).", path.display()))?;
                show_code(out, &code)?;
            }
        }
    } else {
        show_code(out, &code)?;
    }
    let mut session = Session::with(home, device, store, Some(State::default()))?;
    let exported = session.export()?;
    say(
        out,
        &format!(
            "\"{}\" ({}) started Mind Share {} in {}; exported {exported} record{}.",
            session.device.name,
            session.device.device,
            session.device.user,
            session.folder.base().display(),
            plural(exported)
        ),
    )
}

/// `join`: another device, proven by the recovery code.
pub(crate) fn join(ctx: &Context, enroll: &Enroll, out: &mut dyn Write) -> Result<()> {
    let home = Home::new(&ctx.omp_home);
    refuse_if_enrolled(&home)?;
    device_name(&enroll.name)?;
    device_kind(enroll.kind.as_deref())?;
    let store = Store::open(&ctx.omp_home, &passphrase(ctx)?)?;
    let code = recovery_code(ctx)?;
    let identity = Identity::from_code(&code)?;
    let root = folder_root(enroll.folder.as_deref())?;
    let folder = Folder::new(&root, &identity.user_fp());
    let root_pub = identity.root_pub();
    let members = folder
        .cert_ids()?
        .iter()
        .filter(|id| folder.read_cert(id, &root_pub).is_ok())
        .count();
    if members == 0 {
        return Err(Error::msg(format!(
            "no Mind Share for that recovery code in {} (check the code and the folder, and that the sync client has finished downloading)",
            root.display()
        )));
    }
    let device = enroll_device(&home, &store, &identity, &root, enroll)?;
    let mut session = Session::with(home, device, store, Some(State::default()))?;
    let exported = session.export()?;
    say(
        out,
        &format!(
            "\"{}\" ({}) joined Mind Share {} ({members} other machine{}); exported {exported} record{}.",
            session.device.name,
            session.device.device,
            session.device.user,
            plural(members),
            plural(exported)
        ),
    )?;
    say(out, "Run `lucid-mindshare sync` to merge the other machines' facts.")
}

/// "+N facts, ~M forgotten, +K links from <devices>".
fn summary(report: &MergeReport, sources: &BTreeSet<String>) -> String {
    let mut text = format!(
        "+{} facts, ~{} forgotten, +{} links",
        report.added.len(),
        report.forgotten,
        report.links_added
    );
    if report.restored > 0 {
        let _ = write!(text, ", {} restored", report.restored);
    }
    if report.links_removed > 0 {
        let _ = write!(text, ", -{} links", report.links_removed);
    }
    if sources.is_empty() {
        text.push_str(" (nothing new from other machines)");
    } else {
        text.push_str(" from ");
        text.push_str(&sources.iter().map(String::as_str).collect::<Vec<_>>().join(", "));
    }
    text
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(max).collect();
    cut.push('…');
    cut
}

fn merge_into(session: &Session, state: &mut State, gathered: Vec<Record>) -> Result<(Graph, MergeReport)> {
    let mut graph = session.store.graph.clone();
    let mut ids = Snowflake::new()?;
    let report = records::merge(
        &mut graph,
        state,
        gathered,
        &mut Stamp {
            ids: &mut ids,
            now_ms: util::now_ms(),
        },
    );
    Ok((graph, report))
}

fn check_app(guard: Guard, changes: usize) -> Result<()> {
    if guard == Guard::Force {
        return Ok(());
    }
    match lucid_app_state() {
        AppState::Stopped => Ok(()),
        AppState::Running => Err(Error::msg(format!(
            "Quit LUCID, then run `lucid-mindshare sync` again to merge {changes} facts."
        ))),
        AppState::Unknown(why) => Err(Error::msg(format!(
            "could not tell whether LUCID is running ({why}); quit LUCID, then run `lucid-mindshare sync --force` to merge {changes} facts."
        ))),
    }
}

/// `sync`: export, import, merge.
pub(crate) fn sync(ctx: &Context, run: Run, guard: Guard, out: &mut dyn Write) -> Result<()> {
    let mut session = Session::open(ctx)?;
    if run == Run::DryRun {
        return dry_run(&session, out);
    }
    let exported = session.export()?;
    let gathered = session.gather()?;
    for warning in &gathered.warnings {
        say(out, &format!("warning: {warning}"))?;
    }
    let mut state = session.state.clone();
    let (graph, report) = merge_into(&session, &mut state, gathered.records)?;
    for (id, cursor) in gathered.cursors {
        state.cursors.insert(id, cursor);
    }
    if report.changes_graph() {
        check_app(guard, report.changes())?;
        session.store.save(&graph, &session.home.backups())?;
    }
    session.state = state;
    session.save_state()?;
    say(out, &format!("exported {exported} record{}", plural(exported)))?;
    say(out, &summary(&report, &gathered.sources))
}

/// `sync --dry-run`: what would be exported and merged; writes nothing.
fn dry_run(session: &Session, out: &mut dyn Write) -> Result<()> {
    let plan = records::plan_export(&session.store.graph, &session.state, &session.device.device, &util::now_iso());
    let mut state = session.state.clone();
    plan.settle(&mut state);
    let gathered = session.gather()?;
    for warning in &gathered.warnings {
        say(out, &format!("warning: {warning}"))?;
    }
    let (_, report) = merge_into(session, &mut state, gathered.records)?;
    say(
        out,
        &format!("dry run: would export {} record{}", plan.records.len(), plural(plan.records.len())),
    )?;
    say(out, &format!("would merge: {}", summary(&report, &gathered.sources)))?;
    for fact in &report.added {
        say(out, &format!("{} | {} | {}", fact.kind, fact.entity, truncate(&fact.statement, 100)))?;
    }
    Ok(())
}

/// `devices`: the machines list, from public files only.
pub(crate) fn show_devices(ctx: &Context, format: Format, html: Option<&Path>, out: &mut dyn Write) -> Result<()> {
    let home = Home::new(&ctx.omp_home);
    let device = DeviceFile::require(&home)?;
    let root_pub = device.root_pub()?;
    let folder = Folder::new(&device.folder(), &device.user);
    let listing = devices::list(&folder, &root_pub, &device.device)?;
    match format {
        Format::Json => {
            let text = serde_json::to_string_pretty(&listing.rows)
                .map_err(|e| Error::msg(format!("devices encode: {e}")))?;
            say(out, &text)?;
        }
        Format::Table => {
            for warning in &listing.warnings {
                say(out, &format!("warning: {warning}"))?;
            }
            write!(out, "{}", devices::table(&listing.rows)).map_err(|e| Error::Io("stdout".to_owned(), e))?;
        }
    }
    if let Some(path) = html {
        let page = devices::html(
            &listing.rows,
            &device.user,
            &folder.base().display().to_string(),
            &util::now_iso(),
        );
        std::fs::write(path, page).map_err(Error::io(path))?;
        if format == Format::Table {
            let n = listing.rows.len();
            say(out, &format!("wrote {} ({n} machine{})", path.display(), plural(n)))?;
        }
    }
    Ok(())
}

/// `status`: this device, the folder, the user fingerprint, the pending export count (with the unlock only),
/// the last sync and whether LUCID runs.
pub(crate) fn status(ctx: &Context, out: &mut dyn Write) -> Result<()> {
    let home = Home::new(&ctx.omp_home);
    let device = DeviceFile::require(&home)?;
    let root_pub = device.root_pub()?;
    let folder = Folder::new(&device.folder(), &device.user);
    let cert = &device.cert;
    say(
        out,
        &format!(
            "This device:   {} ({}), {}, {}/{}",
            cert.name, cert.device, cert.device_kind, cert.os, cert.arch
        ),
    )?;
    let reachable = if folder.base().is_dir() { "" } else { " (not reachable)" };
    say(out, &format!("Folder:        {}{reachable}", folder.base().display()))?;
    say(out, &format!("User:          {}", device.user))?;
    let device_pub = keys::pub_from_b64(&cert.sign_pub, "sign_pub")?;
    let last = folder
        .read_status(&device.device, &device.user, &device_pub)
        .map_or_else(|| "never".to_owned(), |s| format!("{} (segment {})", s.last_seen, s.head_seq));
    say(out, &format!("Last sync:     {last}"))?;
    if let Ok(Some(cut)) = folder.revocation(&device.device, &root_pub) {
        say(out, &format!("Revoked:       yes, after segment {cut}"))?;
    }
    if ctx.passphrase.is_some() {
        let session = Session::open(ctx)?;
        let plan = records::plan_export(&session.store.graph, &session.state, &session.device.device, &util::now_iso());
        say(out, &format!("Pending export: {} record{}", plan.records.len(), plural(plan.records.len())))?;
    } else {
        say(out, "Pending export: unlock needed for pending count (set LUCID_KG_PASSPHRASE)")?;
    }
    say(out, &format!("LUCID app:     {}", lucid_app_state().describe()))
}

/// `revoke`: signs a revocation with the root key (needs the recovery code).
pub(crate) fn revoke(ctx: &Context, target: &str, out: &mut dyn Write) -> Result<()> {
    let session = Session::open(ctx)?;
    let code = recovery_code(ctx)?;
    let identity = Identity::from_code(&code)?;
    if identity.root_pub() != session.root_pub {
        return Err(Error::msg("that recovery code is not this Mind Share's"));
    }
    let folder = &session.folder;
    let mut found = Vec::new();
    for id in folder.cert_ids()? {
        if let Ok((cert, device_pub)) = folder.read_cert(&id, &session.root_pub)
            && (id == target || cert.name == target)
        {
            found.push((id, cert, device_pub));
        }
    }
    if found.len() > 1 {
        return Err(Error::msg(format!(
            "several machines are named \"{target}\"; revoke by device id"
        )));
    }
    let Some((id, cert, device_pub)) = found.pop() else {
        return Err(Error::msg(format!("no machine named or with id \"{target}\"")));
    };
    if folder.revocation(&id, &session.root_pub)?.is_some() {
        return Err(Error::msg(format!("\"{}\" ({id}) is already revoked", cert.name)));
    }
    let dir = folder.journal_dir(&id);
    let walk = Chain {
        dir: &dir,
        user: &session.device.user,
        device: &id,
        device_pub: &device_pub,
    }
    .walk(&Cursor::default(), None)?;
    let cut_seq = walk.segments.last().map_or(0, |v| v.segment.seq);
    folder.write_revocation(&Revocation::issue(&identity.root, &id, cut_seq, &util::now_iso()))?;
    say(
        out,
        &format!(
            "Revoked \"{}\" ({id}): its segments after {cut_seq} are no longer applied.",
            cert.name
        ),
    )?;
    say(
        out,
        "v0 keeps one content key: a revoked machine that still reaches the folder can still read it.",
    )
}
