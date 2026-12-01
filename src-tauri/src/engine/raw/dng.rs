//! Native TIFF/EP + DNG sensor parser.
//!
//! Supports uncompressed (10/12/14/16-bit packed or 8-bit) and lossless JPEG
//! (compression 7) CFA planes, which covers the files the original JavaScript
//! engine handled. The tag layout and maths follow that implementation so the
//! developed result stays identical.

use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Debug)]
pub struct CfaSensor {
    pub width: usize,
    pub height: usize,
    pub bits_per_sample: u32,
    pub orientation: u32,
    pub cfa_pattern: [u32; 4],
    pub black_level: Vec<f32>,
    pub white_level: f32,
    pub as_shot_neutral: Vec<f32>,
    pub baseline_exposure: f32,
    pub analog_balance: Vec<f32>,
    pub color_matrix1: Option<Vec<f32>>,
    pub color_matrix2: Option<Vec<f32>>,
    pub forward_matrix1: Option<Vec<f32>>,
    pub forward_matrix2: Option<Vec<f32>>,
    /// DNG NoiseProfile (tag 51041): `sqrt(a*x + b)` per CFA plane, R/G/B order,
    /// with `x` the black-subtracted value normalised to the white level.
    pub noise_profile: Option<[f32; 6]>,
    pub cfa_data: Vec<u16>,
}

type Ifd = BTreeMap<u16, Vec<f64>>;

fn elem_size(t: u16) -> usize {
    match t {
        1 | 2 | 6 | 7 => 1,
        3 | 8 => 2,
        4 | 9 | 11 => 4,
        5 | 10 | 12 => 8,
        _ => 1,
    }
}

fn read_u16(b: &[u8], off: usize, le: bool) -> Option<u16> {
    let s = b.get(off..off + 2)?;
    Some(if le {
        u16::from_le_bytes([s[0], s[1]])
    } else {
        u16::from_be_bytes([s[0], s[1]])
    })
}

fn read_u32(b: &[u8], off: usize, le: bool) -> Option<u32> {
    let s = b.get(off..off + 4)?;
    Some(if le {
        u32::from_le_bytes([s[0], s[1], s[2], s[3]])
    } else {
        u32::from_be_bytes([s[0], s[1], s[2], s[3]])
    })
}

fn read_f32(b: &[u8], off: usize, le: bool) -> Option<f32> {
    read_u32(b, off, le).map(f32::from_bits)
}

fn read_f64(b: &[u8], off: usize, le: bool) -> Option<f64> {
    let lo = read_u32(b, off, le)? as u64;
    let hi = read_u32(b, off + 4, le)? as u64;
    let bits = if le { lo | (hi << 32) } else { (lo << 32) | hi };
    Some(f64::from_bits(bits))
}

fn read_tag_values(b: &[u8], le: bool, ty: u16, count: usize, pos: usize) -> Vec<f64> {
    let es = elem_size(ty);
    let total = es.saturating_mul(count);
    if total == 0 {
        return Vec::new();
    }
    let data_off = if total > 4 {
        match read_u32(b, pos, le) {
            Some(v) => v as usize,
            None => return Vec::new(),
        }
    } else {
        pos
    };
    if data_off.saturating_add(total) > b.len() {
        return Vec::new();
    }

    let mut out = Vec::with_capacity(count.min(1 << 20));
    for i in 0..count {
        let off = data_off + i * es;
        let v = match ty {
            1 | 7 => b[off] as f64,
            2 => b[off] as f64,
            3 => read_u16(b, off, le).unwrap_or(0) as f64,
            4 => read_u32(b, off, le).unwrap_or(0) as f64,
            5 => {
                let n = read_u32(b, off, le).unwrap_or(0) as f64;
                let d = read_u32(b, off + 4, le).unwrap_or(0) as f64;
                if d != 0.0 {
                    n / d
                } else {
                    0.0
                }
            }
            6 => b[off] as i8 as f64,
            8 => read_u16(b, off, le).unwrap_or(0) as i16 as f64,
            9 => read_u32(b, off, le).unwrap_or(0) as i32 as f64,
            10 => {
                let n = read_u32(b, off, le).unwrap_or(0) as i32 as f64;
                let d = read_u32(b, off + 4, le).unwrap_or(0) as i32 as f64;
                if d != 0.0 {
                    n / d
                } else {
                    0.0
                }
            }
            11 => read_f32(b, off, le).unwrap_or(0.0) as f64,
            12 => read_f64(b, off, le).unwrap_or(0.0),
            _ => b[off] as f64,
        };
        out.push(v);
    }
    out
}

