//! Chaînes dessinées à la souris et pics posés sur l'arme.
//! Tout est en coordonnées du modèle GTA (Z = haut, mètres). Le même code sert
//! à l'aperçu (reconstruit par le serveur) et à l'export : rendu identique.
use super::toy::{add, cross, dot, norm, scale, sub, V3};
use super::img::Rgba;
use serde_json::Value;
use std::f64::consts::PI;

pub struct Mesh {
    pub v: Vec<V3>,
    pub n: Vec<V3>,
    pub f: Vec<[usize; 3]>,
    /// coordonnées de texture (vide = couleur unie)
    pub uv: Vec<[f64; 2]>,
    /// point autour duquel on tourne / agrandit l'objet
    pub pivot: V3,
}

fn nz(a: V3) -> V3 {
    let l = norm(a);
    if l < 1e-12 {
        [0.0, 0.0, 1.0]
    } else {
        scale(a, 1.0 / l)
    }
}
fn num(o: &Value, k: &str, d: f64) -> f64 {
    o.get(k).and_then(|x| x.as_f64()).unwrap_or(d)
}
fn txt<'a>(o: &'a Value, k: &str, d: &'a str) -> &'a str {
    o.get(k).and_then(|x| x.as_str()).unwrap_or(d)
}
fn v3(x: &Value) -> Option<V3> {
    let a = x.as_array()?;
    Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?])
}
fn lerp(a: V3, b: V3, t: f64) -> V3 {
    add(a, scale(sub(b, a), t))
}

impl Mesh {
    fn new() -> Self {
        Mesh { v: vec![], n: vec![], f: vec![], uv: vec![], pivot: [0.0; 3] }
    }
    fn vert(&mut self, p: V3, n: V3) -> usize {
        self.v.push(p);
        self.n.push(n);
        self.v.len() - 1
    }
    /// triangle orienté vers l'extérieur (d'après les normales des sommets)
    fn tri(&mut self, a: usize, b: usize, c: usize) {
        let fnn = cross(sub(self.v[b], self.v[a]), sub(self.v[c], self.v[a]));
        let vn = add(add(self.n[a], self.n[b]), self.n[c]);
        if dot(fnn, vn) < 0.0 {
            self.f.push([a, c, b]);
        } else {
            self.f.push([a, b, c]);
        }
    }
    /// grille de sommets (rows x cols), refermée sur les colonnes, et sur les lignes si `wrap_rows`
    fn grid(&mut self, base: usize, rows: usize, cols: usize, wrap_rows: bool) {
        let rr = if wrap_rows { rows } else { rows.saturating_sub(1) };
        for i in 0..rr {
            let i2 = (i + 1) % rows;
            for j in 0..cols {
                let j2 = (j + 1) % cols;
                let (a, b, c, d) = (base + i * cols + j, base + i2 * cols + j, base + i2 * cols + j2, base + i * cols + j2);
                self.tri(a, b, c);
                self.tri(a, c, d);
            }
        }
    }
    fn cap(&mut self, base: usize, cols: usize, center: V3, n: V3) {
        let c = self.vert(center, n);
        for j in 0..cols {
            let (a, b) = (base + j, base + (j + 1) % cols);
            // la normale du centre donne le sens
            let fnn = cross(sub(self.v[a], center), sub(self.v[b], center));
            if dot(fnn, n) < 0.0 {
                self.f.push([c, b, a]);
            } else {
                self.f.push([c, a, b]);
            }
        }
    }
}

