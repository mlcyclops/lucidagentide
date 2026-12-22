// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The iframe `sandbox` attribute LUCID uses today, mapped onto native view settings.

/// `PREVIEW_SANDBOX` (`desktop/preview_resolve.ts:33`): the app preview.
pub const PREVIEW_SANDBOX: &str = "allow-scripts allow-forms allow-modals";
/// `PLUGIN_FRAME_SANDBOX` (`desktop/renderer/app.ts:19066`): plugin tabs.
pub const PLUGIN_FRAME_SANDBOX: &str =
    "allow-scripts allow-same-origin allow-forms allow-popups allow-downloads";
/// The Trainer stage (`desktop/renderer/app.ts:840`).
pub const TRAINER_SANDBOX: &str = "allow-scripts allow-same-origin";
/// Viz artifact frames (`desktop/renderer/viz_artifact_popup.ts:13`): scripts, never same-origin.
pub const VIZ_ARTIFACT_SANDBOX: &str = "allow-scripts";

/// One `allow-*` token of the sandbox attribute that LUCID uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Grant {
    /// `allow-scripts`
    Scripts,
    /// `allow-same-origin`
    SameOrigin,
    /// `allow-forms`
    Forms,
    /// `allow-modals`
    Modals,
    /// `allow-popups`
    Popups,
    /// `allow-downloads`
    Downloads,
}

/// What a native view must enforce for one sandbox attribute. Everything defaults to denied,
/// as an empty `sandbox=""` does. Unknown tokens grant nothing (browsers ignore them too).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sandbox(u8);

impl Sandbox {
    /// Parse a space-separated `sandbox` attribute value (ASCII case-insensitive).
    pub fn parse(attr: &str) -> Self {
        let mut s = Self::default();
        for token in attr.split_ascii_whitespace() {
            let grant = match token.to_ascii_lowercase().as_str() {
                "allow-scripts" => Grant::Scripts,
                "allow-same-origin" => Grant::SameOrigin,
                "allow-forms" => Grant::Forms,
                "allow-modals" => Grant::Modals,
                "allow-popups" => Grant::Popups,
                "allow-downloads" => Grant::Downloads,
                _ => continue,
            };
            s.0 |= Self::bit(grant);
        }
        s
    }

    /// Whether `grant` is present.
    pub fn allows(self, grant: Grant) -> bool {
        self.0 & Self::bit(grant) != 0
    }

    /// Run JavaScript at all (`WebKitGTK` `enable-javascript`; `WebView2` `IsScriptEnabled`).
    pub fn javascript(self) -> bool {
        self.allows(Grant::Scripts)
    }

    /// Without `allow-same-origin` the frame has an opaque origin. The closest native setting
    /// is an ephemeral (incognito) data store per view: nothing persists or is shared with
    /// another view (measured in the spike).
    ///
    /// Weaker than the original, kept and flagged: the page still runs with its real origin,
    /// so it has (ephemeral) storage, its `fetch` to that origin is same-origin, and
    /// `event.origin` checks see the real origin, not `"null"`. Serving such views from a
    /// unique per-view origin would close the gap.
    pub fn ephemeral_storage(self) -> bool {
        !self.allows(Grant::SameOrigin)
    }

    /// Without `allow-modals`, `alert`/`confirm`/`prompt`/`print` are no-ops. Enforce it
    /// natively (`WebKitGTK` `script-dialog` handled and dropped); [`Self::init_script`] is the
    /// second line.
    pub fn block_dialogs(self) -> bool {
        !self.allows(Grant::Modals)
    }

    /// Without `allow-forms`, form submission is cancelled. No engine switch exists, so only
    /// [`Self::init_script`] enforces it, and the navigation gate blocks the result anyway.
    pub fn block_forms(self) -> bool {
        !self.allows(Grant::Forms)
    }

    /// Without `allow-downloads`, the host refuses every download.
    pub fn block_downloads(self) -> bool {
        !self.allows(Grant::Downloads)
    }

    /// The init script a host injects to enforce the parts that have no native switch.
    ///
    /// It must be injected into every frame (`wry` `with_initialization_script_for_main_only(js,
    /// false)`), or a child iframe the page creates escapes it. It is JavaScript inside the
    /// untrusted page, so it is a second line behind the navigation gate, never the boundary.
    pub fn init_script(self) -> String {
        let mut js = String::new();
        if self.block_dialogs() {
            js.push_str(
                "for(const k of ['alert','confirm','prompt','print'])window[k]=()=>undefined;",
            );
        }
        if self.block_forms() {
            // `form.submit()` fires no submit event, so stub both submit methods as well.
            js.push_str(
                "addEventListener('submit',e=>e.preventDefault(),true);\
                 HTMLFormElement.prototype.submit=function(){};\
                 HTMLFormElement.prototype.requestSubmit=function(){};",
            );
        }
        js
    }

    fn bit(grant: Grant) -> u8 {
        1 << match grant {
            Grant::Scripts => 0,
            Grant::SameOrigin => 1,
            Grant::Forms => 2,
            Grant::Modals => 3,
            Grant::Popups => 4,
            Grant::Downloads => 5,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_is_scripts_forms_modals_only() {
        let s = Sandbox::parse(PREVIEW_SANDBOX);
        assert!(s.javascript() && s.ephemeral_storage() && !s.block_forms() && !s.block_dialogs());
        assert!(s.block_downloads() && !s.allows(Grant::Popups));
        assert_eq!(s.init_script(), "");
    }

    #[test]
    fn viz_artifacts_get_no_dialogs_or_forms() {
        let s = Sandbox::parse(VIZ_ARTIFACT_SANDBOX);
        assert!(s.ephemeral_storage() && s.block_dialogs() && s.block_forms());
        let js = s.init_script();
        assert!(
            js.contains("preventDefault")
                && js.contains("prototype.submit=")
                && js.contains("'alert'")
        );
    }

    #[test]
    fn plugin_and_trainer_share_storage() {
        assert!(!Sandbox::parse(PLUGIN_FRAME_SANDBOX).ephemeral_storage());
        assert!(!Sandbox::parse(PLUGIN_FRAME_SANDBOX).block_downloads());
        assert!(!Sandbox::parse(TRAINER_SANDBOX).ephemeral_storage());
    }

    #[test]
    fn empty_and_unknown_tokens_deny_everything() {
        assert_eq!(Sandbox::parse(""), Sandbox::default());
        assert_eq!(
            Sandbox::parse("allow-top-navigation bogus"),
            Sandbox::default()
        );
        assert!(Sandbox::parse("ALLOW-SCRIPTS").javascript());
    }
}
