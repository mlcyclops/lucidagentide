// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The pure rules behind the shared lane view (port of `desktop/renderer/lane_view_model.ts`): whether a lane
//! composer sends or stages, whether a pasted image may ride the next prompt, how a staged prompt moves in its
//! queue, and what a staged chip shows before the next poll. The image checks port `image_data_url.ts`.

use super::{clip_utf16, js_trim, utf16_len};

/// Most images per prompt (`composer_attachments.ts`).
pub(crate) const MAX_ATTACHMENTS: usize = 6;
/// Most decoded bytes per image (12 MB).
pub(crate) const MAX_ATTACHMENT_BYTES: usize = 12 * 1024 * 1024;
/// Staged chip preview length, in UTF-16 units (the engine's clip).
const CHIP_CHARS: usize = 140;

/// A busy lane's Send becomes Stage: a turn this surface streams, or the lane working or waiting on an approval.
pub(crate) fn lane_stages(s: LaneActivity<'_>) -> bool {
    s.streaming || s.status == "working" || s.status == "needs-approval"
}

/// What [`lane_stages`] reads.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LaneActivity<'a> {
    /// This surface streams a turn of the lane.
    pub(crate) streaming: bool,
    /// The lane's status word.
    pub(crate) status: &'a str,
}

/// What [`viz_lane_busy`] reads about an Agent Worlds node.
#[derive(Debug, Clone, Copy)]
pub(crate) struct VizNode<'a> {
    /// A prompt from the panel is in flight.
    pub(crate) sending: bool,
    /// The node's Worlds status (`active`, `waiting`, `idle`...).
    pub(crate) status: &'a str,
    /// The lane's own status word, `None` for a demo node.
    pub(crate) lane_status: Option<&'a str>,
}

/// Whether an Agent Worlds lane node is running a turn. The lane's own status word decides; a node with no word
/// (the demo) reads `waiting` as an ask. `sending`: a prompt from the panel is in flight.
pub(crate) fn viz_lane_busy(n: VizNode<'_>) -> bool {
    let word = n.lane_status.unwrap_or(if n.status == "waiting" {
        "needs-approval"
    } else {
        ""
    });
    lane_stages(LaneActivity {
        streaming: n.sending || n.status == "active",
        status: word,
    })
}

/// An image block on a lane prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LaneImage {
    /// `image/png`, `image/jpeg`, `image/webp` or `image/gif`.
    pub(crate) mime_type: String,
    /// Bare base64, no `data:` prefix.
    pub(crate) data: String,
}

/// Parses and validates `^data:image/(png|jpe?g|webp|gif);base64,[A-Za-z0-9+/=]+$` (case-insensitive), after
/// trimming. `image/jpg` reads as `image/jpeg`.
pub(crate) fn parse_image_data_url(url: &str) -> Option<LaneImage> {
    let s = js_trim(url);
    let head = s
        .get(..11)
        .filter(|h| h.eq_ignore_ascii_case("data:image/"))?;
    let rest = &s[head.len()..];
    let semi = rest.find(';')?;
    let sub = rest[..semi].to_ascii_lowercase();
    let mime = match sub.as_str() {
        "png" | "jpeg" | "webp" | "gif" => format!("image/{sub}"),
        "jpg" => "image/jpeg".to_owned(),
        _ => return None,
    };
    let tail = &rest[semi..];
    let b64 = tail
        .get(8..)
        .filter(|_| tail[..8].eq_ignore_ascii_case(";base64,"))?;
    let ok = !b64.is_empty()
        && b64
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='));
    ok.then(|| LaneImage {
        mime_type: mime,
        data: b64.to_owned(),
    })
}

/// Approximate decoded size of a base64 payload.
pub(crate) fn base64_bytes(b64: &str) -> usize {
    let pad = if b64.ends_with("==") {
        2
    } else {
        usize::from(b64.ends_with('='))
    };
    (b64.len() * 3 / 4).saturating_sub(pad)
}

/// Whether one more image (a data URL) may join `existing` on a lane prompt. Fail-closed, the main composer's
/// limits. `Err` carries the reason the user sees.
pub(crate) fn accept_lane_image(
    existing: &[LaneImage],
    data_url: &str,
) -> Result<LaneImage, String> {
    let Some(img) = parse_image_data_url(data_url) else {
        return Err("only PNG, JPEG, WebP or GIF images can be attached".into());
    };
    if existing.len() >= MAX_ATTACHMENTS {
        return Err(format!("up to {MAX_ATTACHMENTS} images per prompt"));
    }
    if base64_bytes(&img.data) > MAX_ATTACHMENT_BYTES {
        return Err(format!(
            "each image must be under {} MB",
            MAX_ATTACHMENT_BYTES / 1024 / 1024
        ));
    }
    Ok(img)
}

/// Which way a staged prompt moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QueueDir {
    /// One place earlier.
    Earlier,
    /// One place later.
    Later,
}

/// A staged prompt moved one place, as the engine's `queueMove` does it; `None` when it cannot move.
pub(crate) fn move_queued<T: Clone>(list: &[T], i: usize, dir: QueueDir) -> Option<Vec<T>> {
    let to = match dir {
        QueueDir::Earlier => i.checked_sub(1)?,
        QueueDir::Later => i + 1,
    };
    if i >= list.len() || to >= list.len() {
        return None;
    }
    let mut next = list.to_vec();
    next.swap(i, to);
    Some(next)
}