// ------------------------------------------------------------ courbes
fn cr(p0: V3, p1: V3, p2: V3, p3: V3, t: f64) -> V3 {
    let (t2, t3) = (t * t, t * t * t);
    let mut o = [0.0; 3];
    for k in 0..3 {
        o[k] = 0.5 * (2.0 * p1[k] + (-p0[k] + p2[k]) * t + (2.0 * p0[k] - 5.0 * p1[k] + 4.0 * p2[k] - p3[k]) * t2 + (-p0[k] + 3.0 * p1[k] - 3.0 * p2[k] + p3[k]) * t3);
    }
    o
}
/// courbe lissée (Catmull-Rom) puis rééchantillonnée à pas constant
fn smooth(pts: &[V3], closed: bool, step: f64) -> Vec<V3> {
    let mut p: Vec<V3> = vec![];
    for &q in pts {
        if p.last().map_or(true, |l| norm(sub(q, *l)) > 1e-5) {
            p.push(q);
        }
    }
    if closed && p.len() > 2 && norm(sub(p[0], p[p.len() - 1])) < 1e-4 {
        p.pop();
    }
    if p.len() < 2 {
        return p;
    }
    let n = p.len() as isize;
    let get = |i: isize| -> V3 {
        if closed {
            p[(((i % n) + n) % n) as usize]
        } else {
            p[i.clamp(0, n - 1) as usize]
        }
    };
    let segs = if closed { n } else { n - 1 };
    let mut dense = vec![];
    for i in 0..segs {
        for k in 0..8 {
            dense.push(cr(get(i - 1), get(i), get(i + 1), get(i + 2), k as f64 / 8.0));
        }
    }
    dense.push(if closed { p[0] } else { p[(n - 1) as usize] });
    resample(&dense, step, closed)
}
fn arclen(d: &[V3]) -> Vec<f64> {
    let mut acc = vec![0.0];
    for i in 1..d.len() {
        acc.push(acc[i - 1] + norm(sub(d[i], d[i - 1])));
    }
    acc
}
fn at_len(d: &[V3], acc: &[f64], s: f64) -> V3 {
    let mut j = match acc.binary_search_by(|x| x.partial_cmp(&s).unwrap_or(std::cmp::Ordering::Less)) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
    };
    j = j.min(d.len().saturating_sub(2));
    let seg = acc[j + 1] - acc[j];
    let t = if seg > 0.0 { ((s - acc[j]) / seg).clamp(0.0, 1.0) } else { 0.0 };
    lerp(d[j], d[j + 1], t)
}
/// `dense` : si `closed`, le dernier point est égal au premier
fn resample(dense: &[V3], step: f64, closed: bool) -> Vec<V3> {
    if dense.len() < 2 {
        return dense.to_vec();
    }
    let acc = arclen(dense);
    let total = *acc.last().unwrap_or(&0.0);
    let m = ((total / step.max(1e-5)).ceil() as usize).clamp(1, 20000);
    let mut out: Vec<V3> = (0..=m).map(|k| at_len(dense, &acc, total * k as f64 / m as f64)).collect();
    if closed {
        out.pop();
    }
    out
}
fn close_loop(p: &[V3]) -> Vec<V3> {
    let mut q = p.to_vec();
    if let Some(&f) = p.first() {
        q.push(f);
    }
    q
}
/// repères qui suivent la courbe sans vriller (transport parallèle) : (T, N, B)
fn frames(p: &[V3], closed: bool) -> Vec<(V3, V3, V3)> {
    let n = p.len();
    if n == 0 {
        return vec![];
    }
    let tan = |i: usize| -> V3 {
        if n == 1 {
            return [1.0, 0.0, 0.0];
        }
        let a = if i == 0 { if closed { p[n - 1] } else { p[0] } } else { p[i - 1] };
        let b = if i + 1 == n { if closed { p[0] } else { p[n - 1] } } else { p[i + 1] };
        nz(sub(b, a))
    };
    let t0 = tan(0);
    let up = if dot(t0, [0.0, 0.0, 1.0]).abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
    let mut nn = nz(sub(up, scale(t0, dot(up, t0))));
    let mut out = vec![];
    for i in 0..n {
        let t = tan(i);
        nn = nz(sub(nn, scale(t, dot(nn, t))));
        out.push((t, nn, cross(t, nn)));
    }
    out
}
/// tube à section ronde, rayon variable
fn sweep(m: &mut Mesh, p: &[V3], fr: &[(V3, V3, V3)], r: &[f64], sides: usize, closed: bool, caps: bool) {
    if p.len() < 2 {
        return;
    }
    let base = m.v.len();
    for i in 0..p.len() {
        let (_, nn, bb) = fr[i];
        for j in 0..sides {
            let a = 2.0 * PI * j as f64 / sides as f64;
            let d = add(scale(nn, a.cos()), scale(bb, a.sin()));
            m.vert(add(p[i], scale(d, r[i])), d);
        }
    }
    m.grid(base, p.len(), sides, closed);
    if caps && !closed {
        let last = p.len() - 1;
        let (t0, _, _) = fr[0];
        let (t1, _, _) = fr[last];
        // bouts : on refait un anneau avec la normale du bout pour des arêtes nettes
        let b0 = m.v.len();
        for j in 0..sides {
            let q = m.v[base + j];
            m.vert(q, scale(t0, -1.0));
        }
        m.cap(b0, sides, p[0], scale(t0, -1.0));
        let b1 = m.v.len();
        for j in 0..sides {
            let q = m.v[base + last * sides + j];
            m.vert(q, t1);
        }
        m.cap(b1, sides, p[last], t1);
    }
}
/// ruban plat (section rectangulaire)
fn sweep_rect(m: &mut Mesh, p: &[V3], fr: &[(V3, V3, V3)], w: f64, h: f64, closed: bool) {
    if p.len() < 2 {
        return;
    }
    // 4 faces (dessus, dessous, deux tranches), chacune sa normale pour des arêtes nettes
    // coin = p + N*(h/2)*cn + B*(w/2)*cb
    let faces: [((f64, f64), (f64, f64), usize); 4] = [((1.0, -1.0), (1.0, 1.0), 0), ((-1.0, -1.0), (-1.0, 1.0), 1), ((-1.0, 1.0), (1.0, 1.0), 2), ((-1.0, -1.0), (1.0, -1.0), 3)];
    for &((n0, b0), (n1, b1), k) in faces.iter() {
        let base = m.v.len();
        for i in 0..p.len() {
            let (_, nn, bb) = fr[i];
            let normal = match k {
                0 => nn,
                1 => scale(nn, -1.0),
                2 => bb,
                _ => scale(bb, -1.0),
            };
            let corner = |cn: f64, cb: f64| add(add(p[i], scale(nn, h / 2.0 * cn)), scale(bb, w / 2.0 * cb));
            m.vert(corner(n0, b0), normal);
            m.vert(corner(n1, b1), normal);
        }
        let rows = p.len();
        let rr = if closed { rows } else { rows - 1 };
        for i in 0..rr {
            let i2 = (i + 1) % rows;
            let (a, b, c, d) = (base + i * 2, base + i2 * 2, base + i2 * 2 + 1, base + i * 2 + 1);
            m.tri(a, b, c);
            m.tri(a, c, d);
        }
    }
    if !closed {
        for (idx, sgn) in [(0usize, -1.0), (p.len() - 1, 1.0)] {
            let (t, nn, bb) = fr[idx];
            let nrm = scale(t, sgn);
            let c = p[idx];
            let q = [
                add(add(c, scale(nn, h / 2.0)), scale(bb, w / 2.0)),
                add(add(c, scale(nn, h / 2.0)), scale(bb, -w / 2.0)),
                add(add(c, scale(nn, -h / 2.0)), scale(bb, -w / 2.0)),
                add(add(c, scale(nn, -h / 2.0)), scale(bb, w / 2.0)),
            ];
            let b = m.v.len();
            for x in q {
                m.vert(x, nrm);
            }
            m.tri(b, b + 1, b + 2);
            m.tri(b, b + 2, b + 3);
        }
    }
}
fn sphere(m: &mut Mesh, c: V3, r: f64, nu: usize, nv: usize) {
    let base = m.v.len();
    for i in 0..=nv {
        let t = PI * i as f64 / nv as f64;
        for j in 0..nu {
            let a = 2.0 * PI * j as f64 / nu as f64;
            let d = [t.sin() * a.cos(), t.sin() * a.sin(), t.cos()];
            m.vert(add(c, scale(d, r)), d);
        }
    }
    m.grid(base, nv + 1, nu, false);
}

