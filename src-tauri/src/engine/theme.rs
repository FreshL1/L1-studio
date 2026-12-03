//! Styles de skin, peinture, usure et stickers.
//! Port EXACT du moteur d'aperçu de studio.html (themeCol, valueNoise, rng, agePass,
//! applyPaints, applyDecals, skinnedBase) : l'export est identique à l'aperçu.
use super::img::{c8, Rgba};
use std::f64::consts::PI;

// ------------------------------------------------------------------ couleurs
const CSS_COLS: &[(&str, &str)] = &[
    ("noir", "#000000"), ("blanc", "#ffffff"), ("rouge", "#ff2030"), ("vert", "#20c060"), ("bleu", "#2040ff"),
    ("jaune", "#ffd400"), ("orange", "#ff8a1f"), ("rose", "#ff5fa2"), ("violet", "#8a3df6"), ("cyan", "#20c0e0"),
    ("gris", "#808080"), ("or", "#ffc24a"), ("argent", "#c8ccd4"), ("marron", "#7a4a1f"),
];

fn parse_hex(c: &str) -> Option<[f64; 3]> {
    let c = c.trim().to_lowercase();
    let c = CSS_COLS.iter().find(|(n, _)| *n == c).map(|(_, v)| v.to_string()).unwrap_or(c);
    let mut c = c.trim_start_matches('#').to_string();
    if c.len() == 3 {
        c = c.chars().flat_map(|ch| [ch, ch]).collect();
    }
    if c.len() < 6 {
        return None;
    }
    let p = |i: usize| u8::from_str_radix(c.get(i..i + 2)?, 16).ok().map(|v| v as f64);
    Some([p(0)?, p(2)?, p(4)?])
}

/// Couleur « #rrggbb » (ou nom) -> [r,g,b] 0..255.
pub fn hex(c: &str) -> [f64; 3] {
    hex_or(c, "#d8d8e0")
}
pub fn hex_or(c: &str, default: &str) -> [f64; 3] {
    if c.trim().is_empty() {
        return parse_hex(default).unwrap_or([216.0, 216.0, 224.0]);
    }
    parse_hex(c).or_else(|| parse_hex(default)).unwrap_or([216.0, 216.0, 224.0])
}

pub fn hsv2rgb(h: f64, s: f64, v: f64) -> [f64; 3] {
    let i = (h * 6.0).floor();
    let f = h * 6.0 - i;
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    match (((i as i64) % 6) + 6) % 6 {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
}

// ------------------------------------------------------------------ bruit (identique au JS)
/// Générateur pseudo-aléatoire « mulberry32 » de studio.html : rng(seed).
pub struct Rng {
    a: i32,
}
impl Rng {
    pub fn new(seed: f64) -> Self {
        let a = to_u32(seed * 2654435761.0);
        Rng { a: if a == 0 { 1 } else { a as i32 } }
    }
    /// Comme rng(n) quand n est déjà un entier 32 bits.
    pub fn from_u32(n: u32) -> Self {
        Rng::new(n as f64)
    }
    pub fn next(&mut self) -> f64 {
        self.a = self.a.wrapping_add(0x6D2B79F5u32 as i32);
        let a = self.a;
        let mut t = (a ^ ((a as u32 >> 15) as i32)).wrapping_mul(1 | a);
        t = t.wrapping_add((t ^ ((t as u32 >> 7) as i32)).wrapping_mul(61 | t)) ^ t;
        ((t ^ ((t as u32 >> 14) as i32)) as u32) as f64 / 4294967296.0
    }
}

/// ToUint32 de JavaScript.
pub fn to_u32(x: f64) -> u32 {
    if !x.is_finite() {
        return 0;
    }
    let t = x.trunc();
    (t.rem_euclid(4294967296.0)) as u32
}

pub struct ValueNoise {
    g: Vec<f32>,
}
const G: i64 = 64;
impl ValueNoise {
    pub fn new(seed: f64) -> Self {
        let mut r = Rng::new(seed);
        ValueNoise { g: (0..G * G).map(|_| r.next() as f32).collect() }
    }
    #[inline]
    fn n(&self, x: f64, y: f64) -> f64 {
        let xi = x.floor();
        let yi = y.floor();
        let fx = x - xi;
        let fy = y - yi;
        let sx = fx * fx * (3.0 - 2.0 * fx);
        let sy = fy * fy * (3.0 - 2.0 * fy);
        let xx = ((xi as i64 % G) + G) % G;
        let yy = ((yi as i64 % G) + G) % G;
        let x1 = (xx + 1) % G;
        let y1 = (yy + 1) % G;
        let a = self.g[(yy * G + xx) as usize] as f64;
        let b = self.g[(yy * G + x1) as usize] as f64;
        let c = self.g[(y1 * G + xx) as usize] as f64;
        let d = self.g[(y1 * G + x1) as usize] as f64;
        a + (b - a) * sx + (c - a) * sy + (a - b - c + d) * sx * sy
    }
    #[inline]
    pub fn get(&self, x: f64, y: f64, fine: bool) -> f64 {
        if fine {
            self.n(x * 7.0, y * 7.0) * 0.45 + self.n(x * 19.0 + 17.0, y * 19.0 + 5.0) * 0.35 + self.n(x * 47.0 + 3.0, y * 47.0 + 41.0) * 0.2
        } else {
            self.n(x * 4.0, y * 4.0) * 0.5 + self.n(x * 11.0 + 17.0, y * 11.0 + 5.0) * 0.3 + self.n(x * 29.0 + 3.0, y * 29.0 + 41.0) * 0.2
        }
    }
}

fn fbm(w: usize, h: usize, seed: f64) -> Vec<f32> {
    let n = ValueNoise::new(seed);
    let mut out = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            out[y * w + x] = n.get(x as f64 / w as f64 * 3.0, y as f64 / h as f64 * 3.0, false).clamp(0.0, 1.0) as f32;
        }
    }
    out
}

fn turb(fr: f64, oc: usize, uu: f64, vv: f64) -> f64 {
    let mut acc = 0.0;
    let mut amp = 1.0;
    let mut f = fr;
    for _ in 0..oc {
        acc += amp * (uu * f + (vv * f * 0.7).cos() * 2.0).sin() * (vv * f * 1.1 + (uu * f * 0.6).sin() * 2.0).cos();
        f *= 2.0;
        amp *= 0.5;
    }
    acc
}

#[inline]
fn cl(x: f64, a: f64, b: f64) -> f64 {
    x.max(a).min(b)
}
#[inline]
fn mix3(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    [a[0] * (1.0 - t) + b[0] * t, a[1] * (1.0 - t) + b[1] * t, a[2] * (1.0 - t) + b[2] * t]
}
#[inline]
fn mul3(a: [f64; 3], k: f64) -> [f64; 3] {
    [a[0] * k, a[1] * k, a[2] * k]
}

