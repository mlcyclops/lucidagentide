// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a click on a guide link does (`openGuide`, `desktop/renderer/app.ts:5256-5261`,
//! PLAY-013, PLAY-014, PLAY-015 and PLAY-833).

use std::collections::BTreeMap;

use lucid_ui_kit::widgets::{ToastOpts, ToastTone};

/// The outcome of a click on a guide link.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum GuideOpen {
    /// Open this absolute path in the Preview panel.
    Preview(String),
    /// Show this toast: the engine has no path for the guide.
    Unavailable(ToastOpts),
}

/// Resolves guide `id` against `paths`, the reply of `lucid_api::Client::guides` (`None` when the
/// call failed). A missing or empty path gives the "Guide unavailable" toast.
pub fn open_guide(paths: Option<&BTreeMap<String, String>>, id: &str) -> GuideOpen {
    match paths.and_then(|m| m.get(id)) {
        Some(path) if !path.is_empty() => GuideOpen::Preview(path.clone()),
        _ => GuideOpen::Unavailable(
            ToastOpts::new(
                "Guide unavailable",
                "The bundled guide could not be resolved. Reinstall or rebuild the app.",
            )
            .tone(ToastTone::Danger)
            .timeout(6000.0),
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use lucid_ui_kit::widgets::{ToastOpts, ToastTone};

    use super::{GuideOpen, open_guide};

    fn paths() -> BTreeMap<String, String> {
        [
            ("choosing", "/app/guides/choosing_a_provider.html"),
            ("xai", "/app/guides/xai_plans.html"),
            ("groq", ""),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
    }

    fn unavailable() -> GuideOpen {
        GuideOpen::Unavailable(
            ToastOpts::new(
                "Guide unavailable",
                "The bundled guide could not be resolved. Reinstall or rebuild the app.",
            )
            .tone(ToastTone::Danger)
            .timeout(6000.0),
        )
    }

    #[test]
    fn a_resolved_guide_opens_in_the_preview() {
        for (id, file) in [("choosing", "choosing_a_provider"), ("xai", "xai_plans")] {
            assert_eq!(
                open_guide(Some(&paths()), id),
                GuideOpen::Preview(format!("/app/guides/{file}.html"))
            );
        }
    }

    #[test]
    fn a_missing_or_empty_path_is_unavailable() {
        assert_eq!(open_guide(Some(&paths()), "openai"), unavailable());
        assert_eq!(open_guide(Some(&paths()), "groq"), unavailable());
    }

    #[test]
    fn a_failed_engine_call_is_unavailable() {
        assert_eq!(open_guide(None, "xai"), unavailable());
    }
}
