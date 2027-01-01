// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-engine-rs --port N [--owners FILE] --engine-folder DIR -- PROGRAM ARGS...`
//!
//! Listens on 127.0.0.1:N, starts the TypeScript engine PROGRAM on a socket file, keeps it running and passes every
//! request on to it. DIR is where the engine is installed and becomes its process folder; the files of the group
//! `bundled` are read from `DIR/desktop`. PROGRAM has to be the engine
//! itself: a program that starts the engine in turn would not be recognized at the other end of the socket.
//!
//! `--owners FILE` names a JSON object from group to owner (`{"usage": "typescript"}`) that counts before the table this
//! program was built with. It is read at the start and again for each line `owners` on standard input. A file that
//! cannot be used stops the start; later, it is reported and nothing changes. A group changes its owner once the engine
//! is not busy. When the engine does not start then, the last owners that worked count again. With
//! `LUCID_ENGINE_COMPARE=1` this program answers the reads of the groups the TypeScript engine owns as well and logs
//! where the two differ.
//!
//! With `LUCID_ENGINE_HANDOFF=stdin` it is told the tokens as the first line on its standard input
//! (`docs/parity/engine-start-line.md`) and nowhere else. It then belongs to the app that wrote the line, and ends when
//! the engine does not come up at the first try. Without a line it makes a UI token up and tries again.
//!
//! The owner of the group `settings` writes the settings file (`docs/parity/settings-path.md`). The other engine sends it
//! its changes with the settings token of the app's line, or with one this program makes for the run.
//!
//! `lucid-engine-rs --port N --attach M` passes requests on to an engine on port M that somebody else started. It knows
//! no folder and no UI token, so it answers the routes this program owns with 501.

use std::cell::Cell;
use std::collections::HashMap;
use std::error::Error;
use std::ffi::OsString;
use std::io;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use lucid_base::build_flavor::{flavor_info, resolve_build_flavor};
use lucid_base::omp_helper::{self, OmpHelpers, Patience};
use lucid_base::repo_root::resolved_repo;
use lucid_engine::agent_sender::Senders;
use lucid_engine::agents::AgentBuilder;
use lucid_engine::app_facts::{BuildInfo, ReleaseNotice};
use lucid_engine::attachments::{Attachments, SWEEP_EVERY, SWEEP_FIRST};
use lucid_engine::boards::FleetBoards;
use lucid_engine::browser::{Browser, Holds};
use lucid_engine::browser_relay::BrowserRelay;
use lucid_engine::bundled::Bundled;
use lucid_engine::chat::host::Host;
use lucid_engine::chat::launch::{self, Launcher};
use lucid_engine::chat::routes::ChatGroup;
use lucid_engine::chat_files::ChatFiles;
use lucid_engine::codegraph::CodeGraphs;
use lucid_engine::compare::Compare;
use lucid_engine::controller::ControllerGroup;
use lucid_engine::creator_reads::CreatorReads;
use lucid_engine::design_doc::DesignDoc;
use lucid_engine::editor::Editor;
use lucid_engine::engine::{Engine, EngineCommand, EngineState, FirstStart, HandOver, supervise};
use lucid_engine::fleet::goal::FleetGoalGroup;
use lucid_engine::fleet::{self, FleetGroup};
use lucid_engine::folders::Folders;
use lucid_engine::git_ai::{self, GitAi};
use lucid_engine::goals::GoalReads;
use lucid_engine::history::{self, History};
use lucid_engine::image_edit::ImageEdit;
use lucid_engine::incidents::Incidents;
use lucid_engine::internal::InternalCalls;
use lucid_engine::jobs::{self, JobsGroup};
use lucid_engine::kgw_reads::KgwReads;
use lucid_engine::left_out::LeftOut;
use lucid_engine::link::SocketFolder;
use lucid_engine::local::Local;
use lucid_engine::log::{self, log};
use lucid_engine::market::Market;
use lucid_engine::meetings::Meetings;
use lucid_engine::netstat::{NetStatus, system_web};
use lucid_engine::network_rules::NetworkRules;
use lucid_engine::old_engine::{DataFolder, data_folder};
use lucid_engine::owner_switch::{Guards, OwnerSwitch};
use lucid_engine::owners::OwnerTable;
use lucid_engine::parent;
use lucid_engine::personal::{self, Personal};
use lucid_engine::plugins::{self, Plugins};
use lucid_engine::preview_files::PreviewFiles;
use lucid_engine::preview_relay::{self, PreviewRelay};
use lucid_engine::proof::random_hex;
use lucid_engine::proxy::{FrontDoor, Limits};
use lucid_engine::reports::{self, Reports};
use lucid_engine::security_review::SecurityReview;
use lucid_engine::settings::{self, ModelChoice, ProviderSignIns, SettingsGroup, SignIn};
use lucid_engine::settings_link::SettingsLink;
use lucid_engine::share::{ShareGuest, ShareHost};
use lucid_engine::side::{self, Ask, Assist, Side};
use lucid_engine::skills::{self, Skills};
use lucid_engine::start_line::{self, Refused, Told};
use lucid_engine::system::System;
use lucid_engine::usage::{Config, Usage};
use lucid_engine::voice::{self, Voice};
use lucid_engine::workspace::{Workspace, settings_file};
use lucid_engine::workspaces::Workspaces;
use lucid_policy::managed_config::PolicySources;
use lucid_session::turn_life::{Clocks, Files};
use lucid_vault::engine_vault::{EngineVault, VAULT_DIR_ENV, engine_vault_dir};
use lucid_vault::meetings_hub::MEETING_HUB_TOKEN_ENV;
use lucid_workspace::report_copy::CLEAN_BUSY;
use tokio::io::{AsyncBufReadExt as _, BufReader};
use tokio::net::TcpListener;
use tokio::runtime::Handle;
use tokio::sync::{Notify, watch};

