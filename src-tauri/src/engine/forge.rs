//! Cœur du moteur : lit/écrit .rpf et .ydr, cuit les skins, ajoute texte 3D / pendentifs / objets
//! (port de forge.py). Les textures suivent EXACTEMENT l'aperçu (theme.rs) : skin → couleurs → usure → stickers.
use super::dxt;
use super::glyphs::{self, P2};
use super::hashes::joaat;
use super::img::{self, Rgba};
use super::meshio;
use super::rpf::{self, Kind};
use super::shapes;
use super::theme::{self, Base, Skin};
use super::toy::{self, add, cross, dot, norm, scale, sub, Part, M3, V3};
use super::ydr::{self, R};
use super::{ferr, FResult, ForgeError};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::f64::consts::PI;
use std::path::PathBuf;
use std::sync::Arc;

const D: u64 = 0x5000_0000;
const OPEN: u32 = 0x4E45_504F;

const TEX_TPL: &str = "000000000100000000000000000000000000000000000000000000000000000000000000000000006027035000000000010080000000000000000000000000000000402000000000000000000000000000080008010000084458543500010000000000000000000000000000000000000000806000000000000000000000000000000000000000000000000000000000";
const DICT_TPL: &str = "00000000010000000000000000000000000000000000000001000000000000007027035000000000030003000000000000260350000000000300030000000000";
const EM_SHADER: &str = "f0de0550000000006954248f0000000007000080d00010010333189d0000000001ff0000000000010000000000000000";
const EM_BLOCK: &str = "0002000000000000c02103500000000001a500000000000060df05500000000001a400000000000070df05500000000001a300000000000080df05500000000001a200000000000090df05500000000001a1000000000000a0df05500000000001a0000000000000b0df0550000000000000803f00000000000000000000803f0000803f0000000000000000000000000000000000000000000000000000000000008041000000000000000000000000000000000000803f00000000000000000000803f000000000000000000000000712bfef1f2548a94067443e95da3204648edeb5e90c154ba1efc9bd7000000000000000000000000000000000000000000000000000000000000000000000000";
const EM_PP: u64 = 1342562032;
const EM_CNT: usize = 7;

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap_or(0)).collect()
}

fn h_diff() -> u32 {
    joaat("DiffuseSampler")
}
fn h_refl() -> u32 {
    joaat("reflectivePower")
}
fn h_bumpi() -> u32 {
    joaat("Bumpiness")
}
fn h_emis() -> u32 {
    joaat("emissiveMultiplier")
}
fn h_speci() -> u32 {
    joaat("specularIntensityMult")
}
fn h_specf() -> u32 {
    joaat("specularFalloffMult")
}

fn finish(name: &str) -> Option<f64> {
    match name {
        "mat" => Some(0.0),
        "satine" => Some(0.25),
        "brillant" => Some(0.8),
        "miroir" => Some(1.8),
        _ => None,
    }
}

// ------------------------------------------------------------------ options JSON
fn oget<'a>(o: &'a Value, k: &str) -> Option<&'a Value> {
    o.get(k).filter(|v| !v.is_null())
}
fn onum(o: &Value, k: &str, d: f64) -> f64 {
    match oget(o, k) {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(d),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(d),
        Some(Value::Bool(b)) => *b as i32 as f64,
        _ => d,
    }
}
fn ostr(o: &Value, k: &str, d: &str) -> String {
    match oget(o, k) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => d.to_string(),
    }
}
/// Vérité « à la Python » (absent -> défaut).
fn obool(o: &Value, k: &str, d: bool) -> bool {
    match o.get(k) {
        None => d,
        Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().map(|x| x != 0.0).unwrap_or(false),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(m)) => !m.is_empty(),
    }
}
fn val_f64(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => s.trim().parse().unwrap_or(0.0),
        _ => 0.0,
    }
}
fn ovec3(o: &Value, k: &str) -> Option<V3> {
    let a = oget(o, k)?.as_array()?;
    if a.is_empty() {
        return None;
    }
    Some([a.first().map(val_f64).unwrap_or(0.0), a.get(1).map(val_f64).unwrap_or(0.0), a.get(2).map(val_f64).unwrap_or(0.0)])
}

fn hx(c: &str) -> [u8; 3] {
    let v = theme::hex_or(c, "#d8d8e0");
    [v[0] as u8, v[1] as u8, v[2] as u8]
}

// ------------------------------------------------------------------ archives
pub struct Node {
    pub data: Vec<u8>,
    pub name: String,
    pub entries: Vec<rpf::Entry>,
    pub children: BTreeMap<usize, Node>,
}

pub struct Drawable {
    pub path: Vec<usize>,
    pub idx: usize,
    pub name: String,
    pub bytes: Vec<u8>,
}

fn inflate_raw(b: &[u8]) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut out = vec![];
    flate2::read::DeflateDecoder::new(b).read_to_end(&mut out).ok()?;
    Some(out)
}

fn slice(d: &[u8], off: usize, len: usize) -> &[u8] {
    let a = off.min(d.len());
    let b = off.saturating_add(len).min(d.len());
    &d[a..b]
}

impl Node {
    pub fn new(data: Vec<u8>, name: &str) -> FResult<Node> {
        if data.len() < 16 || &data[..4] != b"7FPR" {
            return ferr("Ce n'est pas une archive RPF7 (GTA V).");
        }
        let enc = u32::from_le_bytes(data[12..16].try_into().unwrap());
        if enc != OPEN && enc != 0 {
            return ferr("Cette archive est chiffrée par le jeu. Ouvre-la dans OpenIV, exporte le .ydr de l'arme et importe-le ici.");
        }
        let entries = rpf::read(&data)?;
        let mut children = BTreeMap::new();
        for e in &entries {
            if e.kind == Kind::File && e.name.to_lowercase().ends_with(".rpf") {
                let len = if e.cs != 0 { e.cs } else { e.a as usize };
                let mut sub = slice(&data, e.off, len).to_vec();
                if e.cs != 0 {
                    if let Some(d) = inflate_raw(&sub) {
                        sub = d;
                    }
                }
                if sub.len() >= 4 && &sub[..4] == b"7FPR" {
                    children.insert(e.index, Node::new(sub, &e.name)?);
                }
            }
        }
        Ok(Node { data, name: name.to_string(), entries, children })
    }

    pub fn drawables(&self, path: &[usize]) -> Vec<Drawable> {
        let mut out = vec![];
        for e in &self.entries {
            if e.kind == Kind::Res && e.name.to_lowercase().ends_with(".ydr") {
                out.push(Drawable { path: path.to_vec(), idx: e.index, name: e.name.clone(), bytes: slice(&self.data, e.off, rpf::res_len(&self.data, e)).to_vec() });
            }
        }
        for (idx, ch) in &self.children {
            let mut p = path.to_vec();
            p.push(*idx);
            out.extend(ch.drawables(&p));
        }
        out
    }

    /// Ressources .ytd (chemin, index, nom en minuscules, octets).
    pub fn ytds(&self, path: &[usize], out: &mut Vec<(Vec<usize>, usize, String, Vec<u8>)>) {
        for e in &self.entries {
            if e.kind == Kind::Res && e.name.to_lowercase().ends_with(".ytd") {
                out.push((path.to_vec(), e.index, e.name.to_lowercase(), slice(&self.data, e.off, rpf::res_len(&self.data, e)).to_vec()));
            }
        }
        for (idx, ch) in &self.children {
            let mut p = path.to_vec();
            p.push(*idx);
            ch.ytds(&p, out);
        }
    }

    pub fn rebuild(&self, repl: &HashMap<(Vec<usize>, usize), Vec<u8>>, path: &[usize]) -> FResult<Vec<u8>> {
        let mut mine: HashMap<usize, Vec<u8>> = HashMap::new();
        for ((p, i), b) in repl {
            if p.as_slice() == path {
                mine.insert(*i, b.clone());
            }
        }
        for (idx, ch) in &self.children {
            let mut cp = path.to_vec();
            cp.push(*idx);
            if repl.keys().any(|(p, _)| p.len() >= cp.len() && p[..cp.len()] == cp[..]) {
                mine.insert(*idx, ch.rebuild(repl, &cp)?);
            }
        }
        if mine.is_empty() {
            Ok(self.data.clone())
        } else {
            rpf::rebuild(&self.data, &mine)
        }
    }
}

/// (racine ou None, modèles).
pub fn open_file(data: &[u8], name: &str) -> FResult<(Option<Node>, Vec<Drawable>)> {
    if data.len() >= 4 && &data[..4] == b"7FPR" {
        let root = Node::new(data.to_vec(), name)?;
        let ds = root.drawables(&[]);
        if ds.is_empty() {
            return ferr("Aucun modèle d'arme (.ydr) trouvé dans cette archive.");
        }
        return Ok((Some(root), ds));
    }
    if data.len() >= 4 && &data[..4] == b"RSC7" {
        return Ok((None, vec![Drawable { path: vec![], idx: 0, name: name.to_string(), bytes: data.to_vec() }]));
    }
    ferr("Format non reconnu. Importe un .rpf (replace) ou un .ydr.")
}

// ------------------------------------------------------------------ lecture du modèle
const SHADER_NAMES: &[&str] = &[
    "default", "normal", "normal_spec", "spec", "emissive", "emissivestrong", "normal_spec_reflect", "weapon_normal_spec_palette",
    "weapon_normal_spec_tnt", "weapon_normal_spec_detail_palette", "weapon_normal_spec_detail_tnt", "weapon_normal_spec_cutout_palette",
    "weapon_emissive_tnt", "weapon_emissivestrong_alpha", "weapon_normal_spec_alpha", "normal_spec_alpha", "cutout", "alpha", "normal_alpha",
    "normal_spec_cutout", "normal_spec_detail", "glass", "glass_spec",
];
const TYPE_SIZE: [usize; 16] = [2, 4, 4, 8, 4, 8, 12, 16, 4, 4, 4, 2, 4, 4, 4, 4];

pub struct Shader {
    pub ptr: u64,
    pub hash: u32,
    pub name: String,
    /// (hash du paramètre, type, pointeur) dans l'ordre (doublons fusionnés comme un dict Python)
    pub params: Vec<(u32, u8, u64)>,
}
impl Shader {
    pub fn get(&self, h: u32) -> Option<(u8, u64)> {
        self.params.iter().find(|p| p.0 == h).map(|p| (p.1, p.2))
    }
}

type Comps = [Option<(usize, u32)>; 16];

fn decl(r: &R, info: u64) -> FResult<(u32, Comps, usize)> {
    let flags = r.u32(info, 0)?;
    let types = r.u32(info, 8)? as u64 | ((r.u32(info, 12)? as u64) << 32);
    let mut comps: Comps = [None; 16];
    let mut off = 0;
    for c in 0..16 {
        if (flags >> c) & 1 == 1 {
            let t = ((types >> (c * 4)) & 15) as u32;
            comps[c] = Some((off, t));
            off += TYPE_SIZE[t as usize];
        }
    }
    Ok((flags, comps, off))
}

pub fn shaders(r: &R) -> FResult<Vec<Shader>> {
    let sg = r.u64(D, 0x10)?;
    let shp = r.u64(sg, 0x10)?;
    let n = r.u16(sg, 0x18)? as usize;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let sh = r.u64(shp, i * 8)?;
        let pp = r.u64(sh, 0)?;
        let h = r.u32(sh, 8)?;
        let cnt = r.u8(sh, 0x10)? as usize;
        let mut ents = vec![];
        let mut ds = 0;
        for k in 0..cnt {
            let t = r.u8(pp, k * 16)?;
            let p = r.u64(pp, k * 16 + 8)?;
            ents.push((t, p));
            ds += t as usize * 16;
        }
        let ho = cnt * 16 + ds;
        let mut params: Vec<(u32, u8, u64)> = vec![];
        for (k, (t, p)) in ents.into_iter().enumerate() {
            let ph = r.u32(pp, ho + k * 4)?;
            if let Some(e) = params.iter_mut().find(|e| e.0 == ph) {
                e.1 = t;
                e.2 = p;
            } else {
                params.push((ph, t, p));
            }
        }
        let name = SHADER_NAMES.iter().find(|n| joaat(n) == h).map(|s| s.to_string()).unwrap_or_else(|| format!("{:#x}", h));
        out.push(Shader { ptr: sh, hash: h, name, params });
    }
    Ok(out)
}

pub fn tex_name(r: &R, tp: u64) -> Option<String> {
    if tp >> 28 != 5 {
        return None;
    }
    r.cstr(r.u64(tp, 0x28).ok()?).ok()
}

fn half(h: u16) -> f64 {
    let s = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let e = ((h >> 10) & 0x1F) as i32;
    let m = (h & 0x3FF) as f64;
    s * if e == 0 {
        m * 2f64.powi(-24)
    } else if e == 31 {
        if m == 0.0 {
            f64::INFINITY
        } else {
            f64::NAN
        }
    } else {
        (1.0 + m / 1024.0) * 2f64.powi(e - 15)
    }
}

pub struct Geom {
    pub ptr: u64,
    pub tris: usize,
    pub shader: usize,
    pub p: Vec<V3>,
    pub idx: Vec<[usize; 3]>,
    pub uv: Option<Vec<[f64; 2]>>,
}

pub fn geoms(r: &R) -> FResult<(u64, Vec<Geom>)> {
    let lod = r.u64(D, 0x50)?;
    if lod == 0 {
        return ferr("Aucun modèle 3D trouvé dans ce fichier.");
    }
    let mo = r.u64(r.u64(lod, 0)?, 0)?;
    let gp = r.u64(mo, 8)?;
    let gc = r.u16(mo, 0x10)? as usize;
    let smp = r.u64(mo, 0x20)?;
    let mut gs = vec![];
    for i in 0..gc {
        let ge = r.u64(gp, i * 8)?;
        let vb = r.u64(ge, 0x18)?;
        let ib = r.u64(ge, 0x38)?;
        let mut vd = r.u64(vb, 0x10)?;
        if vd == 0 {
            vd = r.u64(vb, 0x20)?;
        }
        let vc = r.u32(vb, 0x18)? as usize;
        let st = r.u16(vb, 8)? as usize;
        let (_, comps, _) = decl(r, r.u64(vb, 0x30)?)?;
        let mut p = vec![];
        let mut uv = None;
        if vc > 0 && (matches!(comps[0], Some((_, 6))) || comps[6].is_some()) {
            let raw = r.raw(vd, 0, vc * st)?;
            let f = |o: usize| f32::from_le_bytes(raw[o..o + 4].try_into().unwrap()) as f64;
            if let Some((o0, 6)) = comps[0] {
                p = (0..vc).map(|k| [f(k * st + o0), f(k * st + o0 + 4), f(k * st + o0 + 8)]).collect();
            }
            match comps[6] {
                Some((o6, 5)) => uv = Some((0..vc).map(|k| [f(k * st + o6), f(k * st + o6 + 4)]).collect()),
                Some((o6, 1)) => {
                    let hh = |o: usize| half(u16::from_le_bytes([raw[o], raw[o + 1]]));
                    uv = Some((0..vc).map(|k| [hh(k * st + o6), hh(k * st + o6 + 2)]).collect())
                }
                _ => {}
            }
        }
        let ic = r.u32(ib, 8)? as usize;
        let ip = r.u64(ib, 0x10)?;
        let mut idx = vec![];
        if ic > 0 && ip != 0 {
            let raw = r.raw(ip, 0, ic * 2)?;
            let u = |k: usize| u16::from_le_bytes([raw[k * 2], raw[k * 2 + 1]]) as usize;
            idx = (0..ic / 3).map(|t| [u(t * 3), u(t * 3 + 1), u(t * 3 + 2)]).collect();
        }
        gs.push(Geom { ptr: ge, tris: ic / 3, shader: r.u16(smp, i * 2)? as usize, p, idx, uv });
    }
    Ok((mo, gs))
}

fn r4(x: f64) -> f64 {
    (x * 1e4).round_ties_even() / 1e4
}

pub fn describe(ydr_bytes: &[u8]) -> FResult<Value> {
    let r = ydr::load(ydr_bytes)?;
    let shs = shaders(&r)?;
    let (_, gs) = geoms(&r)?;
    let mut parts = vec![];
    let mut mn = [f64::MAX; 3];
    let mut mx = [f64::MIN; 3];
    let mut any = false;
    for (i, g) in gs.iter().enumerate() {
        let sh = shs.get(g.shader);
        let mut tex: Option<String> = None;
        if let Some(sh) = sh {
            if let Some((_, p)) = sh.get(h_diff()) {
                tex = tex_name(&r, p);
            }
        }
        parts.push(json!({"index": i, "triangles": g.tris, "shader": sh.map(|s| s.name.clone()).unwrap_or_else(|| "?".into()), "texture": tex}));
        for p in &g.p {
            any = true;
            for k in 0..3 {
                mn[k] = mn[k].min(p[k]);
                mx[k] = mx[k].max(p[k]);
            }
        }
    }
    if !any {
        mn = [0.0; 3];
        mx = [0.0; 3];
    }
    Ok(json!({"parts": parts, "bbox": [[r4(mn[0]), r4(mn[1]), r4(mn[2])], [r4(mx[0]), r4(mx[1]), r4(mx[2])]]}))
}