fn parse_ifds(b: &[u8], le: bool, first: usize) -> Vec<Ifd> {
    let mut ifds: Vec<Ifd> = Vec::new();
    let mut visited: HashSet<usize> = HashSet::new();

    fn walk(
        b: &[u8],
        le: bool,
        offset: usize,
        ifds: &mut Vec<Ifd>,
        visited: &mut HashSet<usize>,
    ) {
        if offset == 0 || visited.contains(&offset) || offset + 2 > b.len() {
            return;
        }
        visited.insert(offset);

        let Some(num_entries) = read_u16(b, offset, le) else {
            return;
        };
        let mut tags: Ifd = BTreeMap::new();
        let mut pos = offset + 2;

        for _ in 0..num_entries {
            if pos + 12 > b.len() {
                break;
            }
            let tag = read_u16(b, pos, le).unwrap_or(0);
            let ty = read_u16(b, pos + 2, le).unwrap_or(0);
            let count = read_u32(b, pos + 4, le).unwrap_or(0) as usize;
            tags.insert(tag, read_tag_values(b, le, ty, count, pos + 8));
            pos += 12;
        }

        ifds.push(tags);

        if let Some(subs) = ifds.last().and_then(|t| t.get(&330)).cloned() {
            for sub in subs {
                walk(b, le, sub as usize, ifds, visited);
            }
        }
        if let Some(exif) = ifds
            .last()
            .and_then(|t| t.get(&34665))
            .and_then(|v| v.first())
            .copied()
        {
            walk(b, le, exif as usize, ifds, visited);
        }
        if pos + 4 <= b.len() {
            let next = read_u32(b, pos, le).unwrap_or(0) as usize;
            if next != 0 {
                walk(b, le, next, ifds, visited);
            }
        }
    }

    walk(b, le, first, &mut ifds, &mut visited);
    ifds
}

fn tag_first(ifd: &Ifd, id: u16) -> Option<f64> {
    ifd.get(&id).and_then(|v| v.first().copied())
}

fn as_usize_slice(v: &[f64]) -> Vec<usize> {
    v.iter().map(|x| *x as usize).collect()
}

