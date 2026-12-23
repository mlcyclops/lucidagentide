// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `harness/creator/blender_cli.ts` (CREATOR-3, ADR-0287): the argv for one Blender background
//! render, and the classifier for what came back.
//!
//! The argv goes to a child process as a vector, never through a shell. A value that cannot ride an argv slot
//! is refused, not escaped. Blender's output is untrusted text: patterns to match and capped text to quote.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::jsutil::{js_trim, prefix_utf16};

/// The widest animation the builder asks for, counted inclusively.
pub const MAX_BLENDER_FRAMES: u32 = 3600;

/// Characters refused in an argv value, besides every other control character.
pub const ARGV_UNSAFE_CHARS: &str = "\0\r\n\t";

const FORMATS: [&str; 4] = ["PNG", "JPEG", "OPEN_EXR", "WEBP"];
const ENGINES: [&str; 3] = ["CYCLES", "BLENDER_EEVEE_NEXT", "BLENDER_WORKBENCH"];
const MAX_QUOTED_CHARS: usize = 160;
const MAX_SAVED_FILES: usize = 4096;
const MAX_SCAN_CHARS: usize = 4_000_000;
const MAX_LINE_CHARS: usize = 400;

/// Render `start..=end`.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct FrameRange {
    /// First frame.
    pub start: f64,
    /// Last frame.
    pub end: f64,
}

/// One background render: `frame` or `range`, never both and never neither.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BlenderRenderInput {
    /// The Blender executable.
    pub exe: String,
    /// The `.blend` file.
    pub blend: String,
    /// Blender's `-o` pattern.
    pub out_pattern: String,
    /// `PNG`, `JPEG`, `OPEN_EXR` or `WEBP`.
    pub format: Option<String>,
    /// Render this one frame.
    pub frame: Option<f64>,
    /// Render these frames.
    pub range: Option<FrameRange>,
    /// Scene name inside the file.
    pub scene: Option<String>,
    /// `CYCLES`, `BLENDER_EEVEE_NEXT` or `BLENDER_WORKBENCH`.
    pub engine: Option<String>,
    /// The user's own `.py`.
    pub python_script: Option<String>,
}

/// The argv to spawn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlenderArgv {
    /// Program first, one element per argument.
    pub argv: Vec<String>,
    /// The argv runs the user's `--python`.
    pub user_script: bool,
    /// What runs, in words.
    pub note: String,
}

/// JS `String(n)`, for numbers below 1e21.
fn js_num_string(n: f64) -> String {
    if n.is_infinite() {
        let sign = if n < 0.0 { "-" } else { "" };
        format!("{sign}Infinity")
    } else {
        // Adding zero turns -0 into 0.
        (n + 0.0).to_string()
    }
}

/// One safe line: control characters become spaces, and the text is clipped at `max` UTF-16 units.
fn one_line(value: &str, max: usize) -> String {
    let mut out = String::new();
    let mut len = 0;
    for c in value.chars() {
        if len >= max {
            out.push_str("...");
            return out;
        }
        if c < ' ' || c == '\u{7f}' {
            out.push(' ');
            len += 1;
        } else {
            out.push(c);
            len += c.len_utf16();
        }
    }
    out
}

fn quoted(value: &str) -> String {
    one_line(value, MAX_QUOTED_CHARS)
}

fn unsafe_arg(label: &str, value: &str) -> Result<(), String> {
    let Some(bad) = value.chars().find(|&c| c < ' ' || c == '\u{7f}') else {
        return Ok(());
    };
    let name = match bad {
        '\0' => "a NUL byte".to_string(),
        '\r' => "a carriage return".to_string(),
        '\n' => "a newline".to_string(),
        '\t' => "a tab".to_string(),
        other => format!("a control character (code {})", u32::from(other)),
    };
    Err(format!(
        "{label} contains {name}, which is refused rather than escaped: {}",
        quoted(value)
    ))
}

fn climbing_arg(label: &str, value: &str) -> Result<(), String> {
    if value.split(['/', '\\']).any(|segment| segment == "..") {
        return Err(format!(
            "{label} contains a \"..\" segment, which is refused so a path cannot climb out of its directory: {}",
            quoted(value)
        ));
    }
    Ok(())
}