// ------------------------------------------------------------------ textures
pub fn has_data(r: &R, tp: u64) -> bool {
    match r.u64(tp, 0x70) {
        Ok(dp) => dp >> 28 == 6 && r.valid(dp),
        Err(_) => false,
    }
}

struct TexInfo {
    w: usize,
    h: usize,
    fmt: u32,
    lv: usize,
    dp: u64,
}

fn tex_info(r: &R, tp: u64) -> Option<TexInfo> {
    if !has_data(r, tp) {
        return None;
    }
    let w = r.u16(tp, 0x50).ok()? as usize;
    let h = r.u16(tp, 0x52).ok()? as usize;
    let fmt = r.u32(tp, 0x58).ok()?;
    let lv = r.u8(tp, 0x5D).ok()? as usize;
    let dp = r.u64(tp, 0x70).ok()?;
    if w < 32 || h < 32 || dp == 0 {
        return None;
    }
    let fcc = fmt.to_le_bytes();
    if &fcc != b"DXT1" && &fcc != b"DXT5" && fmt != 21 {
        return None;
    }
    Some(TexInfo { w, h, fmt, lv, dp })
}

pub fn tex_get(r: &R, tp: u64) -> Option<Rgba> {
    let t = tex_info(r, tp)?;
    let fcc = t.fmt.to_le_bytes();
    let n = if &fcc == b"DXT1" {
        (t.w / 4) * (t.h / 4) * 8
    } else if &fcc == b"DXT5" {
        (t.w / 4) * (t.h / 4) * 16
    } else {
        t.w * t.h * 4
    };
    let data = r.raw(t.dp, 0, n).ok()?;
    dxt::decode(data, t.w, t.h, &fcc, t.fmt)
}

fn seg_room(r: &R, p: u64) -> usize {
    let a = (p & 0x0FFF_FFFF) as usize;
    let len = if p >> 28 == 6 { r.gfx.len() } else { r.sys.len() };
    len.saturating_sub(a)
}

fn bgra_levels(img: &Rgba, lv: usize) -> Vec<u8> {
    let mut out = vec![];
    let mut im = img.clone();
    for _ in 0..lv {
        out.extend_from_slice(&im.bgra());
        im = im.resize_lanczos((im.w / 2).max(1), (im.h / 2).max(1));
    }
    out
}

pub fn tex_put(r: &mut R, tp: u64, rgba: &Rgba) -> FResult<()> {
    let w = r.u16(tp, 0x50)? as usize;
    let h = r.u16(tp, 0x52)? as usize;
    let fmt = r.u32(tp, 0x58)?;
    let lv = r.u8(tp, 0x5D)? as usize;
    let dp = r.u64(tp, 0x70)?;
    let fcc = fmt.to_le_bytes();
    let img = if rgba.w != w || rgba.h != h { rgba.resize_lanczos(w, h) } else { rgba.clone() };
    let mut enc = if &fcc == b"DXT1" || &fcc == b"DXT5" { dxt::encode_mips(&img, &fcc == b"DXT5", lv) } else { bgra_levels(&img, lv) };
    let room = seg_room(r, dp);
    enc.truncate(room);
    r.write(dp, 0, &enc)
}

// ------------------------------------------------------------------ « Alléger la replace »
/// Taille en octets d'un niveau de texture (None = format non géré).
fn level_bytes(fmt: u32, w: usize, h: usize) -> Option<usize> {
    let (bw, bh) = ((w + 3) / 4, (h + 3) / 4);
    match &fmt.to_le_bytes() {
        b"DXT1" | b"ATI1" => Some(bw * bh * 8),
        b"DXT3" | b"DXT5" | b"ATI2" | b"BC7 " => Some(bw * bh * 16),
        _ if fmt == 21 => Some(w * h * 4),
        _ => None,
    }
}

/// Réduit une texture à `max` px maximum en sautant ses plus grands niveaux de mipmap :
/// le niveau suivant (déjà dans le fichier, celui que le jeu affiche de loin) devient la texture.
/// Les octets libérés sont mis à zéro, la compression du .rpf les fait disparaître.
fn shrink_tex(r: &mut R, tp: u64, max: usize) -> FResult<bool> {
    if !has_data(r, tp) {
        return Ok(false);
    }
    let (mut w, mut h) = (r.u16(tp, 0x50)? as usize, r.u16(tp, 0x52)? as usize);
    let fmt = r.u32(tp, 0x58)?;
    let mut lv = r.u8(tp, 0x5D)? as usize;
    let mut stride = r.u16(tp, 0x56)? as usize;
    let mut dp = r.u64(tp, 0x70)?;
    let mut done = false;
    while w.max(h) > max && lv > 1 && w.min(h) >= 32 {
        let n = match level_bytes(fmt, w, h) {
            Some(n) if n <= seg_room(r, dp) => n,
            _ => break,
        };
        r.write(dp, 0, &vec![0u8; n])?;
        dp += n as u64;
        w /= 2;
        h /= 2;
        stride = (stride / 2).max(1);
        lv -= 1;
        done = true;
    }
    if done {
        r.w_u16(tp, 0x50, w as u16)?;
        r.w_u16(tp, 0x52, h as u16)?;
        r.w_u16(tp, 0x56, stride as u16)?;
        r.write(tp, 0x5D, &[lv as u8])?;
        r.w_u64(tp, 0x70, dp)?;
    }
    Ok(done)
}

/// Allège toutes les textures d'un .ydr (textures intégrées) ou d'un .ytd. Renvoie (fichier, nb réduites).
fn shrink_file(by: &[u8], max: usize, is_ytd: bool) -> FResult<(Vec<u8>, usize)> {
    let mut r = ydr::load(by)?;
    let mut tps: Vec<u64> = vec![];
    if is_ytd {
        let n0 = r.u16(D, 0x38)? as usize;
        let lst = r.u64(D, 0x30)?;
        for i in 0..n0 {
            tps.push(r.u64(lst, i * 8)?);
        }
    } else {
        for sh in shaders(&r)? {
            for &(_, t, p) in &sh.params {
                if t == 0 && p != 0 && p >> 28 == 5 && !tps.contains(&p) {
                    tps.push(p);
                }
            }
        }
    }
    let mut n = 0;
    for tp in tps {
        if shrink_tex(&mut r, tp, max)? {
            n += 1;
        }
    }
    Ok(if n > 0 { (r.save(), n) } else { (by.to_vec(), 0) })
}

/// Textures lisibles d'un .ytd (nom, image).
pub fn ytd_textures(by: &[u8]) -> FResult<Vec<(String, Rgba)>> {
    let r = ydr::load(by)?;
    let n = r.u16(D, 0x38)? as usize;
    let lst = r.u64(D, 0x30)?;
    let mut out = vec![];
    for i in 0..n {
        let t = r.u64(lst, i * 8)?;
        let nm = tex_name(&r, t).unwrap_or_else(|| format!("texture_{}", i));
        if let Some(im) = tex_get(&r, t) {
            out.push((nm, im));
        }
    }
    Ok(out)
}

pub fn ytd_names(by: &[u8]) -> FResult<Vec<String>> {
    let r = ydr::load(by)?;
    let n = r.u16(D, 0x38)? as usize;
    let lst = r.u64(D, 0x30)?;
    (0..n).map(|i| Ok(tex_name(&r, r.u64(lst, i * 8)?).unwrap_or_default())).collect()
}

// ------------------------------------------------------------------ calques (masques / stickers)
/// Masque de zone (PNG blanc/noir) au format w×h (gris > 127, voisin le plus proche).
fn mask_at(m: &Rgba, w: usize, h: usize) -> Vec<bool> {
    let lum = |i: usize| -> u32 {
        let p = &m.data[i * 4..i * 4 + 4];
        (p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000
    };
    let mut out = vec![false; w * h];
    for y in 0..h {
        let sy = (((y as f64 + 0.5) * m.h as f64 / h as f64) as usize).min(m.h - 1);
        for x in 0..w {
            let sx = (((x as f64 + 0.5) * m.w as f64 / w as f64) as usize).min(m.w - 1);
            out[y * w + x] = lum(sy * m.w + sx) > 127;
        }
    }
    out
}

#[derive(Clone)]
struct PaintOp {
    mask: String,
    color: String,
    detail: f64,
    glow: bool,
}
#[derive(Clone)]
struct DecalOp {
    layer: String,
    mode: String,
    relief: f64,
}

/// Ce qu'il faut faire sur une texture (même ordre que l'aperçu).
#[derive(Clone, Default)]
pub struct TexOps {
    skin: Option<Skin>,
    paints: Vec<PaintOp>,
    age: Option<(f64, f64)>,
    decals: Vec<DecalOp>,
    /// relief peint dans la texture couleur (armes sans normal map) : (force, creuser)
    bake: Option<(f64, bool)>,
}
impl TexOps {
    fn is_empty(&self) -> bool {
        self.skin.is_none() && self.paints.is_empty() && self.age.is_none() && self.decals.is_empty() && self.bake.is_none()
    }
    fn colors(&self) -> bool {
        self.skin.is_some() || !self.paints.is_empty() || self.age.is_some() || !self.decals.is_empty() || self.bake.is_some()
    }
    fn merge(&mut self, o: &TexOps) {
        if o.skin.is_some() {
            self.skin = o.skin.clone();
        }
        if !o.paints.is_empty() {
            self.paints = o.paints.clone();
        }
        if o.age.is_some() {
            self.age = o.age;
        }
        if !o.decals.is_empty() {
            self.decals = o.decals.clone();
        }
        if o.bake.is_some() {
            self.bake = o.bake;
        }
    }
}

pub type FontFn<'a> = &'a (dyn Fn(&str) -> Option<Arc<Vec<u8>>> + Sync);

pub struct Ctx<'a> {
    /// police par nom de fichier
    pub font: FontFn<'a>,
    /// image du skin « image »
    pub image: Option<&'a Rgba>,
    /// objets importés : id -> fichier
    pub objects: &'a HashMap<String, PathBuf>,
    /// masques et stickers déjà décodés : id -> image
    pub layers: &'a HashMap<String, Rgba>,
}

fn run_ops(orig: &Rgba, ops: &TexOps, ctx: &Ctx) -> Rgba {
    let b = Base::new(orig);
    let mut out = match &ops.skin {
        Some(sk) => theme::skinned(&b, sk, ctx.image),
        None => b.rgba.clone(),
    };
    for p in &ops.paints {
        if let Some(m) = ctx.layers.get(&p.mask) {
            let mk = mask_at(m, b.w, b.h);
            theme::apply_paint(&mut out, &b, &mk, &p.color, p.detail, p.glow);
        }
    }
    if let Some((amt, seed)) = ops.age {
        theme::age_pass(&mut out, b.w, b.h, amt, seed);
    }
    for d in &ops.decals {
        if let Some(l) = ctx.layers.get(&d.layer) {
            let lay = img::decal_layer(l, b.w, b.h);
            theme::apply_decal(&mut out, &b, &lay, &d.mode, d.relief);
        }
    }
    if let Some((amt, inv)) = ops.bake {
        relief_bake(&mut out, b.w, b.h, amt, inv);
    }
    Rgba { w: b.w, h: b.h, data: out }
}

/// « Relief 3D » : la luminosité de la texture couleur (skin + images) devient du relief
/// dans la normal map de l'arme, mélangé au relief d'origine.
/// luminosité floutée (flou carré séparable de rayon `rad`)
fn lum_blur(d: &[u8], w: usize, h: usize, rad: usize) -> Vec<f32> {
    let n = w * h;
    let mut l = vec![0f32; n];
    for q in 0..n {
        let i = q * 4;
        l[q] = (0.299 * d[i] as f32 + 0.587 * d[i + 1] as f32 + 0.114 * d[i + 2] as f32) / 255.0;
    }
    let win = (2 * rad + 1) as f32;
    let mut t = vec![0f32; n];
    for y in 0..h {
        for x in 0..w {
            let mut s = 0f32;
            for k in 0..=2 * rad {
                let xx = (x as i64 + k as i64 - rad as i64).clamp(0, w as i64 - 1) as usize;
                s += l[y * w + xx];
            }
            t[y * w + x] = s / win;
        }
    }
    for y in 0..h {
        for x in 0..w {
            let mut s = 0f32;
            for k in 0..=2 * rad {
                let yy = (y as i64 + k as i64 - rad as i64).clamp(0, h as i64 - 1) as usize;
                s += t[yy * w + x];
            }
            l[y * w + x] = s / win;
        }
    }
    l
}

