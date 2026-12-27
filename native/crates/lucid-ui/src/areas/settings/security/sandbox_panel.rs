// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/sandbox_panel.ts` (P-SANDBOX.5, ADR-0169): the Security panel's
//! "Runtime sandbox" accordion. [`sandbox_section`] turns the engine's `SandboxStatusView` (the
//! `sandbox` of `GET /api/security`, `desktop/dev.ts:3213`) into blocks; [`SandboxPanel`] draws
//! them and sends the switch, prepare, add-folder and revoke actions. The engine decides every
//! action (policy, administrator prompts); the panel reports what happened.

use crate::areas::settings::form::clicked_once;
use egui::{Color32, RichText, Role, Sense, Ui, WidgetInfo};
use lucid_ui_kit::parts::{Button, ButtonKind, Tone as ChipTone, keyed, pill, section_sub};
use lucid_ui_kit::type_scale::TypeStyle;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::{Value, json};

use super::super::fetch::Call;
use super::{Tone, data};
use crate::areas::{AreaCtx, EngineCall};

/// A string field, or "".
fn st<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// A bool field, or false.
fn bo(v: &Value, k: &str) -> bool {
    v.get(k).and_then(Value::as_bool).unwrap_or(false)
}

fn backend_label(b: &str) -> Option<&'static str> {
    Some(match b {
        "bwrap" => "Linux bubblewrap",
        "seatbelt" => "macOS Seatbelt",
        "appcontainer" => "Windows AppContainer",
        "mxc" => "Microsoft eXecution Container",
        "noop" => "disclosed passthrough",
        _ => return None,
    })
}

fn tier_label(t: &str) -> Option<&'static str> {
    Some(match t {
        "base-container" => "kernel BaseContainer tier",
        "appcontainer-bfs" => "AppContainer + BFS tier",
        "appcontainer-dacl" => "AppContainer tier",
        _ => return None,
    })
}

/// The one actionable cause per engine fallback kind; an unknown kind keeps the generic text.
fn fallback_headline(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "user-off" => "Not isolated: you turned the Windows sandbox off",
        "mxc-prep-pending" | "mxc-loopback" => {
            "Not isolated yet: this PC needs a one-time admin step"
        }
        "helper-loopback" => {
            "Not isolated yet: the sandbox's one-time network registration is missing"
        }
        "runtime-probe" => "Not isolated: the agent could not start inside the container",
        "mxc-round-trip" => "Not isolated: the container started but failed its self-test",
        "mxc-refused" => {
            "Not isolated: the container files on disk do not match the trusted version"
        }
        "mxc-no-probe" => "Not isolated: the container program did not answer",
        "helper-probe" => "Not isolated: the Windows AppContainer helper failed its self-test",
        "mxc-not-staged" | "helper-missing" => {
            "Not isolated: no container runtime is installed on this PC"
        }
        _ => return None,
    })
}

fn mode_label(m: &str) -> &str {
    match m {
        "rx" => "read-only",
        "rw" => "read-write",
        other => other,
    }
}

