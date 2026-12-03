//! Lecture d'objets 3D importés : OBJ (+MTL), STL (binaire/texte), GLB (port de meshio.py).
use super::img::Rgba;
use super::toy::V3;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug)]
pub struct MeshError(pub String);
pub type MResult<T> = Result<T, MeshError>;
fn merr<T>(m: &str) -> MResult<T> {
    Err(MeshError(m.to_string()))
}

#[derive(Clone)]
pub struct Mat {
    pub color: Option<V3>,
    pub image: Option<Rgba>,
    pub factor: V3,
}
impl Mat {
    fn none() -> Mat {
        Mat { color: None, image: None, factor: [1.0, 1.0, 1.0] }
    }
}

#[derive(Clone)]
pub struct Rich {
    pub v: Vec<V3>,
    pub f: Vec<[usize; 3]>,
    pub uv: Option<Vec<[f64; 2]>>,
    pub fm: Vec<usize>,
    pub mats: Vec<Mat>,
    /// couleur par sommet (0..255), -1 = absente
    pub vc: Option<Vec<V3>>,
}

pub fn load_mesh(data: &[u8], name: &str) -> MResult<(Vec<V3>, Vec<[usize; 3]>)> {
    let n = name.to_lowercase();
    if n.ends_with(".obj") {
        return obj(data);
    }
    if n.ends_with(".stl") {
        return stl(data);
    }
    if n.ends_with(".glb") {
        return glb(data).map(|g| (g.v, g.f));
    }
    merr("Format d'objet non géré. Utilise un fichier .obj, .stl ou .glb.")
}

fn pf(s: &str) -> f64 {
    s.parse::<f64>().unwrap_or(0.0)
}

fn obj(data: &[u8]) -> MResult<(Vec<V3>, Vec<[usize; 3]>)> {
    let txt = String::from_utf8_lossy(data);
    let mut v: Vec<V3> = vec![];
    let mut f = vec![];
    for line in txt.lines() {
        let p: Vec<&str> = line.split_whitespace().collect();
        if p.is_empty() {
            continue;
        }
        if p[0] == "v" && p.len() >= 4 {
            v.push([pf(p[1]), pf(p[2]), pf(p[3])]);
        } else if p[0] == "f" && p.len() >= 4 {
            let mut idx = vec![];
            for t in &p[1..] {
                let i: i64 = t.split('/').next().unwrap_or("0").parse().unwrap_or(0);
                idx.push(if i > 0 { i - 1 } else { v.len() as i64 + i });
            }
            for k in 1..idx.len() - 1 {
                f.push([idx[0], idx[k], idx[k + 1]]);
            }
        }
    }
    if v.is_empty() || f.is_empty() {
        return merr("Le fichier .obj ne contient pas de forme.");
    }
    let n = v.len() as i64;
    let f: Vec<[usize; 3]> = f.into_iter().filter(|t| t.iter().all(|&i| i >= 0 && i < n)).map(|t| [t[0] as usize, t[1] as usize, t[2] as usize]).collect();
    Ok((v, f))
}