/// relief « peint » : ombres et lumières des motifs calculées dans la texture couleur
/// (même calcul que reliefBake dans l'aperçu)
fn relief_bake(out: &mut [u8], w: usize, h: usize, amt: f64, inv: bool) {
    if w < 3 || h < 3 {
        return;
    }
    let rad = ((w as f64 / 512.0 * 1.5).round() as usize).max(1);
    let b = lum_blur(out, w, h, rad);
    let k = (amt * 6.0) as f32 * if inv { -1.0 } else { 1.0 };
    let (lx, ly, lz) = (-0.55f32, -0.55f32, 0.63f32);
    let r = rad as i64;
    for y in 0..h {
        let ym = (y as i64 - r).max(0) as usize * w;
        let yp = (y as i64 + r).min(h as i64 - 1) as usize * w;
        for x in 0..w {
            let xm = (x as i64 - r).max(0) as usize;
            let xp = (x as i64 + r).min(w as i64 - 1) as usize;
            let nx = -(b[y * w + xp] - b[y * w + xm]) * 0.5 * k;
            let ny = -(b[yp + x] - b[ym + x]) * 0.5 * k;
            let ln = (nx * nx + ny * ny + 1.0).sqrt();
            let sh = ((nx * lx + ny * ly + lz) / ln / lz).clamp(0.25, 1.9);
            let sp = ((sh - 1.0).max(0.0) * 0.9).powf(1.5) * 255.0 * 0.35;
            let i = (y * w + x) * 4;
            for c in 0..3 {
                out[i + c] = (out[i + c] as f32 * sh + sp).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// Décode les masques / stickers utilisés par les options.
pub fn load_layers(opts: &Value, paths: &HashMap<String, PathBuf>) -> HashMap<String, Rgba> {
    let mut ids = vec![];
    if let Some(a) = opts.get("paint").and_then(|x| x.as_array()) {
        ids.extend(a.iter().map(|p| ostr(p, "mask", "")));
    }
    if let Some(a) = opts.get("decals").and_then(|x| x.as_array()) {
        ids.extend(a.iter().map(|p| ostr(p, "layer", "")));
    }
    if let Some(a) = opts.get("objects").and_then(|x| x.as_array()) {
        ids.extend(a.iter().filter(|o| ostr(o, "shape", "") == "@img3d").map(|o| ostr(o, "layer", "")));
    }
    let mut out = HashMap::new();
    for id in ids {
        if out.contains_key(&id) {
            continue;
        }
        if let Some(p) = paths.get(&id) {
            if let Some(im) = std::fs::read(p).ok().and_then(|b| Rgba::decode(&b)) {
                out.insert(id, im);
            }
        }
    }
    out
}

fn parse_skin(o: &Value) -> Skin {
    Skin {
        theme: ostr(o, "theme", "aucun"),
        theme2: ostr(o, "theme2", ""),
        mix: onum(o, "mix", 0.0),
        c1: ostr(o, "c1", "#ff2030"),
        c2: ostr(o, "c2", "#2040ff"),
        c3: ostr(o, "c3", "#20c060"),
        detail: onum(o, "detail", 0.6),
        scale: onum(o, "scale", 1.0),
    }
}

// ------------------------------------------------------------------ textures à créer
#[derive(Clone)]
pub enum TexSrc {
    Color([u8; 3]),
    Image(Rgba),
}

fn levels(src: &TexSrc) -> (Vec<Vec<u8>>, usize) {
    match src {
        TexSrc::Image(im) => {
            let mut lv = vec![];
            let mut s = im.w;
            while s >= 1 {
                lv.push(im.resize_lanczos(s, s).bgra());
                s /= 2;
            }
            (lv, im.w)
        }
        TexSrc::Color(c) => {
            let mut lv = vec![];
            let mut s = 8;
            while s >= 1 {
                lv.push([c[2], c[1], c[0], 255].repeat(s * s));
                s /= 2;
            }
            (lv, 8)
        }
    }
}

fn total(lv: &[Vec<u8>]) -> usize {
    lv.iter().map(|l| l.len()).sum()
}

/// Image flottante (0-255) -> Rgba opaque (troncature comme astype(uint8)).
fn img_from_f(w: usize, h: usize, f: &[f64]) -> Rgba {
    let mut data = vec![255u8; w * h * 4];
    for i in 0..w * h {
        for c in 0..3 {
            data[i * 4 + c] = f[i * 3 + c].clamp(0.0, 255.0) as u8;
        }
    }
    Rgba { w, h, data }
}

// ------------------------------------------------------------------ pendentifs
fn link(c: V3, i: usize, r_: f64, t: f64) -> Part {
    let mut p = toy::torus_full(c, r_, t, i % 2 != 0, 14, 6);
    for v in p.v.iter_mut() {
        *v = [c[0] + (v[0] - c[0]), c[1] + (v[1] - c[1]), c[2] + (v[2] - c[2]) * 1.35];
    }
    p
}

fn tube(pts: &[V3], r: f64, nv: usize) -> Part {
    let n = pts.len();
    let mut v = vec![];
    let mut nn = vec![];
    let mut idx = vec![];
    for (k, &p) in pts.iter().enumerate() {
        let mut d = sub(pts[(k + 1).min(n - 1)], pts[k.saturating_sub(1)]);
        d = scale(d, 1.0 / norm(d));
        let mut u = cross(d, [1.0, 0.0, 0.0]);
        u = scale(u, 1.0 / (norm(u) + 1e-12));
        let w = cross(d, u);
        for j in 0..nv {
            let a = 2.0 * PI * j as f64 / nv as f64;
            let nr = add(scale(u, a.cos()), scale(w, a.sin()));
            v.push(add(p, scale(nr, r)));
            nn.push(nr);
        }
    }
    for k in 0..n - 1 {
        for j in 0..nv {
            let p = (k * nv + j) as u32;
            let q = (k * nv + (j + 1) % nv) as u32;
            let nv = nv as u32;
            idx.extend_from_slice(&[p, p + nv, q, q, p + nv, q + nv]);
        }
    }
    Part::new(v, nn, idx)
}

/// Polygone (u, v) extrudé sur Y entre y0 et y1, posé en (cx + u, y, cz + v).
fn extrude_y(poly: &[P2], y0: f64, y1: f64, cx: f64, cz: f64) -> Part {
    let mut p = poly.to_vec();
    if glyphs::area(&p) < 0.0 {
        p.reverse();
    }
    let tris = glyphs::earclip(&p);
    let mut v = vec![];
    let mut nn = vec![];
    let mut idx: Vec<u32> = vec![];
    for (y, s) in [(y0, -1.0), (y1, 1.0)] {
        let b = v.len() as u32;
        for q in &p {
            v.push([cx + q[0], y, cz + q[1]]);
            nn.push([0.0, s, 0.0]);
        }
        for t in &tris {
            idx.extend(t.iter().map(|&i| b + i as u32));
        }
    }
    for k in 0..p.len() {
        let (a, b) = (p[k], p[(k + 1) % p.len()]);
        let e = [b[0] - a[0], b[1] - a[1]];
        let l = e[1].hypot(-e[0]) + 1e-12;
        let n2 = [e[1] / l, -e[0] / l];
        let nr = [n2[0], 0.0, n2[1]];
        let b0 = v.len() as u32;
        for q in [a, b] {
            for y in [y0, y1] {
                v.push([cx + q[0], y, cz + q[1]]);
                nn.push(nr);
            }
        }
        idx.extend_from_slice(&[b0, b0 + 1, b0 + 2, b0 + 1, b0 + 3, b0 + 2]);
    }
    Part::new(v, nn, idx)
}

fn linspace(a: f64, b: f64, n: usize) -> Vec<f64> {
    (0..n).map(|k| a + (b - a) * k as f64 / (n - 1).max(1) as f64).collect()
}

fn rot_part(p: Part, m: &M3, c: V3) -> Part {
    let v = p.v.iter().map(|&x| add(toy::mv(m, sub(x, c)), c)).collect();
    let n = p.n.iter().map(|&x| toy::mv(m, x)).collect();
    Part { v, n, uv: p.uv, i: p.i }
}

fn bbox2(polys: &[&[P2]]) -> ([f64; 2], [f64; 2]) {
    let mut mn = [f64::MAX; 2];
    let mut mx = [f64::MIN; 2];
    for p in polys {
        for q in p.iter() {
            for k in 0..2 {
                mn[k] = mn[k].min(q[k]);
                mx[k] = mx[k].max(q[k]);
            }
        }
    }
    (mn, mx)
}

type PendantOut = Vec<(TexSrc, Vec<Part>, f64)>;

fn pendant_parts(kind: &str, a: V3, side_y: f64, o: &Value, font: Option<&[u8]>) -> FResult<PendantOut> {
    let c1 = ostr(o, "c1", "#e8b83c");
    let c2 = ostr(o, "c2", "#141418");
    let c3 = ostr(o, "c3", "#d0202e");
    let links = onum(o, "links", 4.0);
    let size = onum(o, "size", 1.0);
    let col = |c: &str| TexSrc::Color(hx(c));
    match kind {
        "chaine" | "chaine_fine" => {
            let fine = kind == "chaine_fine";
            let f = if fine { 0.65 } else { 1.0 };
            let n = links as i64 as usize * if fine { 2 } else { 1 } + 2;
            let pitch = 0.0052 * 0.75 * f;
            let mut metal: Vec<Part> = (0..n).map(|i| link([a[0], 0.0, a[2] - 0.0018 * f - i as f64 * pitch], i, 0.0021 * f, 0.0007 * f)).collect();
            let zb = a[2] - 0.0018 * f - (n - 1) as f64 * pitch - 0.0034 * f;
            metal.push(toy::torus_full([a[0], 0.0, zb], 0.0024 * f, 0.0007 * f, n % 2 != 0, 16, 6));
            Ok(vec![(col(&c1), metal, 0.85)])
        }
        "cordon" => {
            let xa = a[0];
            let l = 0.010 + 0.004 * links;
            let p0 = [xa, side_y + 0.0005, a[2] - 0.0015];
            let p1 = [xa, side_y - 0.0015, a[2] - 0.0015 - l];
            let pts: Vec<V3> = linspace(0.0, 1.0, 22).into_iter().map(|s| add(add(p0, scale(sub(p1, p0), s)), [0.0005 * (s * PI).sin(), -0.0010 * (s * PI).sin(), 0.0])).collect();
            let cord = vec![
                tube(&pts, 0.00055, 8),
                toy::torus_full([xa, side_y + 0.0002, a[2] - 0.0012], 0.0018, 0.0006, true, 14, 6),
                toy::superellipsoid(sub(p1, [0.0, 0.0, 0.0004]), [0.0012, 0.0012, 0.0012], 1.0, 1.0, 10, 8, None),
            ];
            Ok(vec![(col(&ostr(o, "cordon", &c3)), cord, 0.5)])
        }
        "L1" => {
            let n = links as i64 as usize;
            let pitch = 0.0052 * 0.75;
            let mut metal: Vec<Part> = (0..n).map(|i| link([a[0], 0.0, a[2] - 0.0018 - i as f64 * pitch], i, 0.0021, 0.0007)).collect();
            let ztop = a[2] - 0.0018 - (n as f64 - 1.0) * pitch - 0.0028;
            let mut txt = ostr(o, "text", "L1");
            if txt.is_empty() {
                txt = "L1".into();
            }
            let font = font.ok_or_else(|| ForgeError("Police du pendentif introuvable.".into()))?;
            let groups = glyphs::glyph_polys(&txt, font, 0.0, 0.0);
            if groups.is_empty() {
                return ferr("Cette police ne contient pas ces lettres.");
            }
            let outers: Vec<&[P2]> = groups.iter().map(|g| g.0.as_slice()).collect();
            let (mn, mx) = bbox2(&outers);
            let hh = 0.022 * size;
            let sc = hh / (mx[1] - mn[1]);
            let cu = [(mn[0] + mx[0]) / 2.0, (mn[1] + mx[1]) / 2.0];
            let cz = ztop - hh / 2.0 - 0.0008;
            let mut face = vec![];
            let mut edge = vec![];
            for (o_, hs) in &groups {
                let poly = if hs.is_empty() { o_.clone() } else { glyphs::bridge(o_, hs) };
                let q: Vec<P2> = poly.iter().map(|p| [(p[0] - cu[0]) * sc, (p[1] - cu[1]) * sc]).collect();
                edge.push(extrude_y(&q, -0.0016, 0.0016, a[0], cz));
                for sgn in [-1.0, 1.0] {
                    let qq: Vec<P2> = if sgn > 0.0 { q.iter().map(|p| [-p[0], p[1]]).collect() } else { q.clone() };
                    let (y0, y1) = if sgn > 0.0 { (0.0016, 0.0019) } else { (-0.0019, -0.0016) };
                    face.push(extrude_y(&qq, y0, y1, a[0], cz));
                }
            }
            metal.push(toy::torus_full([a[0], 0.0, ztop + 0.0002], 0.0018, 0.0006, false, 14, 6));
            Ok(vec![(col(&c1), metal, 0.85), (col(&c1), face, 0.6), (col(&c2), edge, 0.4)])
        }
        "drapeau" => {
            let (w, hh, t) = (0.030 * size, 0.020 * size, 0.0005);
            let xa = a[0];
            let yh = side_y - 0.0035;
            let zt = a[2] - 0.016 - 0.004 * links / 4.0;
            let zl = zt - hh;
            let p0 = [xa, side_y + 0.0005, a[2] - 0.0015];
            let p1 = [xa, yh - 0.0016, zt + 0.0002];
            let pts: Vec<V3> = linspace(0.0, 1.0, 18).into_iter().map(|s| add(add(p0, scale(sub(p1, p0), s)), [0.0006 * (s * PI).sin(), -0.0012 * (s * PI).sin(), 0.0])).collect();
            let cord = vec![
                tube(&pts, 0.00055, 8),
                toy::superellipsoid([xa, yh - 0.0016, zt + 0.0001], [0.0011, 0.0011, 0.0011], 1.0, 1.0, 10, 8, None),
                toy::torus_full([xa, side_y + 0.0002, a[2] - 0.0012], 0.0018, 0.0006, true, 14, 6),
            ];
            let g = |u: f64, zz: f64| 0.0026 * (u / w * 2.0 * PI * 1.05).sin() * (u / w * 0.7 + 0.3) + 0.0004 * ((zz - zl) / hh * PI * 2.0).sin();
            let panel = |u0: f64, u1: f64| -> Part {
                let (nu, nv) = (12usize, 10usize);
                let mut v = vec![];
                let mut idx: Vec<u32> = vec![];
                for side in [-1.0f64, 1.0] {
                    let b0 = v.len();
                    for i in 0..=nv {
                        let zz = zl + hh * i as f64 / nv as f64;
                        for j in 0..=nu {
                            let u = u0 + (u1 - u0) * j as f64 / nu as f64;
                            v.push([xa + g(u, zz) + side * t, yh - 0.0016 - u, zz]);
                        }
                    }
                    for i in 0..nv {
                        for j in 0..nu {
                            let p = (b0 + i * (nu + 1) + j) as u32;
                            let q = p + nu as u32 + 1;
                            if side > 0.0 {
                                idx.extend_from_slice(&[p, p + 1, q, p + 1, q + 1, q]);
                            } else {
                                idx.extend_from_slice(&[p, q, p + 1, p + 1, q, q + 1]);
                            }
                        }
                    }
                }
                let n = toy::normals(&v, &idx);
                Part::new(v, n, idx)
            };
            let bands: Vec<Part> = (0..3).map(|k| panel(k as f64 * w / 3.0, (k + 1) as f64 * w / 3.0)).collect();
            let cc = ostr(o, "cordon", &c3);
            let mut it = bands.into_iter();
            Ok(vec![
                (col(&cc), cord, 0.6),
                (col(&c1), vec![it.next().unwrap()], 0.35),
                (col(&c2), vec![it.next().unwrap()], 0.35),
                (col(&c3), vec![it.next().unwrap()], 0.35),
            ])
        }
        "couronne" => {
            let n = links as i64 as usize;
            let pitch = 0.0052 * 0.75;
            let mut gold: Vec<Part> = (0..n).map(|i| link([a[0], 0.0, a[2] - 0.0018 - i as f64 * pitch], i, 0.0021, 0.0007)).collect();
            let rr = 0.0105 * size;
            let hh = 0.0085 * size;
            let top = a[2] - 0.0018 - (n as f64 - 1.0) * pitch - 0.0028;
            let ctop = top - rr;
            let cz = ctop - hh;
            let c = [a[0], 0.0, cz];
            let rx = toy::rot('x', PI / 2.0);
            let hring = |cc: V3, r1: f64, r2: f64| rot_part(toy::torus_full(cc, r1, r2, false, 40, 10), &rx, cc);
            let band = |cc: V3, r1: f64, t: f64, h: f64| -> Part {
                let nseg = 48;
                let mut v = vec![];
                let mut nn = vec![];
                let mut idx: Vec<u32> = vec![];
                for (rad, sg) in [(r1 + t / 2.0, 1.0), (r1 - t / 2.0, -1.0)] {
                    let b0 = v.len() as u32;
                    for i in 0..=nseg {
                        let an = 2.0 * PI * i as f64 / nseg as f64;
                        let d = [an.cos(), an.sin(), 0.0];
                        v.push(add(cc, scale(d, rad)));
                        v.push(add(add(cc, scale(d, rad)), [0.0, 0.0, h]));
                        nn.push(scale(d, sg));
                        nn.push(scale(d, sg));
                    }
                    for i in 0..nseg as u32 {
                        let k = b0 + 2 * i;
                        if sg > 0.0 {
                            idx.extend_from_slice(&[k, k + 2, k + 1, k + 1, k + 2, k + 3]);
                        } else {
                            idx.extend_from_slice(&[k, k + 1, k + 2, k + 1, k + 3, k + 2]);
                        }
                    }
                }
                Part::new(v, nn, idx)
            };
            gold.push(band(c, rr, 0.0018, hh));
            gold.push(hring(c, rr, 0.0015));
            gold.push(hring(add(c, [0.0, 0.0, hh]), rr, 0.0012));
            gold.push(toy::torus([a[0], 0.0, ctop], rr * 0.95, 0.0011, false, 0.0, PI, 26, 8));
            for k in 0..6 {
                let an = 2.0 * PI * k as f64 / 6.0 + PI / 6.0;
                let d = [an.cos(), an.sin(), 0.0];
                let base = add(add(c, scale(d, rr)), [0.0, 0.0, hh]);
                let tip = add(add(base, scale(d, 0.0015)), [0.0, 0.0, 0.0075]);
                let mid = scale(add(base, tip), 0.5);
                let mut ax = sub(tip, base);
                let lx = norm(ax);
                ax = scale(ax, 1.0 / lx);
                let rt = toy::mm(&toy::rot('z', an), &toy::rot('y', ax[0].hypot(ax[1]).atan2(ax[2])));
                gold.push(toy::superellipsoid(mid, [0.0026, 0.0016, lx / 2.0], 1.0, 1.6, 14, 10, Some(&rt)));
                gold.push(toy::superellipsoid(add(tip, [0.0, 0.0, 0.0012]), [0.0016, 0.0016, 0.0016], 1.0, 1.0, 10, 8, None));
            }
            let mut ruby = vec![];
            let mut saph = vec![];
            for k in 0..6 {
                let an = 2.0 * PI * k as f64 / 6.0;
                let d = [an.cos(), an.sin(), 0.0];
                let rz = toy::rot('z', an);
                let p = toy::superellipsoid(add(add(c, scale(d, rr + 0.0011)), [0.0, 0.0, hh / 2.0]), [0.0012, 0.0022, 0.0022], 1.0, 1.0, 12, 8, Some(&rz));
                if k % 2 == 0 {
                    ruby.push(p)
                } else {
                    saph.push(p)
                }
            }
            Ok(vec![(col(&c1), gold, 0.8), (col(&c3), ruby, 0.9), (col(&c2), saph, 0.9)])
        }
        _ => Ok(vec![]),
    }
}

// ------------------------------------------------------------------ texte 3D
pub struct TextGeom {
    faces: Vec<Part>,
    sides: Vec<Part>,
    face: [u8; 3],
    side: [u8; 3],
    emis: f64,
    refl: f64,
    face_tex: Option<Rgba>,
}

fn text_motif(motif: &str, c1: &str, c2: &str) -> Option<Rgba> {
    let n = 32usize;
    let a = theme::hex(c1);
    let b = theme::hex(c2);
    let lin = |k: usize| k as f64 / (n - 1) as f64;
    let mut f = vec![0f64; n * n * 3];
    for yi in 0..n {
        for xi in 0..n {
            let (x, y) = (lin(xi), lin(yi));
            let px: [f64; 3] = match motif {
                "degrade_v" => [a[0] * (1.0 - y) + b[0] * y, a[1] * (1.0 - y) + b[1] * y, a[2] * (1.0 - y) + b[2] * y],
                "degrade_h" => [a[0] * (1.0 - x) + b[0] * x, a[1] * (1.0 - x) + b[1] * x, a[2] * (1.0 - x) + b[2] * x],
                "arcenciel" => {
                    let c = theme::hsv2rgb(x * 0.85, 0.9, 1.0);
                    [c[0] * 255.0, c[1] * 255.0, c[2] * 255.0]
                }
                "or" | "chrome" | "or_rose" => {
                    let (hi, mid, lo): ([f64; 3], [f64; 3], [f64; 3]) = match motif {
                        "or" => ([255.0, 236.0, 150.0], [196.0, 140.0, 30.0], [120.0, 75.0, 10.0]),
                        "chrome" => ([255.0, 255.0, 255.0], [170.0, 178.0, 190.0], [70.0, 75.0, 85.0]),
                        _ => ([255.0, 215.0, 200.0], [215.0, 140.0, 120.0], [130.0, 70.0, 60.0]),
                    };
                    let t = (y * PI * 2.6 + 0.4).sin() * 0.5 + 0.5;
                    let mut o = [0.0; 3];
                    for k in 0..3 {
                        o[k] = if t > 0.5 { mid[k] + (hi[k] - mid[k]) * (t - 0.5) * 2.0 } else { lo[k] + (mid[k] - lo[k]) * t * 2.0 };
                    }
                    o
                }
                "rayures" => {
                    if ((x + y) * 6.0).floor() as i64 % 2 == 0 {
                        a
                    } else {
                        b
                    }
                }                // ===== v107 : nouveaux effets de texte =====
                "flammes" => [255.0 - 60.0 * y * y, 230.0 * (1.0 - y) + 20.0, 80.0 * (1.0 - y)],
                "lave" => {
                    let t = ((x * 9.0 + y * 7.0).sin() * (x * 4.0 - y * 11.0).cos()) * 0.5 + 0.5;
                    [180.0 + 75.0 * t, 20.0 + 180.0 * t * t, 40.0 * t * t * t]
                }
                "glace" => {
                    let t = ((x * 3.0 + y * 5.0) * PI).sin() * 0.5 + 0.5;
                    [90.0 + 120.0 * t, 170.0 + 75.0 * t, 230.0 + 25.0 * t]
                }
                "holo" => {
                    let h = x * 0.6 + y * 0.4;
                    let c = theme::hsv2rgb(h - h.floor(), 0.45, 1.0);
                    [c[0] * 255.0, c[1] * 255.0, c[2] * 255.0]
                }
                "toxique" => [170.0 - 130.0 * y, 255.0 - 135.0 * y, 40.0 - 30.0 * y],
                "galaxie" => {
                    let hsh = |p: f64, q: f64| {
                        let v = (p * 12.9898 + q * 78.233).sin() * 43758.5453;
                        v - v.floor()
                    };
                    if hsh(xi as f64, yi as f64) > 0.93 {
                        [255.0, 255.0, 255.0]
                    } else {
                        [30.0 + 90.0 * x, 10.0 + 30.0 * y, 60.0 + 140.0 * x]
                    }
                }
                "damier" => {
                    if ((x * 6.0).floor() + (y * 6.0).floor()) as i64 % 2 == 0 {
                        a
                    } else {
                        b
                    }
                }
                "camo" => {
                    let v = ((x * 5.0).floor() * 12.9898 + (y * 5.0).floor() * 78.233).sin() * 43758.5453;
                    let v = v - v.floor();
                    if v < 0.36 {
                        a
                    } else if v < 0.7 {
                        b
                    } else {
                        [(a[0] + b[0]) * 0.3, (a[1] + b[1]) * 0.3, (a[2] + b[2]) * 0.3]
                    }
                }
                _ => return None,
            };
            let i = (yi * n + xi) * 3;
            f[i..i + 3].copy_from_slice(&px);
        }
    }
    Some(img_from_f(n, n, &f))
}

fn text_geom(o: &Value, font: &[u8], pm: &[V3]) -> FResult<Option<TextGeom>> {
    let txt = ostr(o, "text", "").trim().to_string();
    if txt.is_empty() {
        return Ok(None);
    }
    let simplify = obool(o, "simplify", true);
    let groups = glyphs::glyph_polys(&txt, font, if simplify { 0.0025 } else { 0.0 }, 0.00025);
    if groups.is_empty() {
        return ferr("Cette police ne contient pas ces lettres.");
    }
    let outers: Vec<&[P2]> = groups.iter().map(|g| g.0.as_slice()).collect();
    let (mn, mx) = bbox2(&outers);
    let height = onum(o, "height", 3.0) / 100.0;
    let thick = onum(o, "thick", 4.5) / 1000.0;
    let xmin = pm.iter().map(|p| p[0]).fold(f64::MAX, f64::min);
    let xmax = pm.iter().map(|p| p[0]).fold(f64::MIN, f64::max);
    let l = xmax - xmin;
    let bx = xmin + l * onum(o, "pos", 0.30);
    let tol = 0.006f64.max(l * 0.03);
    let near_top = pm.iter().filter(|p| (p[0] - bx).abs() < tol).map(|p| p[2]).fold(f64::MIN, f64::max);
    let top = if near_top > f64::MIN { near_top } else { pm.iter().map(|p| p[2]).fold(f64::MIN, f64::max) };
    let bz = top - 0.002 + onum(o, "up", 0.0) / 100.0;
    let sc = height / (mx[1] - mn[1]);
    let cu = (mn[0] + mx[0]) / 2.0;
    let to3 = |u: f64, v: f64, x: f64| -> V3 { [bx + x, -(u - cu) * sc, bz + (v - mn[1]) * sc] };
    let mut faces = vec![];
    let mut sides = vec![];
    for (o_, hs) in &groups {
        let poly = if hs.is_empty() { o_.clone() } else { glyphs::bridge(o_, hs) };
        let tris = glyphs::earclip(&poly);
        let ii: Vec<u32> = tris.iter().flat_map(|t| t.iter().map(|&i| i as u32)).collect();
        for sgn in [-1.0, 1.0] {
            let v: Vec<V3> = poly.iter().map(|p| to3(p[0], p[1], sgn * thick / 2.0)).collect();
            let n = vec![[sgn, 0.0, 0.0]; v.len()];
            faces.push(Part::new(v, n, ii.clone()));
        }
        let mut loops: Vec<&Vec<P2>> = vec![o_];
        loops.extend(hs.iter());
        for lp in loops {
            let mut v = vec![];
            let mut nn = vec![];
            let mut ii: Vec<u32> = vec![];
            for k in 0..lp.len() {
                let (a, b) = (lp[k], lp[(k + 1) % lp.len()]);
                let e = [b[0] - a[0], b[1] - a[1]];
                let ln = e[1].hypot(e[0]);
                if ln < 1e-9 {
                    continue;
                }
                let n2 = [e[1] / ln, -e[0] / ln];
                let nr = [0.0, -n2[0], n2[1]];
                let b0 = v.len() as u32;
                for q in [a, b] {
                    for x in [-thick / 2.0, thick / 2.0] {
                        v.push(to3(q[0], q[1], x));
                        nn.push(nr);
                    }
                }
                ii.extend_from_slice(&[b0, b0 + 1, b0 + 2, b0 + 1, b0 + 3, b0 + 2]);
            }
            sides.push(Part::new(v, nn, ii));
        }
    }
    let neon = obool(o, "neon", true);
    let color = ostr(o, "color", "#ff2030");
    Ok(Some(TextGeom {
        faces,
        sides,
        face: hx(&color),
        side: hx(&ostr(o, "side", "#141418")),
        emis: if neon { onum(o, "glow", 5.0) } else { 0.0 },
        refl: finish(&ostr(o, "finish", "")).unwrap_or_else(|| onum(o, "refl", 0.3)),
        face_tex: text_motif(&ostr(o, "motif", "uni"), &color, &ostr(o, "c2", "#ffd400")),
    }))
}

fn move_parts(parts: &mut [Part], mv: Option<V3>) {
    if let Some(d) = mv {
        for p in parts.iter_mut() {
            for v in p.v.iter_mut() {
                *v = add(*v, d);
            }
        }
    }
}

fn rot_of(o: &Value) -> Option<M3> {
    let r = ovec3(o, "rot")?;
    if r.iter().all(|&a| a == 0.0) {
        return None;
    }
    Some(toy::rot_xyz_deg(r))
}

fn rotate_parts(parts: &mut [Part], m: &M3, c: V3) {
    for p in parts.iter_mut() {
        for v in p.v.iter_mut() {
            *v = add(toy::mv(m, sub(*v, c)), c);
        }
        for n in p.n.iter_mut() {
            *n = toy::mv(m, *n);
        }
    }
}

fn bbox3<'a>(it: impl Iterator<Item = &'a V3>) -> (V3, V3) {
    let mut mn = [f64::MAX; 3];
    let mut mx = [f64::MIN; 3];
    for p in it {
        for k in 0..3 {
            mn[k] = mn[k].min(p[k]);
            mx[k] = mx[k].max(p[k]);
        }
    }
    (mn, mx)
}

// ------------------------------------------------------------------ objets importés
struct AtlasOut {
    img: Rgba,
    cuv: Vec<[f64; 2]>,
}

fn atlas(rich: &meshio::Rich, default: [u8; 3]) -> AtlasOut {
    #[derive(Clone, PartialEq, Eq, Hash)]
    enum K {
        C(i64, i64, i64),
        I(usize),
    }
    let rd = |x: f64, q: f64| (x / q).round_ties_even() as i64;
    let f = &rich.f;
    let mut q = 16.0;
    let mut keys: Vec<K> = Vec::with_capacity(f.len());
    for (t, tri) in f.iter().enumerate() {
        if let Some(vc) = &rich.vc {
            if tri.iter().all(|&i| vc[i].iter().all(|&c| c >= 0.0)) {
                let m: Vec<f64> = (0..3).map(|k| tri.iter().map(|&i| vc[i][k]).sum::<f64>() / 3.0).collect();
                keys.push(K::C(rd(m[0], q), rd(m[1], q), rd(m[2], q)));
                continue;
            }
        }
        let fm = rich.fm.get(t).copied().unwrap_or(0);
        let m = rich.mats.get(fm);
        if m.map(|m| m.image.is_some()).unwrap_or(false) && rich.uv.is_some() {
            keys.push(K::I(fm));
        } else {
            let c = m.and_then(|m| m.color).unwrap_or([default[0] as f64, default[1] as f64, default[2] as f64]);
            keys.push(K::C(rd(c[0], q), rd(c[1], q), rd(c[2], q)));
        }
    }
    let uniq = |keys: &[K]| -> Vec<K> {
        let mut seen = HashSet::new();
        keys.iter().filter(|k| seen.insert((*k).clone())).cloned().collect()
    };
    let mut uk = uniq(&keys);
    if uk.len() > 256 {
        q = 32.0;
        keys = keys
            .into_iter()
            .map(|k| match k {
                K::C(a, b, c) => K::C(rd(a as f64 * 16.0, q), rd(b as f64 * 16.0, q), rd(c as f64 * 16.0, q)),
                o => o,
            })
            .collect();
        uk = uniq(&keys);
    }
    let n = uk.len().max(1);
    let g = (n as f64).sqrt().ceil() as usize;
    let has_img = uk.iter().any(|k| matches!(k, K::I(_)));
    let mut a = if has_img { 512 } else { 16 };
    while !has_img && a < g * 8 && a < 256 {
        a *= 2;
    }
    let tt = (a / g).max(1);
    let mut buf = vec![0f64; a * a * 3];
    let mut pos: HashMap<K, (usize, usize)> = HashMap::new();
    for (i, k) in uk.iter().enumerate() {
        let (r_, c_) = (i / g, i % g);
        let (x0, y0) = (c_ * tt, r_ * tt);
        pos.insert(k.clone(), (x0, y0));
        match k {
            K::I(mi) => {
                let m = &rich.mats[*mi];
                let im = m.image.as_ref().unwrap().resize_lanczos(tt, tt);
                let fac = [meshio::lin2srgb(m.factor[0]) / 255.0, meshio::lin2srgb(m.factor[1]) / 255.0, meshio::lin2srgb(m.factor[2]) / 255.0];
                for y in 0..tt {
                    for x in 0..tt {
                        if y0 + y >= a || x0 + x >= a {
                            continue;
                        }
                        let o = ((y0 + y) * a + x0 + x) * 3;
                        for c in 0..3 {
                            buf[o + c] = im.data[(y * tt + x) * 4 + c] as f64 * fac[c];
                        }
                    }
                }
            }
            K::C(r, g2, b) => {
                let col = [(*r as f64 * q).clamp(0.0, 255.0), (*g2 as f64 * q).clamp(0.0, 255.0), (*b as f64 * q).clamp(0.0, 255.0)];
                for y in 0..tt {
                    for x in 0..tt {
                        if y0 + y >= a || x0 + x >= a {
                            continue;
                        }
                        let o = ((y0 + y) * a + x0 + x) * 3;
                        buf[o..o + 3].copy_from_slice(&col);
                    }
                }
            }
        }
    }
    let af = a as f64;
    let ttf = tt as f64;
    let mut cuv = Vec::with_capacity(f.len() * 3);
    for (t, tri) in f.iter().enumerate() {
        let k = &keys[t];
        let (x0, y0) = pos[k];
        match k {
            K::I(_) => {
                let uvs = rich.uv.as_ref().unwrap();
                let mut uv: Vec<[f64; 2]> = tri.iter().map(|&i| uvs[i]).collect();
                let mu = uv.iter().map(|p| p[0]).fold(f64::MAX, f64::min).floor();
                let mv_ = uv.iter().map(|p| p[1]).fold(f64::MAX, f64::min).floor();
                for p in uv.iter_mut() {
                    p[0] = (p[0] - mu).clamp(0.0, 1.0);
                    p[1] = (p[1] - mv_).clamp(0.0, 1.0);
                    cuv.push([(x0 as f64 + 0.5 + p[0] * (ttf - 1.0)) / af, (y0 as f64 + 0.5 + p[1] * (ttf - 1.0)) / af]);
                }
            }
            K::C(..) => {
                for _ in 0..3 {
                    cuv.push([(x0 as f64 + ttf / 2.0) / af, (y0 as f64 + ttf / 2.0) / af]);
                }
            }
        }
    }
    AtlasOut { img: img_from_f(a, a, &buf), cuv }
}

#[derive(Clone)]
pub struct Extra {
    color: TexSrc,
    parts: Vec<Part>,
    refl: f64,
    /// > 0 : la pièce brille (shader émissif, comme le texte néon)
    emis: f64,
    tag: String,
}

fn vertical(p: &[V3]) -> bool {
    let (mn, mx) = bbox3(p.iter());
    mx[2] - mn[2] > (mx[0] - mn[0]) * 1.3
}

fn attach_point(p: &[V3], o: &Value) -> (V3, f64) {
    let (mn, mx) = bbox3(p.iter());
    if vertical(p) {
        let xc = (mn[0] + mx[0]) / 2.0;
        return ([xc, 0.0, mn[2] + onum(o, "down", 0.0) / 100.0], mn[1]);
    }
    let l = mx[0] - mn[0];
    let x = mn[0] + l * onum(o, "pos", 0.62);
    let tol = 0.004f64.max(l * 0.02);
    let mut sl: Vec<V3> = p.iter().filter(|q| (q[0] - x).abs() < tol).cloned().collect();
    if sl.is_empty() {
        sl = p.to_vec();
    }
    let zc = (mn[2] + mx[2]) / 2.0;
    let upper: Vec<&V3> = sl.iter().filter(|q| q[2] > zc - l * 0.15).collect();
    let zmin = if upper.is_empty() { sl.iter().map(|q| q[2]).fold(f64::MAX, f64::min) } else { upper.iter().map(|q| q[2]).fold(f64::MAX, f64::min) };
    let z = zmin + onum(o, "down", 0.0) / 100.0;
    let side: Vec<&V3> = sl.iter().filter(|q| (q[2] - z).abs() < 0.02).collect();
    let side_y = if side.is_empty() { sl.iter().map(|q| q[1]).fold(f64::MAX, f64::min) } else { side.iter().map(|q| q[1]).fold(f64::MAX, f64::min) };
    ([x, 0.0, z], side_y)
}

/// chaîne dessinée / pic : géométrie déjà en coordonnées du modèle
fn drawn_part(ob: &Value, k: usize, layers: &HashMap<String, Rgba>) -> FResult<(Extra, bool)> {
    let img = if ostr(ob, "shape", "") == "@img3d" {
        Some(layers.get(&ostr(ob, "layer", "")).ok_or_else(|| ForgeError("Image 3D : image introuvable, relance l'aperçu.".into()))?)
    } else {
        None
    };
    let m = match img {
        Some(im) => super::drawn::img3d(ob, im).ok_or_else(|| ForgeError("Image 3D : l'image est vide ou entièrement transparente.".into()))?,
        None => super::drawn::build(ob).ok_or_else(|| ForgeError("Tracé trop court : dessine un trait un peu plus long.".into()))?,
    };
    if m.f.len() > 40000 {
        return ferr("Chaîne trop longue ou trop détaillée : baisse le « Détail » ou l'épaisseur, ou dessine-la plus courte.");
    }
    let piv = m.pivot;
    let sz = onum(ob, "size", 1.0).clamp(0.1, 10.0);
    let rm = toy::rot_xyz_deg(ovec3(ob, "rot").unwrap_or([0.0; 3]));
    let mvv = ovec3(ob, "move").unwrap_or([0.0; 3]);
    let v: Vec<V3> = m.v.iter().map(|&p| add(add(piv, toy::mv(&rm, scale(sub(p, piv), sz))), mvv)).collect();
    let n: Vec<V3> = m.n.iter().map(|&q| toy::mv(&rm, q)).collect();
    let step = 2000;
    let mut parts = vec![];
    let mut s0 = 0;
    while s0 < m.f.len() {
        let ch = &m.f[s0..(s0 + step).min(m.f.len())];
        let mut u: Vec<usize> = ch.iter().flat_map(|t| t.iter().cloned()).collect();
        u.sort_unstable();
        u.dedup();
        let pos: HashMap<usize, u32> = u.iter().enumerate().map(|(k, &i)| (i, k as u32)).collect();
        let inv: Vec<u32> = ch.iter().flat_map(|t| t.iter().map(|i| pos[i])).collect();
        let uv: Vec<[f64; 2]> = if m.uv.is_empty() { vec![[0.5, 0.5]; u.len()] } else { u.iter().map(|&i| m.uv[i]).collect() };
        parts.push(Part { v: u.iter().map(|&i| v[i]).collect(), n: u.iter().map(|&i| n[i]).collect(), uv, i: inv });
        s0 += step;
    }
    let color = match img {
        Some(im) if obool(ob, "keepcol", true) => TexSrc::Image(im.clone()),
        _ => TexSrc::Color(hx(&ostr(ob, "color", "#d8dce2"))),
    };
    let refl = finish(&ostr(ob, "finish", "")).unwrap_or(0.85);
    let emis = if oget(ob, "neon").and_then(|x| x.as_bool()).unwrap_or(false) { onum(ob, "glow", 12.0).clamp(1.0, 40.0) } else { 0.0 };
    Ok((Extra { color, parts, refl, emis, tag: format!("objet_{}", k) }, false))
}

fn object_part(path: Option<&PathBuf>, ob: &Value, pm: &[V3], k: usize, anchor: Option<V3>, target: usize, layers: &HashMap<String, Rgba>) -> FResult<(Extra, bool)> {
    if ostr(ob, "shape", "").starts_with('@') {
        return drawn_part(ob, k, layers);
    }
    let mut cut = false;
    let mut nn: Option<Vec<V3>> = None;
    let mut cuv: Option<Vec<[f64; 2]>> = None;
    let mut atl: Option<Rgba> = None;
    let mut sc_o = ovec3(ob, "scale");
    let shape = ostr(ob, "shape", "");
    let (mut v, f): (Vec<V3>, Vec<[usize; 3]>);
    if !shape.is_empty() {
        let (v2, f2, n2) = shapes::make(&shape).ok_or_else(|| ForgeError(format!("Forme inconnue : {}", shape)))?;
        v = v2;
        f = f2;
        nn = Some(n2);
        let depth = onum(ob, "depth", 1.0);
        if depth != 1.0 && sc_o.is_none() {
            sc_o = Some([1.0, depth, 1.0]);
        }
    } else {
        let path = path.ok_or_else(|| ForgeError("Objet introuvable.".into()))?;
        let data = std::fs::read(path).map_err(|_| ForgeError("Objet introuvable.".into()))?;
        let pname = path.to_string_lossy().to_string();
        let mut rich = None;
        if obool(ob, "keep_colors", true) {
            let resdir = path.parent().map(|p| p.join("_textures"));
            rich = Some(meshio::load_rich(&data, &pname, resdir.as_deref()).map_err(|e| ForgeError(e.0))?);
        }
        if let Some(rc) = rich {
            cut = rc.f.len() > target;
            let rc = meshio::simplify_rich(rc, target);
            let has = rc.vc.is_some() || rc.mats.iter().any(|m| m.image.is_some() || m.color.is_some());
            if has && rc.f.len() <= 20000 {
                let at = atlas(&rc, hx(&ostr(ob, "color", "#e8b83c")));
                let (v2, f2, n2) = shapes::smooth_split(&rc.v, &rc.f, 40.0);
                v = v2;
                f = f2;
                nn = Some(n2);
                cuv = Some(at.cuv);
                atl = Some(at.img);
            } else {
                v = rc.v;
                f = rc.f;
            }
        } else {
            let (v2, f2) = meshio::load_mesh(&data, &pname).map_err(|e| ForgeError(e.0))?;
            cut = f2.len() > target;
            let s = meshio::simplify(&v2, &f2, target, None, None, None);
            v = s.0;
            f = s.1;
        }
    }
    if f.len() > 20000 {
        return ferr(format!(
            "L'objet importé est trop détaillé ({} triangles, maximum 20 000). Simplifie-le, par exemple avec « Décimer » dans Blender.",
            f.len()
        ));
    }
    let (mn, mx) = bbox3(v.iter());
    let c = scale(add(mn, mx), 0.5);
    for p in v.iter_mut() {
        *p = sub(*p, c);
    }
    if obool(ob, "yup", true) && shape.is_empty() {
        for p in v.iter_mut() {
            *p = [p[0], -p[2], p[1]];
        }
        if let Some(n) = nn.as_mut() {
            for p in n.iter_mut() {
                *p = [p[0], -p[2], p[1]];
            }
        }
    }
    let size = onum(ob, "size", 3.0) / 100.0;
    let (mn, mx) = bbox3(v.iter());
    let mut ext = (0..3).map(|k| mx[k] - mn[k]).fold(f64::MIN, f64::max);
    if ext == 0.0 {
        ext = 1.0;
    }
    for p in v.iter_mut() {
        *p = scale(*p, size / ext);
    }
    let mut sc = sc_o.unwrap_or([1.0, 1.0, 1.0]);
    for s in sc.iter_mut() {
        if s.abs() < 0.02 {
            *s = 0.02;
        }
    }
    if sc.iter().any(|&s| s != 1.0) {
        for p in v.iter_mut() {
            *p = [p[0] * sc[0], p[1] * sc[1], p[2] * sc[2]];
        }
        if let Some(n) = nn.as_mut() {
            for p in n.iter_mut() {
                let q = [p[0] / sc[0], p[1] / sc[1], p[2] / sc[2]];
                *p = scale(q, 1.0 / (norm(q) + 1e-12));
            }
        }
    }
    let rm = toy::rot_xyz_deg(ovec3(ob, "rot").unwrap_or([0.0; 3]));
    for p in v.iter_mut() {
        *p = toy::mv(&rm, *p);
    }
    if let Some(n) = nn.as_mut() {
        for p in n.iter_mut() {
            *p = toy::mv(&rm, *p);
        }
    }
    let (vmn, vmx) = bbox3(v.iter());
    let (pmn, pmx) = bbox3(pm.iter());
    let mut base = if let Some(an) = anchor {
        sub(an, [0.0, 0.0, vmx[2] - 0.0004])
    } else if vertical(pm) {
        [(pmn[0] + pmx[0]) / 2.0, pmn[1] - vmx[1] - 0.0008, (pmn[2] + pmx[2]) / 2.0]
    } else {
        let (a, _) = attach_point(pm, &json!({"pos": 0.6}));
        [a[0], 0.0, a[2] - vmx[2]]
    };
    let _ = vmn;
    base = add(base, ovec3(ob, "move").unwrap_or([0.0; 3]));
    for p in v.iter_mut() {
        *p = add(*p, base);
    }
    let flat: Vec<u32> = f.iter().flat_map(|t| t.iter().map(|&i| i as u32)).collect();
    let n = nn.unwrap_or_else(|| toy::normals(&v, &flat));
    let maxv = 6000;
    let step = maxv / 3;
    let mut parts = vec![];
    let mut s0 = 0;
    while s0 < f.len() {
        let ch = &f[s0..(s0 + step).min(f.len())];
        let mut u: Vec<usize> = ch.iter().flat_map(|t| t.iter().cloned()).collect();
        u.sort_unstable();
        u.dedup();
        let pos: HashMap<usize, u32> = u.iter().enumerate().map(|(k, &i)| (i, k as u32)).collect();
        let inv: Vec<u32> = ch.iter().flat_map(|t| t.iter().map(|i| pos[i])).collect();
        let uvs = match &cuv {
            Some(c) => u.iter().map(|&i| c[i]).collect(),
            None => vec![[0.5, 0.5]; u.len()],
        };
        parts.push(Part { v: u.iter().map(|&i| v[i]).collect(), n: u.iter().map(|&i| n[i]).collect(), uv: uvs, i: inv });
        s0 += step;
    }
    let color = match atl {
        Some(im) => TexSrc::Image(im),
        None => TexSrc::Color(hx(&ostr(ob, "color", "#d8d8e0"))),
    };
    let refl = finish(&ostr(ob, "finish", "")).unwrap_or_else(|| onum(ob, "refl", 0.6));
    Ok((Extra { color, parts, refl, emis: 0.0, tag: format!("objet_{}", k) }, cut))
}

// ------------------------------------------------------------------ modèles
const ACC: &[&str] = &["_at_", "_mag", "mag1", "mag2", "boxmag", "_clip", "_drum", "_ammo", "_supp", "_scope", "_flsh", "_comp", "_grip", "_rail", "_barrel", "_proj", "_shell"];

fn bbox_of(m: &Value) -> Option<([f64; 3], [f64; 3])> {
    let b = m.get("bbox")?.as_array()?;
    let p = |v: &Value| -> Option<[f64; 3]> {
        let a = v.as_array()?;
        Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?])
    };
    Some((p(b.first()?)?, p(b.get(1)?)?))
}

pub fn model_kind(name: &str, bbox: Option<([f64; 3], [f64; 3])>) -> &'static str {
    let n = name.to_lowercase();
    if ["mag", "_clip", "_drum", "_ammo"].iter().any(|k| n.contains(k)) {
        return "chargeur";
    }
    if ACC.iter().any(|k| n.contains(k)) {
        return "accessoire";
    }
    if let Some((a, b)) = bbox {
        if b[2] - a[2] > (b[0] - a[0]) * 1.3 {
            return "chargeur";
        }
    }
    "arme"
}