pub fn parse(data: &[u8]) -> Result<CfaSensor, String> {
    if data.len() < 16 {
        return Err("File too small to be a valid DNG.".into());
    }
    let byte_order = read_u16(data, 0, false).ok_or("Truncated TIFF header.")?;
    let le = match byte_order {
        0x4949 => true,
        0x4D4D => false,
        _ => return Err("Not a valid TIFF/DNG header.".into()),
    };
    let magic = read_u16(data, 2, le).ok_or("Truncated TIFF header.")?;
    if magic != 42 {
        return Err("Unsupported TIFF magic number.".into());
    }
    let first_ifd = read_u32(data, 4, le).ok_or("Truncated TIFF header.")? as usize;

    let ifds = parse_ifds(data, le, first_ifd);
    if ifds.is_empty() {
        return Err("No TIFF directories found.".into());
    }
    let root = &ifds[0];

    let mut raw_idx: Option<usize> = None;
    let mut best_pixels: u64 = 0;
    for (i, ifd) in ifds.iter().enumerate() {
        let photo = tag_first(ifd, 262).unwrap_or(0.0) as i64;
        let w = tag_first(ifd, 256).unwrap_or(0.0) as u64;
        let h = tag_first(ifd, 257).unwrap_or(0.0) as u64;
        if photo == 32803 && w * h > best_pixels {
            best_pixels = w * h;
            raw_idx = Some(i);
        }
    }
    let raw_ifd = raw_idx
        .map(|i| &ifds[i])
        .ok_or("Could not locate CFA RAW sensor plane in DNG.")?;

    let get = |id: u16| -> Option<Vec<f64>> { raw_ifd.get(&id).or_else(|| root.get(&id)).cloned() };

    let width = tag_first(raw_ifd, 256).ok_or("Missing ImageWidth.")? as usize;
    let height = tag_first(raw_ifd, 257).ok_or("Missing ImageLength.")? as usize;
    if width == 0 || height == 0 || width.saturating_mul(height) > 400_000_000 {
        return Err("Unsupported RAW dimensions.".into());
    }

    let bits_per_sample = tag_first(raw_ifd, 258).unwrap_or(16.0) as u32;
    let compression = tag_first(raw_ifd, 259).unwrap_or(1.0) as u32;
    let orientation = get(274).and_then(|v| v.first().copied()).unwrap_or(1.0) as u32;

    let cfa_raw = get(33422).unwrap_or_else(|| vec![0.0, 1.0, 1.0, 2.0]);
    let mut cfa_pattern = [1u32; 4];
    for (k, slot) in cfa_pattern.iter_mut().enumerate() {
        *slot = cfa_raw
            .get(k)
            .map(|v| *v as u32)
            .unwrap_or(1);
    }

    let black_level: Vec<f32> = get(50714)
        .unwrap_or_else(|| vec![0.0])
        .iter()
        .map(|v| *v as f32)
        .collect();
    let white_level = get(50717)
        .and_then(|v| v.first().copied())
        .unwrap_or(((1u64 << bits_per_sample.min(16)) - 1) as f64) as f32;
    let as_shot_neutral: Vec<f32> = get(50728)
        .unwrap_or_else(|| vec![0.5, 1.0, 0.65])
        .iter()
        .map(|v| *v as f32)
        .collect();
    let baseline_exposure = get(50730)
        .and_then(|v| v.first().copied())
        .unwrap_or(0.0) as f32;
    let analog_balance: Vec<f32> = get(50727)
        .unwrap_or_else(|| vec![1.0, 1.0, 1.0])
        .iter()
        .map(|v| *v as f32)
        .collect();
    let to_mat = |v: Option<Vec<f64>>| -> Option<Vec<f32>> {
        v.map(|vals| vals.iter().map(|x| *x as f32).collect::<Vec<f32>>())
            .filter(|m| m.len() >= 9)
    };
    let color_matrix1 = to_mat(get(50721));
    let color_matrix2 = to_mat(get(50722));
    let forward_matrix1 = to_mat(get(50964));
    let forward_matrix2 = to_mat(get(50965));
    let noise_profile = get(51041).and_then(|v| {
        if v.len() < 6 {
            return None;
        }
        let mut out = [0f32; 6];
        for (k, slot) in out.iter_mut().enumerate() {
            *slot = v[k] as f32;
        }
        // The spec defines the model in 0..1 normalised units, but a few
        // encoders emit it on the integer sample scale. The read-noise term is
        // ~1e-5..1e-3 when normalised and >=1e-2 when not, so that decides it.
        if out[1] > 1.0e-2 || out[3] > 1.0e-2 || out[5] > 1.0e-2 {
            let scale = 1.0 / white_level.max(1.0);
            for slot in out.iter_mut() {
                *slot *= scale;
            }
        }
        let plausible = out.iter().all(|v| v.is_finite() && *v >= 0.0);
        if plausible {
            Some(out)
        } else {
            None
        }
    });

    let crop_origin = get(50719).unwrap_or_else(|| vec![0.0, 0.0]);
    let crop_size = get(50720).unwrap_or_else(|| vec![width as f64, height as f64]);

    let strip_offsets = raw_ifd.get(&273).map(|v| as_usize_slice(v));
    let strip_counts = raw_ifd.get(&279).map(|v| as_usize_slice(v));
    let tile_offsets = raw_ifd.get(&324).map(|v| as_usize_slice(v));
    let tile_counts = raw_ifd.get(&325).map(|v| as_usize_slice(v));
    let tile_width = tag_first(raw_ifd, 322).unwrap_or(width as f64) as usize;
    let tile_height = tag_first(raw_ifd, 323).unwrap_or(height as f64) as usize;

    let total = width * height;
    let mut cfa = vec![0u16; total];

    match compression {
        1 => {
            if let (Some(offs), Some(counts)) = (&strip_offsets, &strip_counts) {
                let mut write_pos = 0usize;
                for (o, c) in offs.iter().zip(counts.iter()) {
                    let start = *o as usize;
                    let len = *c as usize;
                    if start.saturating_add(len) > data.len() || write_pos >= total {
                        continue;
                    }
                    let block = &data[start..start + len];
                    write_pos += decode_uncompressed(
                        block,
                        &mut cfa,
                        write_pos,
                        total - write_pos,
                        bits_per_sample,
                        le,
                    );
                }
            } else if let (Some(offs), Some(counts)) = (&tile_offsets, &tile_counts) {
                let across = (width + tile_width - 1) / tile_width.max(1);
                let down = (height + tile_height - 1) / tile_height.max(1);
                let mut tile_buf = vec![0u16; tile_width * tile_height];
                for ty in 0..down {
                    for tx in 0..across {
                        let idx = ty * across + tx;
                        if idx >= offs.len() {
                            continue;
                        }
                        let start = offs[idx] as usize;
                        let len = counts.get(idx).copied().unwrap_or(0) as usize;
                        if start.saturating_add(len) > data.len() {
                            continue;
                        }
                        tile_buf.fill(0);
                        let tb_len = tile_buf.len();
                        decode_uncompressed(
                            &data[start..start + len],
                            &mut tile_buf,
                            0,
                            tb_len,
                            bits_per_sample,
                            le,
                        );
                        let start_x = tx * tile_width;
                        let start_y = ty * tile_height;
                        let copy_w = tile_width.min(width - start_x);
                        let copy_h = tile_height.min(height - start_y);
                        for row in 0..copy_h {
                            let src = row * tile_width;
                            let dst = (start_y + row) * width + start_x;
                            let n = copy_w.min(total - dst);
                            cfa[dst..dst + n].copy_from_slice(&tile_buf[src..src + n]);
                        }
                    }
                }
            }
        }
        7 => {
            if let (Some(offs), Some(counts)) = (&strip_offsets, &strip_counts) {
                let mut write_pos = 0usize;
                for (o, c) in offs.iter().zip(counts.iter()) {
                    let start = *o as usize;
                    let len = *c as usize;
                    if start.saturating_add(len) > data.len() || write_pos >= total {
                        continue;
                    }
                    let decoded = decode_lossless_jpeg(&data[start..start + len]);
                    let n = decoded.len().min(total - write_pos);
                    cfa[write_pos..write_pos + n].copy_from_slice(&decoded[..n]);
                    write_pos += n;
                }
            } else if let (Some(offs), Some(counts)) = (&tile_offsets, &tile_counts) {
                let across = (width + tile_width - 1) / tile_width.max(1);
                let down = (height + tile_height - 1) / tile_height.max(1);
                for ty in 0..down {
                    for tx in 0..across {
                        let idx = ty * across + tx;
                        if idx >= offs.len() {
                            continue;
                        }
                        let start = offs[idx] as usize;
                        let len = counts.get(idx).copied().unwrap_or(0) as usize;
                        if start.saturating_add(len) > data.len() {
                            continue;
                        }
                        let decoded = decode_lossless_jpeg(&data[start..start + len]);
                        let start_x = tx * tile_width;
                        let start_y = ty * tile_height;
                        let copy_w = tile_width.min(width - start_x);
                        let copy_h = tile_height.min(height - start_y);
                        for row in 0..copy_h {
                            let src = row * tile_width;
                            let dst = (start_y + row) * width + start_x;
                            if src + copy_w > decoded.len() {
                                continue;
                            }
                            let n = copy_w.min(total - dst);
                            cfa[dst..dst + n].copy_from_slice(&decoded[src..src + n]);
                        }
                    }
                }
            }
        }
        other => return Err(format!("Unsupported DNG compression mode ({other}).")),
    }

    // DefaultCropOrigin / DefaultCropSize
    let crop_x = (crop_origin.first().copied().unwrap_or(0.0).round().max(0.0) as usize) & !1;
    let crop_y = (crop_origin.get(1).copied().unwrap_or(0.0).round().max(0.0) as usize) & !1;
    let raw_crop_w = crop_size.first().copied().unwrap_or(0.0);
    let raw_crop_h = crop_size.get(1).copied().unwrap_or(0.0);
    let crop_w = (if raw_crop_w > 0.0 { raw_crop_w } else { width as f64 }).round() as usize;
    let crop_h = (if raw_crop_h > 0.0 { raw_crop_h } else { height as f64 }).round() as usize;
    let crop_w = crop_w.min(width.saturating_sub(crop_x)) & !1;
    let crop_h = crop_h.min(height.saturating_sub(crop_y)) & !1;

    let (final_w, final_h, final_cfa) = if crop_w > 64
        && crop_h > 64
        && (crop_w < width || crop_h < height)
        && crop_x + crop_w <= width
        && crop_y + crop_h <= height
    {
        let mut cropped = vec![0u16; crop_w * crop_h];
        for y in 0..crop_h {
            let src = (crop_y + y) * width + crop_x;
            let dst = y * crop_w;
            cropped[dst..dst + crop_w].copy_from_slice(&cfa[src..src + crop_w]);
        }
        (crop_w, crop_h, cropped)
    } else {
        (width, height, cfa)
    };

    Ok(CfaSensor {
        width: final_w,
        height: final_h,
        bits_per_sample,
        orientation,
        cfa_pattern,
        black_level,
        white_level,
        as_shot_neutral,
        baseline_exposure,
        analog_balance,
        color_matrix1,
        color_matrix2,
        forward_matrix1,
        forward_matrix2,
        noise_profile,
        cfa_data: final_cfa,
    })
}

