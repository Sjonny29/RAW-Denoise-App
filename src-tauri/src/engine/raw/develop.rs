//! RAW CFA development: black/white normalisation, white balance, demosaic,
//! colour matrix and tone curve.

use rayon::prelude::*;

use super::dng::CfaSensor;
use crate::engine::color::{inv3, linear_to_srgb255, mul3, BRADFORD_D50_TO_D65, XYZ_D65_TO_SRGB};
use crate::engine::params::RawParams;
use crate::engine::planes::{quantize_develop, LinearImage, PlanarImage};

pub struct CfaWork {
    pub cfa: Vec<f32>,
    pub wb_gains: [f32; 3],
    pub eq_by_sub: [f32; 4],
    pub clip_threshold: f32,
}

/// Steps 1 and 2 of the original pipeline: sensor normalisation plus the
/// white-balance plan the hot-pixel stage needs for cross-colour comparisons.
pub fn normalize(sensor: &CfaSensor, raw: &RawParams) -> CfaWork {
    let w = sensor.width;
    let h = sensor.height;
    let total = w * h;

    // Per-colour black levels
    let mut bl_per_color = [0f32; 3];
    let blv = &sensor.black_level;
    if blv.len() == 1 || blv.is_empty() {
        let v = blv.first().copied().unwrap_or(0.0);
        bl_per_color = [v, v, v];
    } else if blv.len() == 3 {
        bl_per_color = [blv[0], blv[1], blv[2]];
    } else if blv.len() >= 4 {
        let mut g_sum = 0.0f32;
        let mut g_cnt = 0usize;
        for k in 0..4 {
            let cid = sensor.cfa_pattern[k] as usize;
            if cid == 1 {
                g_sum += blv[k];
                g_cnt += 1;
            } else if cid < 3 {
                bl_per_color[cid] = blv[k];
            }
        }
        bl_per_color[1] = if g_cnt > 0 { g_sum / g_cnt as f32 } else { blv[0] };
    }

    let bl_arr = [
        bl_per_color[(sensor.cfa_pattern[0] as usize).min(2)],
        bl_per_color[(sensor.cfa_pattern[1] as usize).min(2)],
        bl_per_color[(sensor.cfa_pattern[2] as usize).min(2)],
        bl_per_color[(sensor.cfa_pattern[3] as usize).min(2)],
    ];

    let white_level = sensor.white_level.max(1.0);
    let mut cfa = vec![0f32; total];
    cfa.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let py = y & 1;
        for x in 0..w {
            let sub = (py << 1) | (x & 1);
            let bl = bl_arr[sub];
            let norm = (sensor.cfa_data[y * w + x] as f32 - bl) / (white_level - bl).max(1.0);
            row[x] = norm.max(0.0);
        }
    });

    let total_ev = sensor.baseline_exposure + raw.exposure;
    let ev_gain = 2f32.powf(total_ev);

    let n_r = *sensor.as_shot_neutral.first().unwrap_or(&0.5);
    let n_g = *sensor.as_shot_neutral.get(1).unwrap_or(&1.0);
    let n_b = *sensor.as_shot_neutral.get(2).unwrap_or(&0.65);

    let temp_factor = 1.0 + (raw.temp as f32 / 100.0) * 0.45;
    let tint_factor = 1.0 - (raw.tint as f32 / 100.0) * 0.35;

    let raw_gains = [
        (n_g / n_r.max(0.05)) * temp_factor,
        tint_factor,
        (n_g / n_b.max(0.05)) / temp_factor,
    ];
    let min_gain = raw_gains[0].min(raw_gains[1]).min(raw_gains[2]);
    let wb_gains = [
        raw_gains[0] * ev_gain,
        raw_gains[1] * ev_gain,
        raw_gains[2] * ev_gain,
    ];
    let clip_threshold = min_gain * ev_gain * 0.96;

    let mut eq_by_sub = [1f32; 4];
    for k in 0..4 {
        let cid = (sensor.cfa_pattern[k] as usize).min(2);
        eq_by_sub[k] = if wb_gains[1].abs() > 1e-9 {
            wb_gains[cid] / wb_gains[1]
        } else {
            1.0
        };
    }

    CfaWork {
        cfa,
        wb_gains,
        eq_by_sub,
        clip_threshold,
    }
}

/// Result of the RAW develop up to (but not including) the tone curve.
pub struct Developed {
    /// Linear-light Rec.709 RGB, still un-toned and un-quantised.
    pub linear: LinearImage,
    /// White-balance gains applied to the CFA, R/G/B order.
    pub wb_gains: [f32; 3],
    /// Camera -> linear sRGB matrix actually used.
    pub matrix: [f32; 9],
}