/// L'arme principale : pas un _hi, pas un accessoire/chargeur, la plus longue (axe X).
pub fn pick_main(models: &[Value]) -> String {
    let name = |m: &Value| m.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let mut cand: Vec<&Value> = models.iter().filter(|m| !name(m).to_lowercase().ends_with("_hi.ydr")).collect();
    if cand.is_empty() {
        cand = models.iter().collect();
    }
    let score = |m: &Value| -> (bool, bool, f64, u64) {
        let b = bbox_of(m);
        let l = b.map(|(a, b)| b[0] - a[0]).unwrap_or(0.0);
        let n = name(m).to_lowercase();
        let acc = ACC.iter().any(|k| n.contains(k)) || ["mag", "_clip", "_drum", "_ammo"].iter().any(|k| n.contains(k));
        let tris = m.get("parts").and_then(|p| p.as_array()).map(|a| a.iter().map(|p| p.get("triangles").and_then(|x| x.as_u64()).unwrap_or(0)).sum()).unwrap_or(0);
        (!acc, model_kind(&name(m), b) == "arme", l, tris)
    };
    let mut best: Option<(&Value, (bool, bool, f64, u64))> = None;
    for m in cand {
        let s = score(m);
        let better = match &best {
            None => true,
            Some((_, bs)) => s.partial_cmp(bs) == Some(std::cmp::Ordering::Greater),
        };
        if better {
            best = Some((m, s));
        }
    }
    best.map(|(m, _)| name(m)).unwrap_or_default()
}

