//! Colour-space maths shared by develop and the denoise stages.

/// Multiply two row-major 3x3 matrices.
pub fn mul3(a: &[f32; 9], b: &[f32; 9]) -> [f32; 9] {
    let mut out = [0.0f32; 9];
    for r in 0..3 {
        for c in 0..3 {
            out[r * 3 + c] =
                a[r * 3] * b[c] + a[r * 3 + 1] * b[3 + c] + a[r * 3 + 2] * b[6 + c];
        }
    }
    out
}

/// Invert a row-major 3x3 matrix, mirroring the cofactor implementation used by
/// the original engine.
pub fn inv3(m: &[f32; 9]) -> Option<[f32; 9]> {
    let [a, b, c, d, e, f, g, h, i] = *m;
    let aa = e * i - f * h;
    let bb = -(d * i - f * g);
    let cc = d * h - e * g;
    let dd = -(b * i - c * h);
    let ee = a * i - c * g;
    let ff = -(a * h - b * g);
    let gg = b * f - c * e;
    let hh = -(a * f - c * d);
    let ii = a * e - b * d;
    let det = a * aa + b * bb + c * cc;
    if det.abs() < 1e-10 {
        return None;
    }
    let inv = 1.0 / det;
    Some([
        aa * inv,
        dd * inv,
        gg * inv,
        bb * inv,
        ee * inv,
        hh * inv,
        cc * inv,
        ff * inv,
        ii * inv,
    ])
}

/// Linear light -> 8-bit sRGB value (0..255, unrounded).
#[inline]
pub fn linear_to_srgb255(v: f32) -> f32 {
    let clamped = v.clamp(0.0, 1.0);
    let srgb = if clamped <= 0.003_130_8 {
        12.92 * clamped
    } else {
        1.055 * clamped.powf(1.0 / 2.4) - 0.055
    };
    srgb * 255.0
}

/// Rec.709 luma coefficients, shared by the linear working set and the
/// 8-bit `Ycbcr` view.
pub const REC709_LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];

/// 8-bit sRGB value -> linear light (inverse of `linear_to_srgb255`).
#[inline]
pub fn srgb255_to_linear(v: f32) -> f32 {
    let c = (v / 255.0).clamp(0.0, 1.0);
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Rec.709 luma from 8-bit-ish sRGB components. Kept for the headless parity
/// example; the denoise stages work in the `Ycbcr` representation instead.
#[allow(dead_code)]
#[inline]
pub fn luma709(r: f32, g: f32, b: f32) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

pub const XYZ_D65_TO_SRGB: [f32; 9] = [
    3.2404542, -1.5371385, -0.4985314, -0.9692660, 1.8760108, 0.0415560, 0.0556434, -0.2040259,
    1.0572252,
];

pub const BRADFORD_D50_TO_D65: [f32; 9] = [
    0.9555766, -0.0230393, 0.0631636, -0.0282895, 1.0099416, 0.0210077, 0.0122982, -0.0204830,
    1.3299098,
];