/// Steps 4-6: white balance, demosaic, colour transform and highlight
/// reconstruction. The tone curve and quantisation moved to [`encode`] so the
/// denoise stages can work on linear, high-precision samples.
pub fn develop_linear(sensor: &CfaSensor, mut work: CfaWork) -> Developed {
    let w = sensor.width;
    let h = sensor.height;
    let total = w * h;

    // White balance
    let gains = work.wb_gains;
    work.cfa.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let py = y & 1;
        for x in 0..w {
            let sub = (py << 1) | (x & 1);
            let cid = (sensor.cfa_pattern[sub] as usize).min(2);
            row[x] *= gains[cid];
        }
    });
    let cfa = work.cfa;

    let mut r_out = vec![0f32; total];
    let mut g_out = vec![0f32; total];
    let mut b_out = vec![0f32; total];

    // Edge-aware Bayer demosaic
    r_out
        .par_chunks_mut(w)
        .zip(g_out.par_chunks_mut(w))
        .zip(b_out.par_chunks_mut(w))
        .enumerate()
        .for_each(|(y, ((r_row, g_row), b_row))| {
            let row = y * w;
            let y_up = if y > 0 { y - 1 } else { y + 1 };
            let y_dn = if y < h - 1 { y + 1 } else { y - 1 };
            let py = y & 1;

            for x in 0..w {
                let x_lt = if x > 0 { x - 1 } else { x + 1 };
                let x_rt = if x < w - 1 { x + 1 } else { x - 1 };
                let idx = row + x;
                let color_id = (sensor.cfa_pattern[(py << 1) | (x & 1)] as usize).min(2);
                let c_val = cfa[idx];

                match color_id {
                    1 => {
                        g_row[x] = c_val;
                        let left_color =
                            (sensor.cfa_pattern[(py << 1) | (x_lt & 1)] as usize).min(2);
                        let horiz = 0.5 * (cfa[row + x_lt] + cfa[row + x_rt]);
                        let vert = 0.5 * (cfa[y_up * w + x] + cfa[y_dn * w + x]);
                        if left_color == 0 {
                            r_row[x] = horiz;
                            b_row[x] = vert;
                        } else {
                            b_row[x] = horiz;
                            r_row[x] = vert;
                        }
                    }
                    0 => {
                        r_row[x] = c_val;
                        let g_h = (cfa[row + x_lt] - cfa[row + x_rt]).abs();
                        let g_v = (cfa[y_up * w + x] - cfa[y_dn * w + x]).abs();
                        g_row[x] = if g_h < g_v {
                            0.5 * (cfa[row + x_lt] + cfa[row + x_rt])
                        } else if g_v < g_h {
                            0.5 * (cfa[y_up * w + x] + cfa[y_dn * w + x])
                        } else {
                            0.25 * (cfa[row + x_lt]
                                + cfa[row + x_rt]
                                + cfa[y_up * w + x]
                                + cfa[y_dn * w + x])
                        };
                        b_row[x] = 0.25
                            * (cfa[y_up * w + x_lt]
                                + cfa[y_up * w + x_rt]
                                + cfa[y_dn * w + x_lt]
                                + cfa[y_dn * w + x_rt]);
                    }
                    _ => {
                        b_row[x] = c_val;
                        let g_h = (cfa[row + x_lt] - cfa[row + x_rt]).abs();
                        let g_v = (cfa[y_up * w + x] - cfa[y_dn * w + x]).abs();
                        g_row[x] = if g_h < g_v {
                            0.5 * (cfa[row + x_lt] + cfa[row + x_rt])
                        } else if g_v < g_h {
                            0.5 * (cfa[y_up * w + x] + cfa[y_dn * w + x])
                        } else {
                            0.25 * (cfa[row + x_lt]
                                + cfa[row + x_rt]
                                + cfa[y_up * w + x]
                                + cfa[y_dn * w + x])
                        };
                        r_row[x] = 0.25
                            * (cfa[y_up * w + x_lt]
                                + cfa[y_up * w + x_rt]
                                + cfa[y_dn * w + x_lt]
                                + cfa[y_dn * w + x_rt]);
                    }
                }
            }
        });

    let cam_to_srgb = colour_matrix(sensor);
    let (m00, m01, m02, m10, m11, m12, m20, m21, m22) = match cam_to_srgb {
        Some(m) => (m[0], m[1], m[2], m[3], m[4], m[5], m[6], m[7], m[8]),
        None => (1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0),
    };

    let clip_threshold = work.clip_threshold;

    r_out
        .par_chunks_mut(w)
        .zip(g_out.par_chunks_mut(w))
        .zip(b_out.par_chunks_mut(w))
        .for_each(|((r_row, g_row), b_row)| {
            for x in 0..w {
                let mut cr = r_row[x];
                let mut cg = g_row[x];
                let mut cb = b_row[x];

                let max_c = cr.max(cg).max(cb);
                let min_c = cr.min(cg).min(cb);

                if max_c > clip_threshold * 0.85 {
                    if cg >= clip_threshold * 0.92 && max_c > cg {
                        let blend =
                            (1.0f32).min((cg - clip_threshold * 0.92) / (clip_threshold * 0.08));
                        cg += (max_c - cg) * blend;
                        cr = cr.max(cg);
                        cb = cb.max(cg);
                    }
                    let hl = ((min_c - clip_threshold * 0.85) / (clip_threshold * 0.45))
                        .clamp(0.0, 1.0);
                    if hl > 0.0 {
                        let peak = cr.max(cg).max(cb);
                        cr += (peak - cr) * hl;
                        cg += (peak - cg) * hl;
                        cb += (peak - cb) * hl;
                    }
                }

                let mut lr = (m00 * cr + m01 * cg + m02 * cb).max(0.0);
                let mut lg = (m10 * cr + m11 * cg + m12 * cb).max(0.0);
                let mut lb = (m20 * cr + m21 * cg + m22 * cb).max(0.0);

                let max_rgb = lr.max(lg).max(lb);
                if max_rgb > 0.95 {
                    let roll = (1.0f32).min((max_rgb - 0.95) / 0.65);
                    let avg = (lr + lg + lb) / 3.0;
                    let target = max_rgb.max(avg);
                    lr += (target - lr) * roll;
                    lg += (target - lg) * roll;
                    lb += (target - lb) * roll;
                }

                r_row[x] = lr;
                g_row[x] = lg;
                b_row[x] = lb;
            }
        });

    let linear = LinearImage {
        width: w,
        height: h,
        r: r_out,
        g: g_out,
        b: b_out,
    };

    Developed {
        linear,
        wb_gains: gains,
        matrix: cam_to_srgb.unwrap_or([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]),
    }
}