// ------------------------------------------------------------------ pages des ressources
const SLOTM: [(u32, u32); 9] = [(27, 1), (26, 1), (25, 1), (24, 1), (17, 7), (11, 6), (7, 4), (5, 2), (4, 1)];

fn pages_of(f: u32) -> Vec<u32> {
    let mut out = vec![];
    for m in (0..=8u32).rev() {
        let (sh, b) = SLOTM[m as usize];
        let c = (f >> sh) & ((1 << b) - 1);
        for _ in 0..c {
            out.push(m);
        }
    }
    out
}

/// Regroupe les petites pages de fin en pages de taille m_t (même contenu, mêmes adresses).
fn prep_seg(buf: &mut Vec<u8>, f: u32, m_t: u32, shift: Option<u32>) -> Vec<u32> {
    let s0 = f & 0xF;
    let s1 = shift.unwrap_or(s0);
    let d = s1 as i64 - s0 as i64;
    let base = 0x200usize << s1;
    let old = pages_of(f);
    let sizes: Vec<usize> = old.iter().map(|&m| (0x200usize << s0) << m).collect();
    let mut pages: Vec<u32> = old.iter().map(|&m| (m as i64 - d).max(0) as u32).collect();
    let mut tail = 0;
    while tail < pages.len() && pages[pages.len() - 1 - tail] < m_t {
        tail += 1;
    }
    if tail > 0 {
        let t: usize = sizes[sizes.len() - tail..].iter().sum();
        let unit = base << m_t;
        let k = (t + unit - 1) / unit;
        pages.truncate(pages.len() - tail);
        pages.extend(std::iter::repeat(m_t).take(k));
    }
    let need: usize = pages.iter().map(|&m| base << m).sum();
    if buf.len() < need {
        buf.resize(need, 0);
    }
    pages
}

fn flags_of(f: u32, pages: &[u32], shift: Option<u32>) -> FResult<u32> {
    let mut pages = pages.to_vec();
    pages.sort_unstable_by(|a, b| b.cmp(a));
    loop {
        let mut changed = false;
        for m in 0..9u32 {
            let cnt = pages.iter().filter(|&&x| x == m).count() as u32;
            if cnt > (1 << SLOTM[m as usize].1) - 1 {
                if m == 8 {
                    return ferr("Trop d'ajouts pour ce modèle. Réduis la taille ou la complexité.");
                }
                let i = pages.iter().position(|&x| x == m).unwrap();
                pages.splice(i..(i + 2).min(pages.len()), [m + 1]);
                changed = true;
                break;
            }
        }
        if !changed {
            break;
        }
    }
    let mut nf = (f & 0xF000_0000) | shift.unwrap_or(f & 0xF);
    for m in 0..9u32 {
        nf |= (pages.iter().filter(|&&x| x == m).count() as u32) << SLOTM[m as usize].0;
    }
    Ok(nf)
}

struct Seg {
    gfx: bool,
    base: u64,
    cur: usize,
    pend: usize,
    pg: usize,
    npages: usize,
    msg: &'static str,
}
impl Seg {
    fn new(gfx: bool, len: usize, pg: usize, msg: &'static str) -> Seg {
        Seg { gfx, base: if gfx { 0x6000_0000 } else { D }, cur: len, pend: len + pg, pg, npages: 1, msg }
    }
    fn alloc(&mut self, r: &mut R, n: usize, al: usize) -> FResult<u64> {
        let mut off = (self.cur + al - 1) / al * al;
        if off + n > self.pend {
            if n > self.pg {
                return ferr(format!("{} ({} octets).", self.msg, n));
            }
            off = self.pend;
            self.pend += self.pg;
            self.npages += 1;
        }
        self.cur = off + n;
        let buf = if self.gfx { &mut r.gfx } else { &mut r.sys };
        if buf.len() < self.pend {
            buf.resize(self.pend, 0);
        }
        Ok(self.base + off as u64)
    }
    fn put(&mut self, r: &mut R, data: &[u8], al: usize) -> FResult<u64> {
        let p = self.alloc(r, data.len(), al)?;
        let o = (p - self.base) as usize;
        let buf = if self.gfx { &mut r.gfx } else { &mut r.sys };
        buf[o..o + data.len()].copy_from_slice(data);
        Ok(p)
    }
}

fn set_u16(b: &mut [u8], o: usize, v: u16) {
    b[o..o + 2].copy_from_slice(&v.to_le_bytes());
}
fn set_u32(b: &mut [u8], o: usize, v: u32) {
    b[o..o + 4].copy_from_slice(&v.to_le_bytes());
}
fn set_u64(b: &mut [u8], o: usize, v: u64) {
    b[o..o + 8].copy_from_slice(&v.to_le_bytes());
}
fn set_f32(b: &mut [u8], o: usize, v: f32) {
    b[o..o + 4].copy_from_slice(&v.to_le_bytes());
}
fn get_u64(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}
fn get_u32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn cbytes(s: &str) -> Vec<u8> {
    let mut v = s.as_bytes().to_vec();
    v.push(0);
    v
}

fn tex_record(tpl: &[u8], name_p: u64, tw: usize, nlv: usize, dp: u64) -> Vec<u8> {
    let mut t = tpl.to_vec();
    t.resize(0x90, 0);
    set_u64(&mut t, 0x28, name_p);
    set_u16(&mut t, 0x50, tw as u16);
    set_u16(&mut t, 0x52, tw as u16);
    set_u16(&mut t, 0x54, 1);
    set_u16(&mut t, 0x56, (tw * 4) as u16);
    set_u32(&mut t, 0x58, 21);
    t[0x5D] = nlv as u8;
    set_u64(&mut t, 0x70, dp);
    t
}

/// Réécrit la liste (hash, texture) d'un dictionnaire de textures, triée.
fn write_dict(r: &mut R, sys: &mut Seg, td: u64, mut items: Vec<(u32, u64)>) -> FResult<()> {
    items.sort();
    let n = items.len() as u16;
    let hb: Vec<u8> = items.iter().flat_map(|(h, _)| h.to_le_bytes()).collect();
    let pb: Vec<u8> = items.iter().flat_map(|(_, p)| p.to_le_bytes()).collect();
    let hp = sys.put(r, &hb, 16)?;
    r.w_u64(td, 0x20, hp)?;
    r.w_u16(td, 0x28, n)?;
    r.w_u16(td, 0x2A, n)?;
    let pp = sys.put(r, &pb, 16)?;
    r.w_u64(td, 0x30, pp)?;
    r.w_u16(td, 0x38, n)?;
    r.w_u16(td, 0x3A, n)
}

