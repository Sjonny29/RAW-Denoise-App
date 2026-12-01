//! Stage 1 — hot and stuck pixel removal.
//!
//! Two entry points, because the defect model differs per source:
//! * `clean_cfa` works on the Bayer mosaic before demosaicing (DNG files),
//!   comparing a photosite against same-colour and cross-colour neighbours.
//! * `clean_rgb` is the RGB impulse detector used for already-demosaiced
//!   photos, with an isolation mask that keeps stars and thin highlights.

use std::sync::atomic::{AtomicBool, Ordering};

use rayon::prelude::*;

use crate::engine::planes::{quantize_develop, PlanarImage};

/// Returns the number of repaired photosites.
pub fn clean_cfa(
    cfa: &mut [f32],
    width: usize,
    height: usize,
    pattern: [u32; 4],
    eq_by_sub: [f32; 4],
    sens: f32,
) -> usize {
    if sens <= 0.0 || width < 5 || height < 5 {
        return 0;
    }
    let floor = 0.055 - sens * 0.040;
    let src = cfa.to_vec();
    let eq = [
        eq_by_sub[0],
        eq_by_sub[1],
        eq_by_sub[2],
        eq_by_sub[3],
    ];
    let _ = pattern;

    cfa.par_chunks_mut(width)
        .enumerate()
        .map(|(y, row)| {
            if y < 2 || y + 2 >= height {
                return 0usize;
            }
            let py = y & 1;
            let mut repaired = 0usize;
            let mut vals = [0f32; 8];

            for x in 2..width - 2 {
                let idx = y * width + x;
                let v = src[idx];
                let v_eq = v * eq[(py << 1) | (x & 1)];
                if v_eq <= floor {
                    continue;
                }

                vals[0] = src[idx - 2 * width - 2];
                vals[1] = src[idx - 2 * width];
                vals[2] = src[idx - 2 * width + 2];
                vals[3] = src[idx - 2];
                vals[4] = src[idx + 2];
                vals[5] = src[idx + 2 * width - 2];
                vals[6] = src[idx + 2 * width];
                vals[7] = src[idx + 2 * width + 2];

                let mut max_same = vals[0];
                for vv in vals.iter().skip(1) {
                    if *vv > max_same {
                        max_same = *vv;
                    }
                }
                if v - max_same <= floor * 0.6 {
                    continue;
                }

                let mut max_cross = 0f32;
                for dy in -1i32..=1 {
                    let yy = (y as i32 + dy) as usize;
                    let row_sub = ((yy & 1) as usize) << 1;
                    for dx in -1i32..=1 {
                        if dx == 0 && dy == 0 {
                            continue;
                        }
                        let xx = (x as i32 + dx) as usize;
                        let e = src[yy * width + xx] * eq[row_sub | (xx & 1)];
                        if e > max_cross {
                            max_cross = e;
                        }
                    }
                }
                if v_eq - max_cross <= floor {
                    continue;
                }

                vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                row[x] = 0.5 * (vals[3] + vals[4]);
                repaired += 1;
            }
            repaired
        })
        .sum()
}

/// RGB impulse rejection for non-RAW photos.
pub fn clean_rgb(img: &mut PlanarImage, threshold: i32) -> usize {
    if threshold <= 0 {
        return 0;
    }
    let w = img.width;
    let h = img.height;
    if w < 3 || h < 3 {
        return 0;
    }
    let total = w * h;
    let sens = threshold as f32 / 100.0;
    let spike = 68.0 - sens * 52.0;

    let mut peak = vec![0f32; total];
    peak.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let base = y * w;
        for x in 0..w {
            let i = base + x;
            row[x] = (img.r[i] as f32).max(img.g[i] as f32).max(img.b[i] as f32);
        }
    });

    let mut hot = vec![false; total];
    hot.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        if y == 0 || y + 1 >= h {
            return;
        }
        for x in 1..w - 1 {
            let idx = y * w + x;
            let p0 = peak[idx];
            if p0 <= spike {
                continue;
            }
            let neighbours = [
                peak[idx - w - 1],
                peak[idx - w],
                peak[idx - w + 1],
                peak[idx - 1],
                peak[idx + 1],
                peak[idx + w - 1],
                peak[idx + w],
                peak[idx + w + 1],
            ];
            let max_n = neighbours.iter().cloned().fold(f32::MIN, f32::max);
            if p0 - max_n > spike {
                row[x] = true;
            }
        }
    });

    let repaired_mask: Vec<AtomicBool> = (0..total).map(|_| AtomicBool::new(false)).collect();

    for channel in 0..3 {
        let src: Vec<u8> = match channel {
            0 => img.r.clone(),
            1 => img.g.clone(),
            _ => img.b.clone(),
        };
        let mut copy = src.clone();

        copy.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            if y == 0 || y + 1 >= h {
                return;
            }
            let mut buf = [0f32; 8];
            for x in 1..w - 1 {
                let idx = y * w + x;
                if !hot[idx] {
                    continue;
                }
                let v = src[idx] as f32;
                buf[0] = src[idx - w - 1] as f32;
                buf[1] = src[idx - w] as f32;
                buf[2] = src[idx - w + 1] as f32;
                buf[3] = src[idx - 1] as f32;
                buf[4] = src[idx + 1] as f32;
                buf[5] = src[idx + w - 1] as f32;
                buf[6] = src[idx + w] as f32;
                buf[7] = src[idx + w + 1] as f32;

                let max_same = buf.iter().cloned().fold(f32::MIN, f32::max);
                if v - max_same <= spike * 0.5 {
                    continue;
                }

                buf.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                row[x] = quantize_develop(0.5 * (buf[3] + buf[4]));
                repaired_mask[idx].store(true, Ordering::Relaxed);
            }
        });

        match channel {
            0 => img.r = copy,
            1 => img.g = copy,
            _ => img.b = copy,
        }
    }

    repaired_mask
        .iter()
        .filter(|v| v.load(Ordering::Relaxed))
        .count()
}
