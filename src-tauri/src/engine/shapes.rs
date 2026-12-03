//! Formes 3D intégrées (taille ~1, centrées) en coordonnées GTA : X avant, Y côté, Z haut (port de shapes.py).
use super::glyphs::earclip;
use super::toy::{cross, dot, norm, V3};
use std::collections::HashMap;
use std::f64::consts::PI;

type Mesh = (Vec<V3>, Vec<[usize; 3]>);

fn linspace(a: f64, b: f64, n: usize) -> Vec<f64> {
    if n == 1 {
        return vec![a];
    }
    (0..n).map(|k| a + (b - a) * k as f64 / (n - 1) as f64).collect()
}

fn extrude(poly: Vec<[f64; 2]>) -> Mesh {
    let depth = 0.35;
    let mut p = poly;
    if super::glyphs::area(&p) < 0.0 {
        p.reverse();
    }
    let tris = earclip(&p);
    let n = p.len();
    let h = depth / 2.0;
    let mut v: Vec<V3> = p.iter().map(|q| [q[0], -h, q[1]]).collect();
    v.extend(p.iter().map(|q| [q[0], h, q[1]]));
    let mut f: Vec<[usize; 3]> = vec![];
    for t in &tris {
        f.push([t[0], t[2], t[1]]);
        f.push([n + t[0], n + t[1], n + t[2]]);
    }
    for i in 0..n {
        let j = (i + 1) % n;
        f.push([i, j, n + j]);
        f.push([i, n + j, n + i]);
    }
    (v, f.into_iter().map(|t| [t[0], t[2], t[1]]).collect())
}

fn revolve(prof: Vec<[f64; 2]>, seg: usize) -> Mesh {
    let m = prof.len();
    let mut v = vec![];
    let mut f = vec![];
    for i in 0..seg {
        let a = 2.0 * PI * i as f64 / seg as f64;
        for q in &prof {
            v.push([q[0] * a.cos(), q[0] * a.sin(), q[1]]);
        }
    }
    for i in 0..seg {
        let i2 = (i + 1) % seg;
        for k in 0..m - 1 {
            let (a, b, c, d) = (i * m + k, i2 * m + k, i2 * m + k + 1, i * m + k + 1);
            f.push([a, b, c]);
            f.push([a, c, d]);
        }
    }
    (v, f)
}

fn sphere(a: f64, b: f64, c: f64, e1: f64, e2: f64, nu: usize, nv: usize) -> Mesh {
    let sp = |w: f64, e: f64| w.abs().powf(e).copysign(w);
    let mut v = vec![];
    let mut f = vec![];
    for i in 0..=nv {
        let eta = -PI / 2.0 + PI * i as f64 / nv as f64;
        for j in 0..nu {
            let om = 2.0 * PI * j as f64 / nu as f64;
            v.push([a * sp(eta.cos(), e1) * sp(om.cos(), e2), b * sp(eta.cos(), e1) * sp(om.sin(), e2), c * sp(eta.sin(), e1)]);
        }
    }
    for i in 0..nv {
        for j in 0..nu {
            let p = i * nu + j;
            let q = i * nu + (j + 1) % nu;
            f.push([p, q, q + nu]);
            f.push([p, q + nu, p + nu]);
        }
    }
    (v, f)
}

fn torus(r1: f64, r2: f64, nu: usize, nv: usize) -> Mesh {
    let mut v = vec![];
    let mut f = vec![];
    for i in 0..nu {
        let u = 2.0 * PI * i as f64 / nu as f64;
        for j in 0..nv {
            let w = 2.0 * PI * j as f64 / nv as f64;
            v.push([(r1 + r2 * w.cos()) * u.cos(), r2 * w.sin(), (r1 + r2 * w.cos()) * u.sin()]);
        }
    }
    for i in 0..nu {
        for j in 0..nv {
            let a = i * nv + j;
            let b = ((i + 1) % nu) * nv + j;
            let c = ((i + 1) % nu) * nv + (j + 1) % nv;
            let d = i * nv + (j + 1) % nv;
            f.push([a, c, b]);
            f.push([a, d, c]);
        }
    }
    (v, f)
}

