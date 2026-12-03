//! Textures DXT (BC1/BC3) : décodage identique à l'aperçu (decodeTexture de studio.html)
//! et encodage par axe principal (même algorithme que l'ancien dxt.py), en parallèle.
use super::img::Rgba;
use rayon::prelude::*;

#[inline]
fn c565(c: u32) -> [u8; 3] {
    [
        ((((c >> 11) & 31) * 255) / 31) as u8,
        ((((c >> 5) & 63) * 255) / 63) as u8,
        (((c & 31) * 255) / 31) as u8,
    ]
}

/// Décode une texture (DXT1/3/5, A8R8G8B8 = 21, L8 = 28/50) en RGBA. None si format inconnu.
pub fn decode(data: &[u8], w: usize, h: usize, fourcc: &[u8; 4], fmt: u32) -> Option<Rgba> {
    let mut out = vec![0u8; w * h * 4];
    let bw = (w >> 2).max(1);
    let bh = (h >> 2).max(1);
    let get = |i: usize| -> u32 { *data.get(i).unwrap_or(&0) as u32 };
    let color_block = |out: &mut [u8], o: usize, bx: usize, by: usize, four: bool, alpha: Option<&[u8; 16]>| {
        let c0 = get(o) | get(o + 1) << 8;
        let c1 = get(o + 2) | get(o + 3) << 8;
        let p0 = c565(c0);
        let p1 = c565(c1);
        let mut col = [[0u8; 4]; 4];
        col[0] = [p0[0], p0[1], p0[2], 255];
        col[1] = [p1[0], p1[1], p1[2], 255];
        if c0 > c1 || four {
            for k in 0..3 {
                col[2][k] = ((2 * p0[k] as u32 + p1[k] as u32) / 3) as u8;
                col[3][k] = ((p0[k] as u32 + 2 * p1[k] as u32) / 3) as u8;
            }
            col[2][3] = 255;
            col[3][3] = 255;
        } else {
            for k in 0..3 {
                col[2][k] = ((p0[k] as u32 + p1[k] as u32) >> 1) as u8;
                col[3][k] = 0;
            }
            col[2][3] = 255;
            col[3][3] = 0;
        }
        let bits = get(o + 4) | get(o + 5) << 8 | get(o + 6) << 16 | get(o + 7) << 24;
        for y in 0..4 {
            for x in 0..4 {
                let idx = ((bits >> (2 * (y * 4 + x))) & 3) as usize;
                let px = bx + x;
                let py = by + y;
                if px >= w || py >= h {
                    continue;
                }
                let p = (py * w + px) * 4;
                let c = col[idx];
                out[p] = c[0];
                out[p + 1] = c[1];
                out[p + 2] = c[2];
                out[p + 3] = match alpha {
                    Some(a) => a[y * 4 + x],
                    None => c[3],
                };
            }
        }
    };
    let alpha5 = |o: usize, dst: &mut [u8; 16]| {
        let a0 = get(o);
        let a1 = get(o + 1);
        let mut av = [0u8; 8];
        av[0] = a0 as u8;
        av[1] = a1 as u8;
        if a0 > a1 {
            for i in 1..7u32 {
                av[i as usize + 1] = (((7 - i) * a0 + i * a1) / 7) as u8;
            }
        } else {
            for i in 1..5u32 {
                av[i as usize + 1] = (((5 - i) * a0 + i * a1) / 5) as u8;
            }
            av[6] = 0;
            av[7] = 255;
        }
        let lo = get(o + 2) | get(o + 3) << 8 | get(o + 4) << 16;
        let hi = get(o + 5) | get(o + 6) << 8 | get(o + 7) << 16;
        for i in 0..8 {
            dst[i] = av[((lo >> (3 * i)) & 7) as usize];
        }
        for i in 0..8 {
            dst[8 + i] = av[((hi >> (3 * i)) & 7) as usize];
        }
    };
    match fourcc {
        b"DXT1" => {
            for by in 0..bh {
                for bx in 0..bw {
                    color_block(&mut out, (by * bw + bx) * 8, bx * 4, by * 4, false, None);
                }
            }
        }
        b"DXT3" => {
            let mut a8 = [0u8; 16];
            for by in 0..bh {
                for bx in 0..bw {
                    let o = (by * bw + bx) * 16;
                    for (i, v) in a8.iter_mut().enumerate() {
                        let b = get(o + (i >> 1));
                        *v = (if i & 1 == 1 { b >> 4 } else { b & 15 } * 17) as u8;
                    }
                    color_block(&mut out, o + 8, bx * 4, by * 4, true, Some(&a8));
                }
            }
        }
        b"DXT5" => {
            let mut a8 = [0u8; 16];
            for by in 0..bh {
                for bx in 0..bw {
                    let o = (by * bw + bx) * 16;
                    alpha5(o, &mut a8);
                    color_block(&mut out, o + 8, bx * 4, by * 4, true, Some(&a8));
                }
            }
        }
        _ => {
            if fmt == 21 {
                if data.len() < w * h * 4 {
                    return None;
                }
                for i in 0..w * h {
                    out[i * 4] = data[i * 4 + 2];
                    out[i * 4 + 1] = data[i * 4 + 1];
                    out[i * 4 + 2] = data[i * 4];
                    out[i * 4 + 3] = data[i * 4 + 3];
                }
            } else if fmt == 28 || fmt == 50 {
                if data.len() < w * h {
                    return None;
                }
                for i in 0..w * h {
                    out[i * 4] = data[i];
                    out[i * 4 + 1] = data[i];
                    out[i * 4 + 2] = data[i];
                    out[i * 4 + 3] = 255;
                }
            } else {
                return None;
            }
        }
    }
    Some(Rgba { w, h, data: out })
}