const CAMO: &[(&str, [&str; 4])] = &[
    ("woodland", ["#3b4a2a", "#5a6b3c", "#4a3b28", "#15190f"]),
    ("multicam", ["#8f8560", "#6f6a44", "#574d37", "#39412d"]),
    ("urbain", ["#aab0b6", "#d2d7dc", "#515660", "#2c2f35"]),
    ("hiver", ["#eef2f6", "#cdd5dd", "#a6b0bb", "#7a848f"]),
    ("desert", ["#cdb488", "#ad8f58", "#8c7142", "#6a5530"]),
];

// helpers des styles v107 (mêmes formules que le JS)
const TAU: f64 = 6.283185307179586;
fn fr(t: f64) -> f64 {
    t - t.floor()
}
fn c01(t: f64) -> f64 {
    t.max(0.0).min(1.0)
}
fn mx(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}
fn lim(c: [f64; 3]) -> [f64; 3] {
    [c[0].min(255.0), c[1].min(255.0), c[2].min(255.0)]
}
fn hs(a: f64, b: f64) -> f64 {
    fr((a * 12.9898 + b * 78.233).sin() * 43758.5453)
}
pub const THEMES: &[&str] = &[
    "uni", "degrade", "rgb", "carbone", "or", "chrome", "orrose", "cuivre", "militaire", "sang", "glace", "neon", "ocean",
    "doreroyal", "zebre", "foil", "damas", "cameleon", "petrole", "toxique", "plasma", "thermique", "camo", "woodland",
    "multicam", "urbain", "hiver", "desert", "bois", "tigre", "marbre", "pixel", "hydro", "galaxie", "drapeau", "fibre",
    "diamant", "flammes", "serpent", "liquide", "eclairs", "leopard", "holo", "nacre", "givre", "brosse", "velours",
    "ecailles", "marbreor", "prisme", "lave", "circuit", "damier", "fissure", "hexa", "vague", "ondes", "zigzag", "pois", "glitch",
    "aurore", "synthwave", "image",
];