fn ends_with_ignore_case(value: &str, suffix: &str) -> bool {
    let (value, suffix) = (value.as_bytes(), suffix.as_bytes());
    value.len() >= suffix.len() && value[value.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

fn frame_number(label: &str, n: f64) -> Result<f64, String> {
    if n.is_finite() && n.fract() == 0.0 && n >= 0.0 {
        Ok(n)
    } else {
        Err(format!(
            "{label} must be a finite non-negative integer, got {}",
            js_num_string(n)
        ))
    }
}

fn one_of(label: &str, value: Option<&str>, allowed: &[&str]) -> Result<(), String> {
    match value {
        Some(v) if !allowed.contains(&v) => Err(format!(
            "{label} must be one of {}, got {}",
            allowed.join(", "),
            quoted(v)
        )),
        _ => Ok(()),
    }
}

/// The frame flags, which Blender must see last.
fn frame_args(frame: Option<f64>, range: Option<FrameRange>) -> Result<Vec<String>, String> {
    match (frame, range) {
        (Some(_), Some(_)) => Err(
            "frame and range cannot both be supplied: a run renders one still or one animation, not both."
                .to_string(),
        ),
        (None, None) => Err(
            "either frame or range must be supplied: with no -f and no -a Blender opens the blend file and renders nothing."
                .to_string(),
        ),
        (Some(frame), None) => Ok(vec![
            "-f".to_string(),
            js_num_string(frame_number("frame", frame)?),
        ]),
        (None, Some(range)) => {
            let start = frame_number("range.start", range.start)?;
            let end = frame_number("range.end", range.end)?;
            let (from, to) = (js_num_string(start), js_num_string(end));
            if end < start {
                return Err(format!("range end {to} precedes range start {from}."));
            }
            let width = end - start + 1.0;
            if width > f64::from(MAX_BLENDER_FRAMES) {
                return Err(format!(
                    "range {from}..{to} covers {} frames, over the MAX_BLENDER_FRAMES limit of {MAX_BLENDER_FRAMES}.",
                    js_num_string(width)
                ));
            }
            Ok(["-s", &from, "-e", &to, "-a"].map(str::to_string).to_vec())
        }
    }
}

/// Build the argv for one background render, in Blender's documented order:
/// `exe -b <blend> -o <out> [-F fmt] [-S scene] [-E engine] [--python script] (-f n | -s a -e b -a)`.
///
/// # Errors
///
/// The refusal, naming the offending value.
pub fn blender_render_argv(input: &BlenderRenderInput) -> Result<BlenderArgv, String> {
    let BlenderRenderInput {
        exe,
        blend,
        out_pattern,
        format,
        frame,
        range,
        scene,
        engine,
        python_script,
    } = input;
    let script = python_script.as_deref();

    if js_trim(exe).is_empty() {
        return Err("exe is required: name the Blender executable to run.".to_string());
    }
    if js_trim(blend).is_empty() {
        return Err("blend is required: name the .blend file to render.".to_string());
    }
    if js_trim(out_pattern).is_empty() {
        return Err(
            "outPattern is required: Blender needs an -o path to write frames to.".to_string(),
        );
    }
    for (label, value) in [
        ("exe", Some(exe.as_str())),
        ("blend", Some(blend)),
        ("outPattern", Some(out_pattern)),
        ("scene", scene.as_deref()),
        ("pythonScript", script),
    ] {
        value.map_or(Ok(()), |v| unsafe_arg(label, v))?;
    }
    if !ends_with_ignore_case(blend, ".blend") {
        return Err(format!("blend must be a .blend file: {}", quoted(blend)));
    }
    if let Some(script) = script.filter(|s| !ends_with_ignore_case(s, ".py")) {
        return Err(format!(
            "pythonScript must be a .py file the user already has: {}",
            quoted(script)
        ));
    }
    // `scene` is a name inside the file, not a path.
    for (label, value) in [
        ("exe", Some(exe.as_str())),
        ("blend", Some(blend)),
        ("outPattern", Some(out_pattern)),
        ("pythonScript", script),
    ] {
        value.map_or(Ok(()), |v| climbing_arg(label, v))?;
    }
    one_of("format", format.as_deref(), &FORMATS)?;
    one_of("engine", engine.as_deref(), &ENGINES)?;
    let frames = frame_args(*frame, *range)?;

    let mut argv: Vec<String> = [exe.as_str(), "-b", blend, "-o", out_pattern]
        .map(str::to_string)
        .to_vec();
    for (flag, value) in [
        ("-F", format.as_deref()),
        ("-S", scene.as_deref()),
        ("-E", engine.as_deref()),
        // Before the frame flags: Blender runs arguments in order.
        ("--python", script),
    ] {
        if let Some(value) = value {
            argv.extend([flag.to_string(), value.to_string()]);
        }
    }
    argv.extend(frames);

    let note = match script {
        Some(script) => format!(
            "{script} is the user's own file and runs through exec approval; LUCID never writes or edits Blender script content."
        ),
        None => format!("Plain background render of {blend}, no Python involved."),
    };
    Ok(BlenderArgv {
        argv,
        user_script: script.is_some(),
        note,
    })
}

/// What a finished Blender process produced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlenderOutcome {
    /// Exit 0 and at least one saved file.
    pub ok: bool,
    /// The paths Blender reported.
    pub saved_files: Vec<String>,
    /// How many saves it reported.
    pub frames: usize,
    /// The verdict in words.
    pub reason: String,
    /// The first `Error:` line, else the last stderr line.
    pub failing_line: String,
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a constant pattern compiles")
}

/// JS `\s` as class members.
const WS: &str = r"\t\n\x0B\x0C\r \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}";

static SAVED_QUOTED: LazyLock<Regex> = LazyLock::new(|| regex(&format!("Saved:[{WS}]*'([^']*)'")));
static SAVED_BARE: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r"Saved:[{WS}]*([^{WS}][^\n\r\u{{2028}}\u{{2029}}]*)$"
    ))
});

