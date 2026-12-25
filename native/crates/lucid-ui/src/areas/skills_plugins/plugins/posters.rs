// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The bundled card pictures (`desktop/renderer/assets/plugins/<id>-poster.webp`), compiled in so
//! a card has its picture with no network, as in the original. A test fails when the catalog names
//! a picture that is not listed here.

/// Makes `poster` from the ids of the catalog's `Poster::Webp` entries.
macro_rules! posters {
    ($($id:literal)*) => {
        /// The picture of plugin `id`.
        pub(super) fn poster(id: &str) -> Option<&'static [u8]> {
            match id {
                $($id => Some(include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../../desktop/renderer/assets/plugins/",
                    $id,
                    "-poster.webp"
                ))),)*
                _ => None,
            }
        }
    };
}

posters! {
    "pathfinder"
    "myhome"
    "agentictrade187"
    "homeschooltutor"
    "tactical-genai-trainer"
    "lucid-meeting-hub"
    "bundle-patron"
    "bundle-sponsor"
    "world-christmas"
    "world-valentines"
    "world-football"
    "world-st-patricks"
    "world-soccer"
    "world-baseball"
    "world-basketball"
    "world-hockey"
    "world-winter-games"
    "world-summer-games"
    "world-golf"
    "world-tennis"
    "world-horse-racing"
    "world-bowling"
    "world-figure-skating"
    "world-extreme-sports"
    "world-wave-riders"
    "world-swim-dive"
    "world-esports"
    "world-dog-show"
    "world-farm"
    "world-talent-show"
    "world-circus"
    "world-magic-show"
    "world-chef-showdown"
    "world-hospital"
    "world-university"
    "world-construction"
    "world-grand-prix"
    "world-field-exercise"
    "world-flight-deck"
    "world-flight-line"
    "world-boot-camp"
    "world-sea-rescue"
    "world-orbital-ops"
    "world-cyber-ops"
    "world-special-operations"
    "world-florida"
    "world-texas"
    "world-california"
    "world-new-york"
    "world-pennsylvania"
    "world-ohio"
    "world-georgia"
    "world-north-carolina"
    "world-new-jersey"
    "world-virginia"
    "world-illinois"
    "world-michigan"
    "world-washington"
    "world-arizona"
    "world-tennessee"
    "world-massachusetts"
    "world-indiana"
    "world-missouri"
    "world-maryland"
    "world-colorado"
    "world-wisconsin"
    "world-minnesota"
    "world-south-carolina"
    "world-alabama"
    "world-louisiana"
    "world-kentucky"
    "world-oregon"
    "world-oklahoma"
    "world-connecticut"
    "world-utah"
    "world-nevada"
    "world-iowa"
    "world-arkansas"
    "leaps"
    "rapid-survey"
    "quantum-cloak"
    "mdmp-engine"
    "joint-planning-engine"
}

#[cfg(test)]
mod tests {
    use super::super::super::catalog::{PREMIUM_PLUGINS, Poster};

    #[test]
    fn every_catalog_picture_is_bundled_and_decodes() {
        for p in PREMIUM_PLUGINS
            .iter()
            .filter(|p| p.media.poster == Poster::Webp)
        {
            let bytes = super::poster(p.id).unwrap_or_else(|| panic!("no picture for {}", p.id));
            assert!(
                image::load_from_memory(bytes).is_ok(),
                "{} does not decode",
                p.id
            );
        }
    }
}
