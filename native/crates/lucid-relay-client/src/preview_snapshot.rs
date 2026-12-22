//! Preview snapshot geometry: size capping and normalized pen points.

/// Longest edge, in pixels, a preview snapshot is scaled down to.
pub const MAX_SNAPSHOT_EDGE: f64 = 1280.0;

/// Pixel dimensions after fitting; whole numbers, or zero for an invalid input.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Size {
    /// Width in pixels.
    pub w: f64,
    /// Height in pixels.
    pub h: f64,
}

/// A point in image space, each axis clamped to `0.0..=1.0` (top-left is the origin).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NormPoint {
    /// Fraction of the image width from the left edge.
    pub x: f64,
    /// Fraction of the image height from the top edge.
    pub y: f64,
}

/// The displayed image's client rectangle, as `getBoundingClientRect` reports it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    /// Client x of the image's left edge.
    pub left: f64,
    /// Client y of the image's top edge.
    pub top: f64,
    /// Displayed width; zero or less maps every x to 0.
    pub width: f64,
    /// Displayed height; zero or less maps every y to 0.
    pub height: f64,
}

/// JS `Math.round`: half rounds toward +infinity.
fn js_round(x: f64) -> f64 {
    let f = x.floor();
    if x - f >= 0.5 { f + 1.0 } else { f }
}

/// JS `Math.max` / `Math.min`: NaN propagates.
fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

/// Scale so the longest edge is at most `max`, preserving aspect ratio, never upscaling.
pub fn fit_within(w: f64, h: f64, max: f64) -> Size {
    if w.is_nan() || h.is_nan() || max.is_nan() || w <= 0.0 || h <= 0.0 || max <= 0.0 {
        return Size { w: 0.0, h: 0.0 };
    }
    let longest = js_max(w, h);
    if longest <= max {
        return Size {
            w: js_round(w),
            h: js_round(h),
        };
    }
    let scale = max / longest;
    Size {
        w: js_max(1.0, js_round(w * scale)),
        h: js_max(1.0, js_round(h * scale)),
    }
}

/// Map a pointer position to normalized image space, clamped into the image.
pub fn to_norm_point(client_x: f64, client_y: f64, rect: Rect) -> NormPoint {
    let x = if rect.width > 0.0 {
        (client_x - rect.left) / rect.width
    } else {
        0.0
    };
    let y = if rect.height > 0.0 {
        (client_y - rect.top) / rect.height
    } else {
        0.0
    };
    NormPoint {
        x: js_min(1.0, js_max(0.0, x)),
        y: js_min(1.0, js_max(0.0, y)),
    }
}

/// Markup pen width for an image `w` px wide, floor of 3.
pub fn pen_width_for(w: f64) -> f64 {
    js_max(3.0, js_round(w / 220.0))
}
