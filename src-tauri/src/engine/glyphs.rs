//! Contours de lettres (polices .ttf/.otf) -> polygones, trous, triangulation (port de glyphs.py).
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

pub type P2 = [f64; 2];
pub type Poly = Vec<P2>;

struct PolyPen {
    polys: Vec<Poly>,
    cur: Poly,
    steps: usize,
    sc: f64,
    x: f64,
}
impl PolyPen {
    fn pt(&self, x: f32, y: f32) -> P2 {
        [x as f64 * self.sc + self.x, y as f64 * self.sc]
    }
    fn close(&mut self) {
        if self.cur.len() > 2 {
            self.polys.push(std::mem::take(&mut self.cur));
        }
        self.cur.clear();
    }
}
impl ttf_parser::OutlineBuilder for PolyPen {
    fn move_to(&mut self, x: f32, y: f32) {
        if !self.cur.is_empty() {
            self.close();
        }
        self.cur = vec![self.pt(x, y)];
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.pt(x, y);
        self.cur.push(p);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let p0 = *self.cur.last().unwrap_or(&[0.0, 0.0]);
        let p1 = self.pt(x1, y1);
        let p2 = self.pt(x, y);
        let s = self.steps;
        for i in 1..=s {
            let t = i as f64 / s as f64;
            let mt = 1.0 - t;
            self.cur.push([
                mt * mt * p0[0] + 2.0 * mt * t * p1[0] + t * t * p2[0],
                mt * mt * p0[1] + 2.0 * mt * t * p1[1] + t * t * p2[1],
            ]);
        }
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let p0 = *self.cur.last().unwrap_or(&[0.0, 0.0]);
        let p1 = self.pt(x1, y1);
        let p2 = self.pt(x2, y2);
        let p3 = self.pt(x, y);
        let s = self.steps;
        for i in 1..=s {
            let t = i as f64 / s as f64;
            let mt = 1.0 - t;
            let a = mt * mt * mt;
            let b = 3.0 * mt * mt * t;
            let c = 3.0 * mt * t * t;
            let d = t * t * t;
            self.cur.push([a * p0[0] + b * p1[0] + c * p2[0] + d * p3[0], a * p0[1] + b * p1[1] + c * p2[1] + d * p3[1]]);
        }
    }
    fn close(&mut self) {
        PolyPen::close(self);
    }
}

/// Cache des fichiers de police chargés (octets).
fn cache() -> &'static Mutex<HashMap<String, Arc<Vec<u8>>>> {
    static C: OnceLock<Mutex<HashMap<String, Arc<Vec<u8>>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn font_bytes(path: &str) -> Option<Arc<Vec<u8>>> {
    if let Some(b) = cache().lock().unwrap().get(path) {
        return Some(b.clone());
    }
    let b = Arc::new(std::fs::read(path).ok()?);
    cache().lock().unwrap().insert(path.to_string(), b.clone());
    Some(b)
}

pub fn font_has_letters(data: &[u8]) -> bool {
    match ttf_parser::Face::parse(data, 0) {
        Ok(f) => "AEIOUaeiou0123456789".chars().any(|c| f.glyph_index(c).is_some()),
        Err(_) => false,
    }
}

fn text_polys(txt: &str, data: &[u8]) -> Vec<Poly> {
    let face = match ttf_parser::Face::parse(data, 0) {
        Ok(f) => f,
        Err(_) => return vec![],
    };
    let upm = face.units_per_em() as f64;
    let sc = 1.0 / upm;
    let mut x = 0.0;
    let mut out = vec![];
    for ch in txt.chars() {
        let gid = match face.glyph_index(ch) {
            Some(g) => g,
            None => {
                x += 0.3;
                continue;
            }
        };
        let mut pen = PolyPen { polys: vec![], cur: vec![], steps: 10, sc, x };
        face.outline_glyph(gid, &mut pen);
        pen.close();
        out.extend(pen.polys);
        match face.glyph_hor_advance(gid) {
            Some(a) => x += a as f64 * sc,
            None => x += 0.6,
        }
    }
    out
}

#[inline]
fn allclose(a: P2, b: P2) -> bool {
    (a[0] - b[0]).abs() <= 1e-8 + 1e-5 * b[0].abs() && (a[1] - b[1]).abs() <= 1e-8 + 1e-5 * b[1].abs()
}