/// Carte de couleur du thème (Float32, 0-255, w×h×3). Port de themeCol().
pub fn theme_col(theme: &str, wg: usize, hg: usize, c1: &str, c2: &str, c3: &str, scale: f64, img: Option<&Rgba>) -> Vec<f32> {
    let cc1 = hex(c1);
    let cc2 = hex(c2);
    let cc3 = hex(c3);
    let n = wg * hg;
    let mut out = vec![0f32; n * 3];
    let wf = wg as f64;
    let hf = hg as f64;
    macro_rules! set {
        ($i:expr, $c:expr) => {{
            let c: [f64; 3] = $c;
            let i: usize = $i;
            out[i * 3] = c[0] as f32;
            out[i * 3 + 1] = c[1] as f32;
            out[i * 3 + 2] = c[2] as f32;
        }};
    }
    macro_rules! each_xy {
        (|$x:ident, $y:ident, $i:ident| $body:expr) => {{
            for $y in 0..hg {
                for $x in 0..wg {
                    let $i = $y * wg + $x;
                    let c: [f64; 3] = $body;
                    set!($i, c);
                }
            }
        }};
    }
    match theme {
        "uni" => {
            for i in 0..n {
                set!(i, cc1);
            }
        }
        "degrade" => each_xy!(|x, y, _i| {
            let (u, v) = (x as f64 / wf, y as f64 / hf);
            mix3(cc1, cc2, cl(u * 0.85 + v * 0.3, 0.0, 1.0))
        }),
        "rgb" => each_xy!(|x, y, _i| {
            let (u, v) = (x as f64 / wf, y as f64 / hf);
            let hue = ((u + 0.45 * v) * 1.15 * scale) % 1.0;
            mul3(hsv2rgb((hue + 1.0) % 1.0, 0.92, 1.0), 255.0)
        }),
        "carbone" => {
            let sz = (10.0 * wf / 2048.0 * scale).round().max(4.0);
            each_xy!(|x, y, _i| {
                let (xf, yf) = (x as f64, y as f64);
                let cx = (xf / sz).floor();
                let cy = (yf / sz).floor();
                let d = ((cx + cy) / 2.0).floor() % 2.0;
                let fu = (xf % sz) / sz;
                let fv = (yf % sz) / sz;
                let hl = if d == 0.0 { (fv * PI).sin() } else { (fu * PI).sin() * 0.75 };
                let k = 0.55 + 0.6 * hl;
                [(cc1[0] * 0.35 + 22.0) * k, (cc1[1] * 0.35 + 22.0) * k, (cc1[2] * 0.35 + 22.0) * k]
            })
        }
        "or" | "chrome" | "orrose" | "cuivre" => {
            let (base, s1, s2) = match theme {
                "or" => ([214.0, 168.0, 58.0], 7.0, 13.0),
                "chrome" => ([196.0, 200.0, 210.0], 7.0, 13.0),
                "orrose" => ([222.0, 150.0, 146.0], 91.0, 97.0),
                _ => ([188.0, 112.0, 66.0], 91.0, 97.0),
            };
            let nn = fbm(wg, hg, s1);
            let br = fbm(wg, hg, s2);
            for i in 0..n {
                let k = 0.75 + 0.35 * nn[i] as f64 + 0.08 * (br[i] as f64 - 0.5);
                set!(i, mul3(base, k));
            }
        }
        "militaire" => {
            let (nn, n2) = (fbm(wg, hg, 101.0), fbm(wg, hg, 103.0));
            for i in 0..n {
                let k = 0.8 + 0.25 * nn[i] as f64;
                let patch = if n2[i] as f64 > 0.62 { 0.82 } else { 1.0 };
                set!(i, [74.0 * k * patch, 80.0 * k * patch, 52.0 * k * patch]);
            }
        }
        "sang" => {
            let (nn, n2) = (fbm(wg, hg, 111.0), fbm(wg, hg, 113.0));
            for i in 0..n {
                let clot = (nn[i] as f64).powf(1.6);
                let spat = if n2[i] as f64 > 0.72 { 1.25 } else { 1.0 };
                let k = (0.5 + 0.7 * clot) * spat;
                set!(i, [(92.0 * k).min(255.0), 10.0 * k, 10.0 * k]);
            }
        }
        "glace" => {
            let (nn, n2) = (fbm(wg, hg, 121.0), fbm(wg, hg, 123.0));
            for i in 0..n {
                let (a, b) = (nn[i] as f64, n2[i] as f64);
                let crack = cl((a - b).abs() * 7.0 - 1.0, 0.0, 1.0);
                let k = 0.8 + 0.3 * a;
                set!(i, [176.0 * k * (1.0 - crack * 0.5), 206.0 * k * (1.0 - crack * 0.4), 228.0 * k * (1.0 - crack * 0.2) + 40.0 * crack]);
            }
        }
        "neon" => {
            let sc = 14.0 * scale;
            each_xy!(|x, y, _i| {
                let gx = ((x as f64 / wf * sc) % 1.0 - 0.5).abs();
                let gy = ((y as f64 / hf * sc) % 1.0 - 0.5).abs();
                let line = (1.0 - gx.min(gy) * 9.0).max(0.0);
                let glow = line.powf(1.5);
                [10.0 + cc1[0] * glow, 12.0 + cc1[1] * glow, 16.0 + cc1[2] * glow]
            })
        }
        "ocean" => {
            let (nn, n2) = (fbm(wg, hg, 131.0), fbm(wg, hg, 133.0));
            each_xy!(|_x, y, i| {
                let wave = 0.5 + 0.5 * ((y as f64 / hf * 14.0 * scale + (nn[i] as f64 - 0.5) * 4.0) * 6.2832).sin();
                let (deep, surf) = ([8.0, 40.0, 78.0], [30.0, 120.0, 170.0]);
                let t = wave * 0.7 + n2[i] as f64 * 0.3;
                let foam = ((t - 0.9) * 10.0).max(0.0);
                [
                    deep[0] + (surf[0] - deep[0]) * t + 180.0 * foam,
                    deep[1] + (surf[1] - deep[1]) * t + 200.0 * foam,
                    deep[2] + (surf[2] - deep[2]) * t + 200.0 * foam,
                ]
            })
        }
        "doreroyal" => {
            let (nn, n2) = (fbm(wg, hg, 141.0), fbm(wg, hg, 143.0));
            for i in 0..n {
                let k = 0.7 + 0.45 * nn[i] as f64;
                let sheen = (n2[i] as f64).max(0.0).powi(2) * 0.5;
                set!(i, [(196.0 * k + 90.0 * sheen).min(255.0), (150.0 * k + 70.0 * sheen).min(255.0), 40.0 * k + 20.0 * sheen]);
            }
        }
        "zebre" => {
            let nn = fbm(wg, hg, 151.0);
            each_xy!(|x, _y, i| {
                let s = ((x as f64 / wf * 9.0 * scale + (nn[i] as f64 - 0.5) * 3.0) * 6.2832).sin();
                let st = if s > 0.0 { 245.0 } else { 20.0 };
                [st, st, st]
            })
        }
        "foil" => {
            let (nn, n2) = (fbm(wg, hg, 161.0), fbm(wg, hg, 163.0));
            for i in 0..n {
                let hue = ((nn[i] as f64 * 1.5 + n2[i] as f64 * 1.2) * scale) % 1.0;
                let c = hsv2rgb((hue + 1.0) % 1.0, 0.55, 1.0);
                let crink = 0.6 + 0.5 * n2[i] as f64;
                set!(i, mul3(c, 255.0 * crink));
            }
        }
        "damas" => {
            let (nn, n2) = (fbm(wg, hg, 31.0), fbm(wg, hg, 37.0));
            each_xy!(|_x, y, i| {
                let warp = (nn[i] as f64 - 0.5) * 3.4 + (n2[i] as f64 - 0.5) * 1.3;
                let t = (0.5 + 0.5 * ((y as f64 / hf * 20.0 * scale + warp) * 6.2832).sin()).powf(0.85);
                let (lo, hi) = ([34.0, 36.0, 42.0], [158.0, 164.0, 176.0]);
                let r = lo[0] + (hi[0] - lo[0]) * t;
                let g = lo[1] + (hi[1] - lo[1]) * t;
                let b = lo[2] + (hi[2] - lo[2]) * t;
                [r * 0.78 + cc1[0] * 0.22 * t, g * 0.78 + cc1[1] * 0.22 * t, b * 0.78 + cc1[2] * 0.22 * t]
            })
        }
        "cameleon" => {
            let nn = fbm(wg, hg, 51.0);
            each_xy!(|x, y, i| {
                let hue = ((x as f64 / wf * 1.1 + y as f64 / hf * 0.7 + nn[i] as f64 * 0.5) * scale) % 1.0;
                mul3(hsv2rgb((hue + 1.0) % 1.0, 0.85, 0.95), 255.0)
            })
        }
        "petrole" => {
            let (nn, n2) = (fbm(wg, hg, 61.0), fbm(wg, hg, 67.0));
            for i in 0..n {
                let hue = ((nn[i] as f64 * 2.0 + n2[i] as f64) * scale) % 1.0;
                let c = hsv2rgb((hue + 1.0) % 1.0, 0.7, 1.0);
                let film = (n2[i] as f64).powf(1.5);
                set!(i, [18.0 + c[0] * 120.0 * film, 18.0 + c[1] * 120.0 * film, 24.0 + c[2] * 120.0 * film]);
            }
        }
        "toxique" => {
            let (nn, n2) = (fbm(wg, hg, 71.0), fbm(wg, hg, 73.0));
            for i in 0..n {
                let glow = (1.0 - (nn[i] as f64 - n2[i] as f64).abs() * 6.0).max(0.0).powi(2);
                set!(i, [12.0 + 68.0 * glow, 20.0 + 235.0 * glow, 10.0 + 20.0 * glow]);
            }
        }
        "plasma" => each_xy!(|x, y, _i| {
            let uu = x as f64 / wf * 6.2832 * scale;
            let vv = y as f64 / hf * 6.2832 * scale;
            let p = uu.sin() + (vv * 0.8 + 1.0).sin() + ((uu + vv) * 0.5).sin() + ((uu - 3.0).hypot(vv - 3.0)).sin();
            let t = (p + 4.0) / 8.0;
            let hue = (0.72 + t * 0.35) % 1.0;
            mul3(hsv2rgb(hue, 0.8, 0.55 + 0.45 * t), 255.0)
        }),
        "thermique" => {
            let (nn, n2) = (fbm(wg, hg, 81.0), fbm(wg, hg, 83.0));
            let stops = [[8.0, 8.0, 60.0], [20.0, 60.0, 200.0], [20.0, 200.0, 180.0], [240.0, 230.0, 40.0], [240.0, 80.0, 20.0], [255.0, 255.0, 240.0]];
            for i in 0..n {
                let t = cl(nn[i] as f64 * 0.7 + n2[i] as f64 * 0.3, 0.0, 1.0);
                let f = t * 5.0;
                let k = (f.floor() as usize).min(4);
                let g = f - k as f64;
                let (a, b) = (stops[k], stops[k + 1]);
                set!(i, [a[0] + (b[0] - a[0]) * g, a[1] + (b[1] - a[1]) * g, a[2] + (b[2] - a[2]) * g]);
            }
        }
        "camo" => {
            let (n1, n2) = (fbm(wg, hg, 11.0), fbm(wg, hg, 12.0));
            for i in 0..n {
                let mut c = cc1;
                if n1[i] as f64 > 0.52 {
                    c = cc2;
                }
                if n2[i] as f64 > 0.58 && n1[i] as f64 <= 0.62 {
                    c = cc3;
                }
                set!(i, c);
            }
        }
        t if CAMO.iter().any(|(k, _)| *k == t) => {
            let pal: Vec<[f64; 3]> = CAMO.iter().find(|(k, _)| *k == t).unwrap().1.iter().map(|c| hex(c)).collect();
            let (n1, n2, n3) = (fbm(wg, hg, 21.0), fbm(wg, hg, 22.0), fbm(wg, hg, 23.0));
            for i in 0..n {
                let mut c = pal[0];
                if n1[i] as f64 > 0.5 {
                    c = pal[1];
                }
                if n2[i] as f64 > 0.56 {
                    c = pal[2];
                }
                if n3[i] as f64 > 0.6 && (n1[i] as f64) < 0.55 {
                    c = pal[3];
                }
                set!(i, c);
            }
        }
        "bois" | "tigre" | "marbre" | "pixel" | "hydro" | "galaxie" | "drapeau" | "fibre" | "diamant" | "flammes" | "serpent" | "liquide" | "eclairs" | "leopard" => {
            each_xy!(|x, y, _i| {
                let u = x as f64 / wf;
                let v = y as f64 / hf;
                match theme {
                    "bois" => {
                        let t = 0.5 + 0.5 * (u * 22.0 * scale + turb(6.0 * scale, 3, u, v) * 2.2).sin();
                        let gr = 0.9 + 0.1 * (u * 200.0 * scale).sin();
                        [
                            (cc2[0] + (cc1[0] - cc2[0]) * t) * gr,
                            (cc2[1] + (cc1[1] - cc2[1]) * t) * gr,
                            (cc2[2] + (cc1[2] - cc2[2]) * t) * gr,
                        ]
                    }
                    "tigre" => {
                        let st = (v * 14.0 * scale + (u * 5.0).sin() * 2.2 + turb(4.0 * scale, 2, u, v) * 0.6).sin();
                        if st > 0.4 {
                            cc2
                        } else {
                            cc1
                        }
                    }
                    "marbre" => {
                        let t = 0.5 + 0.5 * ((u * 5.0 * scale + turb(5.0 * scale, 4, u, v) * 1.3) * 3.1416).sin();
                        let c0 = mix3(cc1, cc2, t);
                        let vein = ((u * 9.0 * scale + turb(7.0 * scale, 3, u, v) * 1.6) * 3.1416).sin().abs();
                        let m = cl((vein - 0.9) * 10.0, 0.0, 1.0);
                        mix3(c0, cc3, m)
                    }
                    "pixel" => {
                        let cs = (wf / 48.0 / scale.max(0.2)).floor().max(3.0);
                        let cx = (x as f64 / cs).floor();
                        let cy = (y as f64 / cs).floor();
                        let hsh = to_u32(cx * 374761393.0 + cy * 668265263.0);
                        let xr = (hsh ^ (hsh >> 13)) as i32;
                        let hsh = xr.wrapping_mul(1274126177) as u32;
                        match (hsh >> 16) % 4 {
                            0 => cc1,
                            1 => cc2,
                            2 => cc3,
                            _ => [cc1[0] * 0.4 + 8.0, cc1[1] * 0.4 + 8.0, cc1[2] * 0.4 + 8.0],
                        }
                    }
                    "hydro" => {
                        let a = (u * 30.0 * scale).sin() + (v * 26.0 * scale + turb(5.0 * scale, 3, u, v) * 2.0).sin() + ((u + v) * 18.0 * scale).sin();
                        let t = (a / 3.0) * 0.5 + 0.5;
                        let c0 = mix3(cc1, cc2, t);
                        let acc = cl(((a * 2.3).sin() - 0.8) * 5.0, 0.0, 1.0);
                        mix3(c0, cc3, acc)
                    }
                    "drapeau" => {
                        let band = (u * 3.0).floor().clamp(0.0, 2.0) as usize;
                        [cc1, cc2, cc3][band]
                    }
                    "fibre" => {
                        let k = 0.82 + 0.12 * (v * 300.0 * scale + turb(2.0 * scale, 2, u, v) * 3.0).sin() + 0.06 * (v * 1300.0 * scale).sin();
                        mul3(cc1, k)
                    }
                    "diamant" => {
                        let sc = 10.0 * scale;
                        let px = ((u * sc) % 1.0 + 1.0) % 1.0;
                        let py = ((v * sc + ((u * sc).floor() % 2.0) * 0.5) % 1.0 + 1.0) % 1.0;
                        let dd = (px - 0.5).abs() + (py - 0.5).abs();
                        let edge = cl((0.5 - dd) * 4.0, 0.0, 1.0);
                        mul3(cc1, 0.5 + 0.7 * edge)
                    }
                    "flammes" => {
                        let fr = cl((1.0 - v) + turb(5.0 * scale, 4, u, v) * 0.28 - 0.15, 0.0, 1.0);
                        let yel = [255.0, 230.0, 90.0];
                        let red = if cc2[0] != 0.0 || cc2[1] != 0.0 || cc2[2] != 0.0 { cc2 } else { [200.0, 30.0, 20.0] };
                        let fb = (fr * 1.6).min(1.0);
                        let base = [cc1[0] * (1.0 - fr) + red[0] * fb, cc1[1] * (1.0 - fr) + red[1] * fb, cc1[2] * (1.0 - fr) + red[2] * fb];
                        let hot = cl((fr - 0.62) / 0.38, 0.0, 1.0);
                        mix3(base, yel, hot)
                    }
                    "serpent" => {
                        let sc = 16.0 * scale;
                        let cx = u * sc;
                        let cy = v * sc * 1.6 + ((u * sc).floor() % 2.0) * 0.5;
                        let fx = cx - cx.floor() - 0.5;
                        let fy = cy - cy.floor() - 0.5;
                        let d = (fx * fx + fy * fy).sqrt();
                        let shade = cl(1.1 - d * 2.2, 0.3, 1.1);
                        let edge = cl((d - 0.35) * 6.0, 0.0, 1.0);
                        mix3(mul3(cc1, shade), cc2, edge)
                    }
                    "liquide" => {
                        let nn = turb(5.0 * scale, 4, u, v);
                        let hi = cl(nn.abs() * 1.4, 0.0, 1.0);
                        let c0 = mul3(cc1, 0.55 + 0.5 * hi);
                        let spec = cl(((nn * 3.1416).sin().abs() - 0.7) * 4.0, 0.0, 1.0);
                        [c0[0] + cc3[0] * spec * 0.8, c0[1] + cc3[1] * spec * 0.8, c0[2] + cc3[2] * spec * 0.8]
                    }
                    "eclairs" => {
                        let r = turb(4.0 * scale, 4, u, v).abs();
                        let bolt = cl((0.12 - r) * 14.0, 0.0, 1.0);
                        let amb = 0.5 + 0.3 * (turb(3.0 * scale, 2, u, v) * 0.5 + 0.5);
                        mix3(mul3(cc1, amb), cc3, bolt)
                    }
                    "leopard" => {
                        let n1 = turb(5.0 * scale, 3, u, v) * 0.5 + 0.5;
                        let n2 = turb(9.0 * scale, 2, u, v) * 0.5 + 0.5;
                        let mut c = cc1;
                        if n1 > 0.52 && n1 < 0.72 {
                            c = cc3;
                        }
                        if n2 > 0.66 {
                            c = cc2;
                        }
                        c
                    }
                    _ => {
                        // galaxie
                        let neb = turb(4.0 * scale, 4, u, v) * 0.5 + 0.5;
                        let mut c0 = mix3(cc1, cc2, neb);
                        let glow = cl(turb(7.0 * scale, 3, u, v) * 0.5 + 0.5, 0.0, 1.0);
                        c0 = [c0[0] + cc3[0] * glow * glow * 0.6, c0[1] + cc3[1] * glow * glow * 0.6, c0[2] + cc3[2] * glow * glow * 0.6];
                        let star = cl(((u * 140.0).sin() * (v * 140.0).sin() * ((u + v) * 90.0).sin() - 0.97) * 60.0, 0.0, 1.0);
                        [c0[0] + 255.0 * star, c0[1] + 255.0 * star, c0[2] + 255.0 * star]
                    }
                }
            })
        }
        "holo" => each_xy!(|x, y, _i| {
            let (u, v) = (x as f64 / wf, y as f64 / hf);
            let band = (u * 3.0 + v * 2.0) * scale;
            let hue = ((band + 0.15 * (v * 18.0 * scale).sin()) % 1.0 + 1.0) % 1.0;
            let c = hsv2rgb(hue, 0.55, 1.0);
            let line = 0.85 + 0.15 * ((u + v) * 260.0 * scale).sin();
            mul3(c, 255.0 * line)
        }),
        "nacre" => {
            let nn = fbm(wg, hg, 21.0);
            each_xy!(|x, y, i| {
                let (u, v) = (x as f64 / wf, y as f64 / hf);
                let sh = 0.5 + 0.5 * ((u * 3.0 + v * 2.0) * scale * 3.1416 + nn[i] as f64 * 3.0).sin();
                let hue = ((((u * 0.3 + v * 0.2) * scale + 0.08 * (v * 10.0).sin()) % 1.0) + 1.0) % 1.0;
                let irid = hsv2rgb(hue, 0.18, 1.0);
                let base = [cc1[0] * 0.6 + 150.0, cc1[1] * 0.6 + 150.0, cc1[2] * 0.6 + 150.0];
                let k = 0.7 + 0.3 * sh;
                [
                    (base[0] * 0.6 + irid[0] * 255.0 * 0.4) * k,
                    (base[1] * 0.6 + irid[1] * 255.0 * 0.4) * k,
                    (base[2] * 0.6 + irid[2] * 255.0 * 0.4) * k,
                ]
            })
        }
        "givre" => {
            let (nn, n2) = (fbm(wg, hg, 31.0), fbm(wg, hg, 32.0));
            let ice = [200.0, 220.0, 235.0];
            for i in 0..n {
                let frost = 0.6 + 0.4 * nn[i] as f64;
                let crack = cl((n2[i] as f64 - 0.62) * 6.0, 0.0, 1.0);
                let c = [cc1[0] * 0.3 + ice[0] * 0.7, cc1[1] * 0.3 + ice[1] * 0.7, cc1[2] * 0.3 + ice[2] * 0.7];
                set!(i, [c[0] * frost + 255.0 * crack * 0.5, c[1] * frost + 255.0 * crack * 0.5, c[2] * frost + 255.0 * crack * 0.6]);
            }
        }
        "brosse" => {
            let nn = fbm(wg, hg, 41.0);
            each_xy!(|_x, y, i| {
                let yf = y as f64;
                let streak = 0.8 + 0.2 * (yf * 2.0 + nn[i] as f64 * 6.0).sin() + 0.05 * (yf * 0.5).sin();
                let base = [cc1[0] * 0.5 + 110.0, cc1[1] * 0.5 + 112.0, cc1[2] * 0.5 + 118.0];
                mul3(base, streak)
            })
        }
        "velours" => {
            let nn = fbm(wg, hg, 51.0);
            each_xy!(|_x, y, i| {
                let v = y as f64 / hf;
                let sheen = 0.42 + 0.55 * (v * 3.14159).sin().max(0.0).powf(0.6) + 0.14 * (nn[i] as f64 - 0.5);
                mul3(cc1, sheen)
            })
        }
        "ecailles" => {
            let sc = 14.0 * scale;
            each_xy!(|x, y, _i| {
                let uu = x as f64 / wf * sc;
                let vv = y as f64 / hf * sc * 1.4;
                let row = vv.floor();
                let cx = uu + if row % 2.0 != 0.0 { 0.5 } else { 0.0 };
                let fx = cx - cx.floor() - 0.5;
                let fy = vv - row - 0.5;
                let d = (fx * fx + fy * fy * 1.6).sqrt();
                let shade = cl(1.2 - d * 1.8, 0.35, 1.15);
                let edge = cl((d - 0.34) * 7.0, 0.0, 1.0);
                let hi = cl((0.18 - d) * 5.0, 0.0, 1.0);
                [
                    cc1[0] * shade * (1.0 - edge) + cc2[0] * edge + 255.0 * hi * 0.3,
                    cc1[1] * shade * (1.0 - edge) + cc2[1] * edge + 255.0 * hi * 0.3,
                    cc1[2] * shade * (1.0 - edge) + cc2[2] * edge + 255.0 * hi * 0.3,
                ]
            })
        }
        "marbreor" => {
            let (nn, n2) = (fbm(wg, hg, 61.0), fbm(wg, hg, 62.0));
            let gold = [255.0, 205.0, 90.0];
            each_xy!(|x, _y, i| {
                let u = x as f64 / wf;
                let marb = 0.6 + 0.4 * ((u * 4.0 * scale + nn[i] as f64 * 3.0) * 3.14159).sin();
                let c = [cc1[0] * marb + 30.0 * (1.0 - marb), cc1[1] * marb + 30.0 * (1.0 - marb), cc1[2] * marb + 30.0 * (1.0 - marb)];
                let vein = ((u * 7.0 * scale + n2[i] as f64 * 4.0) * 3.14159).sin().abs();
                let m = cl((vein - 0.88) * 9.0, 0.0, 1.0);
                mix3(c, gold, m)
            })
        }
        "prisme" => {
            let sc = 9.0 * scale;
            each_xy!(|x, y, _i| {
                let gx = x as f64 / wf * sc;
                let gy = y as f64 / hf * sc;
                let (cellx, celly) = (gx.floor(), gy.floor());
                let tri = if (gx - cellx) + (gy - celly) > 1.0 { 1.0 } else { 0.0 };
                let h = (((cellx * 0.13 + celly * 0.21 + tri * 0.07) % 1.0) + 1.0) % 1.0;
                let c = hsv2rgb(h, 0.5, 1.0);
                mul3(c, 255.0 * (0.75 + 0.25 * tri))
            })
        }
        "lave" => {
            let (nn, n2) = (fbm(wg, hg, 71.0), fbm(wg, hg, 72.0));
            let (rock, hot, bright) = ([22.0, 18.0, 16.0], [255.0, 120.0, 20.0], [255.0, 230.0, 120.0]);
            for i in 0..n {
                let e = (nn[i] as f64 - 0.5).abs();
                let crack = cl((0.07 - e) * 14.0, 0.0, 1.0);
                let glow = crack * (0.6 + 0.4 * n2[i] as f64);
                let core = cl((0.03 - e) * 30.0, 0.0, 1.0);
                set!(i, [
                    rock[0] + hot[0] * glow + bright[0] * core * 0.6,
                    rock[1] + hot[1] * glow + bright[1] * core * 0.6,
                    rock[2] + hot[2] * glow + bright[2] * core * 0.6
                ]);
            }
        }
        "circuit" => {
            let sc = 22.0 * scale;
            each_xy!(|x, y, _i| {
                let gx = x as f64 / wf * sc;
                let gy = y as f64 / hf * sc;
                let cx = gx - gx.floor();
                let cy = gy - gy.floor();
                let line = if cx.min(1.0 - cx) < 0.08 || cy.min(1.0 - cy) < 0.08 { 1.0 } else { 0.0 };
                let hh = ((gx.floor() * 73.0 + gy.floor() * 131.0) % 7.0 + 7.0) % 7.0;
                let on = if hh < 4.0 { line } else { 0.0 };
                let node = if cx > 0.4 && cx < 0.6 && cy > 0.4 && cy < 0.6 && hh == 0.0 { 1.0 } else { 0.0 };
                let g = (on * 0.8f64).max(node);
                let base = [cc1[0] * 0.18 + 8.0, cc1[1] * 0.18 + 8.0, cc1[2] * 0.18 + 8.0];
                [base[0] + cc2[0] * g, base[1] + cc2[1] * g, base[2] + cc2[2] * g]
            })
        }
        "damier" => {
            let sc = (8.0 * scale).round().max(2.0);
            each_xy!(|x, y, _i| {
                let cx = (x as f64 / (wf / sc)).floor();
                let cy = (y as f64 / (hf / sc)).floor();
                if (cx + cy) % 2.0 != 0.0 {
                    cc1
                } else {
                    cc2
                }
            })
        }
        "fissure" => {
            let nn = fbm(wg, hg, 81.0);
            for i in 0..n {
                let e = (nn[i] as f64 - 0.5).abs();
                let crack = cl((0.05 - e) * 18.0, 0.0, 1.0);
                set!(i, mul3(cc1, 1.0 - crack * 0.85));
            }
        }
        // ===== v107 : nouveaux styles (port exact de themeCol) =====
        "hexa" => {
            let sc = 14.0 * scale;
            let ry = 1.7320508075688772;
            each_xy!(|x, y, _i| {
                let (u, v) = (x as f64 / wf, y as f64 / hf);
                let (px, py) = (u * sc, v * sc);
                let ax = px - px.floor() - 0.5;
                let ay = py - ry * (py / ry).floor() - ry / 2.0;
                let (bx0, by0) = (px - 0.5, py - ry / 2.0);
                let bx = bx0 - bx0.floor() - 0.5;
                let by = by0 - ry * (by0 / ry).floor() - ry / 2.0;
                let g = if ax * ax + ay * ay < bx * bx + by * by { [ax, ay] } else { [bx, by] };
                let d = (g[0].abs() * 0.5 + g[1].abs() * 0.8660254037844386).max(g[0].abs());
                let e = 0.5 - d;
                let ln = c01((0.07 - e) / 0.03);
                let k = 0.7 + 0.6 * e;
                lim(mx([cc1[0] * k, cc1[1] * k, cc1[2] * k], cc2, ln))
            })
        }
        "vague" => each_xy!(|x, y, _i| {
            let (u, v) = (x as f64 / wf, y as f64 / hf);
            let s = v * 10.0 * scale + (u * TAU * 2.0 * scale).sin() * 0.35;
            let w = 0.5 + 0.5 * (s * TAU).sin();
            let c = mx(cc1, cc2, w);
            let hl = w.powi(14) * 70.0;
            lim([c[0] + hl, c[1] + hl, c[2] + hl])
        }),
        "ondes" => each_xy!(|x, y, _i| {
            let (u, v) = (x as f64 / wf, y as f64 / hf);
            let (dx, dy) = (u - 0.5, v - 0.5);
            let d = (dx * dx + dy * dy).sqrt() * 28.0 * scale;
            let w = 0.5 + 0.5 * d.cos();
            mx(cc1, cc2, w * w * w)
        }),
        "zigzag" => each_xy!(|x, y, _i| {
            let (u, v) = (x as f64 / wf, y as f64 / hf);
            let sc = 10.0 * scale;
            let s = v * sc + (fr(u * sc) - 0.5).abs() * 2.0;
            if s.floor().rem_euclid(2.0) != 0.0 {
                cc2
            } else {
                cc1
            }
        }),
        "pois" => each_xy!(|x, y, _i| {
            let (u, v) = (x as f64 / wf, y as f64 / hf);
            let sc = 16.0 * scale;
            let (cx, cy) = (fr(u * sc) - 0.5, fr(v * sc) - 0.5);
            let r = (cx * cx + cy * cy).sqrt();
            mx(cc1, cc2, c01((0.3 - r) / 0.05))
        }),
        "glitch" => each_xy!(|x, y, _i| {
            let (u, v) = (x as f64 / wf, y as f64 / hf);
            let b = (v * 40.0 * scale).floor();
            let hv = hs(b, 1.0);
            let off = if hv > 0.7 { (hs(b, 2.0) - 0.5) * 0.3 } else { 0.0 };
            let uu = u + off;
            let mut c = cc1;
            if hv > 0.45 {
                let blk = hs((uu * 10.0 * scale).floor(), b + 7.0);
                if blk > 0.62 {
                    c = cc2;
                } else if blk < 0.16 {
                    c = cc3;
                }
            }
            let k = if fr(v * 180.0) > 0.5 { 1.0 } else { 0.82 };
            [c[0] * k, c[1] * k, c[2] * k]
        }),
        "aurore" => each_xy!(|x, y, _i| {
            let (u, v) = (x as f64 / wf, y as f64 / hf);
            let sh = 0.7 + 0.3 * (u * 80.0 * scale).sin();
            let a1 = (-((v - 0.35 - 0.12 * (u * TAU * 1.5 * scale + 0.8).sin()) * 8.0).powi(2)).exp();
            let a2 = (-((v - 0.62 - 0.1 * (u * TAU * 2.3 * scale + 2.0).sin()) * 9.0).powi(2)).exp();
            let mut o = [0.0; 3];
            for k in 0..3 {
                o[k] = cc1[k] * 0.15 + cc2[k] * a1 * sh + cc3[k] * a2 * sh * 0.8;
            }
            lim(o)
        }),
        "synthwave" => each_xy!(|x, y, _i| {
            let (u, v) = (x as f64 / wf, y as f64 / hf);
            if v < 0.55 {
                let (dx, dy) = (u - 0.5, v - 0.36);
                let r = (dx * dx + dy * dy).sqrt();
                if r < 0.17 && !(v > 0.36 && fr(v * 40.0) < 0.3) {
                    cc3
                } else {
                    mx(cc1, cc2, v / 0.55)
                }
            } else {
                let d = (v - 0.55) / 0.45;
                let zz = 1.0 / (d + 0.03);
                let hl = if fr(zz * 0.5 * scale) < 0.08 { 1.0 } else { 0.0 };
                let vl = if fr((u - 0.5) * zz * 1.2 * scale + 0.5) < 0.06 { 1.0 } else { 0.0 };
                mx([cc1[0] * 0.12, cc1[1] * 0.12, cc1[2] * 0.12], cc3, f64::max(hl, vl) * c01(d * 3.0))
            }
        }),        "image" if img.is_some() => {
            let r = img.unwrap().resize_lanczos(wg, hg);
            for i in 0..n {
                set!(i, [r.data[i * 4] as f64, r.data[i * 4 + 1] as f64, r.data[i * 4 + 2] as f64]);
            }
        }
        _ => {
            for i in 0..n {
                set!(i, cc1);
            }
        }
    }
    out
}

