// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the user reads when a session does not start because one of LUCID's protecting parts is missing
//! (`REPAIR`, `partLabel` and `protectionRefusal` of `harness/omp/protection_refusal.ts`).
//!
//! The same words as the session guard inside omp says, so every surface reads alike.

/// Every refusal to start a session ends with this sentence.
pub const REPAIR: &str = "Reinstall LUCID to repair it: your settings and sessions stay.";

/// What each part is for, in the reader's words; its name follows in brackets.
pub const LABELS: [(&str, &str); 34] = [
    ("security_extension", "the security gate"),
    ("mcp_result_gate", "the check of what MCP servers send"),
    ("checkin_extension", "the check-in with other agents"),
    ("commit_gate_extension", "the commit check"),
    ("agent_tools_extension", "the agent's tool list"),
    ("convenience_extensions", "the loader of LUCID's tools"),
    ("vault_redact_extension", "the redaction of secrets"),
    ("session_guard_extension", "the start check"),
    ("session_config.yml", "LUCID's omp settings"),
    ("preview_extension", "the preview tools"),
    ("codegraph_extension", "the code graph"),
    ("knowledge_extension", "the knowledge graph tools"),
    ("asksage_extension", "the AskSage sign-in"),
    ("azure_entra_extension", "the Azure sign-in"),
    ("artifact_tools_extension", "the tools for long results"),
    ("agent_builder_extension", "the Agent Builder tools"),
    (
        "slash_command_extension",
        "the tool that makes slash commands",
    ),
    ("fleet_extension", "the agent fleet status"),
    (
        "sandbox_grant_extension",
        "the folder requests of the sandbox",
    ),
    ("interject_extension", "notes to a working agent"),
    ("browser_extension", "the browser tools"),
    ("secret_intake_extension", "the secret dialog"),
    ("design_extension", "the design tools"),
    ("drift_extension", "the video editing tools"),
    ("openfilm_extension", "the film tools"),
    ("img2threejs_extension", "the 3D model tools"),
    ("tool_meta_extension", "the tool names in the activity list"),
    ("judgment_extension", "the second opinion on answers"),
    (
        "stream_beat_extension",
        "the sign of life during long calls",
    ),
    ("usage_capture_extension", "the usage meter"),
    (
        "open_work_extension",
        "stopping the agent process while it is idle",
    ),
    ("token_speed_extension", "the token speed meter"),
    ("lucid_theme_extension", "LUCID's terminal look"),
    ("lucid_welcome_extension", "LUCID's terminal welcome"),
];

/// The code points of the Unicode classes Cc, Cf, Zl and Zp, as inclusive ranges: what a name that is
/// not LUCID's must not carry onto a terminal. `tests/args.rs` compares them with what the TypeScript's
/// pattern matches.
pub const UNPRINTED: [(u32, u32); 23] = [
    (0x0, 0x1f),
    (0x7f, 0x9f),
    (0xad, 0xad),
    (0x600, 0x605),
    (0x61c, 0x61c),
    (0x6dd, 0x6dd),
    (0x70f, 0x70f),
    (0x890, 0x891),
    (0x8e2, 0x8e2),
    (0x180e, 0x180e),
    (0x200b, 0x200f),
    (0x2028, 0x202e),
    (0x2060, 0x2064),
    (0x2066, 0x206f),
    (0xfeff, 0xfeff),
    (0xfff9, 0xfffb),
    (0x110bd, 0x110bd),
    (0x110cd, 0x110cd),
    (0x13430, 0x1343f),
    (0x1bca0, 0x1bca3),
    (0x1d173, 0x1d17a),
    (0xe0001, 0xe0001),
    (0xe0020, 0xe007f),
];

fn unprinted(c: char) -> bool {
    let c = u32::from(c);
    UNPRINTED.iter().any(|&(from, to)| from <= c && c <= to)
}