/// What a sandbox button asks the engine to do.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SbxAction {
    /// `POST /api/security/sandbox/mode` with `auto`, `off` or `unregister`.
    Mode(&'static str),
    /// `POST /api/security/mxc/prepare`.
    Prepare,
    /// `POST /api/security/sandbox-grant/add` with `rx` or `rw` (the engine opens the picker).
    AddFolder(&'static str),
    /// `POST /api/security/sandbox-grant/revoke` for this path.
    Revoke(String),
}

impl SbxAction {
    /// The engine call this action makes.
    pub fn call(&self) -> EngineCall {
        match self {
            Self::Mode(m) => EngineCall::post(
                "/api/security/sandbox/mode",
                json!({ "mode": m }).to_string(),
            ),
            Self::Prepare => EngineCall::post("/api/security/mxc/prepare", "{}"),
            Self::AddFolder(m) => EngineCall::post(
                "/api/security/sandbox-grant/add",
                json!({ "mode": m }).to_string(),
            ),
            Self::Revoke(p) => EngineCall::post(
                "/api/security/sandbox-grant/revoke",
                json!({ "path": p }).to_string(),
            ),
        }
    }

    /// The toast for the engine's reply (`app.ts:21029-21080`); `None` for a cancelled folder pick.
    pub fn toast(&self, reply: Option<&Value>) -> Option<ToastOpts> {
        let detail = reply.map_or("", |r| st(r, "detail")).to_owned();
        let ok = |k| reply.is_some_and(|r| bo(r, k));
        let (good, title, bad_title, fallback) = match self {
            Self::Mode(m) => (
                ok("changed"),
                match *m {
                    "off" => "Sandbox off",
                    "auto" => "Sandbox on",
                    _ => "Registration removed",
                },
                "Sandbox unchanged",
                "The change did not apply.",
            ),
            Self::Prepare => (
                ok("changed"),
                "Host prepared",
                "Host not prepared",
                "The step did not apply.",
            ),
            Self::AddFolder(_) => {
                if ok("cancelled") {
                    return None;
                }
                (
                    ok("added"),
                    "Folder added",
                    "Folder not added",
                    "The permission did not apply.",
                )
            }
            Self::Revoke(p) => {
                let good = ok("revoked");
                let desc = if good {
                    format!(
                        "Removed the grant for {p}. Restart affected MXC agents to clear their launch permissions."
                    )
                } else if detail.is_empty() {
                    "The ACL change did not apply. The grant stays listed.".to_owned()
                } else {
                    detail
                };
                let mut t = ToastOpts::new(
                    if good {
                        "Grant revoked"
                    } else {
                        "Revoke failed"
                    },
                    desc,
                )
                .timeout(if good { 4000.0 } else { 5000.0 });
                if !good {
                    t.tone = ToastTone::Warn;
                }
                return Some(t);
            }
        };
        let (ok_ms, bad_ms) = match self {
            Self::Prepare => (6000.0, 8000.0),
            _ => (5000.0, 6000.0),
        };
        let mut t = if good {
            ToastOpts::new(title, detail).timeout(ok_ms)
        } else {
            ToastOpts::new(
                bad_title,
                if detail.is_empty() {
                    fallback.to_owned()
                } else {
                    detail
                },
            )
            .timeout(bad_ms)
        };
        if !good {
            t.tone = ToastTone::Warn;
        }
        Some(t)
    }
}

/// One button in a control block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SbxButton {
    /// Label.
    pub label: &'static str,
    /// Tip (`Title|Description`).
    pub tip: &'static str,
    /// What it does.
    pub action: SbxAction,
}

/// One entry of a list block (a grant, a runtime folder, a refused reach-out).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SbxItem {
    /// Pills before the title.
    pub pills: Vec<(Tone, String)>,
    /// Host or path.
    pub title: String,
    /// The line under it.
    pub note: String,
    /// Revoke button tip and path, for a grant.
    pub revoke: Option<(&'static str, String)>,
}

/// One block of the accordion body, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SbxBlock {
    /// A posture or note row: optional pill, then text.
    Row {
        /// Row tone.
        tone: Tone,
        /// Pill tone and text.
        pill: Option<(Tone, String)>,
        /// Text.
        text: String,
    },
    /// A paragraph with buttons.
    Ctl {
        /// Text.
        text: String,
        /// Buttons.
        buttons: Vec<SbxButton>,
    },
    /// A headed list.
    List {
        /// Heading.
        head: &'static str,
        /// Entries.
        items: Vec<SbxItem>,
    },
}

/// The accordion: title "Runtime sandbox", a subtitle, whether it starts open, a count badge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxSection {
    /// Subtitle.
    pub sub: String,
    /// Starts expanded.
    pub open: bool,
    /// Badge.
    pub count: Option<String>,
    /// Body.
    pub blocks: Vec<SbxBlock>,
}