/// The path of a `Saved: '<path>'` line, or the unquoted form older builds print.
fn saved_from(line: &str) -> &str {
    if let Some(found) = SAVED_QUOTED.captures(line).and_then(|c| c.get(1)) {
        return found.as_str();
    }
    SAVED_BARE
        .captures(line)
        .and_then(|c| c.get(1))
        .map_or("", |m| js_trim(m.as_str()))
}

/// Read what Blender said and decide whether anything was produced. `code` is `None` when the process was
/// killed.
pub fn classify_blender_output(code: Option<i64>, stdout: &str, stderr: &str) -> BlenderOutcome {
    let (out, err) = (
        prefix_utf16(stdout, MAX_SCAN_CHARS),
        prefix_utf16(stderr, MAX_SCAN_CHARS),
    );
    let scan_truncated = out.len() < stdout.len() || err.len() < stderr.len();
    let lines = || out.split('\n').chain(err.split('\n'));

    let mut saved_files: Vec<String> = Vec::new();
    let mut saved_truncated = false;
    for line in lines().filter(|l| l.contains("Saved:")) {
        let path = saved_from(line);
        if path.is_empty() {
            continue;
        }
        if saved_files.len() >= MAX_SAVED_FILES {
            saved_truncated = true;
            break;
        }
        saved_files.push(one_line(path, MAX_LINE_CHARS));
    }

    let marker = lines()
        .find(|l| l.contains("Error:"))
        .or_else(|| err.rsplit('\n').find(|l| !js_trim(l).is_empty()))
        .unwrap_or("");
    let frames = saved_files.len();
    let cap_note = if saved_truncated {
        format!(" Saved-path list was capped at {MAX_SAVED_FILES} entries.")
    } else if scan_truncated {
        format!(
            " Output was longer than {MAX_SCAN_CHARS} characters and was truncated before scanning."
        )
    } else {
        String::new()
    };
    let failure = match code {
        None => Some(format!(
            "Blender was killed before it reported an exit code, so this run proves nothing ({frames} frame(s) had been saved)."
        )),
        Some(0) if frames == 0 => Some(
            "Blender exited 0 but saved no files: it ran and rendered nothing, so there is no output to show."
                .to_string(),
        ),
        Some(0) => None,
        Some(code) => Some(format!("Blender exited {code} after saving {frames} frame(s).")),
    };
    let ok = failure.is_none();
    let mut reason =
        failure.unwrap_or_else(|| format!("Blender exited 0 and saved {frames} frame(s)."));
    reason.push_str(&cap_note);
    BlenderOutcome {
        ok,
        saved_files,
        frames,
        reason,
        failing_line: if ok {
            String::new()
        } else {
            one_line(marker, MAX_LINE_CHARS)
        },
    }
}
