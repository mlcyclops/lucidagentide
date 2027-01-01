// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of the pure half of `desktop/renderer/gpu_probe.ts` (P-VIZ.GPU1, ADR-0651): classify the
//! GPU from a renderer string, Chromium's feature status, a GL string or a PCI vendor id, and
//! shorten its name. The Rust app's host supplies the strings (wgpu adapter info stands in for
//! WebGL's unmasked renderer).

use serde_json::Value;

use super::has_word;

/// How strong the GPU is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GpuClass {
    /// A software rasterizer.
    Software,
    /// Integrated graphics.
    Integrated,
    /// A discrete card (or a Pro/Max/Ultra Apple chip).
    Discrete,
}

impl GpuClass {
    /// The wire word.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Software => "software",
            Self::Integrated => "integrated",
            Self::Discrete => "discrete",
        }
    }
}

/// One GPU device from Electron's basic info.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuDevice {
    /// PCI vendor id.
    pub vendor_id: u32,
    /// PCI device id.
    pub device_id: u32,
    /// The one in use.
    pub active: bool,
}

/// What the shell reports (Chromium feature status, devices, GL strings).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ElectronGpuInfo {
    /// Feature to status, in the order given.
    pub feature_status: Vec<(String, String)>,
    /// Devices.
    pub devices: Vec<GpuDevice>,
    /// GL renderer.
    pub gl_renderer: Option<String>,
    /// GL vendor.
    pub gl_vendor: Option<String>,
}

/// Which signal decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GpuSource {
    /// Chromium's own software verdict.
    FeatureStatus,
    /// The WebGL string (or its absence).
    Webgl,
    /// The GL string.
    Electron,
    /// The PCI vendor.
    VendorId,
    /// Nothing.
    None,
}

impl GpuSource {
    /// The wire word.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FeatureStatus => "feature-status",
            Self::Webgl => "webgl",
            Self::Electron => "electron",
            Self::VendorId => "vendor-id",
            Self::None => "none",
        }
    }
}

/// The probe result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuProbe {
    /// Class, `None` when unknown (never degrades).
    pub cls: Option<GpuClass>,
    /// Short name.
    pub name: Option<String>,
    /// Raw string the class came from.
    pub renderer: Option<String>,
    /// Deciding signal.
    pub source: GpuSource,
}

/// `SOFTWARE_GL`: a software rasterizer.
pub fn is_software_gl(s: &str) -> bool {
    super::has_any(
        &s.to_lowercase(),
        &[
            "swiftshader",
            "llvmpipe",
            "softpipe",
            "software",
            "basic render",
        ],
    )
}

/// Skips `(tm)` or `(r)` at `i`, returning the index after it.
fn skip_mark(h: &[u8], i: usize) -> Option<usize> {
    for m in [&b"(tm)"[..], b"(r)"] {
        if h[i..].starts_with(m) {
            return Some(i + m.len());
        }
    }
    None
}

fn skip_ws(h: &[u8], mut i: usize) -> usize {
    while h.get(i).is_some_and(u8::is_ascii_whitespace) {
        i += 1;
    }
    i
}

/// Word end at `i` (`\b` after a word character).
fn ends(h: &[u8], i: usize) -> bool {
    h.get(i)
        .is_none_or(|c| !(c.is_ascii_alphanumeric() || *c == b'_'))
}

/// `radeon\s*(\((tm|r)\)\s*)?(rx|pro|r9|r7|vii)\b`.
fn radeon_discrete(h: &[u8]) -> bool {
    let s = std::str::from_utf8(h).unwrap_or("");
    s.match_indices("radeon").any(|(i, _)| {
        let mut j = skip_ws(h, i + 6);
        if let Some(k) = skip_mark(h, j) {
            j = skip_ws(h, k);
        }
        ["rx", "pro", "r9", "r7", "vii"]
            .iter()
            .any(|w| h[j..].starts_with(w.as_bytes()) && ends(h, j + w.len()))
    })
}