impl SandboxSection {
    /// Every visible string in drawing order (title, subtitle, badge, body, button labels).
    pub fn text(&self) -> String {
        let mut out = format!(
            "Runtime sandbox{}{}",
            self.sub,
            self.count.as_deref().unwrap_or("")
        );
        for b in &self.blocks {
            match b {
                SbxBlock::Row { pill, text, .. } => {
                    if let Some((_, p)) = pill {
                        out.push_str(p);
                    }
                    out.push_str(text);
                }
                SbxBlock::Ctl { text, buttons } => {
                    out.push_str(text);
                    for x in buttons {
                        out.push_str(x.label);
                    }
                }
                SbxBlock::List { head, items } => {
                    out.push_str(head);
                    for i in items {
                        for (_, p) in &i.pills {
                            out.push_str(p);
                        }
                        out.push_str(&i.title);
                        if i.revoke.is_some() {
                            out.push_str("Revoke");
                        }
                        out.push_str(&i.note);
                    }
                }
            }
        }
        out
    }
}

/// The MXC host-prep block (`mxcPrepSection`), when MXC is staged.
fn mxc_prep(c: Option<&Value>) -> Option<SbxBlock> {
    let m = c?.get("mxc")?;
    if !bo(m, "staged") {
        return None;
    }
    let prep: Vec<&str> = m
        .get("prepNeeded")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let boot_task = m.get("bootTask").and_then(Value::as_bool);
    let mut steps: Vec<&str> = Vec::new();
    if prep.contains(&"prepare-system-drive") {
        steps.push("grant the container read access to the system-drive root");
    }
    if prep.contains(&"prepare-null-device") {
        steps.push(if boot_task == Some(true) {
            "make the NUL device usable by the container (resets at every boot)"
        } else {
            "make the NUL device usable by the container and install a startup task that redoes it after every reboot"
        });
    }
    if bo(m, "loopbackNeeded") {
        steps.push("register the container's loopback exemption so it can reach the egress proxy");
    }
    let boot = match boot_task {
        None => "",
        Some(true) => " A startup task re-prepares the NUL device after every reboot.",
        Some(false) => {
            " No startup task is installed yet, so after a reboot this host may need Prepare host again."
        }
    };
    let tier_raw = m.get("tier").and_then(Value::as_str);
    let tier = tier_raw
        .and_then(tier_label)
        .or(tier_raw)
        .unwrap_or("unknown tier");
    if steps.is_empty() {
        return Some(SbxBlock::Row {
            tone: Tone::Muted,
            pill: None,
            text: format!("MXC executor staged ({tier}); the host is prepared.{boot}"),
        });
    }
    let n = steps.len();
    Some(SbxBlock::Ctl {
        text: format!(
            "The Microsoft eXecution Container executor is staged ({tier}) but this host still needs {} administrator step{}: {}. Until then the agent runs on the previous sandbox or the disclosed passthrough.",
            if n == 1 {
                "one".to_owned()
            } else {
                n.to_string()
            },
            if n == 1 { "" } else { "s" },
            steps.join("; ")
        ),
        buttons: vec![SbxButton {
            label: "Prepare host (administrator)",
            tip: "Prepare host (administrator)|Runs wxc-host-prep, the loopback registration and the NUL device startup task behind one Windows administrator prompt. Nothing runs without that approval; LUCID re-checks the real state afterwards.",
            action: SbxAction::Prepare,
        }],
    })
}

/// The Windows sandbox switch (`controlSection`).
fn control(c: Option<&Value>) -> Option<SbxBlock> {
    let c = c.filter(|c| bo(c, "available"))?;
    if bo(c, "policyLocked") {
        return Some(SbxBlock::Row {
            tone: Tone::Muted,
            pill: None,
            text: "Your organization's policy keeps the sandbox on. It cannot be turned off here."
                .to_owned(),
        });
    }
    if bo(c, "userOff") {
        let mut buttons = vec![SbxButton {
            label: "Turn on",
            tip: "Turn on|Run the agent inside the Windows AppContainer again. The first time, Windows asks for administrator approval once.",
            action: SbxAction::Mode("auto"),
        }];
        if bo(c, "registered") {
            buttons.push(SbxButton {
                label: "Remove from Windows",
                tip: "Remove from Windows|Removes the sandbox's one-time loopback registration (asks for administrator approval). Turning the sandbox on again re-registers it.",
                action: SbxAction::Mode("unregister"),
            });
        }
        return Some(SbxBlock::Ctl {
            text: "You turned the sandbox off. The agent runs as the disclosed passthrough; the argv gate and the scanner still apply.".to_owned(),
            buttons,
        });
    }
    Some(SbxBlock::Ctl {
        text: "The Windows sandbox is on when this host can run the agent inside it.".to_owned(),
        buttons: vec![SbxButton {
            label: "Turn off",
            tip: "Turn off|Run the agent as the disclosed passthrough instead. No administrator approval needed; the agent restarts.",
            action: SbxAction::Mode("off"),
        }],
    })
}