fn star(n: usize, r1: f64, r2: f64) -> Vec<[f64; 2]> {
    (0..2 * n)
        .map(|k| {
            let r = if k % 2 == 0 { r1 } else { r2 };
            let a = PI * k as f64 / n as f64;
            [r * a.sin(), r * a.cos()]
        })
        .collect()
}

fn heart() -> Vec<[f64; 2]> {
    (0..80)
        .map(|k| {
            let t = 2.0 * PI * k as f64 / 80.0;
            [16.0 * t.sin().powi(3) / 16.0, (13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos()) / 16.0]
        })
        .collect()
}

fn pts(a: &[(f64, f64)]) -> Vec<[f64; 2]> {
    a.iter().map(|p| [p.0, p.1]).collect()
}

pub const SHAPES: &[(&str, &str)] = &[
    ("cube", "Cube"),
    ("sphere", "Boule"),
    ("capsule", "Pilule"),
    ("oeuf", "Œuf"),
    ("cylindre", "Cylindre"),
    ("cone", "Cône"),
    ("balle", "Balle (munition)"),
    ("anneau", "Anneau"),
    ("diamant", "Diamant"),
    ("pyramide", "Pyramide"),
    ("cristal", "Cristal"),
    ("etoile", "Étoile"),
    ("coeur", "Cœur"),
    ("eclair", "Éclair"),
    ("croix", "Croix"),
    ("plus", "Plus"),
    ("fleche", "Flèche"),
    ("hexagone", "Hexagone"),
    ("losange", "Losange"),
    ("lune", "Lune"),
];

fn raw(name: &str) -> Option<Mesh> {
    Some(match name {
        "cube" => sphere(1.0, 1.0, 1.0, 0.12, 0.12, 40, 24),
        "sphere" => sphere(1.0, 1.0, 1.0, 1.0, 1.0, 36, 20),
        "capsule" => sphere(0.45, 0.45, 1.0, 0.5, 1.0, 36, 20),
        "oeuf" => revolve(
            linspace(0.0, 1.0, 24).into_iter().map(|t| [(PI * t).sin() * (0.62 + 0.12 * (1.0 - t)), -(PI * t).cos() * 0.85]).collect(),
            40,
        ),
        "cylindre" => revolve(pts(&[(0.0, -1.0), (0.6, -1.0), (0.6, -1.0), (0.6, 1.0), (0.6, 1.0), (0.0, 1.0)]), 40),
        "cone" => revolve(pts(&[(0.0, -1.0), (0.7, -1.0), (0.7, -1.0), (0.0, 1.0)]), 40),
        "balle" => {
            let mut p = pts(&[(0.0, -1.0), (0.32, -1.0), (0.32, -1.0), (0.32, 0.05)]);
            p.extend(linspace(0.0, PI / 2.0, 12).into_iter().map(|a| [0.32 * a.cos(), 0.05 + 0.95 * a.sin()]));
            revolve(p, 40)
        }
        "anneau" => torus(0.7, 0.3, 40, 16),
        "diamant" => revolve(pts(&[(0.0, -1.0), (0.85, 0.15), (0.85, 0.15), (0.55, 0.55), (0.55, 0.55), (0.0, 0.55)]), 10),
        "pyramide" => revolve(pts(&[(0.0, -0.7), (0.9, -0.7), (0.9, -0.7), (0.0, 0.9)]), 4),
        "cristal" => revolve(pts(&[(0.0, -1.1), (0.45, -0.6), (0.45, -0.6), (0.45, 0.6), (0.45, 0.6), (0.0, 1.1)]), 6),
        "etoile" => extrude(star(5, 1.0, 0.45)),
        "coeur" => extrude(heart()),
        "eclair" => extrude(pts(&[(-0.2, 1.0), (0.45, 1.0), (0.1, 0.25), (0.55, 0.25), (-0.35, -1.0), (-0.05, -0.1), (-0.5, -0.1)])),
        "croix" => extrude(pts(&[
            (-0.22, 1.0),
            (0.22, 1.0),
            (0.22, 0.45),
            (0.65, 0.45),
            (0.65, 0.05),
            (0.22, 0.05),
            (0.22, -1.0),
            (-0.22, -1.0),
            (-0.22, 0.05),
            (-0.65, 0.05),
            (-0.65, 0.45),
            (-0.22, 0.45),
        ])),
        "plus" => extrude(pts(&[
            (-0.3, 1.0),
            (0.3, 1.0),
            (0.3, 0.3),
            (1.0, 0.3),
            (1.0, -0.3),
            (0.3, -0.3),
            (0.3, -1.0),
            (-0.3, -1.0),
            (-0.3, -0.3),
            (-1.0, -0.3),
            (-1.0, 0.3),
            (-0.3, 0.3),
        ])),
        "fleche" => extrude(pts(&[(-1.0, 0.25), (0.2, 0.25), (0.2, 0.6), (1.0, 0.0), (0.2, -0.6), (0.2, -0.25), (-1.0, -0.25)])),
        "hexagone" => {
            let a = linspace(0.0, 2.0 * PI, 7);
            extrude(a[..6].iter().map(|&t| [t.cos(), t.sin()]).collect())
        }
        "losange" => extrude(pts(&[(0.0, 1.0), (0.6, 0.0), (0.0, -1.0), (-0.6, 0.0)])),
        "lune" => {
            let mut p: Vec<[f64; 2]> = linspace(-2.2, 2.2, 40).into_iter().map(|a| [a.cos(), a.sin()]).collect();
            p.extend(linspace(1.9, -1.9, 40).into_iter().map(|a| [0.55 + 0.75 * a.cos(), 0.75 * a.sin()]));
            extrude(p)
        }
        _ => return None,
    })
}