// ------------------------------------------------------------ chaînes
/// maillon : anneau allongé dans le plan (T, w)
fn link(m: &mut Mesh, c: V3, t: V3, w: V3, a: f64, b: f64, r: f64, nu: usize, nv: usize) {
    let pl = nz(cross(t, w));
    let q = |th: f64| -> V3 {
        // ovale « stade » : un peu plus carré qu'une ellipse
        let (ct, st) = (th.cos(), th.sin());
        let sx = ct.abs().powf(0.75).copysign(ct);
        let sy = st.abs().powf(0.75).copysign(st);
        add(add(c, scale(t, a * sx)), scale(w, b * sy))
    };
    let base = m.v.len();
    for i in 0..nu {
        let th = 2.0 * PI * i as f64 / nu as f64;
        let p = q(th);
        let tt = nz(sub(q(th + 1e-3), q(th - 1e-3)));
        let mut on = nz(cross(tt, pl));
        if dot(on, sub(p, c)) < 0.0 {
            on = scale(on, -1.0);
        }
        for j in 0..nv {
            let ph = 2.0 * PI * j as f64 / nv as f64;
            let d = add(scale(on, ph.cos()), scale(pl, ph.sin()));
            m.vert(add(p, scale(d, r)), d);
        }
    }
    m.grid(base, nu, nv, true);
}

