// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! P-CMD.1 / P-CMD.2: the pure text rules of "/" commands. Port of `expandCommandBody`,
//! `expandInlineCommands` and `slashTokenBeforeCaret` (`harness/commands/spec.ts`) and the two
//! interview kickoffs (`commandBuilderPrompt`, `agentInterviewPrompt`).

use lucid_api::agents::UserCommand;

/// The "/" word that ends `before_caret` (with its slash), when it starts the text or follows a
/// space (`slashTokenBeforeCaret`).
#[must_use]
pub fn slash_token(before_caret: &str) -> Option<&str> {
    let word = before_caret.rsplit(char::is_whitespace).next()?;
    word.starts_with('/').then_some(word)
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Expands a command body with the typed args: `$ARGS`, `$1`..`$9`, `$$` for a literal "$". A
/// body with no placeholder gets the args as a last paragraph.
#[must_use]
pub fn expand_body(body: &str, args: &str) -> String {
    let args = args.trim();
    let positional: Vec<&str> = args.split_whitespace().collect();
    let mut out = String::with_capacity(body.len() + args.len());
    let mut placed = false;
    let mut rest = body;
    while let Some(i) = rest.find('$') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        let mut chars = tail.chars();
        let next = chars.next();
        rest = match next {
            Some('$') => {
                out.push('$');
                &tail[1..]
            }
            Some(d @ '1'..='9') => {
                placed = true;
                let n = d.to_digit(10).and_then(|n| usize::try_from(n - 1).ok());
                out.push_str(n.and_then(|n| positional.get(n)).copied().unwrap_or(""));
                &tail[1..]
            }
            _ => match tail.strip_prefix("ARGS") {
                Some(after) if !after.starts_with(is_word) => {
                    placed = true;
                    out.push_str(args);
                    after
                }
                _ => {
                    out.push('$');
                    tail
                }
            },
        };
    }
    out.push_str(rest);
    // `HAS_PLACEHOLDER_RE` also sees the "$1" inside a literal "$$1".
    if !placed && !has_placeholder(body) && !args.is_empty() {
        out.truncate(out.trim_end().len());
        out.push_str("\n\n");
        out.push_str(args);
    }
    out
}

fn has_placeholder(body: &str) -> bool {
    body.match_indices('$').any(|(i, _)| {
        let tail = &body[i + 1..];
        tail.starts_with(|c: char| ('1'..='9').contains(&c))
            || tail
                .strip_prefix("ARGS")
                .is_some_and(|a| !a.starts_with(is_word))
    })
}

/// Every `/name` token of `text` that could be a command: at the start or after a space, a letter
/// then up to 31 letters, digits or hyphens, then the end, a space or sentence punctuation. Yields
/// the byte range of the token with its slash.
pub fn inline_tokens(text: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    text.match_indices('/').filter_map(move |(at, _)| {
        if !text[..at]
            .chars()
            .next_back()
            .is_none_or(char::is_whitespace)
        {
            return None;
        }
        let name = &text[at + 1..];
        if !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
            return None;
        }
        let len = name
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .unwrap_or(name.len());
        let ends = name[len..]
            .chars()
            .next()
            .is_none_or(|c| c.is_whitespace() || ".,;:!?)".contains(c));
        (len <= 32 && ends).then_some((at, at + 1 + len))
    })
}

/// What [`expand_inline`] made of a prompt.
#[derive(Debug, PartialEq, Eq)]
pub struct Inline {
    /// The text to send.
    pub text: String,
    /// Skill-mode commands whose tokens were stripped, each once.
    pub skills: Vec<String>,
}

/// Expands known commands anywhere in `text`: a send command's body replaces its token, a skill
/// command's token is stripped. One pass over the original text, never recursive.
#[must_use]
pub fn expand_inline(text: &str, commands: &[UserCommand]) -> Inline {
    let mut out = String::with_capacity(text.len());
    let mut skills: Vec<String> = Vec::new();
    let mut done = 0;
    for (from, to) in inline_tokens(text) {
        let name = &text[from + 1..to];
        let Some(c) = commands.iter().find(|c| c.name.eq_ignore_ascii_case(name)) else {
            continue;
        };
        out.push_str(&text[done..from]);
        if c.mode == "skill" {
            // The space before the token goes with it.
            if out.ends_with(char::is_whitespace) {
                out.pop();
            }
            if !skills.contains(&c.name) {
                skills.push(c.name.clone());
            }
        } else {
            out.push_str(&expand_body(&c.body, ""));
        }
        done = to;
    }
    out.push_str(&text[done..]);
    Inline {
        text: out.trim().to_owned(),
        skills,
    }
}

