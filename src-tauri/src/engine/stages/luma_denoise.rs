//! Stage 3 — edge-preserving luminance grain removal.
//!
//! Off by default: colour noise is removed by stage 2 while fine texture and
//! natural grain are left untouched unless the user asks for smoothing.

use rayon::prelude::*;

use crate::engine::params::LumaParams;
use crate::engine::planes::Ycbcr;

pub fn apply(ycc: &mut Ycbcr, p: &LumaParams) {
    if !p.on || p.strength <= 0 {
        return;
    }
    let w = ycc.width;
    let h = ycc.height;
    if w < 3 || h < 3 {
        return;
    }
    let l_str = p.strength as f32 / 100.0;
    let radius = (1.0 + l_str * 3.0).round().max(1.0) as i32;
    let sigma_s = radius as f32 * 0.65;
    let inv_two_s2 = 1.0 / (2.0 * sigma_s * sigma_s);
    let sigma_r = 6.0 + l_str * 24.0;
    let inv_two_r2 = 1.0 / (2.0 * sigma_r * sigma_r);

    let mut spatial_w = vec![0f32; (radius + 1) as usize];
    for k in 0..=radius {
        spatial_w[k as usize] = (-(k as f32 * k as f32) * inv_two_s2).exp();
    }

    let mut y_temp = vec![0f32; w * h];
    y_temp
        .par_chunks_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            let base = y * w;
            for x in 0..w {
                let y0 = ycc.y[base + x];
                let mut sw = 1.0f32;
                let mut sy = y0;
                let x0 = (x as i32 - radius).max(0) as usize;
                let x1 = ((x as i32 + radius) as usize).min(w - 1);
                for nx in x0..=x1 {
                    if nx == x {
                        continue;
                    }
                    let v = ycc.y[base + nx];
                    let d = v - y0;
                    let wgt = spatial_w[(nx as i32 - x as i32).unsigned_abs() as usize]
                        * (-(d * d) * inv_two_r2).exp();
                    sw += wgt;
                    sy += v * wgt;
                }
                row[x] = sy / sw;
            }
        });

    let mut filtered = vec![0f32; w * h];
    filtered
        .par_chunks_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            let base = y * w;
            let y0i = (y as i32 - radius).max(0) as usize;
            let y1i = ((y as i32 + radius) as usize).min(h - 1);
            for x in 0..w {
                let y0 = y_temp[base + x];
                let mut sw = 1.0f32;
                let mut sy = y0;
                for ny in y0i..=y1i {
                    if ny == y {
                        continue;
                    }
                    let v = y_temp[ny * w + x];
                    let d = v - y0;
                    let wgt = spatial_w[(ny as i32 - y as i32).unsigned_abs() as usize]
                        * (-(d * d) * inv_two_r2).exp();
                    sw += wgt;
                    sy += v * wgt;
                }
                row[x] = sy / sw;
            }
        });

    ycc.y.copy_from_slice(&filtered);
}