/// Sommets séparés par triangle, normales lissées seulement sous l'angle donné (arêtes nettes).
/// Retourne (V, F, N) avec F = [0,1,2],[3,4,5]…
pub fn smooth_split(v: &[V3], f: &[[usize; 3]], angle: f64) -> (Vec<V3>, Vec<[usize; 3]>, Vec<V3>) {
    let fnm: Vec<V3> = f.iter().map(|t| cross(super::toy::sub(v[t[1]], v[t[0]]), super::toy::sub(v[t[2]], v[t[0]]))).collect();
    let fa: Vec<V3> = fnm.iter().map(|n| super::toy::scale(*n, 1.0 / (norm(*n) + 1e-12))).collect();
    let ct = angle.to_radians().cos();
    let key = |p: V3| -> [i64; 3] { [(p[0] * 1e6).round_ties_even() as i64, (p[1] * 1e6).round_ties_even() as i64, (p[2] * 1e6).round_ties_even() as i64] };
    let mut first: HashMap<[i64; 3], usize> = HashMap::new();
    let canon: Vec<usize> = v.iter().enumerate().map(|(i, p)| *first.entry(key(*p)).or_insert(i)).collect();
    let mut adj: HashMap<usize, Vec<usize>> = HashMap::new();
    for (t, tri) in f.iter().enumerate() {
        for &c in tri {
            adj.entry(canon[c]).or_default().push(t);
        }
    }
    let mut ov = Vec::with_capacity(f.len() * 3);
    let mut on = Vec::with_capacity(f.len() * 3);
    for (t, tri) in f.iter().enumerate() {
        for &c in tri {
            let mut n = [0.0; 3];
            for &u in &adj[&canon[c]] {
                if dot(fa[u], fa[t]) > ct {
                    n = super::toy::add(n, fnm[u]);
                }
            }
            let l = norm(n) + 1e-12;
            ov.push(v[c]);
            on.push(super::toy::scale(n, 1.0 / l));
        }
    }
    let ff = (0..f.len()).map(|t| [t * 3, t * 3 + 1, t * 3 + 2]).collect();
    (ov, ff, on)
}

pub fn make(name: &str) -> Option<(Vec<V3>, Vec<[usize; 3]>, Vec<V3>)> {
    let (v, f) = raw(name)?;
    let f: Vec<[usize; 3]> = f
        .into_iter()
        .filter(|t| norm(cross(super::toy::sub(v[t[1]], v[t[0]]), super::toy::sub(v[t[2]], v[t[0]]))) > 1e-10)
        .collect();
    Some(smooth_split(&v, &f, 40.0))
}