fn stl(data: &[u8]) -> MResult<(Vec<V3>, Vec<[usize; 3]>)> {
    let head = &data[..data.len().min(2000)];
    let ascii = data.len() >= 5 && data[..5].eq_ignore_ascii_case(b"solid") && head.windows(5).any(|w| w == b"facet");
    let mut vs: Vec<V3> = vec![];
    if ascii {
        for line in String::from_utf8_lossy(data).lines() {
            let p: Vec<&str> = line.split_whitespace().collect();
            if p.len() >= 4 && p[0] == "vertex" {
                vs.push([pf(p[1]), pf(p[2]), pf(p[3])]);
            }
        }
    } else {
        if data.len() < 84 {
            return merr("Fichier .stl invalide.");
        }
        let n = u32::from_le_bytes(data[80..84].try_into().unwrap()) as usize;
        if 84 + n * 50 > data.len() {
            return merr("Fichier .stl invalide.");
        }
        for t in 0..n {
            let o = 84 + t * 50 + 12;
            for k in 0..3 {
                let r = |j: usize| f32::from_le_bytes(data[o + k * 12 + j * 4..o + k * 12 + j * 4 + 4].try_into().unwrap()) as f64;
                vs.push([r(0), r(1), r(2)]);
            }
        }
    }
    let nt = vs.len() / 3;
    if nt == 0 {
        return merr("Le fichier .stl ne contient pas de forme.");
    }
    // soudure des sommets identiques
    let mut map: HashMap<[i64; 3], usize> = HashMap::new();
    let mut key = vec![];
    let mut inv = vec![];
    for p in &vs[..nt * 3] {
        let k = [(p[0] * 1e6).round_ties_even() as i64, (p[1] * 1e6).round_ties_even() as i64, (p[2] * 1e6).round_ties_even() as i64];
        let id = *map.entry(k).or_insert_with(|| {
            key.push([k[0] as f64 / 1e6, k[1] as f64 / 1e6, k[2] as f64 / 1e6]);
            key.len() - 1
        });
        inv.push(id);
    }
    Ok((key, inv.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect()))
}

// ------------------------------------------------------------------ GLB
struct Glb {
    js: Value,
    bin: Vec<u8>,
}

fn glb_parse(data: &[u8]) -> MResult<Glb> {
    if data.len() < 12 || &data[..4] != b"glTF" {
        return merr("Fichier .glb invalide.");
    }
    let mut off = 12;
    let mut js = None;
    let mut bin = vec![];
    while off + 8 <= data.len() {
        let ln = u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) as usize;
        let typ = u32::from_le_bytes(data[off + 4..off + 8].try_into().unwrap());
        let end = (off + 8 + ln).min(data.len());
        let chunk = &data[off + 8..end];
        if typ == 0x4E4F534A {
            js = serde_json::from_slice::<Value>(chunk).ok();
        } else if typ == 0x004E4942 {
            bin = chunk.to_vec();
        }
        off += 8 + ln;
    }
    match js {
        Some(js) => Ok(Glb { js, bin }),
        None => merr("Fichier .glb invalide."),
    }
}

fn gu(v: &Value, k: &str, d: u64) -> u64 {
    v.get(k).and_then(|x| x.as_u64()).unwrap_or(d)
}

impl Glb {
    fn acc(&self, i: usize, color_hack: bool) -> MResult<Vec<Vec<f64>>> {
        let bad = || MeshError("Fichier .glb abîmé.".into());
        let a = self.js["accessors"].get(i).ok_or_else(bad)?;
        let bv = self.js["bufferViews"].get(a.get("bufferView").and_then(|x| x.as_u64()).ok_or_else(bad)? as usize).ok_or_else(bad)?;
        let ct = gu(a, "componentType", 5126);
        let sz = match ct {
            5126 | 5125 => 4,
            5123 | 5122 => 2,
            5121 | 5120 => 1,
            _ => return Err(bad()),
        };
        let nc = match a["type"].as_str().unwrap_or("") {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" => 4,
            _ => return Err(bad()),
        };
        let count = gu(a, "count", 0) as usize;
        let start = (gu(bv, "byteOffset", 0) + gu(a, "byteOffset", 0)) as usize;
        let mut stride = gu(bv, "byteStride", (sz * nc) as u64) as usize;
        if stride == 0 {
            stride = sz * nc;
        }
        if count > 0 && start + (count - 1) * stride + sz * nc > self.bin.len() {
            return Err(bad());
        }
        let b = &self.bin;
        let mut out = Vec::with_capacity(count);
        for r in 0..count {
            let o = start + r * stride;
            let row: Vec<f64> = (0..nc)
                .map(|c| {
                    let p = o + c * sz;
                    match ct {
                        5126 => f32::from_le_bytes(b[p..p + 4].try_into().unwrap()) as f64,
                        5125 => u32::from_le_bytes(b[p..p + 4].try_into().unwrap()) as f64,
                        5123 => u16::from_le_bytes([b[p], b[p + 1]]) as f64,
                        5122 => i16::from_le_bytes([b[p], b[p + 1]]) as f64,
                        5121 => b[p] as f64,
                        _ => b[p] as i8 as f64,
                    }
                })
                .collect();
            out.push(row);
        }
        let norm = a.get("normalized").and_then(|x| x.as_bool()).unwrap_or(false);
        let div = if norm {
            match ct {
                5121 => 255.0,
                5123 => 65535.0,
                5120 => 127.0,
                5122 => 32767.0,
                _ => 1.0,
            }
        } else if color_hack && (ct == 5121 || ct == 5123) && nc >= 2 && a.get("name").map(|n| n.to_string().contains("COLOR")).unwrap_or(false) {
            if ct == 5121 {
                255.0
            } else {
                65535.0
            }
        } else {
            1.0
        };
        if div != 1.0 {
            for r in out.iter_mut() {
                for x in r.iter_mut() {
                    *x /= div;
                }
            }
        }
        Ok(out)
    }