/// Add folder (`addFolderRow`).
fn add_folder(c: Option<&Value>) -> Option<SbxBlock> {
    let c = c.filter(|c| bo(c, "available"))?;
    if bo(c, "foldersLocked") {
        return Some(SbxBlock::Row {
            tone: Tone::Muted,
            pill: None,
            text: "Your organization manages which folders the sandbox can reach. Ask your administrator to add one.".to_owned(),
        });
    }
    Some(SbxBlock::Ctl {
        text: "Give the sandbox access to another folder. Windows opens its folder picker; nothing is granted until you choose one.".to_owned(),
        buttons: vec![
            SbxButton {
                label: "Add folder (read-only)",
                tip: "Add folder (read-only)|The agent can read this folder but not change it.",
                action: SbxAction::AddFolder("rx"),
            },
            SbxButton {
                label: "Add folder (read-write)",
                tip: "Add folder (read-write)|The agent can read, create and change files in this folder.",
                action: SbxAction::AddFolder("rw"),
            },
        ],
    })
}

fn mode_pill(mode: &str) -> (Tone, String) {
    (Tone::Muted, mode_label(mode).to_owned())
}

fn grants_block(grants: &[Value]) -> Option<SbxBlock> {
    if grants.is_empty() {
        return None;
    }
    let items = grants
        .iter()
        .map(|g| {
            let un = bo(g, "unconfirmed");
            let mut pills = Vec::new();
            if un {
                pills.push((Tone::Bad, "not confirmed".to_owned()));
            }
            pills.push(mode_pill(st(g, "mode")));
            let reason = st(g, "reason");
            let date: String = st(g, "grantedAt").chars().take(10).collect();
            SbxItem {
                pills,
                title: st(g, "path").to_owned(),
                note: if un {
                    "Found in an old grant list the agent could edit, so the sandbox does not use it. To use this folder, add it again with Add folder; otherwise Revoke it.".to_owned()
                } else {
                    format!("{} \u{b7} {date}", if reason.is_empty() { "no reason given" } else { reason })
                },
                revoke: Some((
                    if un {
                        "Revoke|Remove any Windows permission still on this folder and this row."
                    } else {
                        "Revoke|Remove the Windows permission and the saved grant. Restart affected MXC agents to clear their launch permissions."
                    },
                    st(g, "path").to_owned(),
                )),
            }
        })
        .collect();
    Some(SbxBlock::List {
        head: "Directory grants (standing, until revoked)",
        items,
    })
}

fn runtime_folders(folders: &[Value]) -> Option<SbxBlock> {
    if folders.is_empty() {
        return None;
    }
    let items = folders
        .iter()
        .map(|f| SbxItem {
            pills: vec![mode_pill(st(f, "mode"))],
            title: st(f, "path").to_owned(),
            note: st(f, "why").to_owned(),
            revoke: None,
        })
        .collect();
    Some(SbxBlock::List {
        head: "Always allowed (LUCID's runtime and your organization's policy)",
        items,
    })
}

