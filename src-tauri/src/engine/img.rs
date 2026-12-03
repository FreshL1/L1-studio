//! Petits outils d'image (remplacent Pillow).
use image::imageops::FilterType;
use image::{ImageBuffer, RgbaImage};

#[derive(Clone)]
pub struct Rgba {
    pub w: usize,
    pub h: usize,
    pub data: Vec<u8>,
}

/// Conversion « Uint8ClampedArray » de JavaScript : bornée à 0..255, arrondi au pair, NaN -> 0.
#[inline(always)]
pub fn c8(x: f64) -> u8 {
    if x.is_nan() || x <= 0.0 {
        0
    } else if x >= 255.0 {
        255
    } else {
        x.round_ties_even() as u8
    }
}

impl Rgba {
    pub fn new(w: usize, h: usize) -> Self {
        Rgba { w, h, data: vec![0; w * h * 4] }
    }
    fn to_image(&self) -> RgbaImage {
        ImageBuffer::from_raw(self.w as u32, self.h as u32, self.data.clone()).expect("taille")
    }
    fn from_image(im: RgbaImage) -> Self {
        Rgba { w: im.width() as usize, h: im.height() as usize, data: im.into_raw() }
    }
    pub fn resize(&self, w: usize, h: usize, f: FilterType) -> Rgba {
        if w == self.w && h == self.h {
            return self.clone();
        }
        Self::from_image(image::imageops::resize(&self.to_image(), w.max(1) as u32, h.max(1) as u32, f))
    }
    pub fn resize_lanczos(&self, w: usize, h: usize) -> Rgba {
        self.resize(w, h, FilterType::Lanczos3)
    }
    /// Décode un PNG/JPEG/… en RGBA.
    pub fn decode(bytes: &[u8]) -> Option<Rgba> {
        let im = image::load_from_memory(bytes).ok()?;
        Some(Self::from_image(im.to_rgba8()))
    }
    pub fn png(&self) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        self.to_image().write_to(&mut buf, image::ImageFormat::Png).ok();
        buf.into_inner()
    }
    /// Octets BGRA (format 21 de GTA).
    pub fn bgra(&self) -> Vec<u8> {
        let mut o = self.data.clone();
        for p in o.chunks_exact_mut(4) {
            p.swap(0, 2);
        }
        o
    }
}

/// Calque RGBA d'une image redimensionnée à w×h (lissage en alpha prémultiplié, comme _decal_layer).
pub fn decal_layer(img: &Rgba, w: usize, h: usize) -> Vec<f32> {
    if img.w == w && img.h == h {
        return img.data.iter().map(|&v| v as f32).collect();
    }
    let mut pm = img.clone();
    for p in pm.data.chunks_exact_mut(4) {
        let a = p[3] as f32 / 255.0;
        for c in 0..3 {
            p[c] = (p[c] as f32 * a).round() as u8;
        }
    }
    let r = pm.resize(w, h, FilterType::Triangle);
    let mut out = vec![0f32; w * h * 4];
    for i in 0..w * h {
        let al = r.data[i * 4 + 3] as f32;
        for c in 0..3 {
            out[i * 4 + c] = if al > 0.5 { (r.data[i * 4 + c] as f32 * 255.0 / al.max(1e-3)).min(255.0) } else { 0.0 };
        }
        out[i * 4 + 3] = al;
    }
    out
}

/// Remplit des polygones (anti-crénelage non requis) dans un masque w×h. Règle pair-impair par polygone.
pub fn fill_polygon(mask: &mut [bool], w: usize, h: usize, pts: &[(f64, f64)]) {
    if pts.len() < 3 {
        return;
    }
    let (mut ymin, mut ymax) = (f64::MAX, f64::MIN);
    for p in pts {
        ymin = ymin.min(p.1);
        ymax = ymax.max(p.1);
    }
    let y0 = ymin.floor().max(0.0) as isize;
    let y1 = (ymax.ceil() as isize).min(h as isize - 1);
    let n = pts.len();
    let mut xs: Vec<f64> = Vec::with_capacity(8);
    for y in y0..=y1 {
        let sy = y as f64 + 0.5;
        xs.clear();
        for i in 0..n {
            let (ax, ay) = pts[i];
            let (bx, by) = pts[(i + 1) % n];
            if (ay <= sy && by > sy) || (by <= sy && ay > sy) {
                xs.push(ax + (sy - ay) * (bx - ax) / (by - ay));
            }
        }
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
        for pair in xs.chunks(2) {
            if pair.len() < 2 {
                break;
            }
            let xa = (pair[0] - 0.5).ceil().max(0.0) as isize;
            let xb = ((pair[1] - 0.5).floor() as isize).min(w as isize - 1);
            for x in xa..=xb {
                mask[y as usize * w + x as usize] = true;
            }
        }
        // PIL dessine aussi le contour : on garde au moins un pixel par sommet
    }
    for p in pts {
        let x = p.0.floor() as isize;
        let y = p.1.floor() as isize;
        if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h {
            mask[y as usize * w + x as usize] = true;
        }
    }
}

/// Encode une animation GIF (palette adaptative, boucle infinie).
pub fn gif(frames: &[Rgba], delay_ms: u32) -> Option<Vec<u8>> {
    use image::codecs::gif::{GifEncoder, Repeat};
    use image::{Delay, Frame};
    let mut buf = Vec::new();
    {
        let mut enc = GifEncoder::new_with_speed(&mut buf, 10);
        enc.set_repeat(Repeat::Infinite).ok()?;
        let fr: Vec<Frame> = frames
            .iter()
            .map(|f| {
                let mut d = f.data.clone();
                for p in d.chunks_exact_mut(4) {
                    p[3] = 255;
                }
                Frame::from_parts(
                    ImageBuffer::from_raw(f.w as u32, f.h as u32, d).unwrap(),
                    0,
                    0,
                    Delay::from_numer_denom_ms(delay_ms, 1),
                )
            })
            .collect();
        enc.encode_frames(fr).ok()?;
    }
    Some(buf)
}