/// `apple m\d+\s*(pro|max|ultra)\b`.
fn apple_big(h: &[u8]) -> bool {
    let s = std::str::from_utf8(h).unwrap_or("");
    s.match_indices("apple m").any(|(i, _)| {
        let mut j = i + 7;
        let d = h[j..].iter().take_while(|c| c.is_ascii_digit()).count();
        if d == 0 {
            return false;
        }
        j = skip_ws(h, j + d);
        ["pro", "max", "ultra"]
            .iter()
            .any(|w| h[j..].starts_with(w.as_bytes()) && ends(h, j + w.len()))
    })
}

/// `arc(\((tm|r)\))?\s*[ab]\d{3}\b`.
fn arc_card(h: &[u8]) -> bool {
    let s = std::str::from_utf8(h).unwrap_or("");
    s.match_indices("arc").any(|(i, _)| {
        let mut j = i + 3;
        if let Some(k) = skip_mark(h, j) {
            j = k;
        }
        j = skip_ws(h, j);
        matches!(h.get(j), Some(b'a' | b'b'))
            && h.get(j + 1..j + 4)
                .is_some_and(|d| d.iter().all(u8::is_ascii_digit))
            && ends(h, j + 4)
    })
}

/// The class a renderer string names, or `None`.
pub fn classify_renderer(renderer: Option<&str>) -> Option<GpuClass> {
    let s = renderer.unwrap_or("").trim();
    if s.is_empty() {
        return None;
    }
    let l = s.to_lowercase();
    let h = l.as_bytes();
    if is_software_gl(s) {
        return Some(GpuClass::Software);
    }
    if let Some(i) = l.find("radeon")
        && l[i..]
            .match_indices("graphics")
            .any(|(j, _)| super::bounded(h, i + j, 8))
    {
        return Some(GpuClass::Integrated);
    }
    let discrete = super::has_any(&l, &["nvidia", "geforce", "quadro", "tesla", "firepro"])
        || has_word(&l, "rtx")
        || has_word(&l, "gtx")
        || radeon_discrete(h)
        || apple_big(h)
        || arc_card(h);
    if discrete {
        return Some(GpuClass::Discrete);
    }
    let integrated = super::has_any(
        &l,
        &[
            "intel",
            "radeon",
            "apple",
            "adreno",
            "mali",
            "powervr",
            "qualcomm",
            "vivante",
            "videocore",
        ],
    ) || has_word(&l, "amd")
        || has_word(&l, "ati");
    integrated.then_some(GpuClass::Integrated)
}

/// Chromium reports no GPU compositing, or WebGL without hardware.
pub fn software_by_feature_status(status: Option<&[(String, String)]>) -> bool {
    let Some(st) = status else { return false };
    let get = |k: &str| {
        st.iter()
            .find(|(a, _)| a == k)
            .map_or("", |(_, v)| v.as_str())
    };
    let comp = get("gpu_compositing");
    let webgl = get("webgl");
    comp.contains("software")
        || comp.starts_with("disabled")
        || webgl.contains("software")
        || webgl.starts_with("unavailable")
        || webgl.starts_with("disabled")
}

/// Case-insensitive find of `needle` (ASCII) at or after `from`.
fn find_ci(hay: &str, needle: &str) -> Option<usize> {
    hay.to_ascii_lowercase().find(needle)
}

/// `\b` at `i`: a word character on exactly one side.
fn boundary_after(h: &[u8], i: usize) -> bool {
    let w = |c: &u8| c.is_ascii_alphanumeric() || *c == b'_';
    i > 0 && w(&h[i - 1]) != h.get(i).is_some_and(w)
}