#[allow(clippy::too_many_arguments)]
fn clone_block(r: &mut R, sys: &mut Seg, shdr: &[u8], blk: &[u8], pp: u64, cnt: usize, diff: u64, vec: &[(u32, f32)]) -> FResult<u64> {
    let mut blk = blk.to_vec();
    let blen = blk.len();
    let newpp = sys.alloc(r, blen, 16)?;
    let ds: usize = (0..cnt).map(|k| blk[k * 16] as usize * 16).sum();
    let ho = cnt * 16 + ds;
    for k in 0..cnt {
        let t = blk[k * 16];
        let mut p = get_u64(&blk, k * 16 + 8);
        let h = get_u32(&blk, ho + k * 4);
        if t == 0 {
            if h == h_diff() {
                p = diff;
            } else if !(D <= p && p < D + r.sys.len() as u64) {
                p = 0;
            } else if p != 0 && !has_data(r, p) {
                // référence par nom : une copie par shader (FiveM : « Invalid fixup » sinon)
                let mut t2 = r.raw(p, 0, 0x40)?.to_vec();
                t2.resize(0x90, 0);
                p = sys.put(r, &t2, 16)?;
            }
        } else if pp <= p && p < pp + blen as u64 {
            if let Some(&(_, v)) = vec.iter().find(|(hh, _)| *hh == h) {
                set_f32(&mut blk, (p - pp) as usize, v);
            }
            p = newpp + (p - pp);
        }
        set_u64(&mut blk, k * 16 + 8, p);
    }
    let o = (newpp - D) as usize;
    r.sys[o..o + blen].copy_from_slice(&blk);
    let mut sh = shdr.to_vec();
    set_u64(&mut sh, 0, newpp);
    sys.put(r, &sh, 16)
}

fn clone_local(r: &mut R, sys: &mut Seg, src: u64, diff: u64, vec: &[(u32, f32)]) -> FResult<u64> {
    let pp = r.u64(src, 0)?;
    let cnt = r.u8(src, 0x10)? as usize;
    let blen = r.u16(src, 0x16)? as usize;
    let shdr = r.raw(src, 0, 0x30)?.to_vec();
    let blk = r.raw(pp, 0, blen)?.to_vec();
    clone_block(r, sys, &shdr, &blk, pp, cnt, diff, vec)
}

struct NewGeom {
    ptr: u64,
    shader: usize,
    vmin: V3,
    vmax: V3,
}

struct Emitter {
    lim: usize,
    refv: Vec<u8>,
    decl60: u64,
    vb0: u64,
    ib0: u64,
    g0: u64,
}

impl Emitter {
    fn add_geom(&self, r: &mut R, sys: &mut Seg, vbytes: &[u8], idx: &[u32], shi: usize, vmin: V3, vmax: V3) -> FResult<NewGeom> {
        let vdp = sys.put(r, vbytes, 16)?;
        let ib: Vec<u8> = idx.iter().flat_map(|&i| (i as u16).to_le_bytes()).collect();
        let idp = sys.put(r, &ib, 16)?;
        let nv = vbytes.len() / 60;
        let mut vbs = r.raw(self.vb0, 0, 0x80)?.to_vec();
        set_u16(&mut vbs, 8, 60);
        set_u64(&mut vbs, 0x10, vdp);
        set_u32(&mut vbs, 0x18, nv as u32);
        if get_u64(&vbs, 0x20) != 0 {
            set_u64(&mut vbs, 0x20, vdp);
        }
        set_u64(&mut vbs, 0x30, self.decl60);
        let vbp = sys.put(r, &vbs, 16)?;
        let mut ibs = r.raw(self.ib0, 0, 0x60)?.to_vec();
        set_u32(&mut ibs, 0x08, idx.len() as u32);
        set_u64(&mut ibs, 0x10, idp);
        let ibp = sys.put(r, &ibs, 16)?;
        let mut ge = r.raw(self.g0, 0, 0xA0)?.to_vec();
        set_u64(&mut ge, 0x18, vbp);
        set_u64(&mut ge, 0x38, ibp);
        set_u32(&mut ge, 0x58, idx.len() as u32);
        set_u32(&mut ge, 0x5C, (idx.len() / 3) as u32);
        set_u16(&mut ge, 0x60, nv as u16);
        set_u16(&mut ge, 0x70, 60);
        set_u64(&mut ge, 0x78, vdp);
        Ok(NewGeom { ptr: sys.put(r, &ge, 16)?, shader: shi, vmin, vmax })
    }

    fn pack(&self, parts: &[Part], uvb: Option<[f64; 4]>) -> (Vec<u8>, Vec<u32>, V3, V3) {
        let mut vv: Vec<V3> = vec![];
        let mut nn: Vec<V3> = vec![];
        let mut uu: Vec<[f64; 2]> = vec![];
        let mut ii: Vec<u32> = vec![];
        for p in parts {
            let b0 = vv.len() as u32;
            vv.extend_from_slice(&p.v);
            nn.extend_from_slice(&p.n);
            uu.extend_from_slice(&p.uv);
            ii.extend(p.i.iter().map(|&k| b0 + k));
        }
        for t in ii.chunks_exact_mut(3) {
            let (a, b, c) = (t[0] as usize, t[1] as usize, t[2] as usize);
            let cr = cross(sub(vv[b], vv[a]), sub(vv[c], vv[a]));
            let na = scale(add(add(nn[a], nn[b]), nn[c]), 1.0 / 3.0);
            if dot(cr, na) < 0.0 {
                t.swap(1, 2);
            }
        }
        let mut out = Vec::with_capacity(vv.len() * 60);
        for k in 0..vv.len() {
            let mut v = self.refv.clone();
            for j in 0..3 {
                set_f32(&mut v, j * 4, vv[k][j] as f32);
                set_f32(&mut v, 20 + j * 4, nn[k][j] as f32);
            }
            v[32..36].copy_from_slice(&[0xff; 4]);
            let uv = match uvb {
                None => uu[k],
                Some(b) => [(b[1] - vv[k][1]) / (b[1] - b[0]).max(1e-6), (b[3] - vv[k][2]) / (b[3] - b[2]).max(1e-6)],
            };
            set_f32(&mut v, 36, uv[0] as f32);
            set_f32(&mut v, 40, uv[1] as f32);
            out.extend_from_slice(&v);
            for f in [1.0f32, 0.0, 0.0, -1.0] {
                out.extend_from_slice(&f.to_le_bytes());
            }
        }
        let (mn, mx) = bbox3(vv.iter());
        (out, ii, mn, mx)
    }