// ------------------------------------------------------------------ texture de base
/// Texture d'origine + luminance (comme st.base de l'aperçu).
pub struct Base {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
    pub l: Vec<f32>,
    pub mean: f64,
}
impl Base {
    pub fn new(img: &Rgba) -> Base {
        let n = img.w * img.h;
        let mut l = vec![0f32; n];
        let (mut s, mut cnt) = (0f64, 0usize);
        for i in 0..n {
            let v = (img.data[i * 4] as f64 + img.data[i * 4 + 1] as f64 + img.data[i * 4 + 2] as f64) / 765.0;
            l[i] = v as f32;
            if v > 0.02 {
                s += v;
                cnt += 1;
            }
        }
        let mean = (if cnt > 0 { s / cnt as f64 } else { 0.5 }).max(0.05);
        Base { w: img.w, h: img.h, rgba: img.data.clone(), l, mean }
    }
}

#[derive(Clone, Default)]
pub struct Skin {
    pub theme: String,
    pub theme2: String,
    pub mix: f64,
    pub c1: String,
    pub c2: String,
    pub c3: String,
    pub detail: f64,
    pub scale: f64,
}
impl Skin {
    pub fn active(&self) -> bool {
        !self.theme.is_empty() && self.theme != "aucun"
    }
}

/// Skin appliqué sur la texture (skinnedBase).
pub fn skinned(b: &Base, sk: &Skin, img: Option<&Rgba>) -> Vec<u8> {
    if !sk.active() || (sk.theme == "image" && img.is_none()) {
        return b.rgba.clone();
    }
    let sharp = matches!(sk.theme.as_str(), "pixel" | "diamant" | "drapeau" | "fibre" | "tigre");
    let cap = if sharp { 2048 } else { 1024 };
    let wg = b.w.min(cap);
    let hg = b.h.min(cap);
    let mut col = theme_col(&sk.theme, wg, hg, &sk.c1, &sk.c2, &sk.c3, sk.scale, img);
    if !sk.theme2.is_empty() && sk.theme2 != "aucun" && sk.theme2 != "image" && sk.mix > 0.0 {
        let col2 = theme_col(&sk.theme2, wg, hg, &sk.c1, &sk.c2, &sk.c3, sk.scale, img);
        let m = sk.mix.clamp(0.0, 1.0);
        for (a, b2) in col.iter_mut().zip(col2.iter()) {
            *a = (*a as f64 * (1.0 - m) + *b2 as f64 * m) as f32;
        }
    }
    let mut out = b.rgba.clone();
    let d = sk.detail;
    let sx = wg as f64 / b.w as f64;
    let sy = hg as f64 / b.h as f64;
    for y in 0..b.h {
        let gy = ((y as f64 * sy) as usize).min(hg - 1);
        for x in 0..b.w {
            let i = y * b.w + x;
            let gi = (gy * wg + ((x as f64 * sx) as usize).min(wg - 1)) * 3;
            let sh = (1.0 - d) + d * (b.l[i] as f64 / b.mean).max(0.15).min(1.8);
            out[i * 4] = c8(col[gi] as f64 * sh);
            out[i * 4 + 1] = c8(col[gi + 1] as f64 * sh);
            out[i * 4 + 2] = c8(col[gi + 2] as f64 * sh);
        }
    }
    out
}