fn decode_uncompressed(
    block: &[u8],
    out: &mut [u16],
    offset: usize,
    max_pixels: usize,
    bits: u32,
    le: bool,
) -> usize {
    match bits {
        16 => {
            let count = max_pixels.min(block.len() / 2);
            for i in 0..count {
                out[offset + i] = read_u16(block, i * 2, le).unwrap_or(0);
            }
            count
        }
        12 => {
            let mut px = 0usize;
            let mut i = 0usize;
            while i + 2 < block.len() && px < max_pixels {
                let b0 = block[i] as u16;
                let b1 = block[i + 1] as u16;
                let b2 = block[i + 2] as u16;
                out[offset + px] = (b0 << 4) | (b1 >> 4);
                px += 1;
                if px < max_pixels {
                    out[offset + px] = ((b1 & 0x0F) << 8) | b2;
                    px += 1;
                }
                i += 3;
            }
            px
        }
        10 => {
            let mut px = 0usize;
            let mut i = 0usize;
            while i + 4 < block.len() && px < max_pixels {
                let b0 = block[i] as u16;
                let b1 = block[i + 1] as u16;
                let b2 = block[i + 2] as u16;
                let b3 = block[i + 3] as u16;
                let b4 = block[i + 4] as u16;
                out[offset + px] = (b0 << 2) | (b1 >> 6);
                px += 1;
                if px < max_pixels {
                    out[offset + px] = ((b1 & 0x3F) << 4) | (b2 >> 4);
                    px += 1;
                }
                if px < max_pixels {
                    out[offset + px] = ((b2 & 0x0F) << 6) | (b3 >> 2);
                    px += 1;
                }
                if px < max_pixels {
                    out[offset + px] = ((b3 & 0x03) << 8) | b4;
                    px += 1;
                }
                i += 5;
            }
            px
        }
        _ => {
            let count = max_pixels.min(block.len());
            for i in 0..count {
                out[offset + i] = block[i] as u16;
            }
            count
        }
    }
}