    fn split(&self, p: &Part) -> Vec<Part> {
        if p.v.len() <= self.lim {
            return vec![p.clone()];
        }
        let step = (self.lim / 3).max(1);
        let ntri = p.i.len() / 3;
        let mut out = vec![];
        let mut s0 = 0;
        while s0 < ntri {
            let ch = &p.i[s0 * 3..((s0 + step).min(ntri)) * 3];
            let mut u: Vec<u32> = ch.to_vec();
            u.sort_unstable();
            u.dedup();
            let pos: HashMap<u32, u32> = u.iter().enumerate().map(|(k, &i)| (i, k as u32)).collect();
            out.push(Part {
                v: u.iter().map(|&i| p.v[i as usize]).collect(),
                n: u.iter().map(|&i| p.n[i as usize]).collect(),
                uv: u.iter().map(|&i| p.uv[i as usize]).collect(),
                i: ch.iter().map(|i| pos[i]).collect(),
            });
            s0 += step;
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn emit(&self, r: &mut R, sys: &mut Seg, newg: &mut Vec<NewGeom>, tags: &mut Vec<String>, parts: &[Part], shi: usize, tag: &str, uvb: Option<[f64; 4]>) -> FResult<()> {
        let all: Vec<Part> = parts.iter().flat_map(|p| self.split(p)).collect();
        let mut chunk: Vec<Part> = vec![];
        let mut nv = 0;
        let flush = |chunk: &mut Vec<Part>, r: &mut R, sys: &mut Seg, newg: &mut Vec<NewGeom>, tags: &mut Vec<String>| -> FResult<()> {
            if !chunk.is_empty() {
                let (vb, ii, a, b) = self.pack(chunk, uvb);
                newg.push(self.add_geom(r, sys, &vb, &ii, shi, a, b)?);
                tags.push(tag.to_string());
            }
            chunk.clear();
            Ok(())
        };
        for p in all {
            if nv + p.v.len() > self.lim && !chunk.is_empty() {
                flush(&mut chunk, r, sys, newg, tags)?;
                nv = 0;
            }
            nv += p.v.len();
            chunk.push(p);
        }
        flush(&mut chunk, r, sys, newg, tags)
    }
}

type Elements = Vec<(String, Vec<usize>)>;

#[allow(clippy::too_many_arguments)]
fn add3d(r: &mut R, sf: u32, gf: u32, text: Option<&TextGeom>, extras: &[Extra], drop: &[usize], ytd_out: Option<&mut Vec<(String, TexSrc)>>, ytd_names: &[String]) -> FResult<(u32, u32, Elements)> {
    // IMPORTANT : on ne change jamais la taille de base des pages (sinon FiveM : « Invalid fixup »)
    let sh_s = sf & 0xF;
    let base_sys = 0x200usize << sh_s;
    let base_gfx = 0x200usize << (gf & 0xF);
    let mut m_s = 4u32;
    while (base_sys << m_s) < 0x64000 && m_s < 8 {
        m_s += 1;
    }
    if (base_sys << m_s) < 0x64000 {
        m_s = 6;
    }
    let old_len = r.sys.len();
    let sys_pages = prep_seg(&mut r.sys, sf, m_s, Some(sh_s));
    let mut gfx_pages = pages_of(gf);
    let sh_g = gf & 0xF;
    let mut sys = Seg::new(false, r.sys.len(), base_sys << m_s, "Pièce trop détaillée");
    if r.sys.len() > old_len {
        sys.cur = old_len;
        sys.pend = r.sys.len();
        sys.npages = 0;
    }
    // textures unies
    let sgp = r.u64(D, 0x10)?;
    let mut td = r.u64(sgp, 8)?;
    let mut colors: Vec<(String, TexSrc)> = vec![];
    if let Some(t) = text {
        colors.push(("l1s_face".into(), match &t.face_tex {
            Some(im) => TexSrc::Image(im.clone()),
            None => TexSrc::Color(t.face),
        }));
        colors.push(("l1s_side".into(), TexSrc::Color(t.side)));
    }
    for (k, ex) in extras.iter().enumerate() {
        colors.push((format!("l1s_part_{}", k), ex.color.clone()));
    }
    let mut newtex: HashMap<String, u64> = HashMap::new();
    let mut gfx: Option<Seg> = None;
    let mut m_g = 0u32;
    match ytd_out {
        Some(out) if td == 0 => {
            // textures dans le .ytd de la replace : ici seulement des références par nom
            let mut refb: Option<Vec<u8>> = None;
            'o: for sh in shaders(r)? {
                for &(_, t, p) in &sh.params {
                    if t == 0 && p != 0 && p >> 28 == 5 && !has_data(r, p) && tex_name(r, p).is_some() {
                        refb = Some(r.raw(p, 0, 0x40)?.to_vec());
                        break 'o;
                    }
                }
            }
            let mut refb = refb.unwrap_or_else(|| unhex(TEX_TPL)[..0x40].to_vec());
            refb.resize(0x90, 0);
            let mut have: HashSet<u32> = ytd_names.iter().map(|n| joaat(n)).collect();
            for (key, rgb) in colors {
                let mut nm = key.clone();
                let mut k2 = 2;
                while have.contains(&joaat(&nm)) {
                    nm = format!("{}_{}", key, k2);
                    k2 += 1;
                }
                have.insert(joaat(&nm));
                out.push((nm.clone(), rgb));
                let mut t = refb.clone();
                let np = sys.put(r, &cbytes(&nm), 16)?;
                set_u64(&mut t, 0x28, np);
                newtex.insert(key, sys.put(r, &t, 16)?);
            }
        }
        _ => {
            if td == 0 && (text.is_some() || !extras.is_empty()) {
                return ferr("Cette replace n'a ni textures dans le modèle ni fichier .ytd : impossible d'y ajouter du texte ou des formes sans risquer un crash FiveM.");
            }
            if td == 0 {
                let mut hdr = unhex(DICT_TPL);
                for b in &mut hdr[0x20..0x40] {
                    *b = 0;
                }
                td = sys.put(r, &hdr, 16)?;
                r.w_u64(sgp, 8, td)?;
            }
            let have0 = r.u16(td, 0x38)? as usize;
            let tpl = if have0 > 0 { r.raw(r.u64(r.u64(td, 0x30)?, 0)?, 0, 0x90)?.to_vec() } else { unhex(TEX_TPL) };
            let hp0 = r.u64(td, 0x20)?;
            let mut have: HashSet<u32> = HashSet::new();
            for i in 0..have0 {
                have.insert(r.u32(hp0, i * 4)?);
            }
            let mut built: Vec<(String, String, Vec<Vec<u8>>, usize)> = vec![];
            for (key, rgb) in colors {
                let mut out = key.clone();
                let mut k = 2;
                while have.contains(&joaat(&out)) {
                    out = format!("{}_{}", key, k);
                    k += 1;
                }
                have.insert(joaat(&out));
                let (lv, tw) = levels(&rgb);
                built.push((key, out, lv, tw));
            }
            let cap_g = (base_gfx << 8) - 4096;
            for b in built.iter_mut() {
                while b.2.len() > 1 && total(&b.2) > cap_g {
                    b.2.remove(0);
                    b.3 /= 2;
                }
            }
            let need = built.iter().map(|b| total(&b.2)).max().unwrap_or(0) + 4096;
            while (base_gfx << m_g) < need && m_g < 8 {
                m_g += 1;
            }
            if !built.is_empty() {
                gfx_pages = prep_seg(&mut r.gfx, gf, m_g, Some(sh_g));
            }
            let mut g = Seg::new(true, r.gfx.len(), base_gfx << m_g, "Pièce trop détaillée");
            let mut uname: HashMap<String, String> = HashMap::new();
            for (key, name, lv, tw) in built {
                let dp = g.put(r, &lv.concat(), 4096)?;
                let np = sys.put(r, &cbytes(&name), 16)?;
                let t = tex_record(&tpl, np, tw, lv.len(), dp);
                newtex.insert(key.clone(), sys.put(r, &t, 16)?);
                uname.insert(key, name);
            }
            if !newtex.is_empty() {
                let hp = r.u64(td, 0x20)?;
                let tc = r.u16(td, 0x38)? as usize;
                let lst = r.u64(td, 0x30)?;
                let mut items = vec![];
                for i in 0..tc {
                    items.push((r.u32(hp, i * 4)?, r.u64(lst, i * 8)?));
                }
                for (n, p) in &newtex {
                    items.push((joaat(&uname[n]), *p));
                }
                write_dict(r, &mut sys, td, items)?;
            }
            gfx = Some(g);
        }
    }
    // shaders
    let sg = r.u64(D, 0x10)?;
    let shp = r.u64(sg, 0x10)?;
    let nsh = r.u16(sg, 0x18)? as usize;
    let mut shaders_p = vec![];
    for i in 0..nsh {
        shaders_p.push(r.u64(shp, i * 8)?);
    }
    let mut newsh = vec![];
    if let Some(t) = text {
        let face = newtex["l1s_face"];
        let side = newtex["l1s_side"];
        if t.emis > 0.0 {
            newsh.push(clone_block(r, &mut sys, &unhex(EM_SHADER), &unhex(EM_BLOCK), EM_PP, EM_CNT, face, &[(h_emis(), t.emis as f32)])?);
        } else {
            newsh.push(clone_local(r, &mut sys, shaders_p[0], face, &[(h_refl(), t.refl as f32), (h_bumpi(), 0.0)])?);
        }
        newsh.push(clone_local(r, &mut sys, shaders_p[0], side, &[(h_refl(), t.refl as f32), (h_bumpi(), 0.0)])?);
    }
    for (k, ex) in extras.iter().enumerate() {
        let tp = newtex[&format!("l1s_part_{}", k)];
        if ex.emis > 0.0 {
            newsh.push(clone_block(r, &mut sys, &unhex(EM_SHADER), &unhex(EM_BLOCK), EM_PP, EM_CNT, tp, &[(h_emis(), ex.emis as f32)])?);
        } else {
            newsh.push(clone_local(r, &mut sys, shaders_p[0], tp, &[(h_refl(), ex.refl as f32), (h_bumpi(), 0.0)])?);
        }
    }
    if !newsh.is_empty() {
        let all: Vec<u8> = shaders_p.iter().chain(newsh.iter()).flat_map(|p| p.to_le_bytes()).collect();
        let n = (shaders_p.len() + newsh.len()) as u16;
        let p = sys.put(r, &all, 16)?;
        r.w_u64(sg, 0x10, p)?;
        r.w_u16(sg, 0x18, n)?;
        r.w_u16(sg, 0x1A, n)?;
    }
    // géométries
    let mo = r.u64(r.u64(r.u64(D, 0x50)?, 0)?, 0)?;
    let gp = r.u64(mo, 8)?;
    let gc = r.u16(mo, 0x10)? as usize;
    let mut geos_all = vec![];
    for i in 0..gc {
        geos_all.push(r.u64(gp, i * 8)?);
    }
    let keep: Vec<usize> = (0..gc).filter(|i| !drop.contains(i)).collect();
    if keep.is_empty() && text.is_none() && extras.is_empty() {
        return ferr("Tu ne peux pas masquer toutes les pièces.");
    }
    let g0 = geos_all[0];
    let vb0 = r.u64(g0, 0x18)?;
    let ib0 = r.u64(g0, 0x38)?;
    let mut newg: Vec<NewGeom> = vec![];
    let mut tags: Vec<String> = vec![];
    if text.is_some() || !extras.is_empty() {
        let (flags, comps, _) = decl(r, r.u64(vb0, 0x30)?)?;
        let ok = flags & 0x5f == 0x5f && comps[0] == Some((0, 6)) && comps[3] == Some((20, 6)) && comps[6] == Some((36, 5));
        if !ok {
            return ferr("Le texte 3D et les pendentifs ne sont pas encore compatibles avec ce modèle (format de sommets différent).");
        }
        let mut vd0 = r.u64(vb0, 0x10)?;
        if vd0 == 0 {
            vd0 = r.u64(vb0, 0x20)?;
        }
        let st0 = r.u16(vb0, 8)? as usize;
        let refv = r.raw(vd0, 0, st0.max(44))?[..44].to_vec();
        let decl60 = sys.put(r, &unhex("5f4000003c0000079669995555555577"), 16)?;
        let lim = ((sys.pg as f64 * 0.85) as usize / 60).min(60000);
        let em = Emitter { lim, refv, decl60, vb0, ib0, g0 };
        let mut k0 = nsh;
        if let Some(t) = text {
            let (mn, mx) = bbox3(t.faces.iter().flat_map(|f| f.v.iter()));
            let uvb = [mn[1], mx[1], mn[2], mx[2]];
            em.emit(r, &mut sys, &mut newg, &mut tags, &t.faces, k0, "texte", Some(uvb))?;
            em.emit(r, &mut sys, &mut newg, &mut tags, &t.sides, k0 + 1, "texte", None)?;
            k0 += 2;
        }
        for (k, ex) in extras.iter().enumerate() {
            em.emit(r, &mut sys, &mut newg, &mut tags, &ex.parts, k0 + k, &ex.tag, None)?;
        }
    }
    // modèle
    let bb = r.u64(mo, 0x18)?;
    let smp = r.u64(mo, 0x20)?;
    let nbb = if gc > 1 { gc + 1 } else { 1 };
    let mut oldbb = vec![];
    for i in 0..nbb {
        let s = r.raw(bb, i * 32, 32)?;
        let f: Vec<f64> = (0..8).map(|k| f32::from_le_bytes(s[k * 4..k * 4 + 4].try_into().unwrap()) as f64).collect();
        oldbb.push(f);
    }
    let per0: Vec<(V3, V3)> = (if gc > 1 { &oldbb[1..] } else { &oldbb[..] }).iter().map(|b| ([b[0], b[1], b[2]], [b[4], b[5], b[6]])).collect();
    let mut allbb: Vec<(V3, V3)> = keep.iter().filter_map(|&i| per0.get(i).copied()).collect();
    allbb.extend(newg.iter().map(|g| (g.vmin, g.vmax)));
    let mut gmin = [f64::MAX; 3];
    let mut gmax = [f64::MIN; 3];
    for (a, b) in &allbb {
        for k in 0..3 {
            gmin[k] = gmin[k].min(a[k]);
            gmax[k] = gmax[k].max(b[k]);
        }
    }
    let mut ent = vec![(gmin, gmax)];
    ent.extend(allbb.iter().cloned());
    let mut allg: Vec<u64> = keep.iter().map(|&i| geos_all[i]).collect();
    allg.extend(newg.iter().map(|g| g.ptr));
    let mut smap: Vec<u16> = vec![];
    for &i in &keep {
        smap.push(r.u16(smp, i * 2)?);
    }
    smap.extend(newg.iter().map(|g| g.shader as u16));
    let n = allg.len() as u16;
    let gb: Vec<u8> = allg.iter().flat_map(|p| p.to_le_bytes()).collect();
    let p = sys.put(r, &gb, 16)?;
    r.w_u64(mo, 0x08, p)?;
    r.w_u16(mo, 0x10, n)?;
    r.w_u16(mo, 0x12, n)?;
    let mut eb = vec![];
    for (a, b) in &ent {
        for v in [a[0], a[1], a[2], a[0], b[0], b[1], b[2], b[0]] {
            eb.extend_from_slice(&(v as f32).to_le_bytes());
        }
    }
    let p = sys.put(r, &eb, 16)?;
    r.w_u64(mo, 0x18, p)?;
    let sb: Vec<u8> = smap.iter().flat_map(|s| s.to_le_bytes()).collect();
    let p = sys.put(r, &sb, 16)?;
    r.w_u64(mo, 0x20, p)?;
    r.w_u16(mo, 0x2E, n)?;
    let gmin32: Vec<f64> = gmin.iter().map(|&x| x as f32 as f64).collect();
    let gmax32: Vec<f64> = gmax.iter().map(|&x| x as f32 as f64).collect();
    for k in 0..3 {
        r.w_f32(D, 0x30 + k * 4, gmin[k] as f32)?;
        r.w_f32(D, 0x40 + k * 4, gmax[k] as f32)?;
    }
    let dist = ((0..3).map(|k| (gmax[k] - gmin[k]).powi(2)).sum::<f64>()).sqrt();
    for k in 0..3 {
        r.w_f32(D, 0x20 + k * 4, ((gmin32[k] + gmax32[k]) / 2.0) as f32)?;
    }
    r.w_f32(D, 0x2C, (dist / 2.0) as f32)?;
    // pages
    let gfx_new = if !newtex.is_empty() { gfx.as_ref().map(|g| g.npages).unwrap_or(0) } else { 0 };
    let bound = sys_pages.len() + gfx_pages.len() + sys.npages + gfx_new + 2;
    let mut pi = r.raw(r.u64(D, 0x08)?, 0, 0x10)?.to_vec();
    pi.resize(0x10 + 8 * bound, 0);
    let pip = sys.put(r, &pi, 16)?;
    r.w_u64(D, 0x08, pip)?;
    let mut sp = sys_pages.clone();
    sp.extend(std::iter::repeat(m_s).take(sys.npages));
    let nsf = flags_of(sf, &sp, Some(sh_s))?;
    let ngf = if gfx.is_some() {
        let mut gp2 = gfx_pages.clone();
        gp2.extend(std::iter::repeat(m_g).take(gfx_new));
        flags_of(gf, &gp2, Some(sh_g))?
    } else {
        gf
    };
    r.write(pip, 8, &[pages_of(nsf).len() as u8, pages_of(ngf).len() as u8])?;
    let need = ydr::size_from_flags(nsf);
    if r.sys.len() < need {
        r.sys.resize(need, 0);
    }
    if ydr::size_from_flags(nsf) != r.sys.len() || ydr::size_from_flags(ngf) != r.gfx.len() {
        return ferr("Erreur interne de taille de pages.");
    }
    let mut elements: Elements = vec![];
    for (k, tg) in tags.iter().enumerate() {
        match elements.iter_mut().find(|e| &e.0 == tg) {
            Some(e) => e.1.push(keep.len() + k),
            None => elements.push((tg.clone(), vec![keep.len() + k])),
        }
    }
    Ok((nsf, ngf, elements))
}

// ------------------------------------------------------------------ .ytd (textures à part)
pub fn ytd_apply(by: &[u8], recolor: &HashMap<String, TexOps>, add_: &[(String, TexSrc)], ctx: &Ctx) -> FResult<(Vec<u8>, Vec<String>)> {
    let mut r = ydr::load(by)?;
    let td = D;
    let mut done = vec![];
    let n0 = r.u16(td, 0x38)? as usize;
    let lst = r.u64(td, 0x30)?;
    for i in 0..n0 {
        let t = r.u64(lst, i * 8)?;
        let nm = tex_name(&r, t).unwrap_or_default().to_lowercase();
        if let Some(ops) = recolor.get(&nm) {
            if !ops.colors() {
                continue;
            }
            if let Some(orig) = tex_get(&r, t) {
                let out = run_ops(&orig, ops, ctx);
                tex_put(&mut r, t, &out)?;
                done.push(nm);
            }
        }
    }
    if !add_.is_empty() && n0 > 0 {
        let (mut sf, mut gf) = (r.sf, r.gf);
        let capg = ((0x200usize << (gf & 0xF)) << 8) - 4096;
        let mut lv_all = vec![];
        for (nm, rgb) in add_ {
            let (mut lv, mut tw) = levels(rgb);
            while lv.len() > 1 && total(&lv) > capg {
                lv.remove(0);
                tw /= 2;
            }
            lv_all.push((nm.clone(), lv, tw));
        }
        let sh_s = sf & 0xF;
        let mut m_s = 0u32;
        while ((0x200usize << sh_s) << m_s) < 0x4000 && m_s < 4 {
            m_s += 1;
        }
        let sh_g = gf & 0xF;
        let need = lv_all.iter().map(|x| total(&x.1)).max().unwrap_or(0) + 4096;
        let mut m_g = 0u32;
        while ((0x200usize << sh_g) << m_g) < need && m_g < 8 {
            m_g += 1;
        }
        let sys_pages = prep_seg(&mut r.sys, sf, m_s, Some(sh_s));
        let gfx_pages = prep_seg(&mut r.gfx, gf, m_g, Some(sh_g));
        let mut sys = Seg::new(false, r.sys.len(), (0x200usize << sh_s) << m_s, "Texture trop grande");
        let mut gfx = Seg::new(true, r.gfx.len(), (0x200usize << sh_g) << m_g, "Texture trop grande");
        let tpl = r.raw(r.u64(lst, 0)?, 0, 0x90)?.to_vec();
        let mut items = vec![];
        let hp = r.u64(td, 0x20)?;
        for i in 0..n0 {
            items.push((r.u32(hp, i * 4)?, r.u64(lst, i * 8)?));
        }
        for (nm, lv, tw) in &lv_all {
            let dp = gfx.put(&mut r, &lv.concat(), 4096)?;
            let np = sys.put(&mut r, &cbytes(nm), 16)?;
            let t = tex_record(&tpl, np, *tw, lv.len(), dp);
            items.push((joaat(nm), sys.put(&mut r, &t, 16)?));
        }
        write_dict(&mut r, &mut sys, td, items)?;
        let pm = r.u64(td, 0x08)?;
        if pm != 0 {
            let bound = sys_pages.len() + gfx_pages.len() + sys.npages + gfx.npages + 2;
            let mut pi = r.raw(pm, 0, 0x10)?.to_vec();
            pi.resize(0x10 + 8 * bound, 0);
            let pip = sys.put(&mut r, &pi, 16)?;
            r.w_u64(td, 0x08, pip)?;
        }
        let mut sp = sys_pages.clone();
        sp.extend(std::iter::repeat(m_s).take(sys.npages));
        sf = flags_of(sf, &sp, Some(sh_s))?;
        let mut gp = gfx_pages.clone();
        gp.extend(std::iter::repeat(m_g).take(gfx.npages));
        gf = flags_of(gf, &gp, Some(sh_g))?;
        if pm != 0 {
            let pip = r.u64(td, 0x08)?;
            r.write(pip, 8, &[pages_of(sf).len() as u8, pages_of(gf).len() as u8])?;
        }
        let (ns, ng) = (ydr::size_from_flags(sf), ydr::size_from_flags(gf));
        if r.sys.len() < ns {
            r.sys.resize(ns, 0);
        }
        if r.gfx.len() < ng {
            r.gfx.resize(ng, 0);
        }
        r.sf = sf;
        r.gf = gf;
    }
    Ok((r.save(), done))
}

// ------------------------------------------------------------------ traitement d'un modèle
pub struct Info {
    pub keep: Vec<usize>,
    pub elements: Elements,
    pub recolor: HashMap<String, TexOps>,
    pub add: Vec<(String, TexSrc)>,
}

fn arr<'a>(o: &'a Value, k: &str) -> &'a [Value] {
    o.get(k).and_then(|x| x.as_array()).map(|a| a.as_slice()).unwrap_or(&[])
}