/// Médiane de luminance sous un masque (paintMed).
fn paint_med(b: &Base, mask: &[bool]) -> f64 {
    let mut hist = [0u32; 256];
    let mut sn = 0u64;
    for (i, &m) in mask.iter().enumerate() {
        if m {
            hist[((b.l[i] as f64 * 255.0).round() as usize).min(255)] += 1;
            sn += 1;
        }
    }
    let mut acc = 0u64;
    for (j, &c) in hist.iter().enumerate() {
        acc += c as u64;
        if acc * 2 >= sn {
            return j as f64 / 255.0;
        }
    }
    0.0
}

/// Zone de couleur (applyPaints, pour une zone).
pub fn apply_paint(out: &mut [u8], b: &Base, mask: &[bool], color: &str, detail: f64, glow: bool) {
    let col = hex_or(color, "#ff0000");
    let mr = paint_med(b, mask) + 0.03;
    for (i, &m) in mask.iter().enumerate() {
        if !m {
            continue;
        }
        let r = (b.l[i] as f64 + 0.03) / mr;
        if glow {
            let sh = r.max(0.6).min(1.1);
            let g = 1.16 * (0.88 + 0.2 * sh);
            out[i * 4] = c8((col[0] * g).min(255.0));
            out[i * 4 + 1] = c8((col[1] * g).min(255.0));
            out[i * 4 + 2] = c8((col[2] * g).min(255.0));
        } else {
            let k = (1.0 - detail) + detail * r.max(0.15).min(1.8);
            out[i * 4] = c8(col[0] * k);
            out[i * 4 + 1] = c8(col[1] * k);
            out[i * 4 + 2] = c8(col[2] * k);
        }
    }
}