/// Removes `\s*\([^)]*\)` everywhere.
fn strip_parens(d: &str) -> String {
    let b = d.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    while i < b.len() {
        let ws_end = skip_ws(b, i);
        if b.get(ws_end) == Some(&b'(')
            && let Some(close) = d[ws_end..].find(')')
        {
            i = ws_end + close + 1;
            continue;
        }
        let ch = d[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Removes `\b(nvidia|geforce|amd|intel|ati|mesa|corporation|inc\.?|unspecified version)\b`.
fn strip_vendor_words(d: &str) -> String {
    const ALTS: [&str; 10] = [
        "nvidia",
        "geforce",
        "amd",
        "intel",
        "ati",
        "mesa",
        "corporation",
        "inc.",
        "inc",
        "unspecified version",
    ];
    let l = d.to_ascii_lowercase();
    let h = l.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    while i < d.len() {
        let start_ok = i == 0 || !(h[i - 1].is_ascii_alphanumeric() || h[i - 1] == b'_');
        let hit = start_ok
            .then(|| {
                ALTS.iter()
                    .find(|a| l[i..].starts_with(*a) && boundary_after(h, i + a.len()))
            })
            .flatten();
        if let Some(a) = hit {
            i += a.len();
            continue;
        }
        let ch = d[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Cuts `\s*(Direct3D\d*|OpenGL|Vulkan|Metal)\b.*$`.
fn cut_api(d: &str) -> String {
    let l = d.to_ascii_lowercase();
    let h = l.as_bytes();
    let first = (0..l.len()).find(|&i| {
        ["direct3d", "opengl", "vulkan", "metal"].iter().any(|k| {
            // Bytes, not `l[i..]`: the name may hold a multi-byte character such as ®.
            if !h[i..].starts_with(k.as_bytes()) {
                return false;
            }
            let mut e = i + k.len();
            if *k == "direct3d" {
                e += h[e..].iter().take_while(|c| c.is_ascii_digit()).count();
            }
            ends(h, e)
        })
    });
    let Some(mut k) = first else {
        return d.to_owned();
    };
    while k > 0 && h[k - 1].is_ascii_whitespace() {
        k -= 1;
    }
    d[..k].to_owned()
}

/// A short readable name: `ANGLE (NVIDIA, NVIDIA GeForce RTX 4070 Direct3D11 ...)` becomes `RTX 4070`.
pub fn short_gpu_name(renderer: Option<&str>) -> Option<String> {
    let raw = renderer.unwrap_or("").trim();
    if raw.is_empty() {
        return None;
    }
    let l = raw.to_lowercase();
    let soft = ["swiftshader", "llvmpipe", "softpipe", "basic render driver"]
        .iter()
        .filter_map(|s| l.find(s).map(|i| (i, *s)))
        .min_by_key(|(i, _)| *i);
    if let Some((_, s)) = soft {
        return Some(match s {
            "swiftshader" => "SwiftShader".to_owned(),
            "basic render driver" => "Basic Render Driver".to_owned(),
            other => other.to_owned(),
        });
    }
    let mut d = raw.to_owned();
    if l.starts_with("angle (") && d.ends_with(')') {
        let inner = &d[7..d.len() - 1];
        let parts: Vec<&str> = split_comma_ws(inner);
        d = (if parts.len() >= 2 { parts[1] } else { parts[0] }).to_owned();
    }
    if let Some(0) = find_ci(&d, "angle metal renderer:") {
        d = d[21..].trim_start().to_owned();
    }
    d = cut_api(&d);
    if let Some(i) = d.find('/') {
        d.truncate(i);
    }
    for m in ["(tm)", "(r)"] {
        while let Some(i) = find_ci(&d, m) {
            d.replace_range(i..i + m.len(), "");
        }
    }
    d = strip_parens(&d);
    d = strip_vendor_words(&d);
    let d = d.split_whitespace().collect::<Vec<_>>().join(" ");
    if d.is_empty() {
        return None;
    }
    let n = d.encode_utf16().count();
    if n > 28 {
        let cut: String = d.chars().take(27).collect();
        return Some(format!("{}\u{2026}", cut.trim_end()));
    }
    Some(d)
}

/// `split(/,\s*/)`.
fn split_comma_ws(s: &str) -> Vec<&str> {
    s.split(',')
        .enumerate()
        .map(|(i, p)| if i == 0 { p } else { p.trim_start() })
        .collect()
}

/// PCI vendor to class; AMD is ambiguous (unknown).
fn vendor_class(id: u32) -> Option<GpuClass> {
    match id {
        0x10de => Some(GpuClass::Discrete),
        0x8086 | 0x106b | 0x5143 | 0x13b5 => Some(GpuClass::Integrated),
        0x1414 | 0x1ae0 => Some(GpuClass::Software),
        _ => None,
    }
}

/// Whether the page could create a WebGL (here: a GPU) context at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum WebglContext {
    /// A context exists (or the question was not asked).
    Present,
    /// No context could be created: software.
    Missing,
}

/// The one classification rule: feature status, missing WebGL, the renderer string, the GL
/// string, the active device's vendor; else unknown.
pub fn classify_gpu(
    renderer: Option<&str>,
    webgl: WebglContext,
    electron: Option<&ElectronGpuInfo>,
) -> GpuProbe {
    let gl = electron.and_then(|e| e.gl_renderer.as_deref());
    let name = short_gpu_name(renderer).or_else(|| short_gpu_name(gl));
    let own = |s: Option<&str>| s.map(str::to_owned);
    if software_by_feature_status(electron.map(|e| e.feature_status.as_slice())) {
        return GpuProbe {
            cls: Some(GpuClass::Software),
            name,
            renderer: own(renderer.or(gl)),
            source: GpuSource::FeatureStatus,
        };
    }
    if webgl == WebglContext::Missing {
        return GpuProbe {
            cls: Some(GpuClass::Software),
            name,
            renderer: None,
            source: GpuSource::Webgl,
        };
    }
    if let Some(c) = classify_renderer(renderer) {
        return GpuProbe {
            cls: Some(c),
            name,
            renderer: own(renderer),
            source: GpuSource::Webgl,
        };
    }
    if let Some(c) = classify_renderer(gl) {
        return GpuProbe {
            cls: Some(c),
            name,
            renderer: own(gl),
            source: GpuSource::Electron,
        };
    }
    let devices = electron.map_or(&[][..], |e| e.devices.as_slice());
    let dev = devices
        .iter()
        .find(|d| d.active)
        .or_else(|| devices.first());
    if let Some(c) = dev.and_then(|d| vendor_class(d.vendor_id)) {
        return GpuProbe {
            cls: Some(c),
            name,
            renderer: own(renderer),
            source: GpuSource::VendorId,
        };
    }
    GpuProbe {
        cls: None,
        name,
        renderer: own(renderer),
        source: GpuSource::None,
    }
}

/// Validates the shell's report (`parseElectronGpu`); `None` when it is not an object.
pub fn parse_electron_gpu(raw: &Value) -> Option<ElectronGpuInfo> {
    let o = raw.as_object()?;
    let feature_status = o
        .get("featureStatus")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_owned())))
                .collect()
        })
        .unwrap_or_default();
    let id = |d: &Value, k: &str| {
        d.get(k)
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
    };
    let devices = o
        .get("devices")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|d| {
                    Some(GpuDevice {
                        vendor_id: id(d, "vendorId")?,
                        device_id: id(d, "deviceId")?,
                        active: d.get("active") == Some(&Value::Bool(true)),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let text = |k: &str| {
        o.get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    Some(ElectronGpuInfo {
        feature_status,
        devices,
        gl_renderer: text("glRenderer"),
        gl_vendor: text("glVendor"),
    })
}

#[cfg(test)]
mod tests {
    use super::short_gpu_name;

    #[test]
    fn a_multi_byte_character_in_the_name_does_not_panic() {
        assert!(short_gpu_name(Some("Intel\u{ae} Iris Xe Graphics")).is_some());
    }
}
