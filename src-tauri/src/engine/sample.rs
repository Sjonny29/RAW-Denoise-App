//! Synthetic high-ISO sample generator (port of the canvas demo scene).
//!
//! Builds a low-light night scene with smooth gradients, hard architectural
//! edges, real stars, heavy chroma blotches and 950 single-pixel hot/stuck
//! defects, so every stage has something to prove.

use crate::engine::planes::PlanarImage;

const W: usize = 960;
const H: usize = 640;

struct Rng(u64);

impl Rng {
    fn next_f32(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x >> 40) as f32 / (1u64 << 24) as f32
    }
}

#[inline]
fn blend(dst: &mut [f32], idx: usize, r: f32, g: f32, b: f32, alpha: f32) {
    dst[idx * 3] = dst[idx * 3] * (1.0 - alpha) + r * alpha;
    dst[idx * 3 + 1] = dst[idx * 3 + 1] * (1.0 - alpha) + g * alpha;
    dst[idx * 3 + 2] = dst[idx * 3 + 2] * (1.0 - alpha) + b * alpha;
}

pub fn high_iso_sample() -> PlanarImage {
    let w = W;
    let h = H;
    let mut buf = vec![0f32; w * h * 3];

    // Sky gradient
    let horizon = h as f32 * 0.65;
    let top = [9.0f32, 13.0, 22.0];
    let bottom = [26.0f32, 35.0, 54.0];
    for y in 0..h {
        let t = (y as f32 / horizon).min(1.0);
        let r = top[0] + (bottom[0] - top[0]) * t;
        let g = top[1] + (bottom[1] - top[1]) * t;
        let b = top[2] + (bottom[2] - top[2]) * t;
        for x in 0..w {
            let i = y * w + x;
            buf[i * 3] = r;
            buf[i * 3 + 1] = g;
            buf[i * 3 + 2] = b;
        }
    }

    // Mountain silhouette
    let poly = [
        (0.0f32, 0.58f32 * h as f32),
        (0.25 * w as f32, 0.36 * h as f32),
        (0.52 * w as f32, 0.50 * h as f32),
        (0.78 * w as f32, 0.31 * h as f32),
        (w as f32, 0.48 * h as f32),
        (w as f32, h as f32),
        (0.0, h as f32),
    ];
    for y in 0..h {
        for x in 0..w {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            if point_in_poly(px, py, &poly) {
                let i = (y * w + x) * 3;
                buf[i] = 17.0;
                buf[i + 1] = 20.0;
                buf[i + 2] = 28.0;
            }
        }
    }

    // Wall and table
    fill_rect(&mut buf, w, h, 0.0, 0.62, 1.0, 1.0, [29.0, 30.0, 34.0]);
    fill_rect(&mut buf, w, h, 0.08, 0.68, 0.42, 0.24, [45.0, 47.0, 54.0]);

    // Warm lantern glow with radial falloff
    let cx = 0.72 * w as f32;
    let cy = 0.64 * h as f32;
    let radius = 150.0f32;
    let inner = [255.0f32, 195.0, 110.0];
    let mid = [235.0f32, 125.0, 55.0];
    for y in 0..h {
        for x in 0..w {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let d = (dx * dx + dy * dy).sqrt();
            if d >= radius {
                continue;
            }
            let t = ((d - 8.0) / (radius - 8.0)).max(0.0);
            let (rgb, a) = if t < 0.35 {
                let k = t / 0.35;
                (
                    [
                        inner[0] + (mid[0] - inner[0]) * k,
                        inner[1] + (mid[1] - inner[1]) * k,
                        inner[2] + (mid[2] - inner[2]) * k,
                    ],
                    0.95 + (0.45 - 0.95) * k,
                )
            } else {
                let k = (t - 0.35) / 0.65;
                (mid, 0.45 * (1.0 - k))
            };
            let i = y * w + x;
            blend(&mut buf, i, rgb[0], rgb[1], rgb[2], a);
        }
    }

    // Lantern core
    fill_circle(&mut buf, w, h, cx, cy, 18.0, [255.0, 223.0, 158.0]);

    // Stars that must survive hot-pixel rejection
    let stars = [
        (140.0f32, 85.0f32),
        (310.0, 62.0),
        (485.0, 110.0),
        (640.0, 52.0),
        (835.0, 95.0),
        (220.0, 145.0),
    ];
    for (sx, sy) in stars {
        fill_circle(&mut buf, w, h, sx, sy, 2.2, [248.0, 250.0, 252.0]);
    }

    // ISO-12800 style noise: low frequency blotches + pixel grain
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 3;
            let xf = x as f32;
            let yf = y as f32;
            let wave_r =
                (xf * 0.19 + yf * 0.13).sin() * 16.0 + (xf * 0.31 - yf * 0.23).cos() * 14.0;
            let wave_b =
                (xf * 0.17 - yf * 0.21).cos() * 18.0 + (xf * 0.27 + yf * 0.29).sin() * 14.0;
            let nr = (rng.next_f32() - 0.5) * 34.0 + wave_r;
            let ng = (rng.next_f32() - 0.5) * 16.0;
            let nb = (rng.next_f32() - 0.5) * 38.0 + wave_b;
            buf[i] = (buf[i] + nr).clamp(0.0, 255.0);
            buf[i + 1] = (buf[i + 1] + ng).clamp(0.0, 255.0);
            buf[i + 2] = (buf[i + 2] + nb).clamp(0.0, 255.0);
        }
    }

    // 950 hot / stuck photosites
    for k in 0..950 {
        let hx = 2 + (rng.next_f32() * (w as f32 - 4.0)) as usize;
        let hy = 2 + (rng.next_f32() * (h as f32 - 4.0)) as usize;
        let i = (hy * w + hx) * 3;
        let c = match k % 4 {
            0 => [255.0, 18.0, 25.0],
            1 => [20.0, 255.0, 30.0],
            2 => [35.0, 55.0, 255.0],
            _ => [255.0, 235.0, 255.0],
        };
        buf[i] = c[0];
        buf[i + 1] = c[1];
        buf[i + 2] = c[2];
    }

    let mut img = PlanarImage::new(w, h);
    for i in 0..w * h {
        img.r[i] = buf[i * 3].round().clamp(0.0, 255.0) as u8;
        img.g[i] = buf[i * 3 + 1].round().clamp(0.0, 255.0) as u8;
        img.b[i] = buf[i * 3 + 2].round().clamp(0.0, 255.0) as u8;
    }
    img
}

