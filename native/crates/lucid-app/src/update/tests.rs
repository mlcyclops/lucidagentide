// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The loop against a feed server on this computer, with agents it is told of.

use std::io::{BufRead as _, BufReader, Write as _};
use std::net::TcpListener;
use std::sync::atomic::{AtomicI64, Ordering};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use sha2::{Digest as _, Sha512};

use super::*;

/// What the engine says of the agents, and what it was asked to do.
#[derive(Default)]
struct Fleet {
    /// `None`: the lanes cannot be read.
    lanes: Option<Vec<Value>>,
    stopped: Vec<String>,
    /// commit-install calls, `true` for on.
    commits: Vec<bool>,
}

#[derive(Clone, Default)]
struct Agents(Arc<Mutex<Fleet>>);

impl LaneDeps for Agents {
    fn check(&mut self) -> Option<UpdateCheck> {
        let rows = lock(&self.0).lanes.clone()?;
        parse_update_check(&json!({ "lanes": rows }))
    }

    fn stop(&mut self, ids: &[String]) {
        let mut fleet = lock(&self.0);
        fleet.stopped.extend_from_slice(ids);
        if let Some(lanes) = &mut fleet.lanes {
            lanes.retain(|l| !ids.iter().any(|id| l["id"] == id.as_str()));
        }
    }

    fn commit(&mut self) -> Option<u64> {
        lock(&self.0).commits.push(true);
        Some(0)
    }

    fn release(&mut self) {
        lock(&self.0).commits.push(false);
    }
}

impl Lanes for Agents {
    fn status(&mut self) -> Option<Value> {
        None
    }
}

/// A held lane of `group`, running from the install folder or from its own copy.
fn lane(id: &str, group: &str, runtime: &str) -> Value {
    let blocks = runtime == "install";
    json!({ "id": id, "name": id, "group": group, "status": group, "lastActivityAt": 1, "held": true, "blocksInstall": blocks })
}

/// A feed server: the version it names and the file it serves, both changeable.
#[derive(Clone)]
struct Feed {
    url: String,
    release: Arc<Mutex<(String, Vec<u8>)>>,
}

impl Feed {
    fn start(version: &str, file: &[u8]) -> Self {
        let release = Arc::new(Mutex::new((version.to_owned(), file.to_vec())));
        let served = Arc::clone(&release);
        let url = server(move |name| {
            let (version, file) = lock(&served).clone();
            if Path::new(name).extension().is_some_and(|e| e == "yml") {
                format!(
                    "version: {version}\nfiles:\n  - url: L-x86_64.AppImage\n    sha512: {}\n    size: {}\n  - url: LucidAgent-Setup.exe\n    sha512: {}\n    size: {}\n",
                    STANDARD.encode(Sha512::digest(&file)),
                    file.len(),
                    STANDARD.encode(Sha512::digest(&file)),
                    file.len()
                )
                .into_bytes()
            } else {
                file
            }
        });
        Self { url, release }
    }

    fn publish(&self, version: &str, file: &[u8]) {
        *lock(&self.release) = (version.to_owned(), file.to_vec());
    }
}

/// A server on this computer that answers each `GET` with what `answer` has for the file's name.
fn server(answer: impl Fn(&str) -> Vec<u8> + Send + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}/", listener.local_addr().expect("address"));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.expect("connection");
            let mut lines = BufReader::new(stream.try_clone().expect("clone")).lines();
            let first = lines.next().and_then(Result::ok).unwrap_or_default();
            for line in lines {
                if line.map_or(true, |l| l.is_empty()) {
                    break;
                }
            }
            let path = first.split_whitespace().nth(1).unwrap_or_default();
            let body = answer(path.trim_start_matches('/'));
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(&body);
        }
    });
    url
}

/// The new `AppImage`: a script that leaves a mark beside itself.
const NEW: &[u8] = b"#!/bin/sh\n[ \"$1\" = --check-package ] && exit 0\necho new > \"$0.ran\"\n";

