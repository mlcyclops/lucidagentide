//! Should the phone transcribe, or the desktop? Pure and fail-closed: anything that cannot prove
//! on-device recognition resolves to `Host`.

/// What `SpeechRecognition.available({ processLocally: true })` answered on the phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring the TypeScript union"
)]
pub enum LocalStatus {
    /// On-device recognition is ready to use.
    Available,
    /// The on-device language pack can be installed.
    Downloadable,
    /// The on-device language pack is being installed.
    Downloading,
    /// On-device recognition is not offered.
    Unavailable,
    /// The question could not be asked.
    Unknown,
}

/// What the phone's browser can actually do, probed at runtime by the PWA.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SttCapability {
    /// A `SpeechRecognition` (or `webkitSpeechRecognition`) constructor exists.
    pub supported: bool,
    /// The static availability API exists, so on-device recognition is checkable rather than hoped for.
    pub local_provable: bool,
    /// The availability API's answer, or [`LocalStatus::Unknown`] when it cannot be asked.
    pub local_status: LocalStatus,
    /// Why unsupported: `installed-pwa-ios`, `ios-webkit`, `no-api`, `probe-failed`, or free text.
    pub reason: Option<String>,
}

/// The host's stance, learned from a `welcome`/`state` frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostPosture {
    /// The session is designated CUI.
    pub cui: bool,
    /// Model lockdown is on.
    pub lockdown: bool,
}

/// Where dictation is transcribed, with the one user-facing sentence the phone shows.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring the TypeScript union"
)]
pub enum SttDecision {
    /// The phone transcribes on the device; audio never leaves it.
    DeviceLocal {
        /// Reassurance shown to the user.
        note: String,
    },
    /// On-device recognition needs its language pack installed (or finishing) first.
    InstallFirst {
        /// What the user must do or wait for.
        note: String,
    },
    /// The browser vendor's cloud transcribes; allowed only outside strict posture.
    DeviceCloud {
        /// Warning that the voice leaves the phone.
        warn: String,
    },
    /// The desktop transcribes a hold-to-talk recording offline (the fail-closed default).
    Host {
        /// Why the phone will not transcribe, and what to do instead.
        reason: String,
    },
}

impl SttDecision {
    /// The TS `mode` tag: `device-local`, `install-first`, `device-cloud` or `host`.
    pub fn mode(&self) -> &'static str {
        match self {
            Self::DeviceLocal { .. } => "device-local",
            Self::InstallFirst { .. } => "install-first",
            Self::DeviceCloud { .. } => "device-cloud",
            Self::Host { .. } => "host",
        }
    }
}

/// Both halves of the CUI guarantee: a CUI-designated session and model lockdown.
pub fn is_strict(posture: HostPosture) -> bool {
    posture.cui && posture.lockdown
}

const USE_HOLD_TO_TALK: &str =
    "hold the mic button instead and your desktop will transcribe the recording offline";

fn unsupported_copy(reason: &str) -> Option<String> {
    Some(match reason {
        "installed-pwa-ios" => format!(
            "Safari turns off speech recognition once LUCID is installed to your home screen, so {USE_HOLD_TO_TALK}."
        ),
        "ios-webkit" => format!(
            "Browsers on iPhone and iPad do not give web apps on-device speech recognition, so {USE_HOLD_TO_TALK}."
        ),
        "no-api" => format!("This browser has no speech recognition, so {USE_HOLD_TO_TALK}."),
        "probe-failed" => format!(
            "This browser could not confirm that it would keep your voice on the phone, so {USE_HOLD_TO_TALK}."
        ),
        _ => return None,
    })
}

/// Decide who transcribes. Fail-closed: anything that cannot prove on-device recognition resolves
/// to [`SttDecision::Host`] unless posture is open, where the vendor cloud is allowed with a warning.
pub fn decide_stt_mode(cap: &SttCapability, posture: HostPosture) -> SttDecision {
    if !cap.supported {
        if let Some(known) = cap.reason.as_deref().and_then(unsupported_copy) {
            return SttDecision::Host { reason: known };
        }
        let detail = cap.reason.as_deref().map(crate::support::js_trim);
        let reason = match detail {
            Some(d) if d.contains(' ') => format!(
                "This browser cannot turn your voice into text on the phone ({d}), so {USE_HOLD_TO_TALK}."
            ),
            _ => format!(
                "This browser cannot turn your voice into text on the phone, so {USE_HOLD_TO_TALK}."
            ),
        };
        return SttDecision::Host { reason };
    }

    if cap.local_provable {
        match cap.local_status {
            LocalStatus::Available => {
                return SttDecision::DeviceLocal { note: "Your phone turns your voice into text on the device, so the audio never leaves your phone.".into() };
            }
            LocalStatus::Downloadable => {
                return SttDecision::InstallFirst { note: "Install the on-device language pack once, then your phone can turn your voice into text without sending the audio anywhere.".into() };
            }
            LocalStatus::Downloading => {
                return SttDecision::InstallFirst { note: "The on-device language pack is still downloading, so wait for it to finish before dictating on the phone.".into() };
            }
            _ => {}
        }
    }

    if is_strict(posture) {
        return SttDecision::Host {
            reason: format!(
                "This session is marked CUI and model lockdown is on, so nothing may go to a cloud transcriber: {USE_HOLD_TO_TALK}."
            ),
        };
    }

    SttDecision::DeviceCloud {
        warn: format!(
            "Your browser vendor transcribes this audio on its own servers, so your voice leaves the phone: {USE_HOLD_TO_TALK} to keep it between your devices."
        ),
    }
}