/// The exit code the app reads as "the port is taken" (`ENGINE_EXIT_PORT_BUSY`, `desktop/engine_boot.ts`).
const EXIT_PORT_BUSY: u8 = 48;
const USAGE: &str = "usage: lucid-engine-rs --port N ([--owners FILE] --engine-folder DIR -- PROGRAM ARGS... | --attach PORT), \
                     DIR and a PROGRAM with a folder in it as full paths; FILE a full path";
/// Set to `1`: compare the groups of the TypeScript engine with this program's answers.
const COMPARE: &str = "LUCID_ENGINE_COMPARE";

#[derive(Debug)]
enum Target {
    Attach(u16),
    Start(EngineCommand),
}

/// The command line.
#[derive(Debug)]
struct Args {
    port: u16,
    owners: Option<PathBuf>,
    target: Target,
}

fn parse(mut args: impl Iterator<Item = OsString>) -> Option<Args> {
    let (mut port, mut folder, mut attach, mut program, mut owners) =
        (None, None, None, None, None);
    let number = |v: &OsString| v.to_str()?.parse::<u16>().ok().filter(|p| *p > 0);
    while let Some(flag) = args.next() {
        let value = args.next()?;
        match flag.to_str()? {
            "--port" => port = Some(number(&value)?),
            "--attach" => attach = Some(number(&value)?),
            "--engine-folder" => folder = Some(PathBuf::from(value)),
            "--owners" => owners = Some(PathBuf::from(value)),
            "--" => {
                program = Some(value);
                break;
            }
            _ => return None,
        }
    }
    let target = match (attach, folder, program) {
        (Some(port), None, None) if owners.is_none() => Target::Attach(port),
        (None, Some(folder), Some(program)) => {
            // A relative path would mean one thing here and another in the engine's folder.
            let path = Path::new(&program);
            if !folder.is_absolute()
                || !(path.is_absolute() || path.components().count() == 1)
                || owners.as_ref().is_some_and(|o| !o.is_absolute())
            {
                return None;
            }
            let engine = EngineCommand {
                program,
                args: args.collect(),
                folder,
            };
            Target::Start(engine)
        }
        _ => return None,
    };
    Some(Args {
        port: port?,
        owners,
        target,
    })
}

/// The table this program was built with and the owners in `file`. A file that is named and cannot be used stops the
/// program: nobody may guess who writes a file.
fn owner_table(file: Option<&Path>) -> Result<OwnerTable, String> {
    let table = OwnerTable::embedded();
    let Some(file) = file else {
        return Ok(table);
    };
    let place = file.display();
    let text = std::fs::read_to_string(file)
        .map_err(|e| format!("the owners in {place} cannot be read: {e}"))?;
    table
        .with_owners(&text)
        .map_err(|e| format!("the owners in {place} cannot be used: {e}"))
}

fn main() -> ExitCode {
    let limits = limits();
    let served = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(Box::from)
        .and_then(|runtime| {
            let served = runtime.block_on(serve(limits));
            // Without waiting: on Windows a thread may still read output of the engine that a program it started holds
            // open.
            runtime.shutdown_background();
            served
        });
    let code = match served {
        Ok(()) => 0,
        Err(e) => {
            log(format_args!("cannot start: {e}"));
            if is_port_busy(&*e) { EXIT_PORT_BUSY } else { 1 }
        }
    };
    log::finish();
    ExitCode::from(code)
}

/// The limits this process can keep, with its limit on open files raised to what they need.
#[cfg(unix)]
fn limits() -> Limits {
    use rustix::process::{Resource, getrlimit, setrlimit};

    let need = Limits::default().files();
    let mut files = getrlimit(Resource::Nofile);
    // `None` is no limit.
    if files.current.is_some_and(|n| n < need) {
        let before = files.current;
        files.current = Some(files.maximum.map_or(need, |most| most.min(need)));
        if setrlimit(Resource::Nofile, files).is_err() {
            files.current = before;
        }
    }
    files
        .current
        .map_or_else(Limits::default, Limits::for_files)
}

/// The limits this process can keep. Windows sets none on open files.
#[cfg(windows)]
fn limits() -> Limits {
    Limits::default()
}