/// A part as the user reads it: `the security gate (security_extension)`. A name that is not LUCID's
/// stays as it is, with `?` for each character a terminal would not print.
pub fn part_label(name: &str) -> String {
    match LABELS.iter().find(|(n, _)| *n == name) {
        Some((_, label)) => format!("{label} ({name})"),
        None => name
            .chars()
            .map(|c| if unprinted(c) { '?' } else { c })
            .collect(),
    }
}

/// Why the named parts ended the start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Why {
    /// They are not on disk, or did not load.
    Absent,
    /// They are files that are not LUCID's.
    Foreign,
    /// One of them did not finish, and nobody can say which.
    OneOf,
    /// The session did not report in time.
    Silent,
}

/// The refusal for `names`: extension names, or file names with or without `.ts`.
pub fn protection_refusal(names: &[&str], why: Why) -> String {
    if names.is_empty() {
        return format!(
            "LUCID did not start this session: a part that protects it did not load. {REPAIR}"
        );
    }
    let list = names
        .iter()
        .map(|n| part_label(n.strip_suffix(".ts").unwrap_or(n)))
        .collect::<Vec<_>>()
        .join(", ");
    match why {
        Why::Foreign => format!(
            "LUCID did not start this session: omp was given program code that is not LUCID's: {list}. Start it without that option. {REPAIR}"
        ),
        Why::Silent => format!(
            "LUCID did not start this session: it did not report in time: {list}. Try again: on a busy computer a start can take too long. If that does not help: {REPAIR}"
        ),
        Why::OneOf if names.len() > 1 => format!(
            "LUCID did not start this session: one of the parts that protect it did not finish loading: {list}. {REPAIR}"
        ),
        Why::Absent | Why::OneOf => {
            let parts = if names.len() == 1 {
                "a part that protects"
            } else {
                "parts that protect"
            };
            format!("LUCID did not start this session: {parts} it did not load: {list}. {REPAIR}")
        }
    }
}

/// The refusal inside an error omp reported, without omp's own words around it (`refusalIn`). None when the error is
/// about something else.
pub fn refusal_in(error: &str) -> Option<String> {
    let said = error.find("LUCID did not start ").and_then(|at| {
        let end = error[at..].find(REPAIR)? + REPAIR.len();
        Some(error[at..at + end].to_owned())
    });
    said.or_else(|| {
        gone_module(error).map(|name| protection_refusal(&[name], Why::Absent))
    })
    .or_else(|| {
        error.contains("Trusted extension failed to load").then(|| {
            let shown = &error[..error.floor_char_boundary(300)];
            format!("LUCID did not start this session: one of its extensions did not load. {REPAIR} ({shown})")
        })
    })
}

/// The extension file that went away after the start: omp names its path.
fn gone_module(error: &str) -> Option<&str> {
    let (_, rest) = error.split_once("Trusted extension must be ")?;
    let path = [
        "an existing module file: ",
        "a module file, not a directory: ",
    ]
    .iter()
    .find_map(|words| rest.strip_prefix(words))?;
    let (path, _) = path.lines().next()?.split_once(".ts")?;
    let name = path.rsplit(['/', '\\', '"', ' ']).next()?;
    (!name.is_empty()).then_some(name)
}