pub fn process(ydr_bytes: &[u8], opts: &Value, ctx: &Ctx, with_additions: bool, ytd: Option<&[String]>) -> FResult<(Vec<u8>, Vec<String>, Info)> {
    let mut r = ydr::load(ydr_bytes)?;
    let (mut sf, mut gf) = (r.sf, r.gf);
    let mut report: Vec<String> = vec![];
    let shs = shaders(&r)?;
    let (_, gs) = geoms(&r)?;
    let skin = opts.get("skin").map(parse_skin).unwrap_or_default();
    let ytd_set: HashSet<String> = ytd.map(|y| y.iter().cloned().collect()).unwrap_or_default();
    let mut work_order: Vec<u64> = vec![];
    let mut work: HashMap<u64, Option<TexOps>> = HashMap::new();
    let mut ytd_recolor: HashMap<String, TexOps> = HashMap::new();
    let hd = h_diff();
    let is_ref = |p: u64| p != 0 && p >> 28 == 5;
    // 1) skin
    if skin.active() {
        if skin.theme == "image" && ctx.image.is_none() {
            return ferr("Choisis une image pour le skin.");
        }
        for sh in &shs {
            let (t, p) = match sh.get(hd) {
                Some(x) => x,
                None => continue,
            };
            if t != 0 || !is_ref(p) || work.contains_key(&p) {
                continue;
            }
            let ok = tex_info(&r, p).is_some();
            let nm = tex_name(&r, p).unwrap_or_else(|| "None".into());
            if !ok && ytd.is_some() && ytd_set.contains(&nm.to_lowercase()) {
                ytd_recolor.entry(nm.to_lowercase()).or_default().skin = Some(skin.clone());
                work.insert(p, None);
                work_order.push(p);
                report.push(format!("texture {} : recolorée dans le .ytd", nm));
                continue;
            }
            if !ok {
                report.push(if has_data(&r, p) { format!("texture {} : non modifiable", nm) } else { format!("texture {} : texture du jeu, non modifiable", nm) });
                work.insert(p, None);
                work_order.push(p);
                continue;
            }
            work.insert(p, Some(TexOps { skin: Some(skin.clone()), ..Default::default() }));
            work_order.push(p);
        }
    }
    let layers = obool(opts, "layers", true);
    let tex_by_name = |name: &str| -> Vec<u64> {
        let mut seen = vec![];
        for sh in &shs {
            for &(_, t, p) in &sh.params {
                if t == 0 && is_ref(p) && !seen.contains(&p) && tex_name(&r, p).as_deref() == Some(name) {
                    seen.push(p);
                }
            }
        }
        seen
    };
    fn get_work(r: &R, work: &mut HashMap<u64, Option<TexOps>>, order: &mut Vec<u64>, tp: u64) -> bool {
        if !work.contains_key(&tp) {
            if tex_info(r, tp).is_none() {
                return false;
            }
            work.insert(tp, Some(TexOps::default()));
            order.push(tp);
        }
        work[&tp].is_some()
    }
    if layers {
        for pa in arr(opts, "paint") {
            let mid = ostr(pa, "mask", "");
            if !ctx.layers.contains_key(&mid) {
                continue;
            }
            let op = PaintOp { mask: mid, color: ostr(pa, "color", "#ff0000"), detail: onum(pa, "detail", 0.6), glow: obool(pa, "glow", false) };
            for tp in tex_by_name(&ostr(pa, "tex", "")) {
                if get_work(&r, &mut work, &mut work_order, tp) {
                    work.get_mut(&tp).unwrap().as_mut().unwrap().paints.push(op.clone());
                }
            }
        }
        for de in arr(opts, "decals") {
            let lid = ostr(de, "layer", "");
            if !ctx.layers.contains_key(&lid) {
                continue;
            }
            let op = DecalOp { layer: lid, mode: ostr(de, "mode", "normal"), relief: onum(de, "relief", 0.0) };
            for tp in tex_by_name(&ostr(de, "tex", "")) {
                if get_work(&r, &mut work, &mut work_order, tp) {
                    work.get_mut(&tp).unwrap().as_mut().unwrap().decals.push(op.clone());
                }
            }
        }
    }
    // couleurs / images posées sur une texture rangée dans le .ytd
    let mut mine: HashSet<String> = HashSet::new();
    for sh in &shs {
        for &(_, t, p) in &sh.params {
            if t == 0 && is_ref(p) && !has_data(&r, p) {
                mine.insert(tex_name(&r, p).unwrap_or_default().to_lowercase());
            }
        }
    }
    if ytd.is_some() && layers {
        for pa in arr(opts, "paint") {
            let nm = ostr(pa, "tex", "").to_lowercase();
            let mid = ostr(pa, "mask", "");
            if mine.contains(&nm) && ytd_set.contains(&nm) && ctx.layers.contains_key(&mid) {
                ytd_recolor.entry(nm).or_default().paints.push(PaintOp { mask: mid, color: ostr(pa, "color", "#ff0000"), detail: onum(pa, "detail", 0.6), glow: obool(pa, "glow", false) });
            }
        }
        for de in arr(opts, "decals") {
            let nm = ostr(de, "tex", "").to_lowercase();
            let lid = ostr(de, "layer", "");
            if mine.contains(&nm) && ytd_set.contains(&nm) && ctx.layers.contains_key(&lid) {
                ytd_recolor.entry(nm).or_default().decals.push(DecalOp { layer: lid, mode: ostr(de, "mode", "normal"), relief: onum(de, "relief", 0.0) });
            }
        }
    }
    // 1b) arme vieillie
    let aging = opts.get("aging").cloned().unwrap_or(Value::Null);
    let age_amt = onum(&aging, "amt", 0.0) / 100.0;
    if age_amt > 0.0 && layers {
        let seed = {
            let s = onum(&aging, "seed", 1.0) as i64;
            if s == 0 {
                1
            } else {
                s
            }
        } as f64;
        for sh in &shs {
            if let Some((t, p)) = sh.get(hd) {
                if t == 0 && is_ref(p) {
                    get_work(&r, &mut work, &mut work_order, p);
                }
            }
        }
        for ops in work.values_mut().flatten() {
            ops.age = Some((age_amt, seed));
        }
        if ytd.is_some() {
            for nm in &mine {
                if ytd_set.contains(nm) {
                    ytd_recolor.entry(nm.clone()).or_default().age = Some((age_amt, seed));
                }
            }
        }
    }
    // relief 3D : ombres et lumières des motifs peintes dans la texture couleur (comme l'aperçu)
    let rel = opts.get("relief3d").cloned().unwrap_or(Value::Null);
    let ramt = onum(&rel, "amt", 0.0).clamp(0.0, 3.0);
    if ramt > 0.0 {
        let rinv = obool(&rel, "inv", false);
        let mut seen: HashSet<u64> = HashSet::new();
        let mut nb = 0;
        for sh in &shs {
            let Some((td, pd)) = sh.get(hd) else { continue };
            if td != 0 || !is_ref(pd) || !seen.insert(pd) {
                continue;
            }
            let dn = tex_name(&r, pd).unwrap_or_default().to_lowercase();
            if tex_info(&r, pd).is_some() {
                if get_work(&r, &mut work, &mut work_order, pd) {
                    work.get_mut(&pd).unwrap().as_mut().unwrap().bake = Some((ramt, rinv));
                    nb += 1;
                }
            } else if ytd.is_some() && ytd_set.contains(&dn) {
                ytd_recolor.entry(dn).or_default().bake = Some((ramt, rinv));
                nb += 1;
            }
        }
        report.push(format!("relief 3D : {} texture(s)", nb));
    }
    for tp in &work_order {
        let ops = match work.get(tp) {
            Some(Some(o)) if !o.is_empty() => o,
            _ => continue,
        };
        if let Some(orig) = tex_get(&r, *tp) {
            let out = run_ops(&orig, ops, ctx);
            tex_put(&mut r, *tp, &out)?;
            report.push(format!("texture {} : ok", tex_name(&r, *tp).unwrap_or_else(|| "None".into())));
        }
    }
    // 2) matière
    let mat = opts.get("material").cloned().unwrap_or(Value::Null);
    let mut mv: Vec<(u32, f32)> = vec![];
    if let Some(v) = oget(&mat, "refl") {
        let refl = val_f64(v);
        let g = (refl / 1.8).clamp(0.0, 1.0);
        mv.push((h_refl(), refl as f32));
        mv.push((h_speci(), (0.15 + g * 2.35) as f32));
        mv.push((h_specf(), (8.0 + g * 600.0) as f32));
    }
    if let Some(v) = oget(&mat, "bump") {
        mv.push((h_bumpi(), val_f64(v) as f32));
    }
    for sh in &shs {
        for &(h, val) in &mv {
            if let Some((t, p)) = sh.get(h) {
                if t > 0 && p != 0 {
                    r.w_f32(p, 0, val)?;
                }
            }
        }
    }
    // 2b) finition par pièce
    if let Some(pf) = opts.get("part_finish").and_then(|x| x.as_object()) {
        for (gi, fin) in pf {
            let gi: usize = match gi.parse() {
                Ok(v) => v,
                Err(_) => continue,
            };
            if gi >= gs.len() || !fin.is_object() || oget(fin, "refl").is_none() {
                continue;
            }
            let si = gs[gi].shader;
            let sh = match shs.get(si) {
                Some(s) => s,
                None => continue,
            };
            let tx = ostr(fin, "tex", "");
            if !tx.is_empty() {
                let nm = sh.get(hd).and_then(|(_, p)| if p != 0 { tex_name(&r, p) } else { None }).unwrap_or_default();
                if nm.to_lowercase() != tx.to_lowercase() {
                    continue;
                }
            }
            let refl = onum(fin, "refl", 0.0);
            let g = (refl / 1.8).clamp(0.0, 1.0);
            for (h, val) in [(h_refl(), refl), (h_speci(), 0.15 + g * 2.35), (h_specf(), 8.0 + g * 600.0)] {
                if let Some((t, p)) = sh.get(h) {
                    if t > 0 && p != 0 {
                        r.w_f32(p, 0, val as f32)?;
                    }
                }
            }
        }
    }
    // 3) pièces masquées + ajouts
    let drop: Vec<usize> = arr(opts, "hide").iter().map(|v| val_f64(v) as i64).filter(|&v| v >= 0).map(|v| v as usize).collect();
    let mut pm: Vec<V3> = gs.iter().enumerate().filter(|(i, g)| !g.p.is_empty() && !drop.contains(i)).flat_map(|(_, g)| g.p.iter().cloned()).collect();
    if pm.is_empty() {
        pm.push([0.0; 3]);
    }
    let mut text: Option<TextGeom> = None;
    let mut extras: Vec<Extra> = vec![];
    let mut chain_end: Option<V3> = None;
    let load_font = |name: &str| -> FResult<Arc<Vec<u8>>> { (ctx.font)(name).ok_or_else(|| ForgeError(format!("Police introuvable : {}", name))) };
    if with_additions {
        let to = opts.get("text").cloned().unwrap_or(Value::Null);
        if obool(&to, "enabled", false) && !ostr(&to, "text", "").trim().is_empty() {
            let font = load_font(&ostr(&to, "font", "Poppins-BoldItalic.ttf"))?;
            text = text_geom(&to, &font, &pm)?;
        }
        if let Some(t) = text.as_mut() {
            if let Some(m) = rot_of(&to) {
                let (mn, mx) = bbox3(t.faces.iter().flat_map(|f| f.v.iter()));
                let c = scale(add(mn, mx), 0.5);
                rotate_parts(&mut t.faces, &m, c);
                rotate_parts(&mut t.sides, &m, c);
            }
            let mvv = ovec3(&to, "move");
            move_parts(&mut t.faces, mvv);
            move_parts(&mut t.sides, mvv);
        }
        let po = opts.get("pendant").cloned().unwrap_or(Value::Null);
        let kind = ostr(&po, "kind", "aucun");
        if kind != "aucun" {
            let (a, side_y) = attach_point(&pm, &po);
            let font = if kind == "L1" { Some(load_font(&ostr(&po, "font", "InterDisplay-BlackItalic.otf"))?) } else { None };
            let ex = pendant_parts(&kind, a, side_y, &po, font.as_deref().map(|v| v.as_slice()))?;
            let mvv = ovec3(&po, "move");
            let fr = finish(&ostr(&po, "finish", ""));
            let rm = rot_of(&po);
            for (c, mut pp, rf) in ex {
                if let Some(m) = &rm {
                    rotate_parts(&mut pp, m, a);
                }
                move_parts(&mut pp, mvv);
                extras.push(Extra { color: c, parts: pp, refl: fr.unwrap_or(rf), emis: 0.0, tag: "pendant".into() });
            }
            if matches!(kind.as_str(), "chaine" | "chaine_fine" | "cordon") {
                let a2 = add(a, mvv.unwrap_or([0.0; 3]));
                let mut best: Option<(f64, V3)> = None;
                for e in extras.iter().filter(|e| e.tag == "pendant") {
                    for p in &e.parts {
                        for v in &p.v {
                            let d = norm(sub(*v, a2));
                            if best.map(|b| d > b.0).unwrap_or(true) {
                                best = Some((d, *v));
                            }
                        }
                    }
                }
                chain_end = best.map(|b| b.1);
            }
        }
    }
    let mut obl: Vec<(usize, Value, Option<PathBuf>)> = vec![];
    if with_additions {
        for (k, ob) in arr(opts, "objects").iter().enumerate() {
            let path = ctx.objects.get(&ostr(ob, "id", "")).cloned();
            if path.is_none() && ostr(ob, "shape", "").is_empty() {
                continue;
            }
            obl.push((k, ob.clone(), path));
        }
    }
    let keep: Vec<usize> = (0..gs.len()).filter(|i| !drop.contains(i)).collect();
    let mut elements: Elements = vec![];
    let mut ytd_add: Option<Vec<(String, TexSrc)>> = if ytd.is_some() { Some(vec![]) } else { None };
    if !drop.is_empty() || text.is_some() || !extras.is_empty() || !obl.is_empty() {
        // objets importés trop lourds pour la place dispo : on les allège un peu plus à chaque essai
        let (s0, g0) = (r.sys.clone(), r.gfx.clone());
        let ynames: Vec<String> = ytd.map(|y| y.to_vec()).unwrap_or_default();
        let targets = [18000usize, 10000, 6000, 3500, 2000, 1200];
        for &target in &targets {
            let mut ex = extras.clone();
            let mut heavy = false;
            for (k, ob, path) in &obl {
                let anchor = if obool(ob, "hang", true) { chain_end } else { None };
                let (part, cut) = object_part(path.as_ref(), ob, &pm, *k, anchor, target, ctx.layers)?;
                heavy |= cut;
                ex.push(part);
            }
            r.sys = s0.clone();
            r.gfx = g0.clone();
            if let Some(y) = ytd_add.as_mut() {
                y.clear();
            }
            match add3d(&mut r, sf, gf, text.as_ref(), &ex, &drop, ytd_add.as_mut(), &ynames) {
                Err(e) if heavy && e.0.contains("Trop d") && target > 1200 => continue,
                Err(e) => return Err(e),
                Ok((sf2, gf2, els)) => {
                    sf = sf2;
                    gf = gf2;
                    elements = els;
                    if heavy {
                        report.push(format!("Objet importé très détaillé : allégé automatiquement ({} triangles max).", target));
                    }
                    break;
                }
            }
        }
    }
    r.sf = sf;
    r.gf = gf;
    Ok((r.save(), report, Info { keep, elements, recolor: ytd_recolor, add: ytd_add.unwrap_or_default() }))
}

fn strip_mag(s: &str) -> String {
    // re.sub(r'_mag\d*$', '', s)
    if let Some(i) = s.rfind("_mag") {
        if s[i + 4..].chars().all(|c| c.is_ascii_digit()) {
            return s[..i].to_string();
        }
    }
    s.to_string()
}

pub struct BuildOut {
    pub data: Vec<u8>,
    pub reports: Vec<(String, Vec<String>)>,
    pub info: Value,
}

/// Construit la replace complète. opts.target = nom du modèle principal.
pub fn build(data: &[u8], name: &str, opts: &Value, ctx: &Ctx) -> FResult<BuildOut> {
    let (root, ds) = open_file(data, name)?;
    let target = ostr(opts, "target", "").to_lowercase();
    let base = target.replace("_hi.ydr", ".ydr");
    let mut repl: HashMap<(Vec<usize>, usize), Vec<u8>> = HashMap::new();
    let mut reports = vec![];
    let mut ytds: Vec<(Vec<usize>, usize, String, Vec<u8>)> = vec![];
    if let Some(rt) = &root {
        rt.ytds(&[], &mut ytds);
    }
    let mut all_names: Vec<String> = vec![];
    for y in &ytds {
        if let Ok(ns) = ytd_names(&y.3) {
            all_names.extend(ns.into_iter().map(|n| n.to_lowercase()));
        }
    }
    all_names.sort();
    all_names.dedup();
    let ytd_for = |path: &[usize], nm: &str| -> Option<usize> {
        let n = nm.to_lowercase();
        let n = &n[..n.len().saturating_sub(4)];
        let cands = [n.to_string(), strip_mag(n), strip_mag(&n.replace("_hi", "")) + if n.ends_with("_hi") { "_hi" } else { "" }];
        for c in cands {
            let want = format!("{}.ytd", c);
            if let Some(i) = ytds.iter().position(|y| y.0 == path && y.2 == want) {
                return Some(i);
            }
        }
        None
    };
    let mut ops_recolor: Vec<HashMap<String, TexOps>> = vec![HashMap::new(); ytds.len()];
    let mut ops_add: Vec<Vec<(String, TexSrc)>> = vec![vec![]; ytds.len()];
    let mut infos = json!({});
    // « Alléger la replace » : taille max des textures (0 = taille d'origine)
    let max_tex = match onum(opts, "max_tex", 0.0) as usize {
        m if m >= 64 => m,
        _ => 0,
    };
    for d in &ds {
        let n = d.name.to_lowercase();
        let main = if target.is_empty() { true } else { n == target || n.replace("_hi.ydr", ".ydr") == base };
        let o = if main {
            opts.clone()
        } else {
            json!({
                "skin": if obool(opts, "skin_all", true) { opts.get("skin").cloned().unwrap_or(Value::Null) } else { Value::Null },
                "material": opts.get("material").cloned().unwrap_or(Value::Null),
                "paint": opts.get("paint").cloned().unwrap_or(Value::Null),
                "decals": opts.get("decals").cloned().unwrap_or(Value::Null),
                "layers": obool(opts, "layers", true),
                "aging": opts.get("aging").cloned().unwrap_or(Value::Null),
            })
        };
        let yk = ytd_for(&d.path, &d.name);
        let (new, mut rep, info) = process(&d.bytes, &o, ctx, main, if ytds.is_empty() { None } else { Some(&all_names) })?;
        let new = if max_tex > 0 {
            match shrink_file(&new, max_tex, false) {
                Ok((b, k)) => {
                    if k > 0 {
                        rep.push(format!("{} texture(s) allégée(s) (max {} px)", k, max_tex));
                    }
                    b
                }
                Err(_) => new,
            }
        } else {
            new
        };
        repl.insert((d.path.clone(), d.idx), new);
        reports.push((d.name.clone(), rep));
        for rc in ops_recolor.iter_mut() {
            for (k, v) in &info.recolor {
                rc.entry(k.clone()).or_default().merge(v);
            }
        }
        if let Some(yk) = yk {
            ops_add[yk].extend(info.add.iter().cloned());
        }
        if n == target {
            let els: serde_json::Map<String, Value> = info.elements.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
            infos = json!({"keep": info.keep, "elements": els});
        }
    }
    for (i, y) in ytds.iter().enumerate() {
        let rc = &ops_recolor[i];
        let ad = &ops_add[i];
        let mut newy = None;
        let mut rep = vec![];
        if !(rc.values().all(|o| o.is_empty()) && ad.is_empty()) {
            let (b, done) = ytd_apply(&y.3, rc, ad, ctx)?;
            rep.push(format!("{} texture(s) recolorée(s), {} ajoutée(s)", done.len(), ad.len()));
            newy = Some(b);
        }
        if max_tex > 0 {
            if let Ok((b, k)) = shrink_file(newy.as_deref().unwrap_or(&y.3), max_tex, true) {
                if k > 0 {
                    rep.push(format!("{} texture(s) allégée(s) (max {} px)", k, max_tex));
                    newy = Some(b);
                }
            }
        }
        if let Some(b) = newy {
            repl.insert((y.0.clone(), y.1), b);
            reports.push((y.2.clone(), rep));
        }
    }
    let data = match root {
        None => repl.into_values().next().unwrap_or_default(),
        Some(rt) => rt.rebuild(&repl, &[])?,
    };
    Ok(BuildOut { data, reports, info: infos })
}

// ------------------------------------------------------------------ dev : sonde de géométrie (absente de l'exe livré)
#[cfg(debug_assertions)]
pub fn debug_geom(what: &str, o: &Value, font: Option<&[u8]>) -> Value {
    let mut pm: Vec<V3> = vec![];
    for i in 0..=20 {
        for j in 0..=4 {
            for k in 0..=4 {
                pm.push([-0.2 + 0.5 * i as f64 / 20.0, -0.02 + 0.04 * j as f64 / 4.0, -0.05 + 0.1 * k as f64 / 4.0]);
            }
        }
    }
    let sum = |parts: &[Part]| -> Value {
        Value::Array(
            parts
                .iter()
                .map(|p| {
                    let s = p.v.iter().fold([0.0f64; 3], |a, v| [a[0] + v[0], a[1] + v[1], a[2] + v[2]]);
                    let n = p.n.iter().fold([0.0f64; 3], |a, v| [a[0] + v[0].abs(), a[1] + v[1].abs(), a[2] + v[2].abs()]);
                    json!([p.v.len(), p.i.len(), s, n])
                })
                .collect(),
        )
    };
    let col = |s: &TexSrc| match s {
        TexSrc::Color(c) => json!(c),
        TexSrc::Image(im) => json!(format!("image {}x{}", im.w, im.h)),
    };
    if what == "text" {
        return match text_geom(o, font.unwrap_or(&[]), &pm) {
            Ok(Some(t)) => json!({"faces": sum(&t.faces), "sides": sum(&t.sides), "face": t.face, "side": t.side, "emis": t.emis, "refl": t.refl, "tex": t.face_tex.is_some()}),
            Ok(None) => json!(null),
            Err(e) => json!({"error": e.0}),
        };
    }
    let (a, sy) = attach_point(&pm, o);
    match pendant_parts(what, a, sy, o, font) {
        Ok(v) => json!({"A": a, "side_y": sy, "groups": v.iter().map(|(c, p, r)| json!([col(c), sum(p), r])).collect::<Vec<_>>()}),
        Err(e) => json!({"error": e.0}),
    }
}