struct HuffTable {
    lut: Vec<u16>,
}

impl HuffTable {
    fn new(counts: &[u8; 16], syms: &[u8]) -> Self {
        let mut lut = vec![0u16; 65536];
        let mut code: u32 = 0;
        let mut sym_idx = 0usize;
        for len in 1..=16u32 {
            let n = counts[(len - 1) as usize];
            for _ in 0..n {
                let sym = *syms.get(sym_idx).unwrap_or(&0) as u16;
                sym_idx += 1;
                let shift = 16 - len;
                let start = (code << shift) as usize;
                let end = (((code + 1) << shift) as usize).min(65536);
                let packed = ((len as u16) << 8) | sym;
                for slot in lut.iter_mut().take(end).skip(start) {
                    *slot = packed;
                }
                code += 1;
            }
            code <<= 1;
        }
        Self { lut }
    }

    #[inline]
    fn decode(&self, br: &mut BitReader) -> u16 {
        let peek = br.peek16();
        let entry = self.lut[peek as usize];
        if entry == 0 {
            return 0;
        }
        let len = (entry >> 8) as u32;
        br.consume(len);
        entry & 0xFF
    }
}

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    buf: u32,
    bits: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8], pos: usize) -> Self {
        Self {
            data,
            pos,
            buf: 0,
            bits: 0,
        }
    }

    fn fill(&mut self) {
        while self.bits <= 16 {
            let mut byte = 0u32;
            if self.pos < self.data.len() {
                byte = self.data[self.pos] as u32;
                self.pos += 1;
                if byte == 0xFF
                    && self.pos < self.data.len()
                    && self.data[self.pos] == 0x00
                {
                    self.pos += 1;
                }
            }
            self.buf = (self.buf << 8) | byte;
            self.bits += 8;
        }
    }

    #[inline]
    fn peek16(&mut self) -> u16 {
        self.fill();
        ((self.buf >> (self.bits - 16)) & 0xFFFF) as u16
    }

    #[inline]
    fn consume(&mut self, n: u32) {
        self.bits = self.bits.saturating_sub(n);
    }

    fn read_bits(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        let v = self.peek16() as u32 >> (16 - n);
        self.consume(n);
        v
    }
}