/// The posture row(s) (`postureLine`).
fn posture(s: &Value, c: Option<&Value>, out: &mut Vec<SbxBlock>) {
    let row = |tone, p: (Tone, &str), text: String| SbxBlock::Row {
        tone,
        pill: Some((p.0, p.1.to_owned())),
        text,
    };
    let isolated = bo(s, "isolated");
    let blocked = st(s, "execBlocked");
    if !isolated && blocked.is_empty() && c.is_some_and(|c| bo(c, "userOff")) {
        out.push(row(Tone::Warn, (Tone::Warn, "off"), "Exec is not runtime-isolated: you turned the Windows sandbox off. The argv gate + in-process scanner still apply.".to_owned()));
        return;
    }
    if !blocked.is_empty() {
        out.push(row(
            Tone::Bad,
            (Tone::Bad, "exec blocked"),
            format!("Exec is fail-closed BLOCKED: {blocked}"),
        ));
        return;
    }
    if isolated {
        let b = s.get("backend").and_then(Value::as_str).unwrap_or("noop");
        let backend = backend_label(b).unwrap_or(if b.is_empty() { "?" } else { b });
        let t = st(s, "tier");
        let tier = if t.is_empty() {
            String::new()
        } else {
            format!(" ({})", tier_label(t).unwrap_or(t))
        };
        out.push(row(Tone::Good, (Tone::Good, "isolated"), format!("Exec runs runtime-isolated via {backend}{tier} - declared network/exec caps enforced.")));
        return;
    }
    let fb: &[Value] = s
        .get("fallback")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice);
    if let Some(head) = fb.first()
        && let Some(h) = fallback_headline(st(head, "kind"))
    {
        out.push(row(Tone::Warn, (Tone::Warn, "not isolated"), format!("{h}. {}. Until then exec runs as the disclosed passthrough; the argv gate + in-process scanner still apply.", st(head, "detail"))));
        if fb.len() > 1 {
            let rest: Vec<&str> = fb[1..].iter().map(|f| st(f, "detail")).collect();
            out.push(SbxBlock::Row {
                tone: Tone::Muted,
                pill: None,
                text: format!("Also: {}.", rest.join("; ")),
            });
        }
        return;
    }
    out.push(row(Tone::Warn, (Tone::Warn, "not isolated"), format!("Exec is not runtime-isolated on {} (disclosed passthrough). The argv gate + in-process scanner still apply; no capable sandbox backend on this host - on Windows the MXC executor or the lucid-appcontainer helper is missing, needs host prep, or failed its containment probe.", st(s, "platform"))));
}

fn egress(s: &Value) -> Option<SbxBlock> {
    if !bo(s, "isolated") {
        return None;
    }
    Some(if bo(s, "proxied") {
        SbxBlock::Row { tone: Tone::Good, pill: Some((Tone::Good, "mediated".to_owned())), text: "Subprocess egress is routed through the loopback proxy - every DNS/CONNECT is decided by your egress policy.".to_owned() }
    } else {
        SbxBlock::Row {
            tone: Tone::Warn,
            pill: Some((Tone::Warn, "network-off".to_owned())),
            text: "No egress proxy this session - subprocess network is denied (fail-closed)."
                .to_owned(),
        }
    })
}