fn chain(ob: &Value) -> Option<Mesh> {
    let pts: Vec<V3> = ob.get("path")?.as_array()?.iter().filter_map(v3).collect();
    if pts.len() < 2 {
        return None;
    }
    let closed = ob.get("closed").and_then(|x| x.as_bool()).unwrap_or(false) && pts.len() > 2;
    let th = (num(ob, "thick", 6.0) / 1000.0).clamp(0.0005, 0.05);
    let sag = (num(ob, "sag", 0.0) / 100.0).clamp(0.0, 1.0);
    let det = txt(ob, "detail", "moyen");
    let dk = match det {
        "bas" => 0.6,
        "haut" => 1.5,
        _ => 1.0,
    };
    let style = txt(ob, "style", "maillons");
    // 1) courbe lisse, fine
    let mut c = smooth(&pts, closed, th * 0.25);
    if c.len() < 2 {
        return None;
    }
    // 2) affaissement (la chaîne pend sous son propre poids)
    if sag > 0.0 && !closed {
        let acc = arclen(&c);
        let total = *acc.last().unwrap_or(&0.0);
        for (i, p) in c.iter_mut().enumerate() {
            let s = if total > 0.0 { acc[i] / total } else { 0.0 };
            p[2] -= sag * total * 0.5 * 4.0 * s * (1.0 - s);
        }
    }
    let mut m = Mesh::new();
    let dense = if closed { close_loop(&c) } else { c.clone() };
    let acc = arclen(&dense);
    let total = *acc.last().unwrap_or(&0.0);
    if total < th {
        return None;
    }
    // pivot = moyenne des points tracés (l'interface sait le recalculer pour placer ses poignées)
    let cen = pts.iter().fold([0.0; 3], |s, p| add(s, *p));
    m.pivot = scale(cen, 1.0 / pts.len() as f64);
    let fr_all = frames(&dense, false);
    let near_frame = |s: f64| -> (V3, V3, V3) {
        let i = match acc.binary_search_by(|x| x.partial_cmp(&s).unwrap_or(std::cmp::Ordering::Less)) {
            Ok(i) => i,
            Err(i) => i.min(acc.len() - 1),
        };
        fr_all[i.min(fr_all.len() - 1)]
    };
    match style {
        "billes" => {
            let rb = th / 2.0;
            let pitch = th * 1.3;
            let n = ((total / pitch).floor() as usize).max(1);
            let (nu, nv) = (((12.0 * dk) as usize).max(6), ((8.0 * dk) as usize).max(4));
            let mut balls = vec![];
            for i in 0..=n {
                if closed && i == n {
                    break;
                }
                balls.push(at_len(&dense, &acc, (i as f64 * total / n as f64).min(total)));
            }
            for &b in &balls {
                sphere(&mut m, b, rb, nu, nv);
            }
            let k = if closed { balls.len() } else { balls.len() - 1 };
            for i in 0..k {
                let (a, b) = (balls[i], balls[(i + 1) % balls.len()]);
                let seg = vec![a, b];
                let fr = frames(&seg, false);
                sweep(&mut m, &seg, &fr, &[th * 0.12, th * 0.12], 6, false, false);
            }
        }
        "corde" => {
            let p = resample(&dense, th * 0.3, false);
            let fr = frames(&p, false);
            let acc2 = arclen(&p);
            let (rs, ro) = (th * 0.29, th * 0.22);
            let sides = ((7.0 * dk) as usize).max(5);
            for k in 0..3 {
                let off = k as f64 * 2.0 * PI / 3.0;
                let q: Vec<V3> = p
                    .iter()
                    .enumerate()
                    .map(|(i, &x)| {
                        let ph = 2.0 * PI * acc2[i] / (th * 3.2) + off;
                        let (_, nn, bb) = fr[i];
                        add(x, scale(add(scale(nn, ph.cos()), scale(bb, ph.sin())), ro))
                    })
                    .collect();
                let fq = frames(&q, false);
                sweep(&mut m, &q, &fq, &vec![rs; q.len()], sides, false, true);
            }
        }
        "cordon" => {
            let p = resample(&dense, th * 0.5, closed);
            let fr = frames(&p, closed);
            let sides = ((10.0 * dk) as usize).max(6);
            sweep(&mut m, &p, &fr, &vec![th / 2.0; p.len()], sides, closed, true);
        }
        "ruban" => {
            let p = resample(&dense, th * 0.5, closed);
            let fr = frames(&p, closed);
            sweep_rect(&mut m, &p, &fr, th * 1.6, (th * 0.18).max(0.0004), closed);
        }
        "slime" => {
            let p = resample(&dense, th * 0.35, closed);
            let fr = frames(&p, closed);
            let acc2 = arclen(&p);
            let r: Vec<f64> = acc2
                .iter()
                .map(|&s| {
                    let u = s / th;
                    let w = ((u * 0.71).sin() + (u * 1.37 + 1.3).sin() + (u * 0.33 + 2.0).sin()) / 3.0;
                    th / 2.0 * (0.8 + 0.35 * w)
                })
                .collect();
            let sides = ((10.0 * dk) as usize).max(6);
            sweep(&mut m, &p, &fr, &r, sides, closed, true);
            // gouttes qui pendent
            let every = th * 5.0;
            let nd = (acc2.last().copied().unwrap_or(0.0) / every) as usize;
            for d in 0..nd {
                let s = (d as f64 + 0.6) * every;
                let x = at_len(&p, &acc2, s);
                let len = th * (0.9 + 0.8 * ((d as f64 * 2.17).sin() * 0.5 + 0.5));
                let tip = add(x, [0.0, 0.0, -len]);
                let neck: Vec<V3> = (0..6).map(|k| lerp(x, tip, k as f64 / 5.0)).collect();
                let rr: Vec<f64> = (0..6).map(|k| th * (0.28 - 0.12 * (k as f64 / 5.0))).collect();
                let fn_ = frames(&neck, false);
                sweep(&mut m, &neck, &fn_, &rr, 8, false, false);
                sphere(&mut m, tip, th * 0.3, 10, 7);
            }
        }
        _ => {
            // maillons
            let r = th * 0.16;
            let a = th * 0.85 - r;
            let b = th * 0.5 - r;
            let pitch = 2.0 * (a - r) * 0.97;
            let n = ((total / pitch).floor() as usize).max(1);
            let step = total / n as f64;
            let (nu, nv) = (((16.0 * dk) as usize).max(8), ((6.0 * dk) as usize).max(4));
            for i in 0..n {
                let (s0, s1) = (i as f64 * step, ((i + 1) as f64 * step).min(total));
                let (p0, p1) = (at_len(&dense, &acc, s0), at_len(&dense, &acc, s1));
                let c = lerp(p0, p1, 0.5);
                let t = nz(sub(p1, p0));
                let (_, nn, bb) = near_frame((s0 + s1) / 2.0);
                let side = if i % 2 == 0 { nn } else { bb };
                let w = nz(sub(side, scale(t, dot(side, t))));
                link(&mut m, c, t, w, a, b, r, nu, nv);
            }
        }
    }
    Some(m)
}