struct Rig {
    run: Loop<Agents>,
    inbox: Receiver<Msg>,
    told: Receiver<Told>,
    agents: Agents,
    clock: Arc<AtomicI64>,
    dir: PathBuf,
    feed: Feed,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A loop of an `AppImage` install at 1.0.0 over `feed`.
fn rig(name: &str, feed: Feed) -> Rig {
    let dir = std::env::temp_dir().join(format!("lucid-update-loop-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    let app = dir.join("Lucid.AppImage");
    std::fs::write(&app, "old").expect("app");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    let site = Site {
        source: Source::mirror(&feed.url).expect("mirror"),
        running: "1.0.0".to_owned(),
        platform: "linux",
        kind: InstallKind::Appimage,
        exe: dir.join("lucid"),
        appimage: Some(app),
        updates: dir.join("updates"),
    };
    let plan = site.plan();
    let agents = Agents::default();
    lock(&agents.0).lanes = Some(Vec::new());
    let clock = Arc::new(AtomicI64::new(1_000_000_000));
    let time = Arc::clone(&clock);
    let (to, inbox) = mpsc::channel();
    let (tell, told) = mpsc::channel();
    let run = Loop::new(
        (site, plan),
        agents.clone(),
        tell,
        to,
        Box::new(|| {}),
        Box::new(move || time.load(Ordering::SeqCst)),
    );
    Rig {
        run,
        inbox,
        told,
        agents,
        clock,
        dir,
        feed,
    }
}

impl Rig {
    /// Runs the loop until its check and download are over; returns what it told the window.
    fn settle(&mut self) -> Vec<Told> {
        while self.run.checking || self.run.loading.is_some() {
            let msg = self
                .inbox
                .recv_timeout(Duration::from_secs(10))
                .expect("a worker answers");
            self.run.on(msg);
        }
        self.told.try_iter().collect()
    }

    fn say(&mut self, msg: Msg) -> Vec<Told> {
        self.run.on(msg);
        self.settle()
    }

    /// Presses button `index` of the card that is up.
    fn choose(&mut self, index: usize) -> Vec<Told> {
        let Asking::Card(open) = &self.run.asking else {
            panic!("no card is up");
        };
        let version = open.card.version.clone();
        self.say(Msg::Choice(version, index))
    }

    fn timer(&mut self) -> Vec<Told> {
        self.clock.fetch_add(5 * 3_600_000, Ordering::SeqCst);
        self.run.check(CheckTrigger::Timer);
        self.settle()
    }
}

/// The card on screen after `told`.
fn card(told: &[Told]) -> Option<&UpdateState> {
    told.iter()
        .rev()
        .find_map(|t| match t {
            Told::Card(card) => Some(card.as_ref()),
            _ => None,
        })
        .flatten()
}

fn asked(told: &[Told]) -> &UpdateState {
    card(told).expect("a card")
}

fn taken_away(told: &[Told]) -> bool {
    matches!(
        told.iter().rev().find(|t| matches!(t, Told::Card(_))),
        Some(Told::Card(None))
    )
}

fn notices(told: &[Told]) -> Vec<&str> {
    told.iter()
        .filter_map(|t| match t {
            Told::Notice(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn installing(told: Vec<Told>) -> Option<Installing> {
    told.into_iter().find_map(|t| match t {
        Told::Install(i) => Some(i),
        _ => None,
    })
}

/// What an install of each package does with version 1.1.0 of a release, over the feed the package run writes for
/// the files it makes: the two that replace themselves fetch their own file, every other says how to get it.
#[test]
fn every_package_updates_itself_or_says_where_to_get_the_new_version() {
    let release = std::env::temp_dir().join(format!("lucid-release-{}", std::process::id()));
    std::fs::create_dir_all(&release).expect("dir");
    let files = [
        "LucidAgent-Setup.exe",
        "LucidAgent-win-x64.msi",
        "LucidAgent-mac-arm64.zip",
        "LucidAgent-x86_64.AppImage",
        "lucidagentide-desktop_1.1.0_amd64.deb",
        "lucidagentide-desktop-1.1.0.x86_64.rpm",
    ]
    .map(|name| {
        let file = release.join(name);
        std::fs::write(&file, name).expect("file");
        file
    });
    super::package_run::write_feeds(&release, &files, "1.1.0").expect("feeds");
    let requested = Arc::<Mutex<Vec<String>>>::default();
    let (folder, log) = (release.clone(), Arc::clone(&requested));
    let url = server(move |name| {
        lock(&log).push(name.to_owned());
        std::fs::read(folder.join(name)).unwrap_or_default()
    });

    // The kind, its system, the file it fetches, and what its card says when it fetches none.
    for (kind, platform, fetched, how) in [
        (InstallKind::Nsis, "win32", Some("LucidAgent-Setup.exe"), ""),
        (InstallKind::Msi, "win32", None, "download the new .msi"),
        (InstallKind::MacZip, "darwin", None, "brew upgrade --cask"),
        (
            InstallKind::Appimage,
            "linux",
            Some("LucidAgent-x86_64.AppImage"),
            "",
        ),
        (InstallKind::Deb, "linux", None, "sudo apt install"),
        (InstallKind::Rpm, "linux", None, "sudo dnf install"),
    ] {
        let mut r = rig(&format!("package-{kind:?}"), Feed::start("1.1.0", NEW));
        r.run.site.source = Source::mirror(&url).expect("mirror");
        (r.run.site.kind, r.run.site.platform) = (kind, platform);
        r.run.plan = match kind {
            // A test has no signed program to ask; `lucid-updater` tests the signature.
            InstallKind::Nsis => Plan::Nsis {
                publisher: "CN=a test".to_owned(),
            },
            _ => r.run.site.plan(),
        };
        lock(&requested).clear();
        let told = r.say(Msg::EngineUp);
        let feed = match platform {
            "win32" => "latest.yml",
            "darwin" => "latest-mac.yml",
            _ => "latest-linux.yml",
        };
        let wanted: Vec<_> = [Some(feed), fetched].into_iter().flatten().collect();
        assert_eq!(*lock(&requested), wanted, "{kind:?}");
        match (kind, fetched) {
            // The made-up Setup carries no signature, so it is not opened; the download is what counts here.
            (InstallKind::Nsis, _) => assert!(installing(told).is_none()),
            (_, Some(_)) => {
                assert_eq!(asked(&told).phase, UpdatePhase::Ready, "{kind:?}");
                assert_eq!(asked(&told).choices[0], "Restart now", "{kind:?}");
            }
            (_, None) => {
                let card = asked(&told);
                assert_eq!(
                    (card.phase, card.version.as_str()),
                    (UpdatePhase::Available, "1.1.0"),
                    "{kind:?}"
                );
                let said = card.detail.clone().unwrap_or_default();
                assert!(said.contains(how), "{kind:?}: {said}");
                let told = r.choose(0);
                assert!(
                    told.iter()
                        .any(|t| matches!(t, Told::Open(page) if *page == url)),
                    "{kind:?} opens no download page"
                );
            }
        }
    }
    std::fs::remove_dir_all(release).expect("cleanup");
}

#[test]
fn a_new_version_arrives_unseen_and_then_asks() {
    let mut r = rig("newer", Feed::start("1.1.0", NEW));
    let told = r.say(Msg::EngineUp);
    let cards: Vec<_> = told.iter().filter(|t| matches!(t, Told::Card(_))).collect();
    assert_eq!(cards.len(), 1, "a download nobody asked for stays silent");
    let card = asked(&told);
    assert_eq!(
        (card.phase, card.version.as_str()),
        (UpdatePhase::Ready, "1.1.0")
    );
    assert_eq!(card.choices, ["Restart now", "Later"]);
    assert!(!card.manual);
}

#[cfg(unix)]
#[test]
fn restart_puts_the_new_appimage_in_place_and_starts_it() {
    let mut r = rig("install", Feed::start("1.1.0", NEW));
    r.say(Msg::EngineUp);
    let told = r.choose(0);
    assert_eq!(lock(&r.agents.0).commits, [true]);
    let app = r.dir.join("Lucid.AppImage");
    assert_eq!(
        std::fs::read(&app).expect("app"),
        b"old",
        "nothing changes while the window is up"
    );
    installing(told).expect("install").run();
    assert_eq!(std::fs::read(&app).expect("app"), NEW);
    assert_eq!(
        std::fs::read(r.dir.join("Lucid.AppImage.previous")).expect("kept"),
        b"old"
    );
    let ran = r.dir.join("Lucid.AppImage.ran");
    let mark = std::iter::repeat_with(|| {
        std::thread::sleep(Duration::from_millis(20));
        std::fs::read_to_string(&ran).unwrap_or_default()
    })
    .take(500)
    .find(|m| !m.is_empty());
    assert_eq!(mark.as_deref(), Some("new\n"), "the new one did not start");

    // The new one reaches its engine: the note and the old AppImage go.
    r.run.site.running = "1.1.0".to_owned();
    r.run.asking = Asking::Nothing;
    r.say(Msg::EngineUp);
    assert!(Note::read(&r.run.site.updates).is_none());
    assert!(!r.dir.join("Lucid.AppImage.previous").exists());
}

#[test]
fn an_install_that_did_not_take_is_said_at_the_next_start() {
    let mut r = rig("not-taken", Feed::start("1.0.0", NEW));
    let note = Note::new("1.0.0", "1.1.0", None);
    note.write(&r.run.site.updates).expect("note");
    let told = r.say(Msg::EngineUp);
    let said = told.iter().any(|t| matches!(t, Told::Warn(title, text) if title == "The update did not install" && text.contains("1.1.0")));
    assert!(said);
    assert!(Note::read(&r.run.site.updates).is_none());
}

#[test]
fn the_same_or_an_older_version_offers_nothing() {
    for (name, version) in [("same", "1.0.0"), ("older", "0.9.0")] {
        let mut r = rig(name, Feed::start(version, NEW));
        let told = r.say(Msg::EngineUp);
        assert!(
            card(&told).is_none() && notices(&told).is_empty(),
            "{version}"
        );
        let told = r.say(Msg::Check);
        assert_eq!(
            notices(&told),
            ["LUCID 1.0.0 is the latest version."],
            "{version}"
        );
        assert!(card(&told).is_none());
    }
}

#[test]
fn offline_is_quiet_except_by_hand() {
    let port = TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .expect("port")
        .port();
    let mut r = rig("offline", Feed::start("1.1.0", NEW));
    r.run.site.source = Source::mirror(&format!("http://127.0.0.1:{port}/")).expect("url");
    let told = r.say(Msg::EngineUp);
    assert!(told.is_empty());
    let told = r.say(Msg::Check);
    let said = notices(&told);
    assert!(
        said.len() == 1 && said[0].contains("could not be reached"),
        "{said:?}"
    );
}

#[test]
fn a_file_that_is_not_the_feeds_is_said_only_to_who_asked() {
    let feed = Feed::start("1.1.0", NEW);
    let mut r = rig("wrong", feed);
    // A part that cannot become the file: the folder is taken by a plain file.
    std::fs::create_dir_all(&r.run.site.updates).expect("updates");
    let hash = Sha512::digest(NEW);
    let start = u64::from_be_bytes(hash[..8].try_into().expect("8 bytes"));
    let folder = format!("1.1.0-{start:016x}");
    std::fs::write(r.run.site.updates.join(folder), "in the way").expect("block");
    let told = r.say(Msg::EngineUp);
    assert!(card(&told).is_none() && notices(&told).is_empty());
    let told = r.say(Msg::Check);
    let said = notices(&told);
    assert!(
        said.len() == 1 && said[0].starts_with("The download of LUCID 1.1.0 failed. "),
        "{said:?}"
    );
    assert!(taken_away(&told), "the progress card stayed");
}

#[test]
fn later_is_quiet_for_a_day_but_not_to_who_asks() {
    let mut r = rig("later", Feed::start("1.1.0", NEW));
    r.say(Msg::EngineUp);
    let told = r.choose(1);
    assert!(taken_away(&told));
    let told = r.timer();
    assert!(card(&told).is_none(), "asked again within a day");
    let told = r.say(Msg::Check);
    assert!(asked(&told).manual);
    r.choose(1);
    r.clock.fetch_add(25 * 3_600_000, Ordering::SeqCst);
    let told = r.timer();
    assert_eq!(asked(&told).phase, UpdatePhase::Ready);
}

#[test]
fn a_newer_version_renames_the_card_that_waits() {
    let feed = Feed::start("1.1.0", NEW);
    let mut r = rig("rename", feed.clone());
    r.say(Msg::EngineUp);
    feed.publish("1.2.0", b"#!/bin/sh\n# 1.2.0\n");
    let told = r.timer();
    assert_eq!(asked(&told).version, "1.2.0");
    let cards = told.iter().filter(|t| matches!(t, Told::Card(_))).count();
    assert_eq!(cards, 1, "the card was taken away for the download");
}

/// The names in `dir` of copies that wait to replace the `AppImage`.
fn stages(dir: &Path) -> Vec<OsString> {
    std::fs::read_dir(dir)
        .expect("dir")
        .map(|e| e.expect("entry").file_name())
        .filter(|n| n.to_string_lossy().starts_with(".lucid-update"))
        .collect()
}

#[test]
fn stay_at_the_close_question_lifts_the_commit_and_installs_nothing() {
    let mut r = rig("stay", Feed::start("1.1.0", NEW));
    r.say(Msg::EngineUp);
    let told = r.choose(0);
    drop(installing(told).expect("install"));
    r.say(Msg::Stayed);
    assert_eq!(lock(&r.agents.0).commits, [true, false]);
    assert!(stages(&r.dir).is_empty(), "the staged copy stayed");
    assert_eq!(
        std::fs::read(r.dir.join("Lucid.AppImage")).expect("app"),
        b"old"
    );
    assert!(Note::read(&r.run.site.updates).is_none());
    let told = r.say(Msg::Check);
    assert_eq!(asked(&told).phase, UpdatePhase::Ready);
}

#[test]
fn idle_and_stuck_agents_are_named_and_stopped_on_request() {
    let mut r = rig("stop", Feed::start("1.1.0", NEW));
    lock(&r.agents.0).lanes = Some(vec![
        lane("a", "idle", "install"),
        lane("b", "stuck", "own"),
    ]);
    let told = r.say(Msg::EngineUp);
    let card = asked(&told);
    assert_eq!(
        card.choices,
        ["Stop 2 idle or stuck agents and restart", "Later"]
    );
    let told = r.choose(0);
    assert!(installing(told).is_some());
    assert_eq!(lock(&r.agents.0).stopped, ["b", "a"]);
}

#[test]
fn an_agent_in_the_install_folder_or_unreadable_agents_hold_the_install() {
    let mut r = rig("hold", Feed::start("1.1.0", NEW));
    lock(&r.agents.0).lanes = Some(vec![lane("a", "working", "install")]);
    let told = r.say(Msg::EngineUp);
    assert_eq!(asked(&told).choices, ["Later"]);
    r.choose(0);
    lock(&r.agents.0).lanes = None;
    let told = r.say(Msg::Check);
    assert_eq!(asked(&told).choices, ["Later"]);
    assert_eq!(lock(&r.agents.0).commits, Vec::<bool>::new());
}

#[test]
fn an_agent_that_started_while_the_card_waited_holds_the_install() {
    let mut r = rig("late", Feed::start("1.1.0", NEW));
    r.say(Msg::EngineUp);
    lock(&r.agents.0).lanes = Some(vec![lane("a", "working", "install")]);
    let told = r.choose(0);
    assert!(
        told.iter()
            .any(|t| matches!(t, Told::Warn(title, _) if title == "Update waits"))
    );
    assert!(installing(told).is_none());
    assert_eq!(lock(&r.agents.0).commits, [true, false]);
}

#[test]
fn an_install_by_hand_says_how_and_downloads_nothing() {
    let mut r = rig("by-hand", Feed::start("1.1.0", NEW));
    r.run.site.kind = InstallKind::Deb;
    r.run.plan = r.run.site.plan();
    let told = r.say(Msg::EngineUp);
    let card = asked(&told);
    assert_eq!(card.phase, UpdatePhase::Available);
    assert!(
        card.detail
            .as_deref()
            .is_some_and(|d| d.contains("apt install"))
    );
    assert_eq!(card.choices, ["Open download page", "Later"]);
    let told = r.choose(0);
    let page = r.feed.url.clone();
    assert!(
        told.iter()
            .any(|t| matches!(t, Told::Open(url) if *url == page))
    );
    assert!(!r.run.site.updates.exists(), "something was downloaded");
}

#[test]
fn previews_checkouts_and_managed_installs_check_nothing() {
    use crate::{boot, packaged};
    let checks = |l: &Launch, policy| site(l, |_| None, || policy).is_some();
    let mut launch = boot::tests::no_engine(Path::new("/nonexistent"));
    launch.identity_port = f64::from(launch.flavor.default_port);
    assert!(!checks(&launch, UpdatePolicy::Github), "a source checkout");
    let exe = packaged::tests::package("update-site");
    let mut package = packaged::tests::found(&exe);
    launch.host_exe.clone_from(&exe);
    // A preview, on its own port or on the one `LUCID_PORT` names.
    for port in [5329.0, 6000.0] {
        (launch.identity_port, launch.package) = (port, Some(package.clone()));
        assert!(
            !checks(&launch, UpdatePolicy::Github),
            "a preview on {port}"
        );
    }
    package.channel = packaged::Channel::Release;
    launch.package = Some(package);
    assert!(
        checks(&launch, UpdatePolicy::Github),
        "a release with LUCID_PORT=5329 is a release"
    );
    launch.identity_port = f64::from(launch.flavor.default_port);
    assert!(!checks(&launch, UpdatePolicy::Managed));
    let feed = |url: &str| UpdatePolicy::Feed {
        feed_url: url.to_owned(),
    };
    assert!(checks(&launch, feed("https://updates.example.com/lucid")));
    assert!(!checks(&launch, feed("http://updates.example.com/lucid")));

    // Another program's `AppImage`, from whose terminal this one was started, is not this one's.
    let folder = exe.parent().expect("folder");
    let appimage = |dir: &Path| {
        let var = |name: &str| match name {
            "APPIMAGE" => Some("/apps/Some.AppImage".into()),
            "APPDIR" => Some(dir.as_os_str().to_owned()),
            _ => None,
        };
        site(&launch, var, || UpdatePolicy::Github)
            .expect("a site")
            .appimage
    };
    assert_eq!(appimage(folder), Some("/apps/Some.AppImage".into()));
    assert_eq!(appimage(&folder.join("resources")), None);
    std::fs::remove_dir_all(folder).expect("cleanup");
}

/// The version that was just installed starts with a damaged package or an engine that does not come up.
#[test]
fn a_first_start_that_fails_names_the_way_back_and_the_old_version_knows() {
    let mut r = rig("back-by-hand", Feed::start("1.1.0", NEW));
    assert_eq!(way_back(&r.dir), None, "nothing was installed");
    let note = Note::new("1.0.0", APP_VERSION, None);
    note.write(&r.run.site.updates).expect("note");
    let words = way_back(&r.dir).expect("a way back");
    assert!(words.contains("installed over 1.0.0"), "{words}");
    // Also without a file that was kept: Windows, or a download by hand.
    let told = r.say(Msg::EngineUp);
    assert_eq!(warned(&told), ["You went back to LUCID 1.0.0"]);
}

#[test]
fn an_install_that_fails_says_why_at_the_next_start() {
    let mut r = rig("fails", Feed::start("1.1.0", NEW));
    r.say(Msg::EngineUp);
    let install = installing(r.choose(0)).expect("install");
    for stage in stages(&r.dir) {
        std::fs::remove_file(r.dir.join(stage)).expect("remove");
    }
    install.run();
    assert_eq!(
        std::fs::read(r.dir.join("Lucid.AppImage")).expect("app"),
        b"old"
    );
    assert!(!r.dir.join("Lucid.AppImage.previous").exists());
    r.run.asking = Asking::Nothing;
    r.run.schedule.prompt_closed(PromptChoice::Dismiss);
    let told = r.say(Msg::EngineUp);
    let said = told.iter().any(
        |t| matches!(t, Told::Warn(_, text) if text.contains("Lucid.AppImage could not be replaced (")),
    );
    assert!(said);
    assert_eq!(asked(&told).version, "1.1.0", "it is offered again");
}

/// The feed goes on to a release whose file is refused: the card that waits still installs.
#[test]
fn a_refused_newer_file_leaves_the_card_with_its_own() {
    let feed = Feed::start("1.1.0", NEW);
    let mut r = rig("refused", feed.clone());
    r.say(Msg::EngineUp);
    let own = std::mem::replace(
        &mut r.run.plan,
        Plan::Nsis {
            publisher: "CN=Nobody".to_owned(),
        },
    );
    feed.publish("1.2.0", b"not signed");
    let told = r.timer();
    assert!(told.is_empty());
    r.run.plan = own;
    assert!(installing(r.choose(0)).is_some());
}

/// Each way on after the downloaded file is gone: said truly, then downloaded again on request.
#[test]
fn a_download_that_is_gone_is_said_and_comes_again() {
    let mut r = rig("gone", Feed::start("1.1.0", NEW));
    r.say(Msg::EngineUp);
    let updates = r.run.site.updates.clone();
    std::fs::remove_dir_all(&updates).expect("remove");
    let told = r.choose(0);
    assert!(installing(told).is_none());
    assert!(matches!(r.run.asking, Asking::Nothing));
    let told = r.say(Msg::Check);
    assert_eq!(asked(&told).phase, UpdatePhase::Ready);
    assert!(installing(r.choose(0)).is_some());
}

#[test]
fn a_version_that_does_not_start_names_the_way_back() {
    let dir = std::env::temp_dir();
    let kept = std::env::current_exe().expect("exe");
    let note = Note::new("1.0.0", "1.1.0", Some(kept.clone()));
    let words = way_back_words(&note, "https://example.com/v1.0.0");
    assert!(words.contains(&kept.display().to_string()), "{words}");
    assert!(
        words.contains("download 1.0.0 again from https://example.com/v1.0.0"),
        "{words}"
    );
    let gone = Note::new("1.0.0", "1.1.0", Some(dir.join("lucid-no-such-file")));
    assert!(!way_back_words(&gone, "p").contains("lucid-no-such-file"));
}

#[test]
fn agents_on_the_previous_version_are_named() {
    let status = json!({ "lanes": [
        { "name": "a", "heldRuntime": "previous", "status": "working" },
        { "name": "b", "heldRuntime": "previous", "status": "stopped" },
        { "name": "c", "heldRuntime": "current", "status": "idle" },
    ] });
    let (title, text) = previous_version(&status).expect("a reminder");
    assert_eq!(title, "1 agent runs the previous version");
    assert!(text.starts_with("\"a\" kept running"), "{text}");
    assert_eq!(previous_version(&json!({ "lanes": [] })), None);
}

/// The press of button `index` on the card of `version`.
fn press(version: &str, index: usize) -> Msg {
    Msg::Choice(version.to_owned(), index)
}

/// The titles of what stays until it is dismissed.
fn warned(told: &[Told]) -> Vec<&str> {
    told.iter()
        .filter_map(|t| match t {
            Told::Warn(title, _) => Some(title.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_withdrawn_release_gives_way_to_the_one_the_feed_names() {
    let feed = Feed::start("1.2.0", b"#!/bin/sh\n# 1.2.0\n");
    let mut r = rig("withdrawn", feed.clone());
    r.say(Msg::EngineUp);
    feed.publish("1.1.0", NEW);
    let told = r.timer();
    assert_eq!(asked(&told).version, "1.1.0");
    let told = r.choose(0);
    assert_eq!(warned(&told), Vec::<&str>::new());
    assert!(installing(told).is_some());
}

#[test]
fn a_release_taken_back_takes_its_card_along() {
    let feed = Feed::start("1.1.0", NEW);
    let mut r = rig("taken-back", feed.clone());
    r.say(Msg::EngineUp);
    feed.publish("1.0.0", b"old");
    assert!(taken_away(&r.timer()));
    let told = r.say(Msg::Check);
    assert_eq!(notices(&told), ["LUCID 1.0.0 is the latest version."]);
    // Published again, it is offered again.
    feed.publish("1.1.0", NEW);
    assert_eq!(asked(&r.timer()).version, "1.1.0");
}

#[test]
fn going_back_is_said_once_and_that_version_waits_until_asked_for() {
    let feed = Feed::start("1.1.0", NEW);
    let mut r = rig("back", feed.clone());
    let kept = r.dir.join("Lucid.AppImage.previous");
    std::fs::write(&kept, "old").expect("kept");
    r.run.plan = Plan::Appimage { file: kept.clone() };
    let note = Note::new("1.0.0", "1.1.0", Some(kept));
    note.write(&r.run.site.updates).expect("note");
    let told = r.say(Msg::EngineUp);
    assert_eq!(warned(&told), ["You went back to LUCID 1.0.0"]);
    assert!(card(&told).is_none(), "offered at once");
    // The next start says nothing and offers nothing either.
    let told = r.say(Msg::EngineUp);
    assert!(told.is_empty());
    let told = r.say(Msg::Check);
    assert_eq!(asked(&told).version, "1.1.0");
    r.choose(1);
    r.clock.fetch_add(25 * 3_600_000, Ordering::SeqCst);
    feed.publish("1.2.0", NEW);
    assert_eq!(asked(&r.timer()).version, "1.2.0");
}

#[test]
fn a_press_on_a_card_that_was_replaced_does_nothing() {
    let feed = Feed::start("1.1.0", NEW);
    let mut r = rig("late-press", feed.clone());
    r.say(Msg::EngineUp);
    lock(&r.agents.0).lanes = Some(vec![lane("a", "idle", "own")]);
    feed.publish("1.2.0", b"#!/bin/sh\n# 1.2.0\n");
    assert_eq!(asked(&r.timer()).choices.len(), 3);
    // "Later" of the first card.
    let told = r.say(press("1.1.0", 1));
    assert!(told.is_empty(), "the second card took the press");
    assert!(installing(r.choose(1)).is_some());
}