fn is_port_busy(e: &(dyn Error + 'static)) -> bool {
    e.downcast_ref::<io::Error>()
        .is_some_and(|e| e.kind() == io::ErrorKind::AddrInUse)
}

/// The switch for the data folder `folder`, and the owners the front door goes by: those the switch has made real. For
/// an engine that is only attached to nothing is locked or settled, so there the wish counts as it is.
fn owner_switch(
    folder: &Path,
    target: &Target,
    wanted: watch::Receiver<OwnerTable>,
) -> (OwnerSwitch, watch::Receiver<OwnerTable>) {
    let (switch, served) = OwnerSwitch::new(folder, wanted.clone());
    match target {
        Target::Attach(_) => (switch, wanted),
        Target::Start(..) => (switch, served),
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "the one place that puts the program together"
)]
async fn serve(limits: Limits) -> Result<(), Box<dyn Error>> {
    let Args {
        port,
        owners: owners_file,
        target,
    } = parse(std::env::args_os().skip(1)).ok_or(USAGE)?;
    let (want, wanted) = watch::channel(owner_table(owners_file.as_deref())?);
    let told = take_line().await?;
    // Before the engine starts: without the public port there is nothing to start it for.
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
    let signal = stop_signal()?;
    // The app looks after omp's helper when it closes. When it was killed, nobody else is left to do that.
    let helpers = Cell::new(None);
    // The TypeScript engine says so when it ends LUCID (`proxy::END_PATH`).
    let told_to_end = Arc::new(Notify::new());
    let stop = async {
        tokio::select! {
            () = signal => {}
            () = parent::ended(parent::from_env()) => helpers.set(Some(look_at_helpers())),
            () = told_to_end.notified() => {}
        }
    };
    // Known before the first request comes.
    let begin = match &target {
        Target::Attach(engine) => {
            EngineState::Up(Engine::attached((Ipv4Addr::LOCALHOST, *engine).into()))
        }
        Target::Start(..) => EngineState::Down("it is starting".to_owned()),
    };
    let (state, engine) = watch::channel(begin);
    let folder = data_folder().ok_or("there is no home folder")?;
    let (mut switch, served) = owner_switch(&folder, &target, wanted);
    let mut door =
        FrontDoor::new(port, engine, served.clone(), limits).with_guards(switch.guards());
    // The whisper-server of the group `voice` ends with this program, whichever way `serve` returns.
    let mut whisper = None;
    // And so does the agent of the chat.
    let mut agent = None;
    // And so do the running plugins.
    let mut running = None;
    // The lanes are let go of with it.
    let mut _lanes = None;
    // Declared after it, so dropped before it: the controller lets go of its lanes before the fleet does.
    let mut _controller = None;
    // And the one that answers beside it.
    let mut _side = None;
    let mut settings = None;
    // An import stops and the keys of the personal store are wiped, whichever way `serve` returns.
    let mut personal = None;
    // Ended when this function ends.
    let mut _sign_ins = None;
    // And the log says what the TypeScript engine never got.
    let mut _unsent = None;
    let start = match target {
        // It does not know that engine's token, so it answers nothing itself.
        Target::Attach(_) => None,
        Target::Start(command) => {
            let nonce = nonce()?;
            let (first, told) = first_start(told)?;
            let home = std::env::home_dir().ok_or("there is no home folder")?;
            let group = Config::new(
                home,
                command.folder.clone(),
                environment(),
                told.main_token.clone(),
            );
            let incidents = incidents(
                &group,
                told.main_token.clone(),
                served.clone(),
                switch.guards(),
            );
            let internal = random_hex::<32>()?;
            let calls = InternalCalls::new(state.subscribe(), port, &internal);
            let attachments = attachments(
                &group,
                &command.folder,
                calls.clone(),
                served.clone(),
                switch.guards(),
            );
            let own = settings_group(&group, &command.folder, &told, calls.clone())?;
            settings = Some(Arc::clone(&own));
            let link = settings_link(&group, &command.folder, &told, state.subscribe())?
                .with_own(Arc::clone(&own), served.clone());
            let personal_key = random_hex::<32>()?;
            let store = personal_group(
                &group,
                &command.folder,
                link.clone(),
                calls.clone(),
                personal_key.clone(),
            );
            store.start(served.clone(), switch.guards());
            personal = Some(Arc::clone(&store));
            let voice = voice_group(&group, &command.folder, &told.main_token, link.clone());
            whisper = Some(StopWhisper(Arc::clone(&voice)));
            let share_host = Arc::new(ShareHost::new(
                link.clone(),
                Arc::clone(&own),
                calls.clone(),
                Arc::clone(&voice),
                served.clone(),
            ));
            door = door
                .with_usage(Arc::new(Usage::new(group.clone())))
                .with_voice(voice)
                .with_incidents(incidents);
            // `DESKTOP_DIR`: the engine runs as `desktop/dev.ts` or as `bin/lucid-engine` in this folder.
            let desktop = command.folder.join("desktop");
            door = door.with_bundled(Arc::new(Bundled::new(desktop, told.main_token.clone())));
            let skills = skills_group(&group, &command.folder, &told.main_token, calls.clone());
            let chat = chat_group(&group, &told, port, Arc::clone(&own), calls.clone());
            agent = Some(StopChat(Arc::clone(&chat)));
            let plugins = Arc::new(Plugins::new(
                plugins::Config {
                    home: group.home.clone(),
                    folder: command.folder.clone(),
                    env: group.env.clone(),
                    port,
                },
                calls.clone(),
            ));
            running = Some(StopPlugins(Arc::clone(&plugins)));
            let history = history_group(
                &group,
                &command.folder,
                &told.main_token,
                calls.clone(),
                link.clone(),
            );
            let launcher = chat.launcher();
            let reports = reports_group(&group, &command.folder, &told, link.clone(), &calls);
            let sign_in = Arc::new(SignIn::new(Arc::clone(&own), served.clone()));
            let provider_sign_ins = Arc::new(ProviderSignIns::new(
                Arc::clone(&own),
                served.clone(),
                calls.clone(),
            ));
            _sign_ins = Some(StopSignIns(Arc::clone(&provider_sign_ins)));
            tokio::spawn(Arc::clone(&provider_sign_ins).end_when_given_away());
            let relay = relay_group(&group, calls.clone());
            tokio::spawn(Arc::clone(&relay).register_when_up(
                state.subscribe(),
                served.clone(),
                switch.guards(),
            ));
            let share_guest = Arc::new(ShareGuest::new(link.clone(), served.clone()));
            let task =
                Arc::clone(&reports).clean_when_owned(served.clone(), switch.guards(), CLEAN_BUSY);
            tokio::spawn(task);
            _unsent = Some(ReportUnsent(calls.clone()));
            let workspaces =
                workspace_group(&group, &command.folder, &told, link, calls.clone(), &own);
            let choice = Arc::new(ModelChoice::new(Arc::clone(&own), served.clone()));
            let beside = side_process(&group, &told, Arc::clone(&own), calls.clone());
            beside.follow(served.clone());
            _side = Some(StopSide(Arc::clone(&beside)));
            let mut locals = local_groups(
                &group,
                &command.folder,
                &told,
                calls.clone(),
                &own,
                attachments,
            );
            let launcher_of_jobs = Arc::clone(&launcher);
            let fleet = fleet_group(
                &group,
                &command.folder,
                &told,
                launcher,
                Arc::clone(&history),
                Arc::clone(&workspaces),
            );
            _lanes = Some(StopFleet(Arc::clone(&fleet)));
            let goal = FleetGoalGroup::new(Arc::clone(&fleet), &group.home);
            let mut env = group.env.clone();
            env.extend(told.credentials.clone());
            let controller =
                ControllerGroup::new(Arc::clone(&fleet), &group.home, &command.folder, env);
            let dismissing = Arc::clone(&controller);
            fleet.on_dismiss(move |lane| dismissing.forget(lane));
            let left = Arc::clone(&controller);
            switch.on_leave("controller", move || left.release());
            _controller = Some(StopController(Arc::clone(&controller)));
            // After the controller's, which has to let go first. Kept lanes would not see what the TypeScript engine
            // does with them meanwhile.
            let kept = Arc::clone(&fleet);
            switch.on_leave("fleet", move || kept.shut_down());
            controller.start(served.clone());
            let working = Arc::clone(&controller);
            switch.guards().also_busy(move || {
                working
                    .busy()
                    .then(|| "a paired controller's agent is working".to_owned())
            });
            let jobs_config = jobs_config(&group, &command, &told);
            let jobs = JobsGroup::new(
                jobs_config,
                Arc::clone(&fleet),
                launcher_of_jobs,
                own.vault(),
                served.clone(),
                switch.guards(),
                door.ui_seen(),
            );
            let running = Arc::clone(&jobs);
            switch.guards().also_busy(move || {
                (!running.running().is_empty()).then(|| "a scheduled job is running".to_owned())
            });
            jobs.start();
            door = door
                .with_calls_back(&internal, Arc::clone(&told_to_end))
                .with_jobs_back(Arc::clone(&jobs));
            locals.push(jobs);
            locals.push(controller);
            locals.push(Arc::new(goal));
            locals.push(fleet);
            locals.push(workspaces);
            locals.push(sign_in);
            locals.push(choice);
            let senders = Senders::new(calls.clone(), tokio::runtime::Handle::current());
            locals.push(Arc::new(Browser::new(senders, Holds::default())));
            let senders = Senders::new(calls.clone(), tokio::runtime::Handle::current());
            locals.push(Arc::new(PreviewRelay::new(senders, preview_relay::HOLD)));
            locals.push(Arc::new(Assist::new(Arc::clone(&beside))));
            locals.push(Arc::new(Ask::new(beside)));
            let mut env: HashMap<String, String> = group.env.clone().into_iter().collect();
            env.extend(told.credentials.clone());
            locals.push(Arc::new(ImageEdit::new(
                &group.home,
                &command.folder,
                env,
                settings_file(&group.home, &command.folder, |name| std::env::var_os(name)),
                Arc::clone(&own),
                None,
                calls.clone(),
            )));
            locals.push(provider_sign_ins);
            locals.push(Arc::new(SecurityReview::new(&group.home, calls.clone())));
            locals.push(relay);
            locals.push(Arc::new(BuildInfo::new(&group, port, |name| {
                std::env::var_os(name)
            })));
            locals.push(Arc::new(ReleaseNotice::new(&group)));
            locals.push(left_out_group(&group));
            locals.push(share_guest);
            locals.push(share_host);
            let local: Arc<dyn Local> = Arc::<Personal>::clone(&store);
            locals.push(local);
            door = door
                .with_internal(calls)
                .with_settings(Arc::clone(&own))
                .with_skills(skills)
                .with_chat(chat)
                .with_history(history)
                .with_reports(reports)
                .with_personal(store)
                .with_locals(told.main_token.clone(), locals)
                .with_plugins(plugins);
            if std::env::var_os(COMPARE).is_some_and(|v| v == "1") {
                let report = Box::new(|line: String| log(format_args!("{line}")));
                match Compare::new(group, folder.join("engine-compare"), report) {
                    Ok(compare) => door = door.with_compare(Arc::new(compare)),
                    Err(e) => log(format_args!("nothing is compared: {e}")),
                }
            }
            Some((command, nonce, first, told, (internal, personal_key)))
        }
    };
    // A task of its own: nothing the supervisor does may hold up a request.
    let door = tokio::spawn(door.serve(listener));
    match start {
        None => stop.await,
        Some((command, nonce, first, told, (internal, personal_key))) => {
            if let Some(file) = owners_file {
                tokio::spawn(watch_owners(file, want));
            }
            let mut old = DataFolder::new(&folder, port, &nonce);
            if let Some(StopWhisper(voice)) = &whisper {
                old = old.with_voice(Arc::clone(voice));
            }
            if let Some(StopChat(chat)) = &agent {
                old = old.with_chat(Arc::clone(chat));
            }
            if let Some(settings) = &settings {
                old = old.with_settings(Arc::clone(settings));
            }
            if let Some(StopPlugins(plugins)) = &running {
                old = old.with_plugins(Arc::clone(plugins));
            }
            let what = HandOver {
                public_port: port,
                nonce,
                told,
                internal_token: Some(internal),
                chat: (agent.as_ref()).map_or_else(Arc::default, |StopChat(chat)| chat.left()),
                personal_key: Some(personal_key),
            };
            let sockets = SocketFolder::new(&folder, port)?;
            let ended = supervise(
                command,
                first,
                what,
                sockets,
                &mut old,
                &mut switch,
                state,
                stop,
            )
            .await;
            // The server and the downloads end while `old` and `switch` still hold their locks.
            if let Some(StopWhisper(voice)) = &whisper {
                let _ = tokio::time::timeout(LAST_VOICE, voice.release()).await;
            }
            if let Some(StopPlugins(plugins)) = &running {
                let _ = tokio::time::timeout(LAST_PLUGINS, plugins.runtime().stop_all()).await;
            }
            // Secrets that lie in plain text for a while do not outlast this program.
            if let Some(settings) = settings {
                let cleaned = tokio::task::spawn_blocking(move || settings.clean_up());
                let _ = tokio::time::timeout(LAST_CLEANUP, cleaned).await;
            }
            if let Some(personal) = personal.take() {
                let closed = tokio::task::spawn_blocking(move || personal.close(LAST_IMPORT));
                let _ = tokio::time::timeout(LAST_IMPORT + LAST_LOCK, closed).await;
            }
            // Work of a request can still run in a blocking thread: the locks of the groups and of this port stay to the
            // end of the process, which is when the system lets go of them.
            std::mem::forget((old, switch));
            ended?;
        }
    }
    if let Some(helpers) = helpers.take() {
        // Free for the next start of the app.
        door.abort();
        helpers.settle(LAST_AGENTS);
    }
    Ok(())
}

/// The engine's vault: beside the settings file that is named, else where it always was. The key's record has its name
/// from this folder.
fn vault_of(group: &Config) -> EngineVault {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    let state = if var("LUCID_GUI_SETTINGS_FILE").is_some() {
        settings_file(&group.home, &group.folder, |name| std::env::var_os(name))
    } else {
        group.home.join(".omp").join("lucid-gui.json")
    };
    let dir = var(VAULT_DIR_ENV).map(|dir| group.folder.join(dir).into_os_string());
    EngineVault::system(&engine_vault_dir(&state, dir.as_deref()))
}

/// The group `settings`, for the engine installed in `folder` and told what `told` says.
fn settings_group(
    group: &Config,
    folder: &Path,
    told: &Told,
    calls: InternalCalls,
) -> Result<Arc<SettingsGroup>, &'static str> {
    // The add-on lies beside the engine's files, wherever this program is.
    if let Some(folder) = folder.to_str() {
        lucid_base::repo_root::look_first_in(folder);
    }
    let var = |name: &str| std::env::var_os(name);
    let file = settings_file(&group.home, folder, var);
    let old = group.home.join(".omp").join("lucid-gui.json");
    let named = var("LUCID_GUI_SETTINGS_FILE").is_some_and(|f| !f.is_empty());
    let creator = flavor_info(resolve_build_flavor(Some(&group.env), None)).creator_build;
    let mut env = group.env.clone();
    env.extend(told.credentials.clone());
    let config = settings::Config {
        home: group.home.clone(),
        settings: file.clone(),
        before: (!named && !creator && file != old).then(|| old.clone()),
        vault: vault_of(group),
        env,
        workspace: Workspace::new(group.home.clone(), folder.to_owned(), file),
        policy: PolicySources::from_process(),
        ui_token: told.main_token.clone(),
        settings_token: told.settings_token.clone().ok_or("no settings token")?,
        vault_token: told.vault_token.clone().unwrap_or_default(),
    };
    Ok(Arc::new(SettingsGroup::new(config, calls)))
}