pub fn area(p: &[P2]) -> f64 {
    let n = p.len();
    let mut s = 0.0;
    for i in 0..n {
        let j = (i + 1) % n;
        s += p[i][0] * p[j][1] - p[j][0] * p[i][1];
    }
    0.5 * s
}

fn point_in_poly(poly: &[P2], pt: P2) -> bool {
    let (x, y) = (pt[0], pt[1]);
    let n = poly.len();
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = (poly[i][0], poly[i][1]);
        let (xj, yj) = (poly[j][0], poly[j][1]);
        if ((yi > y) != (yj > y)) && (x < (xj - xi) * (y - yi) / (yj - yi + 1e-20) + xi) {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn dp_simplify(p: Poly, eps: f64) -> Poly {
    if eps <= 0.0 || p.len() < 8 {
        return p;
    }
    let mut q = p.clone();
    q.push(p[0]);
    fn rec(q: &[P2], a: usize, b: usize, eps: f64, out: &mut Vec<usize>) {
        if b <= a + 1 {
            out.push(a);
            return;
        }
        let (pa, pb) = (q[a], q[b]);
        let d = [pb[0] - pa[0], pb[1] - pa[1]];
        let l = d[0].hypot(d[1]);
        let mut best = 0;
        let mut bd = -1.0;
        for (k, s) in q[a + 1..b].iter().enumerate() {
            let dist = if l > 1e-12 { (d[0] * (s[1] - pa[1]) - d[1] * (s[0] - pa[0])).abs() / l } else { (s[0] - pa[0]).hypot(s[1] - pa[1]) };
            if dist > bd {
                bd = dist;
                best = k;
            }
        }
        if bd > eps {
            rec(q, a, a + 1 + best, eps, out);
            rec(q, a + 1 + best, b, eps, out);
        } else {
            out.push(a);
        }
    }
    let mut idx = vec![];
    rec(&q, 0, q.len() - 1, eps, &mut idx);
    let r: Poly = idx.iter().map(|&i| q[i]).collect();
    if r.len() >= 3 {
        r
    } else {
        p
    }
}

/// Groupes (contour extérieur, trous) du texte. Coordonnées en « em ».
pub fn glyph_polys(txt: &str, data: &[u8], eps: f64, min_area: f64) -> Vec<(Poly, Vec<Poly>)> {
    let mut polys: Vec<Poly> = vec![];
    for mut p in text_polys(txt, data) {
        if p.len() > 1 && allclose(p[0], *p.last().unwrap()) {
            p.pop();
        }
        let mut keep = vec![p[0]];
        for i in 1..p.len() {
            let d = [p[i][0] - p[i - 1][0], p[i][1] - p[i - 1][1]];
            if d[0].hypot(d[1]) > 1e-6 {
                keep.push(p[i]);
            }
        }
        let p = dp_simplify(keep, eps);
        if area(&p).abs() < min_area || p.len() < 3 {
            continue;
        }
        polys.push(p);
    }
    if polys.is_empty() {
        return vec![];
    }
    let ar: Vec<f64> = polys.iter().map(|p| area(p)).collect();
    let big = ar.iter().enumerate().max_by(|a, b| a.1.abs().partial_cmp(&b.1.abs()).unwrap()).unwrap().0;
    let osign = ar[big].signum();
    let mut groups: Vec<(Poly, Vec<Poly>)> = vec![];
    let mut holes: Vec<Poly> = vec![];
    for (p, a) in polys.into_iter().zip(ar.iter()) {
        if a.signum() == osign {
            let mut o = p;
            if *a < 0.0 {
                o.reverse();
            }
            groups.push((o, vec![]));
        } else {
            let mut h = p;
            if *a > 0.0 {
                h.reverse();
            }
            holes.push(h);
        }
    }
    for h in holes {
        let cands: Vec<usize> = (0..groups.len()).filter(|&i| point_in_poly(&groups[i].0, h[0])).collect();
        if cands.is_empty() {
            continue;
        }
        let i = *cands.iter().min_by(|&&a, &&b| area(&groups[a].0).abs().partial_cmp(&area(&groups[b].0).abs()).unwrap()).unwrap();
        groups[i].1.push(h);
    }
    groups
}

fn seg_inter(a: P2, b: P2, c: P2, d: P2) -> bool {
    let cr = |o: P2, u: P2, v: P2| (u[0] - o[0]) * (v[1] - o[1]) - (u[1] - o[1]) * (v[0] - o[0]);
    let d1 = cr(c, d, a);
    let d2 = cr(c, d, b);
    let d3 = cr(a, b, c);
    let d4 = cr(a, b, d);
    (d1 * d2 < 0.0) && (d3 * d4 < 0.0)
}

/// Relie les trous au contour extérieur (un seul polygone simple).
pub fn bridge(o: &[P2], holes: &[Poly]) -> Poly {
    let mut poly: Poly = o.to_vec();
    let mut hs: Vec<&Poly> = holes.iter().collect();
    hs.sort_by(|a, b| {
        let ma = a.iter().map(|p| p[0]).fold(f64::MIN, f64::max);
        let mb = b.iter().map(|p| p[0]).fold(f64::MIN, f64::max);
        mb.partial_cmp(&ma).unwrap()
    });
    for h in hs {
        let hi = h.iter().enumerate().max_by(|a, b| a.1[0].partial_cmp(&b.1[0]).unwrap()).unwrap().0;
        let hp = h[hi];
        let mut edges: Vec<(P2, P2)> = (0..poly.len()).map(|i| (poly[i], poly[(i + 1) % poly.len()])).collect();
        for hh in holes {
            for i in 0..hh.len() {
                edges.push((hh[i], hh[(i + 1) % hh.len()]));
            }
        }
        let mut best: Option<usize> = None;
        let mut bd = 1e9;
        for (k, &op) in poly.iter().enumerate() {
            let dd = (op[0] - hp[0]).hypot(op[1] - hp[1]);
            if dd >= bd {
                continue;
            }
            let blocked = edges.iter().any(|&(a, b)| {
                !(allclose(a, op) || allclose(b, op) || allclose(a, hp) || allclose(b, hp)) && seg_inter(hp, op, a, b)
            });
            if blocked {
                continue;
            }
            best = Some(k);
            bd = dd;
        }
        let best = best.unwrap_or(0);
        let hr: Poly = (0..h.len()).map(|i| h[(hi + i) % h.len()]).collect();
        let mut np: Poly = poly[..=best].to_vec();
        np.extend_from_slice(&hr);
        np.push(hr[0]);
        np.push(poly[best]);
        np.extend_from_slice(&poly[best + 1..]);
        poly = np;
    }
    poly
}

/// Triangulation par oreilles (même algorithme que earclip()).
pub fn earclip(p: &[P2]) -> Vec<[usize; 3]> {
    let mut idx: Vec<usize> = (0..p.len()).collect();
    let mut tris = vec![];
    let cr = |o: P2, u: P2, v: P2| (u[0] - o[0]) * (v[1] - o[1]) - (u[1] - o[1]) * (v[0] - o[0]);
    let mut guard = 0;
    while idx.len() > 3 && guard < 200000 {
        guard += 1;
        let mut found = false;
        let n = idx.len();
        for k in 0..n {
            let i0 = idx[(k + n - 1) % n];
            let i1 = idx[k];
            let i2 = idx[(k + 1) % n];
            let (a, b, c) = (p[i0], p[i1], p[i2]);
            if cr(a, b, c) <= 1e-12 {
                continue;
            }
            let mut ok = true;
            for &j in &idx {
                if j == i0 || j == i1 || j == i2 {
                    continue;
                }
                let q = p[j];
                if allclose(q, a) || allclose(q, b) || allclose(q, c) {
                    continue;
                }
                if cr(a, b, q) >= 0.0 && cr(b, c, q) >= 0.0 && cr(c, a, q) >= 0.0 {
                    ok = false;
                    break;
                }
            }
            if ok {
                tris.push([i0, i1, i2]);
                idx.remove(k);
                found = true;
                break;
            }
        }
        if !found {
            tris.push([idx[idx.len() - 1], idx[0], idx[1]]);
            idx.remove(0);
        }
    }
    if idx.len() == 3 {
        tris.push([idx[0], idx[1], idx[2]]);
    }
    tris
}
