//! The trusted awareness preamble telling the agent how many remote guests are watching.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShareCounts {
    pub view: i64,
    pub edit: i64,
}

/// Reduce a roster to access counts (anything that is not an edit guest counts as view-only).
pub fn access_counts(access: &[Option<&str>]) -> ShareCounts {
    let edit = access.iter().filter(|a| **a == Some("edit")).count() as i64;
    ShareCounts {
        view: access.len() as i64 - edit,
        edit,
    }
}

/// `None` when nobody is watching. Counts are clamped to 0..=999.
pub fn build_share_awareness(counts: Option<ShareCounts>) -> Option<String> {
    let counts = counts?;
    let view = counts.view.clamp(0, 999);
    let edit = counts.edit.clamp(0, 999);
    let n = view + edit;
    if n <= 0 {
        return None;
    }
    let mix = [
        if edit > 0 {
            format!("{edit} can drive the session")
        } else {
            String::new()
        },
        if view > 0 {
            format!("{view} view-only")
        } else {
            String::new()
        },
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(", ");
    let who = if n == 1 {
        "A remote guest is".to_string()
    } else {
        format!("{n} remote guests are")
    };
    Some(format!(
        "<session-share guests=\"{n}\">{who} watching this session live on their device ({mix}). They see replies and tool activity as they stream. When you build or change something visual, suggest broadcasting the Preview to them: the user taps \"To phone\" in the Preview toolbar, and phone guests can mark the snapshot up and send it back as an image prompt. Guest names are withheld (untrusted).</session-share>"
    ))
}