// ------------------------------------------------------------ pics
fn spike(ob: &Value) -> Option<Mesh> {
    let at = v3(ob.get("at")?)?;
    let dir = nz(v3(ob.get("dir")?)?);
    let len = (num(ob, "len", 14.0) / 1000.0).clamp(0.001, 0.3);
    let rb = (num(ob, "width", 4.0) / 2000.0).clamp(0.0003, 0.05);
    let kind = txt(ob, "style", "pic");
    // rotation autour de la normale (degrés) : oriente la courbe des cornes et les arêtes de la pyramide
    let tw = num(ob, "twist", 0.0).to_radians();
    if kind == "pyramide" || kind == "rivet" {
        return turned(at, dir, len, rb, kind, tw);
    }
    // courbure = angle de l'arc en degrés (la corne suit un arc de cercle)
    let curve = match kind {
        "pic" => 0.0,
        _ => num(ob, "curve", 90.0).clamp(0.0, 200.0).to_radians(),
    };
    let rb = if kind == "epine" { rb * 0.6 } else { rb };
    let b0 = [-1.0, 0.0, 0.0];
    let b0 = if dot(dir, b0).abs() > 0.9 { [0.0, 0.0, 1.0] } else { b0 };
    let bend = rot_axis(nz(sub(b0, scale(dir, dot(b0, dir)))), dir, tw);
    let ns = if curve > 0.0 { 28 } else { 6 };
    let start = sub(at, scale(dir, len * 0.06));
    let mut p = vec![];
    let mut r = vec![];
    let pw = match kind {
        "corne" => 0.85,
        "epine" => 1.3,
        _ => 1.0,
    };
    for i in 0..=ns {
        let s = i as f64 / ns as f64;
        let (fw, fb) = arc(len, curve, s);
        p.push(add(add(start, scale(dir, fw)), scale(bend, fb)));
        r.push((rb * (1.0 - s).max(0.0).powf(pw)).max(if i == ns { 0.0 } else { rb * 0.015 }));
    }
    let mut m = Mesh::new();
    m.pivot = at;
    let fr = frames(&p, false);
    let sides = 16;
    sweep(&mut m, &p, &fr, &r, sides, false, false);
    // fond (dans la surface)
    let b = m.v.len();
    for j in 0..sides {
        let q = m.v[j];
        m.vert(q, scale(dir, -1.0));
    }
    m.cap(b, sides, p[0], scale(dir, -1.0));
    Some(m)
}