/// The chip a staged prompt shows until the next poll.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StagedChip {
    /// Text, clipped to 140 units plus an ellipsis.
    pub(crate) text: String,
    /// Image count.
    pub(crate) images: usize,
    /// File count, only when there are files.
    pub(crate) files: Option<usize>,
}

/// The chip for a just-staged prompt.
pub(crate) fn staged_chip(text: &str, images: usize, files: usize) -> StagedChip {
    let text = if utf16_len(text) > CHIP_CHARS {
        format!("{}\u{2026}", clip_utf16(text, CHIP_CHARS))
    } else {
        text.to_owned()
    };
    StagedChip {
        text,
        images,
        files: (files > 0).then_some(files),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &str = "data:image/png;base64,iVBORw0KGgo=";

    fn stages((streaming, status): (bool, &str)) -> bool {
        lane_stages(LaneActivity { streaming, status })
    }
    fn viz((sending, status, lane_status): (bool, &str, Option<&str>)) -> bool {
        viz_lane_busy(VizNode {
            sending,
            status,
            lane_status,
        })
    }

    #[test]
    fn send_or_stage() {
        assert!(stages((true, "awaiting-input")));
        assert!(stages((false, "working")));
        assert!(stages((false, "needs-approval")));
        for s in ["awaiting-input", "done", "starting", "error", "stopped", ""] {
            assert!(!stages((false, s)));
        }
    }

    #[test]
    fn viz_busy() {
        assert!(!viz((false, "waiting", Some("awaiting-input"))));
        assert!(!viz((false, "idle", Some("done"))));
        assert!(viz((false, "waiting", Some("needs-approval"))));
        assert!(viz((false, "active", Some("working"))));
        assert!(viz((false, "active", Some("awaiting-input"))));
        assert!(viz((true, "waiting", Some("awaiting-input"))));
        assert!(viz((false, "waiting", None)));
        assert!(!viz((false, "idle", None)));
    }

    fn img(m: &str, d: &str) -> LaneImage {
        LaneImage {
            mime_type: m.into(),
            data: d.into(),
        }
    }

    #[test]
    fn accept_images() {
        assert_eq!(
            accept_lane_image(&[], PNG),
            Ok(img("image/png", "iVBORw0KGgo="))
        );
        assert_eq!(
            accept_lane_image(&[], "data:image/jpg;base64,AAAA"),
            Ok(img("image/jpeg", "AAAA"))
        );
        for url in [
            "",
            "data:text/html;base64,PGI+",
            "data:image/svg+xml;base64,PHN2Zz4=",
            "data:image/bmp;base64,Qk0=",
            "data:image/png;base64,<b>",
            "https://example.com/a.png",
        ] {
            assert!(accept_lane_image(&[], url).is_err(), "{url}");
        }
        let full = vec![img("image/png", "AAAA"); MAX_ATTACHMENTS];
        assert!(accept_lane_image(&full[1..], PNG).is_ok());
        let r = accept_lane_image(&full, PNG).expect_err("over the count");
        assert!(r.contains(&MAX_ATTACHMENTS.to_string()));
        let at = "A".repeat(MAX_ATTACHMENT_BYTES / 3 * 4);
        assert!(accept_lane_image(&[], &format!("data:image/png;base64,{at}")).is_ok());
        assert!(accept_lane_image(&[], &format!("data:image/png;base64,{at}AAAA")).is_err());
    }

    #[test]
    fn moves() {
        let q = ["a", "b", "c"];
        assert_eq!(
            move_queued(&q, 1, QueueDir::Earlier),
            Some(vec!["b", "a", "c"])
        );
        assert_eq!(
            move_queued(&q, 1, QueueDir::Later),
            Some(vec!["a", "c", "b"])
        );
        assert_eq!(move_queued(&q, 0, QueueDir::Earlier), None);
        assert_eq!(move_queued(&q, 2, QueueDir::Later), None);
        assert_eq!(move_queued(&q, 3, QueueDir::Earlier), None);
        // The TS NaN-index case has no usize equivalent.
    }

    #[test]
    fn chip() {
        assert_eq!(
            staged_chip("short", 1, 0),
            StagedChip {
                text: "short".into(),
                images: 1,
                files: None
            }
        );
        let long = staged_chip(&"x".repeat(200), 0, 2);
        assert_eq!(long.text, format!("{}\u{2026}", "x".repeat(140)));
        assert_eq!(long.files, Some(2));
    }

    #[test]
    fn golden() {
        let mut n = 0;
        for c in crate::areas::fleet::model::golden::cases() {
            let got = match c.f.as_str() {
                "acceptLaneImage" => match accept_lane_image(&[], &c.args[0]) {
                    Ok(i) => format!("ok {} {}", i.mime_type, i.data),
                    Err(e) => format!("err {e}"),
                },
                "stagedChip" => {
                    let ch = staged_chip(&c.args[0], 1, c.args[1].parse().expect("files count"));
                    format!(
                        "{}|{}",
                        ch.text,
                        ch.files.map_or(String::new(), |f| f.to_string())
                    )
                }
                _ => continue,
            };
            assert_eq!(got, c.expected, "{} {:?}", c.f, c.args);
            n += 1;
        }
        assert!(n >= 5, "lane view golden cases missing");
    }
}