#[inline]
fn to565(c: [f32; 3]) -> u32 {
    let q = |v: f32| -> u32 { (v.round_ties_even().clamp(0.0, 255.0)) as u32 };
    let (r, g, b) = (q(c[0]), q(c[1]), q(c[2]));
    (((r * 31 + 127) / 255) << 11) | (((g * 63 + 127) / 255) << 5) | ((b * 31 + 127) / 255)
}
#[inline]
fn from565(v: u32) -> [f32; 3] {
    [
        ((v >> 11) & 31) as f32 * 255.0 / 31.0,
        ((v >> 5) & 63) as f32 * 255.0 / 63.0,
        (v & 31) as f32 * 255.0 / 31.0,
    ]
}

fn color_block(px: &[[f32; 4]; 16]) -> [u8; 8] {
    let mut mean = [0f32; 3];
    for p in px {
        for k in 0..3 {
            mean[k] += p[k];
        }
    }
    for m in mean.iter_mut() {
        *m /= 16.0;
    }
    let mut cov = [[0f32; 3]; 3];
    for p in px {
        let x = [p[0] - mean[0], p[1] - mean[1], p[2] - mean[2]];
        for i in 0..3 {
            for j in 0..3 {
                cov[i][j] += x[i] * x[j];
            }
        }
    }
    let mut v = [1f32; 3];
    for _ in 0..8 {
        let nv = [
            cov[0][0] * v[0] + cov[0][1] * v[1] + cov[0][2] * v[2],
            cov[1][0] * v[0] + cov[1][1] * v[1] + cov[1][2] * v[2],
            cov[2][0] * v[0] + cov[2][1] * v[1] + cov[2][2] * v[2],
        ];
        let n = (nv[0] * nv[0] + nv[1] * nv[1] + nv[2] * nv[2]).sqrt() + 1e-9;
        v = [nv[0] / n, nv[1] / n, nv[2] / n];
    }
    let (mut tmin, mut tmax) = (f32::MAX, f32::MIN);
    for p in px {
        let t = (p[0] - mean[0]) * v[0] + (p[1] - mean[1]) * v[1] + (p[2] - mean[2]) * v[2];
        tmin = tmin.min(t);
        tmax = tmax.max(t);
    }
    let lo = [mean[0] + v[0] * tmin, mean[1] + v[1] * tmin, mean[2] + v[2] * tmin];
    let hi = [mean[0] + v[0] * tmax, mean[1] + v[1] * tmax, mean[2] + v[2] * tmax];
    let mut c0 = to565(hi);
    let mut c1 = to565(lo);
    if c0 < c1 {
        std::mem::swap(&mut c0, &mut c1);
    }
    let p0 = from565(c0);
    let p1 = from565(c1);
    let pal = [
        p0,
        p1,
        [(2.0 * p0[0] + p1[0]) / 3.0, (2.0 * p0[1] + p1[1]) / 3.0, (2.0 * p0[2] + p1[2]) / 3.0],
        [(p0[0] + 2.0 * p1[0]) / 3.0, (p0[1] + 2.0 * p1[1]) / 3.0, (p0[2] + 2.0 * p1[2]) / 3.0],
    ];
    let mut bits: u32 = 0;
    if c0 != c1 {
        for (k, p) in px.iter().enumerate() {
            let mut best = 0;
            let mut bd = f32::MAX;
            for (j, q) in pal.iter().enumerate() {
                let d = (p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2);
                if d < bd {
                    bd = d;
                    best = j;
                }
            }
            bits |= (best as u32) << (2 * k);
        }
    }
    let mut o = [0u8; 8];
    o[0] = (c0 & 255) as u8;
    o[1] = (c0 >> 8) as u8;
    o[2] = (c1 & 255) as u8;
    o[3] = (c1 >> 8) as u8;
    o[4..8].copy_from_slice(&bits.to_le_bytes());
    o
}