/// The one link to the owner of the settings, through which every group of this program changes them.
fn settings_link(
    group: &Config,
    folder: &Path,
    told: &Told,
    engine: watch::Receiver<EngineState>,
) -> Result<SettingsLink, &'static str> {
    let token = told.settings_token.as_deref().ok_or("no settings token")?;
    let file = settings_file(&group.home, folder, |name| std::env::var_os(name));
    Ok(SettingsLink::new(engine, token, file))
}

/// The group `personal`, for the engine installed in `folder`. `door_key` opens its door to that engine.
fn personal_group(
    group: &Config,
    folder: &Path,
    link: SettingsLink,
    calls: InternalCalls,
    door_key: String,
) -> Arc<Personal> {
    Personal::new(personal::Config {
        home: group.home.clone(),
        folder: folder.to_path_buf(),
        env: group.env.clone(),
        settings_file: settings_file(&group.home, folder, |name| std::env::var_os(name)),
        settings: link,
        complete: Some(calls),
        door_key,
    })
}

/// The group `reports`, for the engine installed in `folder` and told what `told` says.
fn reports_group(
    group: &Config,
    folder: &Path,
    told: &Told,
    link: SettingsLink,
    calls: &InternalCalls,
) -> Arc<Reports> {
    // As text, a variable that is not UTF-8 as the TypeScript reads it.
    let env = std::env::vars_os()
        .map(|(name, value)| {
            let text = |v: OsString| v.to_string_lossy().into_owned();
            (text(name), text(value))
        })
        .collect();
    let config = reports::Config::new(
        group.home.clone(),
        folder.to_path_buf(),
        env,
        told.main_token.clone(),
    );
    Arc::new(Reports::new(config).with_engine(calls.clone(), link))
}

