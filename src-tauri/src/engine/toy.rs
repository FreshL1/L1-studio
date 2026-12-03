//! Petites formes arrondies (tores, superellipsoïdes) + outils de géométrie (port de toy_shapes.py).
use std::f64::consts::PI;

pub type V3 = [f64; 3];
pub type M3 = [[f64; 3]; 3];

/// Morceau de géométrie : positions, normales, UV par sommet, indices de triangles.
#[derive(Clone, Default)]
pub struct Part {
    pub v: Vec<V3>,
    pub n: Vec<V3>,
    pub uv: Vec<[f64; 2]>,
    pub i: Vec<u32>,
}
impl Part {
    pub fn new(v: Vec<V3>, n: Vec<V3>, i: Vec<u32>) -> Part {
        let uv = vec![[0.5, 0.5]; v.len()];
        Part { v, n, uv, i }
    }
}

#[inline]
pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
#[inline]
pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
#[inline]
pub fn scale(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
#[inline]
pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
#[inline]
pub fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
#[inline]
pub fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}
#[inline]
pub fn mv(m: &M3, v: V3) -> V3 {
    [dot(m[0], v), dot(m[1], v), dot(m[2], v)]
}
pub fn mm(a: &M3, b: &M3) -> M3 {
    let mut r = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            r[i][j] = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    r
}

pub fn rot(ax: char, ang: f64) -> M3 {
    let (s, c) = ang.sin_cos();
    match ax {
        'y' => [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]],
        'z' => [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]],
        _ => [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]],
    }
}

/// Rotation (degrés) appliquée dans l'ordre Rz · Ry · Rx.
pub fn rot_xyz_deg(r: [f64; 3]) -> M3 {
    let (rx, ry, rz) = (r[0].to_radians(), r[1].to_radians(), r[2].to_radians());
    mm(&mm(&rot('z', rz), &rot('y', ry)), &rot('x', rx))
}

/// Normales lissées par sommet (somme des normales de faces non normalisées).
pub fn normals(v: &[V3], idx: &[u32]) -> Vec<V3> {
    let mut n = vec![[0.0; 3]; v.len()];
    for t in idx.chunks_exact(3) {
        let (a, b, c) = (t[0] as usize, t[1] as usize, t[2] as usize);
        let f = cross(sub(v[b], v[a]), sub(v[c], v[a]));
        for &k in &[a, b, c] {
            n[k] = add(n[k], f);
        }
    }
    for x in n.iter_mut() {
        let l = norm(*x) + 1e-12;
        *x = scale(*x, 1.0 / l);
    }
    n
}

fn sp(w: f64, e: f64) -> f64 {
    w.abs().powf(e).copysign(w)
}

pub fn superellipsoid(center: V3, half: V3, e1: f64, e2: f64, nu: usize, nv: usize, r: Option<&M3>) -> Part {
    let (a, b, c) = (half[0], half[1], half[2]);
    let mut v = Vec::with_capacity((nu + 1) * (nv + 1));
    for i in 0..=nv {
        let eta = -PI / 2.0 + PI * i as f64 / nv as f64;
        for j in 0..=nu {
            let om = -PI + 2.0 * PI * j as f64 / nu as f64;
            let mut p = [a * sp(eta.cos(), e1) * sp(om.cos(), e2), b * sp(eta.cos(), e1) * sp(om.sin(), e2), c * sp(eta.sin(), e1)];
            if let Some(m) = r {
                p = mv(m, p);
            }
            v.push(add(p, center));
        }
    }
    let mut idx = vec![];
    for i in 0..nv {
        for j in 0..nu {
            let p = (i * (nu + 1) + j) as u32;
            let q = p + nu as u32 + 1;
            idx.extend_from_slice(&[p, p + 1, q, p + 1, q + 1, q]);
        }
    }
    let n = normals(&v, &idx);
    let uv = (0..=nv).flat_map(|i| (0..=nu).map(move |j| [j as f64 / nu as f64, i as f64 / nv as f64])).collect();
    Part { v, n, uv, i: idx }
}

pub fn torus(center: V3, rr: f64, r: f64, axis_x: bool, a0: f64, a1: f64, nu: usize, nv: usize) -> Part {
    let rz = rot('z', PI / 2.0);
    let mut v = Vec::with_capacity((nu + 1) * (nv + 1));
    for i in 0..=nu {
        let u = a0 + (a1 - a0) * i as f64 / nu as f64;
        for j in 0..=nv {
            let w = 2.0 * PI * j as f64 / nv as f64;
            let mut p = [(rr + r * w.cos()) * u.cos(), r * w.sin(), (rr + r * w.cos()) * u.sin()];
            if axis_x {
                p = mv(&rz, p);
            }
            v.push(add(p, center));
        }
    }
    let mut idx = vec![];
    for i in 0..nu {
        for j in 0..nv {
            let p = (i * (nv + 1) + j) as u32;
            let q = p + nv as u32 + 1;
            idx.extend_from_slice(&[p, q, p + 1, q, q + 1, p + 1]);
        }
    }
    let n = normals(&v, &idx);
    let uv = (0..=nu).flat_map(|i| (0..=nv).map(move |j| [i as f64 / nu as f64, j as f64 / nv as f64])).collect();
    Part { v, n, uv, i: idx }
}

pub fn torus_full(center: V3, rr: f64, r: f64, axis_x: bool, nu: usize, nv: usize) -> Part {
    torus(center, rr, r, axis_x, 0.0, 2.0 * PI, nu, nv)
}
