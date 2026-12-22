// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The guide link on a provider card (`desktop/renderer/app.ts:5090-5092`, PLAY-011 and PLAY-012).

/// The text of the guide link on the card of provider `id`, or `None` when that provider has no
/// guide. The ids are the keys of `GUIDE_FILES` in `desktop/guides_manifest.ts`.
pub fn link_label(id: &str) -> Option<&'static str> {
    // "typesafe" is the judgment backend (P-JEV.1): its guide answers what Jev is, not which
    // subscription tier to buy (desktop/renderer/app.ts:5087-5092).
    const JEV: &str = "Jev explained: uses, settings and data privacy";
    const PLAN: &str = "Which plan do I need? Open the guide";
    match id {
        "choosing" | "google" | "google-vertex" | "antigravity-cli" | "openai" | "anthropic"
        | "xai" | "github-copilot" | "azure" | "perplexity" | "openrouter" | "deepseek"
        | "moonshot" | "qwen-portal" | "zai" | "minimax" | "groq" | "elevenlabs" => Some(PLAN),
        "typesafe" => Some(JEV),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use lucid_skills::guides_manifest::GUIDE_FILES;

    use super::link_label;

    const PLAN: &str = "Which plan do I need? Open the guide";

    #[test]
    fn every_manifest_id_has_a_link() {
        for (id, _) in GUIDE_FILES.iter().filter(|(id, _)| *id != "typesafe") {
            assert_eq!(link_label(id), Some(PLAN), "{id}");
        }
    }

    #[test]
    fn typesafe_has_its_own_text() {
        assert_eq!(
            link_label("typesafe"),
            Some("Jev explained: uses, settings and data privacy")
        );
    }

    #[test]
    fn other_ids_have_no_link() {
        for id in ["", "ollama", "OpenAI", "openai ", "gemini", "constructor-x"] {
            assert_eq!(link_label(id), None, "{id:?}");
        }
    }
}
