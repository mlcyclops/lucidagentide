// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The day of a user, step by step. A step passes only when its result is on the screen, and where
//! the result is a file, a request or a process, when that is there (or gone) too.

use std::fs;
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::desk::{ENTER, Node, Res, text};
use crate::model::{Asked, KEY};
use crate::procs;
use crate::report::Numbers;
use crate::world::{World, button, says};

/// One step: what the user does, and its check.
pub(crate) struct Step {
    pub(crate) name: &'static str,
    pub(crate) run: fn(&mut World, &mut Numbers) -> Res<()>,
}

const fn step(name: &'static str, run: fn(&mut World, &mut Numbers) -> Res<()>) -> Step {
    Step { name, run }
}

/// Every step, in the order of the day.
pub(crate) const STEPS: &[Step] = &[
    step("the app runs its own programs", own_programs),
    step("start: the window shows", start),
    step("sign in with a key", sign_in),
    step("choose a folder", folder),
    step("a prompt gets a streamed answer", prompt),
    step("attach a file", attach),
    step("a slash command", slash),
    step("change the model", change_model),
    step("a tool asks, allowed: it runs", allowed),
    step("a tool asks, refused: it does not run", refused),
    step("stop a running answer", stop),
    step("a new session", new_session),
    step("close: no process is left", close),
    step("open again: the old session is listed", reopen),
    step("resume it and go on", resume),
    step("a setting is there after a restart", setting),
    step("a security notice is shown and can be read", notice),
    step("a Fleet agent: start, watch, answer, stop", fleet),
];

/// The model chosen first, and the one changed to: as the picker names them, and as omp asks for them.
const FIRST: (&str, &str) = ("Grok 4.3", "grok-4.3");
const SECOND: (&str, &str) = ("Grok 4.5", "grok-4.5");

/// Which bun, omp and Python run: they must come from the package. Others of the same names stand
/// first in the PATH for the whole run, and leave a mark when they are started; the last step looks
/// again, since Python starts with the first scan.
fn own_programs(w: &mut World, n: &mut Numbers) -> Res<()> {
    w.start()?;
    w.wait_ready()?;
    let until = Instant::now() + crate::world::patient(20);
    loop {
        n.programs.extend(w.programs());
        let omp = n.programs.iter().any(|p| crate::world::omp_of(p).is_some());
        if omp || Instant::now() > until {
            break;
        }
        sleep(Duration::from_millis(100));
    }
    n.omp = w.omp_version(&n.programs);
    w.end();
    // Judged at the end of the day, when Python ran too.
    Ok(())
}

fn start(w: &mut World, _: &mut Numbers) -> Res<()> {
    w.end();
    w.start()?;
    w.wait_ready()?;
    first_questions(w)
}

/// What a home of its own is asked at the first start: skipped, as someone in a hurry does.
fn first_questions(w: &World) -> Res<()> {
    // A question takes no answer in its first half second.
    let settle = || sleep(Duration::from_millis(900));
    w.see("what's your role?", 30)?;
    settle();
    w.escape()?;
    w.see("Set your work email", 20)?;
    settle();
    w.escape()?;
    w.see("Do you handle Government CUI?", 20)?;
    settle();
    w.press_if("No - standard use", |n| {
        n.name.starts_with("No - standard use")
    })?;
    w.see("Connect an AI provider", 20)?;
    settle();
    w.press_if("I'll do it later", |n| {
        n.name.starts_with("I'll do it later")
    })?;
    w.wait("no question left", 10, |_, n| {
        (!says(n, "Connect an AI provider")).then_some(())
    })
}

/// The last turn the model was asked for that holds `words`.
fn asked(w: &World, words: &str) -> Res<Asked> {
    w.model
        .asked()
        .into_iter()
        .rfind(|a| a.turn && a.user.contains(words))
        .ok_or_else(|| format!("the model was never asked \"{words}\""))
}

/// The answer is finished: the button is Send again.
fn answered(w: &World) -> Res<()> {
    w.wait("the end of the answer", 30, |_, n| {
        (button(n, "Send") && !button(n, "Stop")).then_some(())
    })
}