/// The group `browser-relay`, which asks the TypeScript engine for its omp and launcher command.
fn relay_group(group: &Config, calls: InternalCalls) -> Arc<BrowserRelay> {
    let ask = Box::new(move |omp| Handle::current().block_on(calls.relay_host(omp)));
    // Its omp is started with this program's variables, which hold no token any more.
    let env = group.env.clone().into_iter().collect();
    Arc::new(BrowserRelay::new(
        &group.home,
        &group.folder,
        env,
        PolicySources::from_process(),
        ask,
    ))
}

/// The commit panel's decisions go to the audit of the TypeScript engine, in the order they were made.
fn commit_audit(calls: InternalCalls) -> git_ai::Audit {
    Box::new(move |decision, reason| {
        if let Err(e) = Handle::current().block_on(calls.record_commit(decision, reason)) {
            log(format_args!("a commit decision is not in the audit: {e}"));
        }
    })
}

/// The group `workspace`, over the same settings and vault as the group `settings`.
fn workspace_group(
    group: &Config,
    folder: &Path,
    told: &Told,
    link: SettingsLink,
    calls: InternalCalls,
    own: &SettingsGroup,
) -> Arc<Workspaces> {
    let mut env = group.env.clone();
    env.extend(told.credentials.clone());
    let file = settings_file(&group.home, folder, |name| std::env::var_os(name));
    Arc::new(Workspaces::new(
        group.home.clone(),
        folder.to_path_buf(),
        file,
        link,
        calls,
        own.vault(),
        env,
    ))
}