/// The extension that a line of omp's stderr says did not load, and why (`extensionLeftOut`).
pub fn extension_left_out(line: &str) -> Option<(String, String)> {
    let said = line.strip_prefix("[LUCID_EXTENSION_LEFT_OUT] ")?;
    let said: serde_json::Value = serde_json::from_str(said).ok()?;
    let text = |key: &str| said[key].as_str().map(str::to_owned);
    Some((text("name")?, text("reason")?))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_refusal_is_read_out_of_an_error() {
        let whole = protection_refusal(&["security_extension"], Why::Absent);
        let error = format!("omp: Internal error: {whole} (code 1)");
        assert_eq!(refusal_in(&error).as_deref(), Some(&*whole));
        let gone =
            "Trusted extension must be an existing module file: /a b/x/security_extension.ts";
        assert_eq!(refusal_in(gone).as_deref(), Some(&*whole));
        let other = refusal_in("Trusted extension failed to load: x");
        assert!(other.is_some_and(|w| w.ends_with("(Trusted extension failed to load: x)")));
        assert_eq!(refusal_in("no route to host"), None);
    }

    #[test]
    fn a_line_names_an_extension_that_did_not_load() {
        let line = r#"[LUCID_EXTENSION_LEFT_OUT] {"name":"viz","reason":"no file"}"#;
        assert_eq!(
            extension_left_out(line),
            Some(("viz".into(), "no file".into()))
        );
        assert_eq!(extension_left_out("[LUCID_EXTENSION_LEFT_OUT] nope"), None);
        assert_eq!(extension_left_out("viz"), None);
    }

    use super::*;

    #[test]
    fn a_known_part_reads_as_its_purpose_with_the_name_in_brackets() {
        assert_eq!(
            part_label("security_extension"),
            "the security gate (security_extension)"
        );
        assert_eq!(
            part_label("session_config.yml"),
            "LUCID's omp settings (session_config.yml)"
        );
    }

    #[test]
    fn an_unknown_name_keeps_its_text_without_what_a_terminal_would_not_print() {
        assert_eq!(
            part_label("a\u{1b}[2Jb\u{202e}c\u{2028}d\u{e0041}"),
            "a?[2Jb?c?d?"
        );
        assert_eq!(part_label("caf\u{e9} \u{2014} x"), "caf\u{e9} \u{2014} x");
    }

    // `omp_start.test.ts`: "a missing protecting file is a refusal that names it and says how to repair".
    #[test]
    fn a_file_name_loses_its_ending() {
        let text = protection_refusal(&["a.ts"], Why::Absent);
        assert!(text.contains(": a. Reinstall"), "{text}");
    }

    #[test]
    fn the_sentences() {
        assert_eq!(
            protection_refusal(&[], Why::Absent),
            "LUCID did not start this session: a part that protects it did not load. Reinstall LUCID to repair it: your settings and sessions stay."
        );
        assert_eq!(
            protection_refusal(&["security_extension.ts"], Why::Absent),
            "LUCID did not start this session: a part that protects it did not load: the security gate (security_extension). Reinstall LUCID to repair it: your settings and sessions stay."
        );
        assert_eq!(
            protection_refusal(&["mcp_result_gate", "session_config.yml"], Why::Absent),
            "LUCID did not start this session: parts that protect it did not load: the check of what MCP servers send (mcp_result_gate), LUCID's omp settings (session_config.yml). Reinstall LUCID to repair it: your settings and sessions stay."
        );
        assert_eq!(
            protection_refusal(&["mine"], Why::Foreign),
            "LUCID did not start this session: omp was given program code that is not LUCID's: mine. Start it without that option. Reinstall LUCID to repair it: your settings and sessions stay."
        );
        assert_eq!(
            protection_refusal(&["session_guard_extension"], Why::Silent),
            "LUCID did not start this session: it did not report in time: the start check (session_guard_extension). Try again: on a busy computer a start can take too long. If that does not help: Reinstall LUCID to repair it: your settings and sessions stay."
        );
        assert_eq!(
            protection_refusal(&["checkin_extension", "commit_gate_extension"], Why::OneOf),
            "LUCID did not start this session: one of the parts that protect it did not finish loading: the check-in with other agents (checkin_extension), the commit check (commit_gate_extension). Reinstall LUCID to repair it: your settings and sessions stay."
        );
        // One name: nobody has to guess which.
        assert_eq!(
            protection_refusal(&["checkin_extension"], Why::OneOf),
            protection_refusal(&["checkin_extension"], Why::Absent)
        );
    }
}
