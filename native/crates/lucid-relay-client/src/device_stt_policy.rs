//! Should the phone transcribe, or the desktop? Pure and fail-closed: anything that cannot prove
//! on-device recognition resolves to `Host`.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalStatus {
    Available,
    Downloadable,
    Downloading,
    Unavailable,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SttCapability {
    pub supported: bool,
    pub local_provable: bool,
    pub local_status: LocalStatus,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostPosture {
    pub cui: bool,
    pub lockdown: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SttDecision {
    DeviceLocal { note: String },
    InstallFirst { note: String },
    DeviceCloud { warn: String },
    Host { reason: String },
}

impl SttDecision {
    pub fn mode(&self) -> &'static str {
        match self {
            Self::DeviceLocal { .. } => "device-local",
            Self::InstallFirst { .. } => "install-first",
            Self::DeviceCloud { .. } => "device-cloud",
            Self::Host { .. } => "host",
        }
    }
}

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