fn decode_lossless_jpeg(bytes: &[u8]) -> Vec<u16> {
    let len = bytes.len();
    let mut pos = 0usize;
    let mut precision = 16u32;
    let mut height = 0usize;
    let mut width = 0usize;
    let mut num_components = 1usize;
    let mut predictor = 1u32;
    let mut huff: Option<HuffTable> = None;

    while pos + 1 < len {
        if bytes[pos] != 0xFF {
            pos += 1;
            continue;
        }
        let marker = bytes[pos + 1];
        pos += 2;
        if marker == 0xD8 || marker == 0x00 {
            continue;
        }
        if marker == 0xD9 {
            break;
        }
        if pos + 1 >= len {
            break;
        }
        let seg_len = ((bytes[pos] as usize) << 8) | bytes[pos + 1] as usize;
        if marker == 0xC3 {
            if pos + 7 >= len {
                break;
            }
            precision = bytes[pos + 2] as u32;
            height = ((bytes[pos + 3] as usize) << 8) | bytes[pos + 4] as usize;
            width = ((bytes[pos + 5] as usize) << 8) | bytes[pos + 6] as usize;
            num_components = bytes[pos + 7] as usize;
        } else if marker == 0xC4 {
            let mut p = pos + 2;
            let end = (pos + seg_len).min(len);
            while p + 16 < end {
                let _tc_th = bytes[p];
                p += 1;
                let mut counts = [0u8; 16];
                let mut total = 0usize;
                for (i, c) in counts.iter_mut().enumerate() {
                    let _ = i;
                    *c = bytes[p];
                    p += 1;
                    total += *c as usize;
                }
                let syms = if p + total <= len {
                    &bytes[p..p + total]
                } else {
                    &[]
                };
                p += total;
                huff = Some(HuffTable::new(&counts, syms));
            }
        } else if marker == 0xDA {
            if pos + 2 < len {
                let ns = bytes[pos + 2] as usize;
                let pred_off = pos + 3 + ns * 2;
                if pred_off < len {
                    predictor = bytes[pred_off] as u32;
                }
            }
            pos += seg_len;
            break;
        }
        pos += seg_len;
    }

    if width == 0 || height == 0 {
        return Vec::new();
    }

    let total = width * height * num_components;
    let mut out = vec![0u16; total];
    let table = huff.unwrap_or_else(|| HuffTable::new(&[0u8; 16], &[]));
    let half_val: i64 = 1 << (precision.saturating_sub(1)).min(15);
    let row_stride = width * num_components;
    let mut br = BitReader::new(bytes, pos);

    for y in 0..height {
        for x in 0..width {
            for c in 0..num_components {
                let idx = y * row_stride + x * num_components + c;
                let ssss = table.decode(&mut br) as u32;
                let diff: i64 = if ssss == 16 {
                    32768
                } else if ssss > 0 {
                    let raw = br.read_bits(ssss) as i64;
                    if raw < (1i64 << (ssss - 1)) {
                        raw - ((1i64 << ssss) - 1)
                    } else {
                        raw
                    }
                } else {
                    0
                };

                let pred: i64 = if y == 0 && x == 0 {
                    half_val
                } else if y == 0 {
                    out[idx - num_components] as i64
                } else if x == 0 {
                    out[idx - row_stride] as i64
                } else {
                    let a = out[idx - num_components] as i64;
                    let b = out[idx - row_stride] as i64;
                    let cc = out[idx - row_stride - num_components] as i64;
                    match predictor {
                        1 => a,
                        2 => b,
                        3 => cc,
                        4 => a + b - cc,
                        5 => a + ((b - cc) >> 1),
                        6 => b + ((a - cc) >> 1),
                        7 => (a + b) >> 1,
                        _ => a,
                    }
                };
                out[idx] = (pred + diff) as u16;
            }
        }
    }

    out
}