/// Builds the "Runtime sandbox" accordion from a `SandboxStatusView`; `None` when there is
/// nothing to show (no state, no grants, no switch). `open` starts false unless the state is
/// worth noticing (not isolated, or blocked); the host ORs in its remembered expanded state.
pub fn sandbox_section(status: Option<&Value>) -> Option<SandboxSection> {
    let status = status.filter(|v| v.is_object());
    let s = status
        .and_then(|v| v.get("state"))
        .filter(|s| s.is_object());
    let arr = |k: &str| {
        status
            .and_then(|v| v.get(k))
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice)
    };
    let grants = arr("grants");
    let c = status
        .and_then(|v| v.get("control"))
        .filter(|c| c.is_object());
    let ctl: Vec<SbxBlock> = [control(c), mxc_prep(c)].into_iter().flatten().collect();
    let folders: Vec<SbxBlock> = [
        add_folder(c),
        grants_block(grants),
        runtime_folders(arr("runtimeFolders")),
    ]
    .into_iter()
    .flatten()
    .collect();
    let Some(s) = s else {
        if grants.is_empty() && ctl.is_empty() {
            return None;
        }
        let n = grants.len();
        return Some(SandboxSection {
            sub: if n == 0 {
                "not started".to_owned()
            } else {
                format!("{n} directory grant{}", if n == 1 { "" } else { "s" })
            },
            open: false,
            count: (n > 0).then(|| n.to_string()),
            blocks: ctl.into_iter().chain(folders).collect(),
        });
    };
    let blocks_in = arr("egressBlocks");
    let isolated = bo(s, "isolated");
    let blocked = !st(s, "execBlocked").is_empty();
    let user_off = c.is_some_and(|c| bo(c, "userOff"));
    let head_kind = s
        .get("fallback")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .map_or("", |f| st(f, "kind"));
    let prep_first = !isolated
        && !blocked
        && !user_off
        && matches!(head_kind, "mxc-prep-pending" | "mxc-loopback");
    let mut blocks = Vec::new();
    posture(s, c, &mut blocks);
    if prep_first {
        blocks.extend(mxc_prep(c));
        blocks.extend(egress(s));
        blocks.extend(control(c));
    } else {
        blocks.extend(egress(s));
        blocks.extend(ctl);
    }
    blocks.extend(folders);
    if !blocks_in.is_empty() {
        blocks.push(SbxBlock::List {
            head: "Subprocess reach-outs refused (this session)",
            items: blocks_in
                .iter()
                .map(|b| SbxItem {
                    pills: vec![(Tone::Bad, st(b, "channel").to_owned())],
                    title: st(b, "host").to_owned(),
                    note: st(b, "reason").to_owned(),
                    revoke: None,
                })
                .collect(),
        });
    } else if isolated {
        blocks.push(SbxBlock::Row {
            tone: Tone::Muted,
            pill: None,
            text: "No subprocess reach-outs have been refused this session.".to_owned(),
        });
    }
    let sub = if blocked {
        "exec blocked \u{b7} fail-closed"
    } else if isolated {
        "runtime-isolated"
    } else {
        "not isolated \u{b7} disclosed"
    };
    Some(SandboxSection {
        sub: sub.to_owned(),
        open: !isolated || blocked,
        count: (!blocks_in.is_empty()).then(|| blocks_in.len().to_string()),
        blocks,
    })
}

/// Which glyph and kind a sandbox button draws.
fn face(a: &SbxAction) -> (&'static str, ButtonKind) {
    match a {
        SbxAction::Mode("auto") | SbxAction::Prepare => ("shield", ButtonKind::Ok),
        SbxAction::Mode(_) | SbxAction::Revoke(_) => ("close", ButtonKind::Default),
        SbxAction::AddFolder("rx") => ("plus", ButtonKind::Ok),
        SbxAction::AddFolder(_) => ("plus", ButtonKind::Default),
    }
}

/// The Security panel's "Runtime sandbox" section: draws [`sandbox_section`] of the snapshot the
/// shell already reads, sends the actions and toasts what the engine answered.
#[derive(Debug, Default)]
pub struct SandboxPanel {
    call: Call,
    pending: Option<SbxAction>,
    /// What the user did with the header; until then the posture decides.
    open: Option<bool>,
}

impl SandboxPanel {
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a plain on/off that every caller has as a bool"
    )]
    /// Draws the section for `status` (`sandbox` of `GET /api/security`). `stale` keeps the
    /// buttons off while the snapshot is older than the last action. Returns true when an
    /// action was answered, so the caller reads the snapshot again.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        status: Option<&Value>,
        stale: bool,
    ) -> bool {
        let mut read_again = false;
        if let Some(r) = self.call.poll()
            && let Some(a) = self.pending.take()
        {
            // Only an `ok` reply can report a change.
            let reply = r.as_ref().ok().filter(|v| v["ok"] == true).map(data);
            if let Some(t) = a.toast(reply) {
                ctx.toast(t);
            }
            read_again = true;
        }
        let Some(sec) = sandbox_section(status) else {
            return read_again;
        };
        let mut open = self.open.unwrap_or(sec.open);
        let was = open;
        // Disabled until the reload is in: the rows on screen are from before the action.
        let idle = !self.call.busy() && !stale && !read_again;
        let clicked = draw_section(ui, ctx, &sec, &mut open, idle);
        if open != was {
            self.open = Some(open);
        }
        if let Some(a) = clicked {
            self.call.send(ctx, a.call());
            self.pending = Some(a);
            ui.ctx().request_repaint();
        }
        read_again
    }
}