/// Tone curve, sRGB transfer, orientation and 8-bit quantisation. This mirrors
/// the original engine exactly; it simply runs after the denoise stages now.
pub fn encode(linear: &LinearImage, shadow_lift: f32, orientation: u32) -> PlanarImage {
    let w = linear.width;
    let h = linear.height;
    let total = w * h;

    let lift_power = 1.0 - shadow_lift * 0.35;
    let mut r_out = vec![0f32; total];
    let mut g_out = vec![0f32; total];
    let mut b_out = vec![0f32; total];

    r_out
        .par_chunks_mut(w)
        .zip(g_out.par_chunks_mut(w))
        .zip(b_out.par_chunks_mut(w))
        .enumerate()
        .for_each(|(row, ((r_row, g_row), b_row))| {
            let base = row * w;
            for x in 0..w {
                let i = base + x;
                let mut lr = linear.r[i];
                let mut lg = linear.g[i];
                let mut lb = linear.b[i];

                let lum = 0.2126 * lr + 0.7152 * lg + 0.0722 * lb;
                if lum > 1e-6 {
                    let compressed = lum / (1.0 + lum * 0.22) * 1.18;
                    let lifted = if shadow_lift > 0.0 {
                        compressed.min(1.5).powf(lift_power)
                    } else {
                        compressed
                    };
                    let scale = lifted / lum;
                    lr *= scale;
                    lg *= scale;
                    lb *= scale;
                }

                r_row[x] = linear_to_srgb255(lr);
                g_row[x] = linear_to_srgb255(lg);
                b_row[x] = linear_to_srgb255(lb);
            }
        });

    let (r_o, g_o, b_o, out_w, out_h) = apply_orientation(r_out, g_out, b_out, w, h, orientation);

    let mut img = PlanarImage::new(out_w, out_h);
    let n = out_w * out_h;
    for i in 0..n {
        img.r[i] = quantize_develop(r_o[i]);
        img.g[i] = quantize_develop(g_o[i]);
        img.b[i] = quantize_develop(b_o[i]);
    }
    img
}