/// The groups that answer on their own, for the engine installed in `folder`. `own` has the vault.
fn local_groups(
    group: &Config,
    folder: &Path,
    told: &Told,
    calls: InternalCalls,
    own: &SettingsGroup,
    attachments: Arc<Attachments>,
) -> Vec<Arc<dyn Local>> {
    let data_root = group.env.get("LUCID_DATA_ROOT").map(String::as_str);
    let env: HashMap<String, String> = group
        .env
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let settings = settings_file(&group.home, folder, |name| std::env::var_os(name));
    // The Meeting Hub bearer the app kept, which the engine takes out of its start line or its environment.
    let hub_token = told
        .credentials
        .get(MEETING_HUB_TOKEN_ENV)
        .or_else(|| group.env.get(MEETING_HUB_TOKEN_ENV))
        .map_or("", String::as_str);
    vec![
        Arc::new(FleetBoards::new(&group.home, folder, data_root)),
        Arc::new(ChatFiles::new(&group.home, folder, settings.clone())),
        Arc::new(Folders::new(
            group.home.clone(),
            folder,
            PolicySources::from_process(),
        )),
        Arc::new(GoalReads::new(
            &group.home,
            folder,
            settings.clone(),
            env.clone(),
        )),
        Arc::new(CodeGraphs::new(&group.home, folder, settings.clone())),
        Arc::new(GitAi::new(
            &group.home,
            folder,
            settings.clone(),
            environment(),
            PolicySources::from_process(),
            commit_audit(calls.clone()),
        )),
        Arc::new(NetworkRules::new(
            &group.home,
            folder,
            settings.clone(),
            None,
        )),
        Arc::new(AgentBuilder::new(
            &group.home,
            folder,
            settings.clone(),
            env.clone(),
        )),
        Arc::new(DesignDoc::new(&group.home, folder, settings.clone())),
        Arc::new(KgwReads::new(&group.home)),
        Arc::new(CreatorReads::new(&group.home, folder, &env)),
        Arc::new(Meetings::new(own.vault(), &group.home, &env, hub_token)),
        Arc::new(NetStatus::new(&env, settings.clone(), system_web)),
        Arc::new(PreviewFiles::new(&group.home, folder, settings, env, calls)),
        Arc::new(Editor::new(
            &group.home,
            folder,
            group.env.clone().into_iter().collect(),
        )),
        Arc::new(System::default()),
        Arc::new(Market::new(own.vault())),
        attachments,
    ]
}

/// The group `attachments`. A task of its own deletes the expired files whenever this program has the group then.
fn attachments(
    group: &Config,
    folder: &Path,
    calls: InternalCalls,
    served: watch::Receiver<OwnerTable>,
    guards: Guards,
) -> Arc<Attachments> {
    let env = group
        .env
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let attachments = Arc::new(Attachments::new(
        &group.home,
        folder,
        env,
        PolicySources::from_process(),
        calls,
    ));
    tokio::spawn(Arc::clone(&attachments).sweep_when_owned(
        served,
        guards,
        SWEEP_FIRST,
        SWEEP_EVERY,
    ));
    attachments
}

/// The group `incidents`. A task of its own deletes the old incidents whenever `served` gives this program the group, so
/// the start does not wait for that.
fn incidents(
    group: &Config,
    token: String,
    served: watch::Receiver<OwnerTable>,
    guards: Guards,
) -> Arc<Incidents> {
    let data_root = group.env.get("LUCID_DATA_ROOT").map(String::as_str);
    let incidents = Arc::new(Incidents::new(&group.home, data_root, token));
    tokio::spawn(Arc::clone(&incidents).prune_when_owned(served, guards));
    incidents
}