/// A wrapped paragraph in `color` at `size` px (`.sbx-row`, `.sbx-ctl-txt`): one block of text.
fn para(ui: &mut Ui, text: &str, size: f32, color: Color32) {
    let g = TypeStyle::new(size).wrapped(ui.ctx(), text, color, ui.available_width());
    let (rect, resp) = ui.allocate_exact_size(g.size(), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    ui.painter().galley(rect.min, g, color);
}

fn chip(tone: Tone) -> ChipTone {
    match tone {
        Tone::Good => ChipTone::Green,
        Tone::Warn => ChipTone::Amber,
        Tone::Bad => ChipTone::Red,
        Tone::Muted => ChipTone::Neutral,
    }
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that every caller has as a bool"
)]
/// Draws a built section; returns the action of a clicked button. Its buttons take input only
/// while `idle`.
pub fn draw_section(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    sec: &SandboxSection,
    open: &mut bool,
    idle: bool,
) -> Option<SbxAction> {
    let p = ctx.palette();
    let ink = |token: &str| p.color(token).unwrap_or(Color32::GRAY);
    let (text_ink, muted) = (ink("txt-2"), ink("txt-4"));
    let mut clicked = None;
    let count = sec.count.as_deref().unwrap_or("");
    section_sub(ui, "Runtime sandbox", &sec.sub, count, open, |ui| {
        ui.spacing_mut().item_spacing = egui::vec2(9.0, 7.0);
        for b in &sec.blocks {
            match b {
                SbxBlock::Row {
                    tone,
                    pill: pl,
                    text,
                } => {
                    ui.horizontal_top(|ui| {
                        if let Some((t, s)) = pl {
                            pill(ui, s, chip(*t));
                        }
                        if *tone == Tone::Muted {
                            para(ui, text, 11.5, muted);
                        } else {
                            para(ui, text, 12.5, text_ink);
                        }
                    });
                }
                SbxBlock::Ctl { text, buttons } => {
                    para(ui, text, 12.5, text_ink);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        for x in buttons {
                            let (icon, kind) = face(&x.action);
                            let b = Button::new(x.label).icon(icon).kind(kind).tip(x.tip);
                            if ui.add_enabled(idle, b).clicked() {
                                clicked = Some(x.action.clone());
                            }
                        }
                    });
                }
                SbxBlock::List { head, items } => {
                    ui.add_space(4.0);
                    ui.separator();
                    ui.add(
                        egui::Label::new(
                            RichText::new(head.to_uppercase())
                                .size(11.0)
                                .strong()
                                .color(ink("txt-3")),
                        )
                        .truncate(),
                    )
                    .on_hover_text(*head);
                    // The grants are read again while the panel is open: a press stays with its folder.
                    for i in items {
                        keyed(ui, ("grant", head, &i.title), |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                for (t, s) in &i.pills {
                                    pill(ui, s, chip(*t));
                                }
                                // Revoke pinned right; the path ellipsizes between it and the pills.
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if let Some((tip, path)) = &i.revoke {
                                            let b = Button::new("Revoke").icon("close").tip(tip);
                                            if clicked_once(&ui.add_enabled(idle, b)) {
                                                clicked = Some(SbxAction::Revoke(path.clone()));
                                            }
                                        }
                                        ui.with_layout(
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                let t = RichText::new(i.title.as_str())
                                                    .monospace()
                                                    .size(12.0);
                                                ui.add(egui::Label::new(t).truncate());
                                            },
                                        );
                                    },
                                );
                            });
                            // The unconfirmed row's sentence says what to do, so it wraps.
                            let wraps = i.pills.first().is_some_and(|(t, _)| *t == Tone::Bad)
                                && i.revoke.is_some();
                            if wraps {
                                para(ui, &i.note, 11.0, ink("txt-3"));
                            } else {
                                let t = RichText::new(i.note.as_str())
                                    .size(11.0)
                                    .color(ink("txt-3"));
                                ui.add(egui::Label::new(t).truncate());
                            }
                        });
                    }
                }
            }
        }
    });
    clicked
}