fn blend_matrix(a: &Option<Vec<f32>>, b: &Option<Vec<f32>>, alpha: f32) -> Option<[f32; 9]> {
    let to_arr = |v: &Vec<f32>| -> [f32; 9] {
        let mut out = [0f32; 9];
        for i in 0..9 {
            out[i] = v[i];
        }
        out
    };
    match (a, b) {
        (Some(x), Some(y)) if x.len() >= 9 && y.len() >= 9 => {
            let (x, y) = (to_arr(x), to_arr(y));
            let mut out = [0f32; 9];
            for i in 0..9 {
                out[i] = x[i] * (1.0 - alpha) + y[i] * alpha;
            }
            Some(out)
        }
        (_, Some(y)) if y.len() >= 9 => Some(to_arr(y)),
        (Some(x), _) if x.len() >= 9 => Some(to_arr(x)),
        _ => None,
    }
}

fn colour_matrix(sensor: &CfaSensor) -> Option<[f32; 9]> {
    let n = &sensor.as_shot_neutral;
    let rb_ratio = if n.get(2).copied().unwrap_or(0.0) > 0.0 {
        n[0] / n[2]
    } else {
        0.75
    };
    let alpha = ((rb_ratio - 0.45) / (1.05 - 0.45)).clamp(0.0, 1.0);

    let active_forward = blend_matrix(&sensor.forward_matrix1, &sensor.forward_matrix2, alpha);
    let active_colour = blend_matrix(&sensor.color_matrix1, &sensor.color_matrix2, alpha);

    let mut cam_to_srgb: Option<[f32; 9]> = None;

    if let Some(forward) = active_forward {
        let d50 = [0.96422f32, 1.0, 0.82521];
        let mut fm = forward;
        for r in 0..3 {
            let sum = fm[r * 3] + fm[r * 3 + 1] + fm[r * 3 + 2];
            if sum.abs() > 1e-5 {
                let scale = d50[r] / sum;
                fm[r * 3] *= scale;
                fm[r * 3 + 1] *= scale;
                fm[r * 3 + 2] *= scale;
            }
        }
        let cam_to_xyz = mul3(&BRADFORD_D50_TO_D65, &fm);
        cam_to_srgb = Some(mul3(&XYZ_D65_TO_SRGB, &cam_to_xyz));
    } else if let Some(colour) = active_colour {
        let ab = &sensor.analog_balance;
        let abv = [
            ab.first().copied().unwrap_or(1.0),
            ab.get(1).copied().unwrap_or(1.0),
            ab.get(2).copied().unwrap_or(1.0),
        ];
        let mut ab_cm = [0f32; 9];
        for r in 0..3 {
            for c in 0..3 {
                ab_cm[r * 3 + c] = colour[r * 3 + c] * abv[r];
            }
        }
        if let Some(inv) = inv3(&ab_cm) {
            let cam_to_xyz = mul3(&BRADFORD_D50_TO_D65, &inv);
            cam_to_srgb = Some(mul3(&XYZ_D65_TO_SRGB, &cam_to_xyz));
        }
    }

    if let Some(mut m) = cam_to_srgb {
        for r in 0..3 {
            let sum = m[r * 3] + m[r * 3 + 1] + m[r * 3 + 2];
            if sum.abs() > 1e-5 {
                let inv = 1.0 / sum;
                m[r * 3] *= inv;
                m[r * 3 + 1] *= inv;
                m[r * 3 + 2] *= inv;
            }
        }
        Some(m)
    } else {
        None
    }
}

fn apply_orientation(
    r: Vec<f32>,
    g: Vec<f32>,
    b: Vec<f32>,
    w: usize,
    h: usize,
    orientation: u32,
) -> (Vec<f32>, Vec<f32>, Vec<f32>, usize, usize) {
    if orientation <= 1 || orientation > 8 {
        return (r, g, b, w, h);
    }
    let swap = (5..=8).contains(&orientation);
    let out_w = if swap { h } else { w };
    let out_h = if swap { w } else { h };
    let total = out_w * out_h;
    let mut out_r = vec![0f32; total];
    let mut out_g = vec![0f32; total];
    let mut out_b = vec![0f32; total];

    for y in 0..h {
        for x in 0..w {
            let src = y * w + x;
            let (nx, ny) = match orientation {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (h - 1 - y, x),
                7 => (h - 1 - y, w - 1 - x),
                8 => (y, w - 1 - x),
                _ => (x, y),
            };
            let dst = ny * out_w + nx;
            out_r[dst] = r[src];
            out_g[dst] = g[src];
            out_b[dst] = b[src];
        }
    }

    (out_r, out_g, out_b, out_w, out_h)
}