fn alpha_block(px: &[[f32; 4]; 16]) -> [u8; 8] {
    let a0 = px.iter().map(|p| p[3]).fold(f32::MIN, f32::max);
    let a1 = px.iter().map(|p| p[3]).fold(f32::MAX, f32::min);
    let mut pal = [0f32; 8];
    pal[0] = a0;
    pal[1] = a1;
    for i in 1..7 {
        pal[i + 1] = ((7 - i) as f32 * a0 + i as f32 * a1) / 7.0;
    }
    let mut bits: u64 = 0;
    if a0 != a1 {
        for (k, p) in px.iter().enumerate() {
            let mut best = 0;
            let mut bd = f32::MAX;
            for (j, q) in pal.iter().enumerate() {
                let d = (p[3] - q).abs();
                if d < bd {
                    bd = d;
                    best = j;
                }
            }
            bits |= (best as u64) << (3 * k);
        }
    }
    let mut o = [0u8; 8];
    o[0] = a0 as u8;
    o[1] = a1 as u8;
    for k in 0..6 {
        o[2 + k] = ((bits >> (8 * k)) & 255) as u8;
    }
    o
}

/// Encode un niveau (dimensions multiples de 4 conseillées).
pub fn encode(img: &Rgba, dxt5: bool) -> Vec<u8> {
    let bw = (img.w / 4).max(1);
    let bh = (img.h / 4).max(1);
    let bs = if dxt5 { 16 } else { 8 };
    let mut out = vec![0u8; bw * bh * bs];
    out.par_chunks_mut(bs).enumerate().for_each(|(bi, dst)| {
        let bx = bi % bw;
        let by = bi / bw;
        let mut px = [[0f32; 4]; 16];
        for y in 0..4 {
            for x in 0..4 {
                let sx = (bx * 4 + x).min(img.w.saturating_sub(1));
                let sy = (by * 4 + y).min(img.h.saturating_sub(1));
                let p = (sy * img.w + sx) * 4;
                px[y * 4 + x] = [img.data[p] as f32, img.data[p + 1] as f32, img.data[p + 2] as f32, img.data[p + 3] as f32];
            }
        }
        let c = color_block(&px);
        if dxt5 {
            dst[..8].copy_from_slice(&alpha_block(&px));
            dst[8..].copy_from_slice(&c);
        } else {
            dst.copy_from_slice(&c);
        }
    });
    out
}

/// Niveaux de mip successifs (réduction Lanczos), comme encode_mips.
pub fn encode_mips(img: &Rgba, dxt5: bool, levels: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut im = img.clone();
    for _ in 0..levels.max(1) {
        out.extend_from_slice(&encode(&im, dxt5));
        let nw = (im.w / 2).max(4);
        let nh = (im.h / 2).max(4);
        im = im.resize_lanczos(nw, nh);
    }
    out
}