/// Kickoff for `/command [description]`: the agent asks, then calls `slash_command_create`.
#[must_use]
pub fn command_builder_prompt(desc: &str) -> String {
    let focus = if desc.is_empty() {
        String::new()
    } else {
        format!("\n\nThe user's starting idea: {desc}")
    };
    format!(
        "The user wants to CREATE a reusable \"/\" slash command - a saved prompt they trigger by typing /<name>. \
Interview them briefly (skip anything already clear), then create it with the slash_command_create tool.{focus}\
\n\nYou need: (1) a NAME (lowercase letters/digits/hyphens, e.g. pr-review); (2) exactly WHAT it should do \
- the prompt body it runs (use $ARGS for the text typed after the name, or $1..$9 for positional args); \
(3) MODE - \"send\" (expand the body + args and send it as a turn) or \"skill\" (activate the body as a \
persistent instruction until cleared). If it's already clear, skip straight to creating it. Then call \
slash_command_create with {{ name, description, body, mode }}. NEVER put a secret value in the body - \
reference a vault credential by name instead."
    )
}

/// Kickoff for `/agent [description]` (`agentInterviewPrompt`).
#[must_use]
pub fn agent_interview_prompt(desc: &str) -> String {
    let have = format!("\nWhat I have in mind: {desc}");
    [
        "I want to build a reusable AGENT using LUCID's Agent Builder. Please run the \"what kind of agent do you want to build\" interview with me, step by step:",
        if desc.is_empty() { "" } else { &have },
        "\n1. Ask what the agent should DO: its goal and the ordered steps of its workflow.",
        "2. Ask which tools it needs and which websites / APIs it must reach.",
        "3. Ask which CREDENTIALS it needs, but declare each by NAME only (e.g. SALESFORCE_API_TOKEN). NEVER ask me for a password, API key, or token VALUE; I add values in the Secrets & connections panel, which stores them in the encrypted vault.",
        "4. If I don't know how to obtain a credential, read the vendor's official docs and walk me through generating it.",
        "Keep each step short and ask ONE thing at a time. Once we've agreed on the plan, call the `agent_builder_open` tool to open it in the Agent Builder for me to review and confirm.",
        if desc.is_empty() {
            "\nAsk your first question now: what should this agent do?"
        } else {
            "\nStart by briefly confirming my idea, then ask your first clarifying question."
        },
    ]
    .iter()
    .filter(|l| !l.is_empty())
    .copied()
    .collect::<Vec<_>>()
    .join("\n")
}

/// The args after a leading `/name`, when `text` starts with that word (any case).
#[must_use]
pub fn leading_args<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let head = text.strip_prefix('/')?;
    let word = head.get(..name.len())?;
    let rest = &head[name.len()..];
    // A name also holds hyphens: `/pr-review` is not `/pr`.
    let longer = rest.starts_with(|c| is_word(c) || c == '-');
    (word.eq_ignore_ascii_case(name) && !longer).then(|| rest.trim_start())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(name: &str, body: &str, mode: &str) -> UserCommand {
        UserCommand::new(name, "", body, mode, 0.0)
    }

    // The cases of harness/commands/spec.test.ts.
    #[test]
    fn body_placeholders() {
        assert_eq!(
            expand_body("Review $ARGS now", " the diff "),
            "Review the diff now"
        );
        assert_eq!(expand_body("$2 then $1 ($9)", "a b"), "b then a ()");
        assert_eq!(expand_body("cost $$5 $ARGSX", ""), "cost $5 $ARGSX");
        assert_eq!(expand_body("Do it.\n", "extra"), "Do it.\n\nextra");
        assert_eq!(expand_body("é $x", ""), "é $x");
    }

    #[test]
    fn inline_expansion_skips_paths_and_unknowns() {
        let c = [
            cmd("lic", "add the header", "send"),
            cmd("terse", "be terse", "skill"),
        ];
        let r = expand_inline("fix /lic, then /terse see /usr/bin and /nope", &c);
        assert_eq!(r.text, "fix add the header, then see /usr/bin and /nope");
        assert_eq!(r.skills, ["terse"]);
        assert_eq!(expand_inline("/TERSE /terse", &c).text, "");
    }

    #[test]
    fn token_before_the_caret() {
        assert_eq!(slash_token("fix this /lic"), Some("/lic"));
        assert_eq!(slash_token("/"), Some("/"));
        assert_eq!(slash_token("a/b"), None);
        assert_eq!(slash_token("/x "), None);
        assert_eq!(leading_args("/Command  do x", "command"), Some("do x"));
        assert_eq!(leading_args("/commands", "command"), None);
        assert_eq!(leading_args("/command-x do", "command"), None);
        assert_eq!(leading_args("/pr-review 42", "pr-review"), Some("42"));
    }
}