/// Opens the model list and picks `model`.
fn pick_model(w: &World, model: (&str, &str)) -> Res<()> {
    // Right after signing in, the window of providers and models is still open.
    if !button(&w.nodes()?, "Models") {
        w.press_if("the model chip", |n| n.name.starts_with("Model: "))?;
    }
    w.press("Models")?;
    // The list fills by itself: nothing here presses Refresh.
    // Over it stands how many there are, "Search 23 models"; without a number there are none.
    w.wait("the models, by themselves", 15, |_, n| {
        n.iter()
            .filter_map(|n| n.name.strip_prefix("Search "))
            .any(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
            .then_some(())
    })?;
    w.fill("Search models", model.0)?;
    w.press(model.0)?;
    let chip = format!("Model: {}", model.0);
    w.wait(&format!("the chip \"{chip}\""), 20, |_, n| {
        n.iter().any(|n| n.name == chip).then_some(())
    })?;
    // Not by its button: the note "Model: ..." lies over it for some seconds, as in the original.
    for _ in 0..3 {
        if !button(&w.nodes()?, "Close Providers and models") {
            return Ok(());
        }
        w.escape()?;
        sleep(Duration::from_millis(300));
    }
    Err("the window of providers and models does not close".to_owned())
}

fn sign_in(w: &mut World, _: &mut Numbers) -> Res<()> {
    w.be_ready()?;
    // The chip opens the model list; the providers are one tab over.
    w.press_if("the model chip", |n| n.name.starts_with("Model: "))?;
    w.press("Providers")?;
    w.press_if("the xAI tile", |n| n.name.starts_with("xAI"))?;
    w.fill("XAI_API_KEY", KEY)?;
    w.press("Save")?;
    w.see("XAI_API_KEY saved", 20)?;
    pick_model(w, FIRST)
}

/// Opens Settings and the card `card` of `category`.
fn settings(w: &World, category: &str, card: &str) -> Res<()> {
    w.press("Settings")?;
    w.press(category)?;
    // The cards come after the categories, and one card is named like a category begins.
    w.press(card)
}

fn folder(w: &mut World, _: &mut Numbers) -> Res<()> {
    w.be_ready()?;
    settings(w, "Workspace & profile", "Workspace")?;
    let project = w.project().display().to_string();
    w.fill("Folder path", &project)?;
    w.press("Open")?;
    w.wait("the folder's name in the title bar", 40, |_, n| {
        n.iter()
            .any(|n| n.name.starts_with("Workspace: garden"))
            .then_some(())
    })?;
    close_overlays(w)
}

/// Back to the conversation: closes Settings and answers a first-use question with "not now".
fn close_overlays(w: &World) -> Res<()> {
    for _ in 0..4 {
        let n = w.nodes()?;
        if button(&n, "Not now") {
            w.press("Not now")?;
        } else if says(&n, "Search settings") {
            w.escape()?;
        } else {
            return Ok(());
        }
        sleep(Duration::from_millis(300));
    }
    Err("Settings do not close".to_owned())
}

fn prompt(w: &mut World, n: &mut Numbers) -> Res<()> {
    w.be_ready()?;
    // Only after a sign-in that did not get as far as the model.
    let chosen = format!("Model: {}", FIRST.0);
    if !button(&w.nodes()?, &chosen) {
        pick_model(w, FIRST)?;
    }
    let from = Numbers::now();
    let sent = w.send("Tell me the lighthouse story")?;
    let early = w.wait("the first word of the answer", 60, |_, n| {
        n.iter()
            .find(|n| n.name.contains("Once a"))
            .map(|n| n.name.clone())
    })?;
    let first = sent.elapsed();
    w.see("heliotrope", 30)?;
    answered(w)?;
    n.chat = Some((from, Numbers::now()));
    let a = asked(w, "lighthouse story")?;
    n.first_letter = Some((first, a.at.saturating_duration_since(sent)));
    if early.contains("heliotrope") {
        return Err("the answer came in one piece, not as it was written".to_owned());
    }
    if !a.authorized {
        return Err("the typed key did not reach the provider".to_owned());
    }
    if a.model != FIRST.1 {
        return Err(format!("{} answered, not the chosen {}", a.model, FIRST.1));
    }
    Ok(())
}

fn attach(w: &mut World, _: &mut Numbers) -> Res<()> {
    w.be_ready()?;
    let file = w.project().join("notes.txt");
    fs::write(&file, "The jar on the shelf holds marmalade.\n").map_err(text("notes.txt"))?;
    w.press("Add files and more")?;
    w.press_if("Add files or photos", |n| n.name == "Add files or photos")?;
    w.fill("Path of a file to add", &file.display().to_string())?;
    w.desk.key(&[], ENTER)?;
    w.see("notes.txt", 15)?;
    // The file is scanned before it can go; Send says so if it is pressed too early.
    sleep(Duration::from_secs(2));
    w.send("Please read my attachment")?;
    w.see("Your file says marmalade.", 40)?;
    answered(w)
}

/// The first line of the list of commands.
const LIST: &str = "Tab to complete";

/// What stands in the message box.
fn in_box(w: &World) -> Res<String> {
    let (field, _) = w
        .message_box(&w.nodes()?)
        .ok_or("the message box is gone")?;
    w.desk.typed(&field)
}

fn slash(w: &mut World, _: &mut Numbers) -> Res<()> {
    w.be_ready()?;
    // The list comes with the first "/", and Esc closes it and leaves the text.
    w.write("/")?;
    w.see(LIST, 5)?;
    w.escape()?;
    if says(&w.nodes()?, LIST) {
        return Err("Esc does not close the list".to_owned());
    }
    let left = in_box(w)?;
    if left != "/" {
        return Err(format!("after Esc the message box has {left:?}, not \"/\""));
    }

    // The user's own command: picked, given a name, and sent as its text.
    w.desk.type_text("greet")?;
    w.see("/greet", 5)?;
    w.see(LIST, 5)?;
    w.desk.key(&[], ENTER)?;
    w.wait("\"/greet \" in the message box", 5, |w, _| {
        (in_box(w).ok()? == "/greet ").then_some(())
    })?;
    w.desk.type_text("Rosalind")?;
    w.desk.key(&[], ENTER)?;
    w.see("Greetings, gardener.", 40)?;
    answered(w)?;
    let a = asked(w, "greet the gardener")?;
    if !a.user.contains("greet the gardener named Rosalind") || a.user.contains("/greet") {
        return Err(format!("the model got {:?}", a.user));
    }

    // A built-in skill: picked, shown, and with the next message at the model.
    let skill = "Test-Driven Development";
    w.write("/tdd")?;
    w.see(skill, 5)?;
    w.desk.key(&[], ENTER)?;
    let chip = |n: &Node| n.name.starts_with("Skill: ") && n.name.contains(skill);
    w.wait("the skill's chip", 10, |_, n| {
        n.iter().any(chip).then_some(())
    })?;
    w.send("Please prune the roses")?;
    w.see("The roses are pruned.", 40)?;
    answered(w)?;
    if !asked(w, "prune the roses")?
        .body
        .contains("Practice strict TDD")
    {
        return Err("the skill is shown, but its text did not reach the model".to_owned());
    }
    w.press_if("the skill's chip", chip)?;
    w.wait("no skill's chip", 10, |_, n| {
        (!n.iter().any(chip)).then_some(())
    })
}

fn change_model(w: &mut World, _: &mut Numbers) -> Res<()> {
    w.be_ready()?;
    pick_model(w, SECOND)?;
    w.send("Please water the tulips")?;
    w.see("The tulips are watered.", 60)?;
    answered(w)?;
    let a = asked(w, "water the tulips")?;
    if a.model == SECOND.1 {
        Ok(())
    } else {
        Err(format!("{} answered, not the chosen {}", a.model, SECOND.1))
    }
}

/// Asks for the command of `prompt` and waits until its question shows.
fn question(w: &World, prompt: &str, folder: &str) -> Res<()> {
    w.send(prompt)?;
    w.see("The agent wants to run", 60)?;
    w.see(folder, 5)?;
    sleep(Duration::from_millis(900));
    if w.project().join(folder).exists() {
        return Err("the command ran before it was allowed".to_owned());
    }
    Ok(())
}

fn allowed(w: &mut World, n: &mut Numbers) -> Res<()> {
    w.be_ready()?;
    question(w, "Now make the allowed file", "allowed-folder")?;
    // The command was scanned, so the scanner's Python runs now.
    n.programs.extend(w.programs());
    w.press_if("Allow once", |n| {
        let name = n.name.to_lowercase();
        name.contains("allow") && name.contains("once")
    })?;
    w.see("The command ended: saffron.", 40)?;
    answered(w)?;
    fs::read_to_string(w.project().join("allowed-folder/proof"))
        .map(|_| ())
        .map_err(text("it was allowed and did not run"))
}

fn refused(w: &mut World, _: &mut Numbers) -> Res<()> {
    w.be_ready()?;
    question(w, "Now make the refused file", "refused-folder")?;
    w.press_if("the refusing button", |n| {
        let name = n.name.to_lowercase();
        name.starts_with("block") || name.starts_with("deny") || name.starts_with("reject")
    })?;
    answered(w)?;
    sleep(Duration::from_secs(1));
    if w.project().join("refused-folder").exists() {
        return Err("it was refused and ran".to_owned());
    }
    Ok(())
}

fn stop(w: &mut World, n: &mut Numbers) -> Res<()> {
    w.be_ready()?;
    w.send("Please count without end")?;
    w.see("number 12", 60)?;
    n.memory_turn = procs::memory(&w.mark);
    w.press("Stop")?;
    let at = Instant::now();
    answered(w)?;
    // The answer must end for the model too, not only on the screen.
    while at.elapsed() < Duration::from_secs(10) {
        if asked(w, "count without end")?.hung_up.is_some() {
            let numbers = |n: &[Node]| {
                n.iter()
                    .map(|n| n.name.matches("number ").count())
                    .max()
                    .unwrap_or(0)
            };
            let before = numbers(&w.nodes()?);
            sleep(Duration::from_secs(1));
            return if numbers(&w.nodes()?) == before {
                Ok(())
            } else {
                Err("the answer goes on after Stop".to_owned())
            };
        }
        sleep(Duration::from_millis(50));
    }
    Err("the model still answers 10 s after Stop".to_owned())
}

fn new_session(w: &mut World, _: &mut Numbers) -> Res<()> {
    w.be_ready()?;
    w.press("New session")?;
    sleep(Duration::from_millis(400));
    if button(&w.nodes()?, "Start new session") {
        w.press("Start new session")?;
    }
    w.see("Ask the agent anything", 20)?;
    w.send("Please sweep the garden path")?;
    w.see("The path is swept.", 60)?;
    answered(w)?;
    let a = asked(w, "sweep the garden path")?;
    if a.body.contains("lighthouse story") {
        return Err("the new session still knows the old one".to_owned());
    }
    Ok(())
}

/// How long a helper may take to end by itself after the app did.
const LEAVE: Duration = Duration::from_secs(15);

fn close(w: &mut World, n: &mut Numbers) -> Res<()> {
    w.be_ready()?;
    // Who started what, while the parents still live.
    let before = procs::of_run(&w.mark);
    n.close = Some(w.close()?);
    let at = Instant::now();
    let name = |pid: u32| {
        let line = before
            .iter()
            .find(|p| p.pid == pid)
            .map(|p| p.line.clone())
            .or_else(|| procs::command(pid))
            .unwrap_or_else(|| format!("process {pid}"));
        line.replace(&w.dir.display().to_string(), "<run>")
    };
    let mut seen: Vec<(u32, String)> = Vec::new();
    loop {
        let left = procs::of_run(&w.mark);
        for p in &left {
            if !seen.iter().any(|(pid, _)| *pid == p.pid) {
                let parent = before
                    .iter()
                    .find(|b| b.pid == p.pid)
                    .map(|b| name(b.parent));
                let by = parent.unwrap_or_else(|| "nobody known".to_owned());
                seen.push((p.pid, format!("`{}`, child of `{by}`", name(p.pid))));
            }
        }
        n.left = seen.iter().map(|(_, what)| what.clone()).collect();
        n.all_gone = left.is_empty().then(|| at.elapsed());
        if left.is_empty() {
            return Ok(());
        }
        if at.elapsed() > LEAVE {
            // When it does leave, for the record.
            while at.elapsed() < Duration::from_secs(60) && !procs::of_run(&w.mark).is_empty() {
                sleep(Duration::from_millis(100));
            }
            let gone = procs::of_run(&w.mark).is_empty();
            n.all_gone = gone.then(|| at.elapsed());
            let end = n.all_gone.map_or_else(
                || "it stays for more than a minute".to_owned(),
                |d| format!("it ends by itself after {:.1} s", d.as_secs_f32()),
            );
            return Err(format!(
                "more than {} s after the app ended this still ran, {end}: {}",
                LEAVE.as_secs(),
                n.left.join("; ")
            ));
        }
        sleep(Duration::from_millis(100));
    }
}

/// The row of the first session in the list.
const OLD: &str = "Session: Tell me the lighthouse story";

fn reopen(w: &mut World, n: &mut Numbers) -> Res<()> {
    w.end();
    let from = Numbers::now();
    w.start()?;
    w.wait_ready()?;
    let listed = w.wait("the old session in the list", 30, |_, n| {
        n.iter().any(|n| n.name.starts_with(OLD)).then_some(())
    });
    n.start = Some((from, Numbers::now()));
    listed
}

fn resume(w: &mut World, _: &mut Numbers) -> Res<()> {
    w.be_ready()?;
    w.press_if("the old session", |n| n.name.starts_with(OLD))?;
    w.see("heliotrope", 30)?;
    w.send("Tell me which word ended the story")?;
    w.see("periwinkle", 60)?;
    answered(w)?;
    let a = asked(w, "which word ended the story")?;
    if a.body.contains("Once a keeper") {
        Ok(())
    } else {
        Err("the model got the question without the conversation before it".to_owned())
    }
}

fn setting(w: &mut World, _: &mut Numbers) -> Res<()> {
    w.be_ready()?;
    let name = "Rosalind Gardener";
    settings(w, "Workspace & profile", "Profile")?;
    w.fill("Name", name)?;
    // The Workspace card above has a Save too (the git token's), and is open when step 3 came just before.
    w.press_after("Save", |n| n.editable() && n.name == "Name")?;
    w.see("Saved", 10)?;
    close_overlays(w)?;
    w.close()?;
    w.start()?;
    w.wait_ready()?;
    settings(w, "Workspace & profile", "Profile")?;
    let kept = w.wait("the name in its field", 15, |w, n| {
        let n = n.iter().find(|n| n.editable() && n.name == "Name")?;
        (w.desk.typed(n).ok()?.trim() == name).then_some(())
    });
    close_overlays(w)?;
    kept
}

fn notice(w: &mut World, _: &mut Numbers) -> Res<()> {
    w.be_ready()?;
    w.send("Now make the hidden file")?;
    // A question for the command may come first; the notice follows its answer.
    w.wait("the notice, or the question before it", 60, |_, n| {
        (says(n, "Blocked bash") || says(n, "The agent wants to run")).then_some(())
    })?;
    if says(&w.nodes()?, "The agent wants to run") {
        w.press_if("Allow once", |n| n.name.starts_with("Allow once"))?;
    }
    // The line in the conversation stays; the card at the edge leaves by itself.
    w.see("Blocked bash", 60)?;
    w.see("hidden-Unicode content quarantined", 5)?;
    answered(w)?;
    if w.project().join("hidden-file").exists() {
        return Err("the notice shows, but the command ran".to_owned());
    }
    Ok(())
}

fn fleet(w: &mut World, _: &mut Numbers) -> Res<()> {
    w.be_ready()?;
    w.press("LUCID Fleet - hub and agents")?;
    w.press_if("+ Agent", |n| {
        n.name.contains("Agent") && n.name.contains('+')
    })?;
    let project = w.project().display().to_string();
    w.fill("The folder this agent works in", &project)?;
    w.fill("A name for this agent", "helper")?;
    w.press("Spawn")?;
    let field = "Prompt this agent";
    w.wait("the agent's own message box", 90, |_, n| {
        n.iter()
            .any(|n| n.editable() && n.enabled() && n.name == field)
            .then_some(())
    })?;
    w.see("prompt this agent below", 60)?;
    w.fill(field, "Please say hello from the lane")?;
    w.desk.key(&[], ENTER)?;
    w.see("all is well: tamarind", 60)?;
    w.press_if("the agent's Stop button", |n| {
        n.name.starts_with("Stop the agent")
    })?;
    w.see("Agent stopped", 20)
}