/// Arme vieillie (agePass). amt 0..1.
pub fn age_pass(out: &mut [u8], w: usize, h: usize, amt: f64, seed: f64) {
    if amt <= 0.0 {
        return;
    }
    let refm = w.max(h) as f64;
    let wn = ValueNoise::new(seed);
    let gn = ValueNoise::new(seed + 131.0);
    let mut r = Rng::new((to_u32(seed * 2654435761.0) as f64) + 7.0);
    let thr = 0.1 + amt * 0.62;
    for y in 0..h {
        for x in 0..w {
            let k = (y * w + x) * 4;
            if out[k + 3] < 8 {
                continue;
            }
            let lum = (0.299 * out[k] as f64 + 0.587 * out[k + 1] as f64 + 0.114 * out[k + 2] as f64) / 255.0;
            let g = gn.get(x as f64 / refm * 1.5, y as f64 / refm * 1.5, false);
            let grime = 1.0 - 0.18 * amt * (g - 0.4).max(0.0) / 0.6;
            out[k] = c8(out[k] as f64 * grime);
            out[k + 1] = c8(out[k + 1] as f64 * grime);
            out[k + 2] = c8(out[k + 2] as f64 * grime);
            let m = wn.get(x as f64 / refm * 2.2, y as f64 / refm * 2.2, true);
            if m < thr {
                let s = ((thr - m) / thr.max(0.001) * 1.15).min(1.0);
                let sl = 0.5 + 0.55 * lum;
                let (mr, mg, mb) = (160.0 * sl, 165.0 * sl, 172.0 * sl);
                out[k] = c8(out[k] as f64 * (1.0 - s) + mr * s);
                out[k + 1] = c8(out[k + 1] as f64 * (1.0 - s) + mg * s);
                out[k + 2] = c8(out[k + 2] as f64 * (1.0 - s) + mb * s);
            }
        }
    }
    let ns = (amt * 42.0).round() as usize;
    let lw = (refm / 900.0).max(0.7);
    for _ in 0..ns {
        let x0 = r.next() * w as f64;
        let y0 = r.next() * h as f64;
        let an = (r.next() - 0.5) * 1.1 + if r.next() < 0.5 { 0.0 } else { PI };
        let len = refm * (0.04 + r.next() * 0.3);
        let (dx, dy) = (an.cos(), an.sin());
        let br = 0.5 + r.next() * 0.5;
        let mut t = 0.0;
        while t < len {
            let cx = x0 + dx * t;
            let cy = y0 + dy * t;
            let ww = lw * (1.0 - (t / len - 0.5).abs() * 1.3);
            if ww > 0.0 {
                for oy in -2i64..=2 {
                    for ox in -2i64..=2 {
                        let px = (cx + ox as f64).round_js();
                        let py = (cy + oy as f64).round_js();
                        if px < 0 || py < 0 || px >= w as i64 || py >= h as i64 {
                            continue;
                        }
                        let k = (py as usize * w + px as usize) * 4;
                        if out[k + 3] < 8 {
                            continue;
                        }
                        let dd = ((px as f64 - cx) * dy - (py as f64 - cy) * dx).abs();
                        let a = (ww - dd).max(0.0).min(1.0) * br * 0.8;
                        let sv = 205.0;
                        out[k] = c8(out[k] as f64 * (1.0 - a) + sv * a);
                        out[k + 1] = c8(out[k + 1] as f64 * (1.0 - a) + (sv + 6.0) * a);
                        out[k + 2] = c8(out[k + 2] as f64 * (1.0 - a) + (sv + 14.0) * a);
                    }
                }
            }
            t += 0.5;
        }
    }
}