/// What the app told this program, or a UI token of its own, as an engine has that is given none. Only then the first
/// start is tried again. A settings token it was not told is made for the run.
fn first_start(told: Option<Told>) -> Result<(FirstStart, Told), Box<dyn Error>> {
    let (first, mut told) = match told {
        Some(told) => (FirstStart::GiveUp, told),
        None => (
            FirstStart::Repeat,
            Told {
                main_token: random_hex::<32>()?,
                ..Told::default()
            },
        ),
    };
    if told.settings_token.is_none() {
        told.settings_token = Some(random_hex::<32>()?);
    }
    Ok((first, told))
}

/// Reads `file` again for each line `owners` on standard input.
async fn watch_owners(file: PathBuf, want: watch::Sender<OwnerTable>) {
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if line.trim_end() != "owners" {
            continue;
        }
        match owner_table(Some(&file)) {
            Ok(table) => {
                want.send_replace(table);
            }
            Err(e) => log(format_args!("nothing changes: {e}")),
        }
    }
    // Kept: without it the last wish would still count, but the switch would have nobody to wait for.
    want.closed().await;
}

/// Says in the log how many records were left, when dropped.
struct ReportUnsent(InternalCalls);

impl Drop for ReportUnsent {
    fn drop(&mut self) {
        self.0.report_unsent();
    }
}

/// Ends the whisper-server of the group `voice` when dropped.
struct StopWhisper(Arc<Voice>);

impl Drop for StopWhisper {
    fn drop(&mut self) {
        self.0.stop_whisper();
    }
}

/// Ends the process trees of the plugins when dropped, waiting for nothing.
struct StopPlugins(Arc<Plugins>);

impl Drop for StopPlugins {
    fn drop(&mut self) {
        self.0.runtime().end_all_now();
    }
}

/// Ends the process of the short answers when dropped.
struct StopSide(Arc<Side>);