    fn roots(&self) -> Vec<usize> {
        let nodes = self.js["nodes"].as_array().map(|a| a.len()).unwrap_or(0);
        if let Some(sc) = self.js["scenes"].as_array() {
            if !sc.is_empty() {
                let i = (gu(&self.js, "scene", 0) as usize).min(sc.len() - 1);
                if let Some(ns) = sc[i]["nodes"].as_array() {
                    if !ns.is_empty() {
                        return ns.iter().filter_map(|x| x.as_u64().map(|v| v as usize)).collect();
                    }
                }
            }
        }
        let mut kids = std::collections::HashSet::new();
        if let Some(a) = self.js["nodes"].as_array() {
            for n in a {
                if let Some(c) = n["children"].as_array() {
                    for x in c {
                        if let Some(v) = x.as_u64() {
                            kids.insert(v as usize);
                        }
                    }
                }
            }
        }
        (0..nodes).filter(|i| !kids.contains(i)).collect()
    }
}

type M4 = [[f64; 4]; 4];
fn m4_eye() -> M4 {
    let mut m = [[0.0; 4]; 4];
    for i in 0..4 {
        m[i][i] = 1.0;
    }
    m
}
fn m4_mul(a: &M4, b: &M4) -> M4 {
    let mut r = [[0.0; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            r[i][j] = (0..4).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    r
}
fn fv(v: &Value, k: &str, d: &[f64]) -> Vec<f64> {
    v.get(k).and_then(|x| x.as_array()).map(|a| a.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect()).unwrap_or_else(|| d.to_vec())
}
fn qmat(node: &Value) -> M4 {
    if let Some(m) = node.get("matrix").and_then(|x| x.as_array()) {
        if m.len() == 16 {
            let mut r = [[0.0; 4]; 4];
            for i in 0..4 {
                for j in 0..4 {
                    r[j][i] = m[i * 4 + j].as_f64().unwrap_or(0.0);
                }
            }
            return r;
        }
    }
    let t = fv(node, "translation", &[0.0, 0.0, 0.0]);
    let s = fv(node, "scale", &[1.0, 1.0, 1.0]);
    let q = fv(node, "rotation", &[0.0, 0.0, 0.0, 1.0]);
    let (x, y, z, w) = (q[0], q[1], q[2], q[3]);
    let r = [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
        [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
        [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
    ];
    let mut m = m4_eye();
    for i in 0..3 {
        for j in 0..3 {
            m[i][j] = r[i][j] * s[j];
        }
        m[i][3] = t[i];
    }
    m
}

struct GlbPrim {
    nv: usize,
    nf: usize,
    prim: Value,
}

struct GlbMesh {
    v: Vec<V3>,
    f: Vec<[usize; 3]>,
    prims: Vec<GlbPrim>,
}

fn glb_walk(g: &Glb, ni: usize, m: M4, out: &mut GlbMesh, depth: usize) -> MResult<()> {
    if depth > 64 {
        return Ok(());
    }
    let node = match g.js["nodes"].get(ni) {
        Some(n) => n,
        None => return Ok(()),
    };
    let m = m4_mul(&m, &qmat(node));
    if let Some(mi) = node.get("mesh").and_then(|x| x.as_u64()) {
        if let Some(prims) = g.js["meshes"][mi as usize]["primitives"].as_array() {
            for prim in prims {
                if gu(prim, "mode", 4) != 4 {
                    continue;
                }
                let pi = match prim["attributes"]["POSITION"].as_u64() {
                    Some(p) => p as usize,
                    None => continue,
                };
                let p = g.acc(pi, false)?;
                let base = out.v.len();
                for r in &p {
                    let x = [r[0], r.get(1).copied().unwrap_or(0.0), r.get(2).copied().unwrap_or(0.0), 1.0];
                    let mut o = [0.0; 3];
                    for i in 0..3 {
                        o[i] = (0..4).map(|k| m[i][k] * x[k]).sum();
                    }
                    out.v.push(o);
                }
                let idx: Vec<usize> = match prim.get("indices").and_then(|x| x.as_u64()) {
                    Some(ii) => g.acc(ii as usize, false)?.into_iter().map(|r| r[0] as usize).collect(),
                    None => (0..p.len()).collect(),
                };
                let nf = idx.len() / 3;
                for t in 0..nf {
                    let tri = [idx[t * 3] + base, idx[t * 3 + 1] + base, idx[t * 3 + 2] + base];
                    if tri.iter().all(|&i| i < out.v.len()) {
                        out.f.push(tri);
                    } else {
                        out.f.push([base, base, base]);
                    }
                }
                out.prims.push(GlbPrim { nv: p.len(), nf, prim: prim.clone() });
            }
        }
    }
    if let Some(ch) = node.get("children").and_then(|x| x.as_array()) {
        for c in ch {
            if let Some(c) = c.as_u64() {
                glb_walk(g, c as usize, m, out, depth + 1)?;
            }
        }
    }
    Ok(())
}

fn glb_with(g: &Glb) -> MResult<GlbMesh> {
    let mut used = vec![];
    for k in ["extensionsRequired", "extensionsUsed"] {
        if let Some(a) = g.js[k].as_array() {
            used.extend(a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())));
        }
    }
    if used.iter().any(|u| u == "KHR_draco_mesh_compression" || u == "EXT_meshopt_compression") {
        return merr("Ce .glb est compressé (Draco/Meshopt). Ouvre-le dans Blender puis réexporte-le en .glb SANS compression (décoche « Compression »).");
    }
    let mut out = GlbMesh { v: vec![], f: vec![], prims: vec![] };
    for ni in g.roots() {
        glb_walk(g, ni, m4_eye(), &mut out, 0)?;
    }
    if out.v.is_empty() {
        return merr("Le fichier .glb ne contient pas de forme.");
    }
    Ok(out)
}

fn glb(data: &[u8]) -> MResult<GlbMesh> {
    let g = glb_parse(data)?;
    glb_with(&g)
}

// ------------------------------------------------------------------ couleurs et textures
pub fn lin2srgb(c: f64) -> f64 {
    let c = c.clamp(0.0, 1.0);
    (if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }) * 255.0
}

fn rgb_only(mut im: Rgba) -> Rgba {
    for p in im.data.chunks_exact_mut(4) {
        p[3] = 255;
    }
    im
}

pub fn load_rich(data: &[u8], name: &str, resdir: Option<&Path>) -> MResult<Rich> {
    let n = name.to_lowercase();
    if n.ends_with(".glb") {
        return glb_rich(data);
    }
    if n.ends_with(".obj") {
        if let Some(rd) = resdir {
            if let Some(r) = obj_rich(data, rd) {
                return Ok(r);
            }
        }
    }
    let (v, f) = load_mesh(data, name)?;
    let nf = f.len();
    let mut out = Rich { v, f, uv: None, fm: vec![0; nf], mats: vec![Mat::none()], vc: None };
    if n.ends_with(".obj") {
        obj_vcolors(data, &mut out);
    }
    Ok(out)
}

fn obj_vcolors(data: &[u8], out: &mut Rich) {
    let mut c: Vec<Option<V3>> = vec![];
    for line in String::from_utf8_lossy(data).lines() {
        let p: Vec<&str> = line.split_whitespace().collect();
        if !p.is_empty() && p[0] == "v" {
            c.push(if p.len() >= 7 { Some([pf(p[4]), pf(p[5]), pf(p[6])]) } else { None });
        }
    }
    if !c.is_empty() && c.iter().all(|x| x.is_some()) && c.len() == out.v.len() {
        let c: Vec<V3> = c.into_iter().map(|x| x.unwrap()).collect();
        let mx = c.iter().flat_map(|x| x.iter()).cloned().fold(f64::MIN, f64::max);
        let k = if mx <= 1.0 { 255.0 } else { 1.0 };
        out.vc = Some(c.into_iter().map(|x| [x[0] * k, x[1] * k, x[2] * k]).collect());
    }
}

fn glb_rich(data: &[u8]) -> MResult<Rich> {
    let g = glb_parse(data)?;
    let gm = glb_with(&g)?;
    let mut imgs: HashMap<usize, Option<Rgba>> = HashMap::new();
    let mut image = |ti: usize| -> Option<Rgba> {
        if let Some(i) = imgs.get(&ti) {
            return i.clone();
        }
        let im = (|| {
            let src = g.js["textures"][ti]["source"].as_u64()? as usize;
            let bv = &g.js["bufferViews"][g.js["images"][src]["bufferView"].as_u64()? as usize];
            let o = gu(bv, "byteOffset", 0) as usize;
            let l = bv["byteLength"].as_u64()? as usize;
            Rgba::decode(g.bin.get(o..o + l)?).map(rgb_only)
        })();
        imgs.insert(ti, im.clone());
        im
    };
    let mut mats: Vec<Mat> = vec![];
    let mut matidx: HashMap<Option<u64>, usize> = HashMap::new();
    let mut uvs: Vec<Vec<[f64; 2]>> = vec![];
    let mut vcs: Vec<Option<Vec<V3>>> = vec![];
    let mut fms: Vec<usize> = vec![];
    let (mut has_uv, mut has_vc) = (false, false);
    for p in &gm.prims {
        let at = &p.prim["attributes"];
        if let Some(t) = at["TEXCOORD_0"].as_u64() {
            uvs.push(g.acc(t as usize, true)?.into_iter().map(|r| [r[0], r.get(1).copied().unwrap_or(0.0)]).collect());
            has_uv = true;
        } else {
            uvs.push(vec![[0.5, 0.5]; p.nv]);
        }
        if let Some(c) = at["COLOR_0"].as_u64() {
            let a = &g.js["accessors"][c as usize];
            let ct = gu(a, "componentType", 5126);
            let mut col = g.acc(c as usize, true)?;
            let norm = a.get("normalized").and_then(|x| x.as_bool()).unwrap_or(false);
            let named = (ct == 5121 || ct == 5123) && a.get("name").map(|n| n.to_string().contains("COLOR")).unwrap_or(false);
            if !norm && !named {
                let d = if ct == 5121 { 255.0 } else if ct == 5123 { 65535.0 } else { 1.0 };
                for r in col.iter_mut() {
                    for x in r.iter_mut() {
                        *x /= d;
                    }
                }
            }
            vcs.push(Some(col.into_iter().map(|r| [lin2srgb(r[0]), lin2srgb(r.get(1).copied().unwrap_or(0.0)), lin2srgb(r.get(2).copied().unwrap_or(0.0))]).collect()));
            has_vc = true;
        } else {
            vcs.push(None);
        }
        let mi = p.prim.get("material").and_then(|x| x.as_u64());
        let id = if let Some(&id) = matidx.get(&mi) {
            id
        } else {
            let m = mi.and_then(|i| g.js["materials"].get(i as usize)).cloned().unwrap_or(Value::Null);
            let pbr = &m["pbrMetallicRoughness"];
            let fac = fv(pbr, "baseColorFactor", &[1.0, 1.0, 1.0, 1.0]);
            let im = pbr["baseColorTexture"]["index"].as_u64().and_then(|t| image(t as usize));
            let col = if pbr.get("baseColorFactor").is_some() { Some([lin2srgb(fac[0]), lin2srgb(fac[1]), lin2srgb(fac[2])]) } else { None };
            mats.push(Mat { color: col, image: im, factor: [fac[0], fac[1], fac[2]] });
            matidx.insert(mi, mats.len() - 1);
            mats.len() - 1
        };
        fms.extend(std::iter::repeat(id).take(p.nf));
    }
    let uv = if has_uv { Some(uvs.iter().flatten().cloned().collect::<Vec<_>>()) } else { None };
    let vc = if has_vc {
        let mut o = vec![];
        for (c, u) in vcs.iter().zip(uvs.iter()) {
            match c {
                Some(c) => o.extend_from_slice(c),
                None => o.extend(std::iter::repeat([-1.0; 3]).take(u.len())),
            }
        }
        Some(o)
    } else {
        None
    };
    let nf = gm.f.len();
    Ok(Rich {
        v: gm.v,
        f: gm.f,
        uv,
        fm: if fms.len() == nf { fms } else { vec![0; nf] },
        mats: if mats.is_empty() { vec![Mat::none()] } else { mats },
        vc,
    })
}

fn find(resdir: &Path, fname: &str) -> Option<std::path::PathBuf> {
    let base = fname.replace('\\', "/");
    let base = base.rsplit('/').next().unwrap_or("").to_lowercase();
    for e in std::fs::read_dir(resdir).ok()?.flatten() {
        if e.file_name().to_string_lossy().to_lowercase() == base {
            return Some(e.path());
        }
    }
    None
}

fn obj_rich(data: &[u8], resdir: &Path) -> Option<Rich> {
    let txt = String::from_utf8_lossy(data);
    let lines: Vec<&str> = txt.lines().collect();
    let mut mats: Vec<(String, Mat)> = vec![];
    for l in &lines {
        if !l.starts_with("mtllib ") {
            continue;
        }
        let lib = l[7..].trim();
        let path = match find(resdir, lib) {
            Some(p) => p,
            None => continue,
        };
        let content = std::fs::read(&path).ok()?;
        let content = String::from_utf8_lossy(&content);
        let mut cur: Option<usize> = None;
        for l2 in content.lines() {
            let p: Vec<&str> = l2.split_whitespace().collect();
            if p.is_empty() {
                continue;
            }
            if p[0] == "newmtl" {
                let nm = p[1..].join(" ");
                if let Some(i) = mats.iter().position(|m| m.0 == nm) {
                    mats[i].1 = Mat::none();
                    cur = Some(i);
                } else {
                    mats.push((nm, Mat::none()));
                    cur = Some(mats.len() - 1);
                }
            } else if let Some(c) = cur {
                if p[0] == "Kd" && p.len() >= 4 {
                    mats[c].1.color = Some([(pf(p[1]) * 255.0).clamp(0.0, 255.0), (pf(p[2]) * 255.0).clamp(0.0, 255.0), (pf(p[3]) * 255.0).clamp(0.0, 255.0)]);
                } else if p[0] == "map_Kd" {
                    if let Some(tp) = find(resdir, p[p.len() - 1]) {
                        if let Ok(b) = std::fs::read(&tp) {
                            mats[c].1.image = Rgba::decode(&b).map(rgb_only);
                        }
                    }
                }
            }
        }
    }
    if mats.is_empty() {
        return None;
    }
    let names: Vec<String> = mats.iter().map(|m| m.0.clone()).collect();
    let mut v: Vec<V3> = vec![];
    let mut vt: Vec<[f64; 2]> = vec![];
    let mut vc: Vec<V3> = vec![];
    let mut uvc: Vec<[f64; 2]> = vec![];
    let mut fm = vec![];
    let mut cur: Option<usize> = None;
    for l in &lines {
        let p: Vec<&str> = l.split_whitespace().collect();
        if p.is_empty() {
            continue;
        }
        match p[0] {
            "v" if p.len() >= 4 => v.push([pf(p[1]), pf(p[2]), pf(p[3])]),
            "vt" if p.len() >= 3 => vt.push([pf(p[1]), 1.0 - pf(p[2])]),
            "usemtl" => {
                let nm = p[1..].join(" ");
                cur = names.iter().position(|n| *n == nm);
            }
            "f" if p.len() >= 4 => {
                let mut cs = vec![];
                for t in &p[1..] {
                    let q: Vec<&str> = t.split('/').collect();
                    let vi: i64 = q[0].parse().unwrap_or(0);
                    let vi = if vi > 0 { vi - 1 } else { v.len() as i64 + vi };
                    let ti = if q.len() > 1 && !q[1].is_empty() {
                        let t: i64 = q[1].parse().unwrap_or(0);
                        Some(if t > 0 { t - 1 } else { vt.len() as i64 + t })
                    } else {
                        None
                    };
                    cs.push((vi, ti));
                }
                for k in 1..cs.len() - 1 {
                    for &(vi, ti) in &[cs[0], cs[k], cs[k + 1]] {
                        if vi < 0 || vi as usize >= v.len() {
                            vc.push([0.0; 3]);
                        } else {
                            vc.push(v[vi as usize]);
                        }
                        uvc.push(match ti {
                            Some(t) if t >= 0 && (t as usize) < vt.len() => vt[t as usize],
                            _ => [0.5, 0.5],
                        });
                    }
                    fm.push(cur.unwrap_or(names.len()));
                }
            }
            _ => {}
        }
    }
    if vc.is_empty() {
        return None;
    }
    let mut ms: Vec<Mat> = mats.into_iter().map(|m| m.1).collect();
    ms.push(Mat::none());
    let n = vc.len() / 3;
    Some(Rich { v: vc, f: (0..n).map(|t| [t * 3, t * 3 + 1, t * 3 + 2]).collect(), uv: Some(uvc), fm, mats: ms, vc: None })
}

// ------------------------------------------------------------------ allègement
type Attempt = (Vec<usize>, Vec<[usize; 3]>, Vec<usize>);

/// Allège un objet trop détaillé (regroupement des sommets sur une grille). Garde matériaux, UV et couleurs.
pub fn simplify(v: &[V3], f: &[[usize; 3]], target: usize, fm: Option<&[usize]>, uv: Option<&[[f64; 2]]>, vc: Option<&[V3]>) -> (Vec<V3>, Vec<[usize; 3]>, Option<Vec<usize>>, Option<Vec<[f64; 2]>>, Option<Vec<V3>>) {
    if f.len() <= target {
        return (v.to_vec(), f.to_vec(), fm.map(|x| x.to_vec()), uv.map(|x| x.to_vec()), vc.map(|x| x.to_vec()));
    }
    let nf = f.len();
    let fmv: Vec<usize> = fm.map(|x| x.to_vec()).unwrap_or_else(|| vec![0; nf]);
    let mut lo = [f64::MAX; 3];
    let mut hi = [f64::MIN; 3];
    for p in v {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let mut ext = (0..3).map(|k| hi[k] - lo[k]).fold(0.0, f64::max);
    if ext == 0.0 {
        ext = 1.0;
    }
    let corner: Vec<usize> = f.iter().flat_map(|t| t.iter().cloned()).collect();
    let attempt = |res: usize, uvq: usize| -> Attempt {
        let mut map: HashMap<[i64; 6], usize> = HashMap::with_capacity(corner.len() / 2);
        let mut inv = Vec::with_capacity(corner.len());
        for (ci, &c) in corner.iter().enumerate() {
            let p = v[c];
            let mut key = [0i64; 6];
            for k in 0..3 {
                key[k] = ((p[k] - lo[k]) / ext * res as f64).floor() as i64;
            }
            key[3] = fmv[ci / 3] as i64;
            if uvq > 0 {
                let u = uv.unwrap()[c];
                key[4] = (u[0] * uvq as f64).floor() as i64;
                key[5] = (u[1] * uvq as f64).floor() as i64;
            }
            let n = map.len();
            inv.push(*map.entry(key).or_insert(n));
        }
        let mut seen = std::collections::HashSet::new();
        let mut nfv = vec![];
        let mut nfm = vec![];
        for t in 0..nf {
            let tri = [inv[t * 3], inv[t * 3 + 1], inv[t * 3 + 2]];
            if tri[0] == tri[1] || tri[1] == tri[2] || tri[0] == tri[2] {
                continue;
            }
            let mut s = tri;
            s.sort();
            if seen.insert(s) {
                nfv.push(tri);
                nfm.push(fmv[t]);
            }
        }
        (inv, nfv, nfm)
    };
    let mut best: Option<Attempt> = None;
    let uvqs: Vec<usize> = if uv.is_some() { vec![8, 0] } else { vec![0] };
    for uvq in uvqs {
        let (mut lo_r, mut hi_r) = (3i64, 1024i64);
        while lo_r <= hi_r {
            let mid = (lo_r + hi_r) / 2;
            let r = attempt(mid as usize, uvq);
            if r.1.len() <= target {
                best = Some(r);
                lo_r = mid + 1;
            } else {
                hi_r = mid - 1;
            }
        }
        if best.is_some() {
            break;
        }
    }
    let (inv, nfv, nfm) = best.unwrap_or_else(|| attempt(3, 0));
    let n = inv.iter().max().map(|m| m + 1).unwrap_or(0);
    let mut cnt = vec![0f64; n];
    let mut sv = vec![[0f64; 3]; n];
    let mut su = vec![[0f64; 2]; n];
    let mut sc = vec![[0f64; 3]; n];
    let mut cc = vec![0f64; n];
    for (ci, &c) in corner.iter().enumerate() {
        let g = inv[ci];
        cnt[g] += 1.0;
        for k in 0..3 {
            sv[g][k] += v[c][k];
        }
        if let Some(uv) = uv {
            su[g][0] += uv[c][0];
            su[g][1] += uv[c][1];
        }
        if let Some(vc) = vc {
            if vc[c][0] >= 0.0 {
                cc[g] += 1.0;
                for k in 0..3 {
                    sc[g][k] += vc[c][k];
                }
            }
        }
    }
    let mut used = vec![false; n];
    for t in &nfv {
        for &i in t {
            used[i] = true;
        }
    }
    let mut remap = vec![usize::MAX; n];
    let mut nv = vec![];
    let mut nuv = vec![];
    let mut nvc = vec![];
    for g in 0..n {
        if !used[g] {
            continue;
        }
        remap[g] = nv.len();
        let c = cnt[g].max(1.0);
        nv.push([sv[g][0] / c, sv[g][1] / c, sv[g][2] / c]);
        nuv.push([su[g][0] / c, su[g][1] / c]);
        nvc.push(if cc[g] > 0.0 { [sc[g][0] / cc[g], sc[g][1] / cc[g], sc[g][2] / cc[g]] } else { [-1.0; 3] });
    }
    let nfv: Vec<[usize; 3]> = nfv.into_iter().map(|t| [remap[t[0]], remap[t[1]], remap[t[2]]]).collect();
    (nv, nfv, fm.map(|_| nfm), uv.map(|_| nuv), vc.map(|_| nvc))
}

pub fn simplify_rich(r: Rich, target: usize) -> Rich {
    if r.f.len() <= target {
        return r;
    }
    let (v, f, fm, uv, vc) = simplify(&r.v, &r.f, target, Some(&r.fm), r.uv.as_deref(), r.vc.as_deref());
    Rich { v, f, fm: fm.unwrap(), uv, vc, mats: r.mats }
}