fn fill_rect(
    buf: &mut [f32],
    w: usize,
    h: usize,
    x0: f32,
    y0: f32,
    rw: f32,
    rh: f32,
    c: [f32; 3],
) {
    let x_start = (x0 * w as f32).round() as usize;
    let y_start = (y0 * h as f32).round() as usize;
    let x_end = ((x0 + rw) * w as f32).round() as usize;
    let y_end = ((y0 + rh) * h as f32).round() as usize;
    for y in y_start..y_end.min(h) {
        for x in x_start..x_end.min(w) {
            let i = (y * w + x) * 3;
            buf[i] = c[0];
            buf[i + 1] = c[1];
            buf[i + 2] = c[2];
        }
    }
}

fn fill_circle(
    buf: &mut [f32],
    w: usize,
    h: usize,
    cx: f32,
    cy: f32,
    radius: f32,
    c: [f32; 3],
) {
    let x0 = (cx - radius).floor().max(0.0) as usize;
    let x1 = ((cx + radius).ceil() as usize).min(w - 1);
    let y0 = (cy - radius).floor().max(0.0) as usize;
    let y1 = ((cy + radius).ceil() as usize).min(h - 1);
    let r2 = radius * radius;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            if dx * dx + dy * dy <= r2 {
                let i = (y * w + x) * 3;
                buf[i] = c[0];
                buf[i + 1] = c[1];
                buf[i + 2] = c[2];
            }
        }
    }
}

fn point_in_poly(px: f32, py: f32, poly: &[(f32, f32)]) -> bool {
    let mut inside = false;
    let n = poly.len();
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        if ((yi > py) != (yj > py))
            && (px < (xj - xi) * (py - yi) / (yj - yi) + xi)
        {
            inside = !inside;
        }
        j = i;
    }
    inside
}