impl Drop for StopSide {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// The process that answers beside the chat. Its settings are those of `settings`.
fn side_process(
    group: &Config,
    told: &Told,
    settings: Arc<SettingsGroup>,
    calls: InternalCalls,
) -> Arc<Side> {
    let var = |name: &str| std::env::var_os(name);
    let file = settings_file(&group.home, &group.folder, var);
    let mut env = group.env.clone();
    env.extend(told.credentials.clone());
    let config = side::Config {
        home: group.home.clone(),
        repo: resolved_repo().clone(),
        env,
        workspace: Workspace::new(group.home.clone(), group.folder.clone(), file),
        policy: PolicySources::from_process(),
        idle: launch::idle_time(told.omp_idle_ms),
    };
    Side::new(config, vault_of(group), settings, calls, Handle::current())
}

/// Ends the sign-in programs of the group `provider-sign-in` when dropped.
struct StopSignIns(Arc<ProviderSignIns>);

impl Drop for StopSignIns {
    fn drop(&mut self) {
        self.0.shut_down();
    }
}

/// Ends the agent of the group `chat` when dropped.
struct StopChat(Arc<ChatGroup>);

impl Drop for StopChat {
    fn drop(&mut self) {
        self.0.shut_down();
    }
}

/// Lets go of the controller's lanes when the program ends.
struct StopController(Arc<ControllerGroup>);

impl Drop for StopController {
    fn drop(&mut self) {
        self.0.release();
    }
}

/// Lets go of the lanes when the program ends.
struct StopFleet(Arc<FleetGroup>);

impl Drop for StopFleet {
    fn drop(&mut self) {
        self.0.shut_down();
    }
}

/// The group `fleet`, for the engine installed in `folder`. Its lanes start as the chat does.
fn fleet_group(
    group: &Config,
    folder: &Path,
    told: &Told,
    launcher: Arc<Launcher>,
    history: Arc<History>,
    workspaces: Arc<Workspaces>,
) -> Arc<FleetGroup> {
    let mut env = group.env.clone();
    env.extend(told.credentials.clone());
    let config = fleet::Config {
        home: group.home.clone(),
        folder: folder.to_path_buf(),
        env,
    };
    Arc::new(FleetGroup::new(config, launcher, history, workspaces))
}

/// What the group `jobs` reads of the process: an OS task runs `bin/lucid`, else the Bun the
/// engine runs on.
fn jobs_config(group: &Config, command: &EngineCommand, told: &Told) -> jobs::Config {
    let mut env = group.env.clone();
    env.extend(told.credentials.clone());
    let bun = env.get("LUCID_BUN_BIN").map(PathBuf::from).or_else(|| {
        let program = PathBuf::from(&command.program);
        program
            .file_stem()
            .is_some_and(|s| s == "bun")
            .then_some(program)
    });
    jobs::Config {
        bun,
        home: group.home.clone(),
        env,
        has_main: !told.main_token.is_empty(),
    }
}

/// The group `chat` of the engine on `port`. Its settings are those of `settings`, which has looked where LUCID's files
/// are.
fn chat_group(
    group: &Config,
    told: &Told,
    port: u16,
    settings: Arc<SettingsGroup>,
    calls: InternalCalls,
) -> Arc<ChatGroup> {
    let var = |name: &str| std::env::var_os(name);
    let file = settings_file(&group.home, &group.folder, var);
    let mut env = group.env.clone();
    env.extend(told.credentials.clone());
    let config = launch::Config {
        home: group.home.clone(),
        repo: resolved_repo().clone(),
        env,
        workspace: Workspace::new(group.home.clone(), group.folder.clone(), file),
        policy: PolicySources::from_process(),
        public_port: port,
        idle: launch::idle_time(told.omp_idle_ms),
    };
    let launcher = Launcher::new(config, vault_of(group), settings, calls, Handle::current());
    let files = Files::of_engine(&group.home, port);
    Arc::new(ChatGroup::new(
        Host::new(launcher),
        Clocks::default(),
        files,
        told.main_token.clone(),
    ))
}

/// The group `left-out`.
fn left_out_group(group: &Config) -> Arc<LeftOut> {
    let var = |name: &str| std::env::var_os(name);
    let file = settings_file(&group.home, &group.folder, var);
    let workspace = Workspace::new(group.home.clone(), group.folder.clone(), file);
    Arc::new(LeftOut::new(group, workspace, var))
}

/// The group `voice`, for the engine installed in `folder`. It reads its settings from the settings file of that engine
/// and changes them there through `link`.
fn voice_group(group: &Config, folder: &Path, ui_token: &str, link: SettingsLink) -> Arc<Voice> {
    let config = voice::Config::new(
        group.home.clone(),
        folder,
        group.env.clone(),
        ui_token.to_owned(),
    );
    Arc::new(Voice::new(config).with_settings(link))
}

/// The group `history`, for the engine installed in `folder`.
fn history_group(
    group: &Config,
    folder: &Path,
    ui_token: &str,
    calls: InternalCalls,
    link: SettingsLink,
) -> Arc<History> {
    let config = history::Config {
        env: group.env.clone(),
        home: group.home.clone(),
        folder: folder.to_path_buf(),
        settings: settings_file(&group.home, folder, |name| std::env::var_os(name)),
        ui_token: ui_token.to_owned(),
    };
    Arc::new(History::new(config, calls).with_settings(link))
}

/// The group `skills`, for the engine installed in `folder`.
fn skills_group(
    group: &Config,
    folder: &Path,
    ui_token: &str,
    calls: InternalCalls,
) -> Arc<Skills> {
    let config = skills::Config {
        home: group.home.clone(),
        folder: folder.to_path_buf(),
        settings: settings_file(&group.home, folder, |name| std::env::var_os(name)),
        env: group.env.clone(),
        policy: PolicySources::from_process(),
        ui_token: ui_token.to_owned(),
    };
    Arc::new(Skills::new(config, calls))
}

/// The environment as text; a variable that is none is of no use to the group.
fn environment() -> HashMap<String, String> {
    std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect()
}

/// How long the end of this program waits for the server and the downloads of the group `voice` to end.
const LAST_VOICE: Duration = Duration::from_secs(5);

/// How long the end of this program waits for the plugins to end.
const LAST_PLUGINS: Duration = Duration::from_secs(5);

/// How long the end of this program waits for its secrets to be taken out of the user's files.
const LAST_CLEANUP: Duration = Duration::from_secs(5);
/// How long the end of the program waits for a running import of the personal store.
const LAST_IMPORT: Duration = Duration::from_secs(5);
/// And for the stores to be locked after that.
const LAST_LOCK: Duration = Duration::from_secs(2);

/// For the agents of a killed app, which notice it when the engine has ended and then end by themselves.
const LAST_AGENTS: Patience = Patience {
    looks: 100,
    limit: Duration::from_secs(5),
};

/// omp's helpers, as they are while the agents still run.
fn look_at_helpers() -> OmpHelpers {
    let home = std::env::home_dir();
    let folders = home.map(|home| omp_helper::folders(|name| std::env::var_os(name), &home));
    OmpHelpers::look(folders.unwrap_or_default())
}

/// The nonce the app gave this program, which it expects from the engine too, or a new one.
fn nonce() -> Result<String, Box<dyn Error>> {
    if let Some(given) = std::env::var_os("LUCID_ENGINE_NONCE").filter(|n| !n.is_empty()) {
        return Ok(given
            .into_string()
            .map_err(|_| "LUCID_ENGINE_NONCE is not text")?);
    }
    Ok(random_hex::<16>()?)
}

/// How long the app may take to write the line. It does right after the start (`HANDOFF_TIMEOUT_MS`,
/// `desktop/engine_handoff.ts`).
const LINE_WAIT: Duration = Duration::from_secs(10);

/// What the app tells this program, when it has announced that.
async fn take_line() -> Result<Option<Told>, Refused> {
    if !start_line::announced(std::env::var_os(start_line::ANNOUNCED).as_deref())? {
        return Ok(None);
    }
    let reading = tokio::task::spawn_blocking(|| start_line::read(io::stdin().lock()));
    match tokio::time::timeout(LINE_WAIT, reading).await {
        Ok(Ok(told)) => told.map(Some),
        _ => Err(Refused::NoLine),
    }
}

/// Resolves when the program is told to end.
#[cfg(unix)]
fn stop_signal() -> io::Result<impl Future<Output = ()>> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    // The terminal it was started in has closed.
    let mut hup = signal(SignalKind::hangup())?;
    Ok(async move {
        tokio::select! {
            _ = term.recv() => {}
            _ = int.recv() => {}
            _ = hup.recv() => {}
        }
    })
}

/// Resolves when the program is told to end.
#[cfg(windows)]
fn stop_signal() -> io::Result<impl Future<Output = ()>> {
    let mut ctrl_c = tokio::signal::windows::ctrl_c()?;
    Ok(async move {
        ctrl_c.recv().await;
    })
}