/// point de l'arc à la fraction s : (avance le long de la normale, écart vers le côté)
fn arc(len: f64, th: f64, s: f64) -> (f64, f64) {
    if th < 1e-4 {
        return (len * s, 0.0);
    }
    let rc = len / th;
    (rc * (th * s).sin(), rc * (1.0 - (th * s).cos()))
}

fn rot_axis(v: V3, k: V3, a: f64) -> V3 {
    let (c, s) = (a.cos(), a.sin());
    add(add(scale(v, c), scale(cross(k, v), s)), scale(k, dot(k, v) * (1.0 - c)))
}

/// pics « tournés » : pyramide (4 faces plates) et rivet-pic (socle + pointe)
fn turned(at: V3, dir: V3, len: f64, rb: f64, kind: &str, tw: f64) -> Option<Mesh> {
    let b0 = if dir[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
    let x = rot_axis(nz(sub(b0, scale(dir, dot(b0, dir)))), dir, tw);
    let z = cross(x, dir);
    let base = sub(at, scale(dir, len * 0.06));
    let loc = |r: f64, h: f64, a: f64| add(base, add(scale(dir, h), add(scale(x, r * a.cos()), scale(z, r * a.sin()))));
    let mut m = Mesh::new();
    m.pivot = at;
    let down = scale(dir, -1.0);
    if kind == "pyramide" {
        let c: Vec<V3> = (0..4).map(|k| loc(rb * 1.2, 0.0, PI / 4.0 + k as f64 * PI / 2.0)).collect();
        let top = add(base, scale(dir, len));
        for k in 0..4 {
            let (a, b) = (c[k], c[(k + 1) % 4]);
            let mut n = nz(cross(sub(b, a), sub(top, a)));
            if dot(n, sub(add(a, b), scale(base, 2.0))) < 0.0 {
                n = scale(n, -1.0);
            }
            let (i, j, t) = (m.vert(a, n), m.vert(b, n), m.vert(top, n));
            m.tri(i, j, t);
        }
        let q: Vec<usize> = c.iter().map(|&p| m.vert(p, down)).collect();
        m.tri(q[0], q[1], q[2]);
        m.tri(q[0], q[2], q[3]);
        return Some(m);
    }
    // rivet-pic : profil (rayon, hauteur), arêtes vives entre chaque tronçon
    let prof = [(rb, 0.0), (rb, len * 0.22), (rb * 0.82, len * 0.3), (rb * 0.06, len * 0.97), (0.0, len)];
    let sides = 20;
    for w in prof.windows(2) {
        let ((r0, y0), (r1, y1)) = (w[0], w[1]);
        let (nr, ny) = (y1 - y0, -(r1 - r0));
        let l = (nr * nr + ny * ny).sqrt().max(1e-12);
        let b = m.v.len();
        for j in 0..sides {
            let a = j as f64 / sides as f64 * 2.0 * PI;
            let n = nz(add(scale(dir, ny / l), add(scale(x, nr / l * a.cos()), scale(z, nr / l * a.sin()))));
            m.vert(loc(r0, y0, a), n);
            m.vert(loc(r1, y1, a), n);
        }
        for j in 0..sides {
            let (a, c) = (b + j * 2, b + ((j + 1) % sides) * 2);
            if r0 > 0.0 {
                m.tri(a, c, a + 1);
            }
            if r1 > 0.0 {
                m.tri(c, c + 1, a + 1);
            }
        }
    }
    let b = m.v.len();
    for j in 0..sides {
        let a = j as f64 / sides as f64 * 2.0 * PI;
        m.vert(loc(rb, 0.0, a), down);
    }
    m.cap(b, sides, base, down);
    Some(m)
}

/// image en 3D : le logo détouré devient une pièce en relief posée sur l'arme
/// (hauteur = opacité adoucie, plus un peu de relief tiré de la luminosité)
pub fn img3d(ob: &Value, im: &Rgba) -> Option<Mesh> {
    let at = v3(ob.get("at")?)?;
    let n = nz(v3(ob.get("dir")?)?);
    if im.w < 2 || im.h < 2 {
        return None;
    }
    let wm = num(ob, "width", 30.0).clamp(3.0, 300.0) / 1000.0;
    let dep = num(ob, "depth", 3.0).clamp(0.2, 30.0) / 1000.0;
    let rl = (num(ob, "relief", 50.0) / 100.0).clamp(0.0, 1.0);
    let tw = num(ob, "twist", 0.0).to_radians();
    let asp = im.h as f64 / im.w as f64;
    let hm = wm * asp;
    let nx = 150usize;
    let ny = ((nx as f64 * asp).round() as usize).clamp(8, 300);
    let (gw, gh) = (nx + 1, ny + 1);
    // échantillonnage bilinéaire de l'image (opacité + luminosité)
    let samp = |fx: f64, fy: f64| -> (f64, f64) {
        let x = (fx * (im.w - 1) as f64).clamp(0.0, (im.w - 1) as f64);
        let y = (fy * (im.h - 1) as f64).clamp(0.0, (im.h - 1) as f64);
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(im.w - 1), (y0 + 1).min(im.h - 1));
        let (tx, ty) = (x - x0 as f64, y - y0 as f64);
        let px = |xx: usize, yy: usize| {
            let i = (yy * im.w + xx) * 4;
            let d = &im.data;
            let a = d[i + 3] as f64 / 255.0;
            (a, a * (0.299 * d[i] as f64 + 0.587 * d[i + 1] as f64 + 0.114 * d[i + 2] as f64) / 255.0)
        };
        let (p00, p10, p01, p11) = (px(x0, y0), px(x1, y0), px(x0, y1), px(x1, y1));
        let a = (p00.0 * (1.0 - tx) + p10.0 * tx) * (1.0 - ty) + (p01.0 * (1.0 - tx) + p11.0 * tx) * ty;
        let la = (p00.1 * (1.0 - tx) + p10.1 * tx) * (1.0 - ty) + (p01.1 * (1.0 - tx) + p11.1 * tx) * ty;
        (a, if a > 1e-3 { la / a } else { 0.0 })
    };
    let mut a = vec![0f64; gw * gh];
    let mut l = vec![0f64; gw * gh];
    for gy in 0..gh {
        for gx in 0..gw {
            let (aa, ll) = samp(gx as f64 / nx as f64, gy as f64 / ny as f64);
            a[gy * gw + gx] = aa;
            l[gy * gw + gx] = ll;
        }
    }
    let blur = |src: &Vec<f64>| -> Vec<f64> {
        let mut t = src.clone();
        for gy in 0..gh {
            for gx in 0..gw {
                let mut acc = 0.0;
                for dy in -1i64..=1 {
                    for dx in -1i64..=1 {
                        let xx = (gx as i64 + dx).clamp(0, gw as i64 - 1) as usize;
                        let yy = (gy as i64 + dy).clamp(0, gh as i64 - 1) as usize;
                        acc += src[yy * gw + xx];
                    }
                }
                t[gy * gw + gx] = acc / 9.0;
            }
        }
        t
    };
    // distance exacte au contour (en cases) : le contour passe là où l'opacité vaut 0,5
    // (points interpolés entre deux sommets voisins), donc pas d'escalier sur les diagonales
    let inside: Vec<bool> = a.iter().map(|&v| v >= 0.5).collect();
    let mut xpts: Vec<Vec<[f64; 2]>> = vec![vec![]; gw * gh];
    for gy in 0..gh {
        for gx in 0..gw {
            let q = gy * gw + gx;
            let (x, y) = (gx as f64, gy as f64);
            if gx + 1 < gw && inside[q] != inside[q + 1] {
                let t = ((0.5 - a[q]) / (a[q + 1] - a[q])).clamp(0.0, 1.0);
                xpts[q].push([x + t, y]);
            }
            if gy + 1 < gh && inside[q] != inside[q + gw] {
                let t = ((0.5 - a[q]) / (a[q + gw] - a[q])).clamp(0.0, 1.0);
                xpts[q].push([x, y + t]);
            }
            if inside[q] {
                if gx == 0 { xpts[q].push([x - 0.5, y]); }
                if gy == 0 { xpts[q].push([x, y - 0.5]); }
                if gx + 1 == gw { xpts[q].push([x + 0.5, y]); }
                if gy + 1 == gh { xpts[q].push([x, y + 0.5]); }
            }
        }
    }
    let cw = wm / nx as f64;
    // largeur du bord : assez large pour ne jamais faire de paroi verticale (sinon escalier)
    let bw_mm = match txt(ob, "edge", "rond") {
        "net" => (dep * 0.3).max(2.5 * cw),
        _ => dep.clamp(0.0006, 0.006).max(2.5 * cw),
    };
    let rr = ((bw_mm / cw).ceil() as i64 + 2).clamp(2, 34);
    let bw_mm = bw_mm.min((rr - 1) as f64 * cw);
    let mut dist = vec![0f64; gw * gh];
    for gy in 0..gh as i64 {
        for gx in 0..gw as i64 {
            let q = gy as usize * gw + gx as usize;
            if !inside[q] {
                continue;
            }
            let mut best = rr as f64;
            for yy in (gy - rr).max(0)..=(gy + rr).min(gh as i64 - 1) {
                for xx in (gx - rr).max(0)..=(gx + rr).min(gw as i64 - 1) {
                    for c in &xpts[yy as usize * gw + xx as usize] {
                        let d = ((c[0] - gx as f64).powi(2) + (c[1] - gy as f64).powi(2)).sqrt();
                        if d < best {
                            best = d;
                        }
                    }
                }
            }
            dist[q] = best;
        }
    }
    let dist = blur(&dist);
    let l = blur(&l);
    // profil du bord : arrondi (quart de cercle), biseauté (45°) ou net (presque droit)
    let edge = txt(ob, "edge", "rond");
    let bw = bw_mm;
    let prof = |dm: f64| -> f64 {
        let t = (dm / bw).clamp(0.0, 1.0);
        match edge {
            "biseau" => t,
            "net" => t * t * (3.0 - 2.0 * t),
            _ => (t * std::f64::consts::FRAC_PI_2).sin(),
        }
    };
    let hgt: Vec<f64> = (0..gw * gh).map(|q| prof(dist[q] * cw) * ((1.0 - rl) + rl * l[q])).collect();
    // repère : « haut » de l'image = vers le haut du monde si possible
    let z = [0.0, 0.0, 1.0];
    let up0 = if dot(n, z).abs() < 0.9 { z } else { [1.0, 0.0, 0.0] };
    let up = rot_axis(nz(sub(up0, scale(n, dot(up0, n)))), n, tw);
    let right = cross(up, n);
    let ch = hm / ny as f64;
    let hat = |gx: i64, gy: i64| hgt[(gy.clamp(0, gh as i64 - 1) as usize) * gw + gx.clamp(0, gw as i64 - 1) as usize];
    let mut m = Mesh::new();
    m.pivot = at;
    for gy in 0..gh {
        for gx in 0..gw {
            let q = gy * gw + gx;
            let h = hgt[q];
            // sommet extérieur : collé sur le contour exact du logo (pied de la pièce sans escalier)
            let (mut fx, mut fy) = (gx as f64, gy as f64);
            if !inside[q] {
                let mut bd = 2.6;
                let mut cand: Vec<[f64; 2]> = vec![];
                for yy in gy.saturating_sub(2)..(gy + 3).min(gh) {
                    for xx in gx.saturating_sub(2)..(gx + 3).min(gw) {
                        cand.extend(xpts[yy * gw + xx].iter());
                    }
                }
                for c in cand {
                    let d = ((c[0] - gx as f64).powi(2) + (c[1] - gy as f64).powi(2)).sqrt();
                    if d < bd {
                        bd = d;
                        fx = c[0].clamp(0.0, nx as f64);
                        fy = c[1].clamp(0.0, ny as f64);
                    }
                }
            }
            let p = add(add(add(at, scale(n, 0.0003 + dep * h)), scale(right, (fx / nx as f64 - 0.5) * wm)), scale(up, (0.5 - fy / ny as f64) * hm));
            let dhx = (hat(gx as i64 + 1, gy as i64) - hat(gx as i64 - 1, gy as i64)) * dep / (2.0 * cw);
            let dhu = -(hat(gx as i64, gy as i64 + 1) - hat(gx as i64, gy as i64 - 1)) * dep / (2.0 * ch);
            let nn = nz(sub(sub(n, scale(right, dhx)), scale(up, dhu)));
            m.vert(p, nn);
            m.uv.push([fx / nx as f64, fy / ny as f64]);
        }
    }
    for gy in 0..ny {
        for gx in 0..nx {
            let q = [gy * gw + gx, gy * gw + gx + 1, (gy + 1) * gw + gx + 1, (gy + 1) * gw + gx];
            if !q.iter().any(|&k| inside[k]) {
                continue;
            }
            // diagonale qui suit la pente (évite les dents de scie sur les bords en biais)
            // ordre fixe tourné vers l'extérieur (q0,q1,q2 regarde vers -n sur cette grille) :
            // pas d'orientation auto, qui retournait des triangles sur les parois raides
            if (hgt[q[0]] - hgt[q[2]]).abs() <= (hgt[q[1]] - hgt[q[3]]).abs() {
                m.f.push([q[0], q[2], q[1]]);
                m.f.push([q[0], q[3], q[2]]);
            } else {
                m.f.push([q[0], q[3], q[1]]);
                m.f.push([q[1], q[3], q[2]]);
            }
        }
    }
    if m.f.is_empty() {
        return None;
    }
    Some(m)
}

/// `shape` = "@chaine" ou "@pic"
pub fn build(ob: &Value) -> Option<Mesh> {
    match txt(ob, "shape", "") {
        "@chaine" => chain(ob),
        "@pic" => spike(ob),
        _ => None,
    }
}