trait RoundJs {
    fn round_js(self) -> i64;
}
impl RoundJs for f64 {
    /// Math.round de JavaScript (moitié vers +∞).
    fn round_js(self) -> i64 {
        (self + 0.5).floor() as i64
    }
}

fn blend_px(b: f64, t: f64, m: &str) -> f64 {
    match m {
        "mul" => b * t / 255.0,
        "ovl" => {
            if b < 128.0 {
                2.0 * b * t / 255.0
            } else {
                255.0 - 2.0 * (255.0 - b) * (255.0 - t) / 255.0
            }
        }
        "scr" => 255.0 - (255.0 - b) * (255.0 - t) / 255.0,
        "add" => (b + t).min(255.0),
        "eng" => (b + (t - 128.0) * 1.3).max(0.0).min(255.0),
        _ => t,
    }
}

/// Pose un sticker (applyDecals). `layer` = RGBA (0..255) à la taille de la texture.
pub fn apply_decal(out: &mut [u8], b: &Base, layer: &[f32], mode: &str, relief: f64) {
    let mr = b.mean + 0.03;
    let fast = mode == "normal" && relief == 0.0;
    let n = b.w * b.h;
    for q in 0..n {
        let i = q * 4;
        let a = layer[i + 3];
        if a <= 0.0 {
            continue;
        }
        let f = a as f64 / 255.0;
        if fast {
            if a >= 255.0 {
                out[i] = c8(layer[i] as f64);
                out[i + 1] = c8(layer[i + 1] as f64);
                out[i + 2] = c8(layer[i + 2] as f64);
            } else {
                let g = 1.0 - f;
                for c in 0..3 {
                    out[i + c] = c8(out[i + c] as f64 * g + layer[i + c] as f64 * f);
                }
            }
            continue;
        }
        let k = if relief != 0.0 { (1.0 - relief) + relief * ((b.l[q] as f64 + 0.03) / mr).max(0.15).min(1.8) } else { 1.0 };
        for c in 0..3 {
            let bb = out[i + c] as f64;
            out[i + c] = c8(bb * (1.0 - f) + blend_px(bb, (layer[i + c] as f64 * k).min(255.0), mode) * f);
        }
    }
}
