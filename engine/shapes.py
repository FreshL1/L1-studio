"""Formes 3D intégrées (taille ~1, centrées). Retourne (V, F) en coordonnées GTA : X avant, Y côté, Z haut."""
import math
import numpy as np
from .glyphs import earclip

def _extrude(poly, depth=0.35):
    """Polygone 2D (u -> X, v -> Z) extrudé sur Y."""
    p = np.array(poly, float)
    a = 0.5 * np.sum(p[:, 0] * np.roll(p[:, 1], -1) - np.roll(p[:, 0], -1) * p[:, 1])
    if a < 0: p = p[::-1]
    tris = earclip([tuple(x) for x in p]); n = len(p); h = depth / 2
    V = [[x, -h, z] for x, z in p] + [[x, h, z] for x, z in p]; F = []
    for t in tris: F.append([t[0], t[2], t[1]]); F.append([n + t[0], n + t[1], n + t[2]])
    for i in range(n):
        j = (i + 1) % n; F += [[i, j, n + j], [i, n + j, n + i]]
    return np.array(V), np.array(F)[:, [0, 2, 1]]

def _revolve(prof, seg=40):
    """Profil (r, z) tourné autour de Z."""
    V = []; F = []; m = len(prof)
    for i in range(seg):
        a = 2 * math.pi * i / seg
        for r, z in prof: V.append([r * math.cos(a), r * math.sin(a), z])
    for i in range(seg):
        i2 = (i + 1) % seg
        for k in range(m - 1):
            a, b, c, d = i * m + k, i2 * m + k, i2 * m + k + 1, i * m + k + 1
            F += [[a, b, c], [a, c, d]]
    return np.array(V), np.array(F)

def _sphere(a=1, b=1, c=1, e1=1.0, e2=1.0, nu=36, nv=20):
    V = []; F = []; sp = lambda w, e: math.copysign(abs(w) ** e, w)
    for i in range(nv + 1):
        eta = -math.pi / 2 + math.pi * i / nv
        for j in range(nu):
            om = 2 * math.pi * j / nu
            V.append([a * sp(math.cos(eta), e1) * sp(math.cos(om), e2), b * sp(math.cos(eta), e1) * sp(math.sin(om), e2), c * sp(math.sin(eta), e1)])
    for i in range(nv):
        for j in range(nu):
            p = i * nu + j; q = i * nu + (j + 1) % nu; F += [[p, q, q + nu], [p, q + nu, p + nu]]
    return np.array(V), np.array(F)

def _torus(R=0.7, r=0.3, nu=40, nv=16):
    V = []; F = []
    for i in range(nu):
        u = 2 * math.pi * i / nu
        for j in range(nv):
            v = 2 * math.pi * j / nv; V.append([(R + r * math.cos(v)) * math.cos(u), r * math.sin(v), (R + r * math.cos(v)) * math.sin(u)])
    for i in range(nu):
        for j in range(nv):
            a = i * nv + j; b = ((i + 1) % nu) * nv + j; c = ((i + 1) % nu) * nv + (j + 1) % nv; d = i * nv + (j + 1) % nv; F += [[a, c, b], [a, d, c]]
    return np.array(V), np.array(F)

def _star(n=5, r1=1.0, r2=0.45):
    return [((r1 if k % 2 == 0 else r2) * math.sin(math.pi * k / n), (r1 if k % 2 == 0 else r2) * math.cos(math.pi * k / n)) for k in range(2 * n)]

def _heart():
    pts = []
    for k in range(80):
        t = 2 * math.pi * k / 80; pts.append((16 * math.sin(t) ** 3 / 16, (13 * math.cos(t) - 5 * math.cos(2 * t) - 2 * math.cos(3 * t) - math.cos(4 * t)) / 16))
    return pts

SHAPES = {
    'cube': ('Cube', lambda: _sphere(1, 1, 1, 0.12, 0.12, 40, 24)),
    'sphere': ('Boule', lambda: _sphere()),
    'capsule': ('Pilule', lambda: _sphere(0.45, 0.45, 1, 0.5, 1.0)),
    'oeuf': ('Œuf', lambda: _revolve([(math.sin(math.pi * t) * (0.62 + 0.12 * (1 - t)), -math.cos(math.pi * t) * 0.85) for t in np.linspace(0, 1, 24)])),
    'cylindre': ('Cylindre', lambda: _revolve([(0, -1), (0.6, -1), (0.6, -1), (0.6, 1), (0.6, 1), (0, 1)])),
    'cone': ('Cône', lambda: _revolve([(0, -1), (0.7, -1), (0.7, -1), (0, 1)])),
    'balle': ('Balle (munition)', lambda: _revolve([(0, -1), (0.32, -1), (0.32, -1), (0.32, 0.05)] + [(0.32 * math.cos(a), 0.05 + 0.95 * math.sin(a)) for a in np.linspace(0, math.pi / 2, 12)])),
    'anneau': ('Anneau', lambda: _torus()),
    'diamant': ('Diamant', lambda: _revolve([(0, -1), (0.85, 0.15), (0.85, 0.15), (0.55, 0.55), (0.55, 0.55), (0, 0.55)], 10)),
    'pyramide': ('Pyramide', lambda: _revolve([(0, -0.7), (0.9, -0.7), (0.9, -0.7), (0, 0.9)], 4)),
    'cristal': ('Cristal', lambda: _revolve([(0, -1.1), (0.45, -0.6), (0.45, -0.6), (0.45, 0.6), (0.45, 0.6), (0, 1.1)], 6)),
    'etoile': ('Étoile', lambda: _extrude(_star())),
    'coeur': ('Cœur', lambda: _extrude(_heart())),
    'eclair': ('Éclair', lambda: _extrude([(-0.2, 1), (0.45, 1), (0.1, 0.25), (0.55, 0.25), (-0.35, -1), (-0.05, -0.1), (-0.5, -0.1)])),
    'croix': ('Croix', lambda: _extrude([(-0.22, 1), (0.22, 1), (0.22, 0.45), (0.65, 0.45), (0.65, 0.05), (0.22, 0.05), (0.22, -1), (-0.22, -1), (-0.22, 0.05), (-0.65, 0.05), (-0.65, 0.45), (-0.22, 0.45)])),
    'plus': ('Plus', lambda: _extrude([(-0.3, 1), (0.3, 1), (0.3, 0.3), (1, 0.3), (1, -0.3), (0.3, -0.3), (0.3, -1), (-0.3, -1), (-0.3, -0.3), (-1, -0.3), (-1, 0.3), (-0.3, 0.3)])),
    'fleche': ('Flèche', lambda: _extrude([(-1, 0.25), (0.2, 0.25), (0.2, 0.6), (1, 0), (0.2, -0.6), (0.2, -0.25), (-1, -0.25)])),
    'hexagone': ('Hexagone', lambda: _extrude([(math.cos(a), math.sin(a)) for a in np.linspace(0, 2 * math.pi, 7)[:-1]])),
    'losange': ('Losange', lambda: _extrude([(0, 1), (0.6, 0), (0, -1), (-0.6, 0)])),
    'lune': ('Lune', lambda: _extrude([(math.cos(a), math.sin(a)) for a in np.linspace(-2.2, 2.2, 40)] +
                                       [(0.55 + 0.75 * math.cos(a), 0.75 * math.sin(a)) for a in np.linspace(1.9, -1.9, 40)])),
}

def smooth_split(V, F, angle=40):
    """Sommets séparés par triangle, normales lissées seulement sous l'angle donné (arêtes nettes)."""
    V = np.asarray(V, float); F = np.asarray(F)
    fn = np.cross(V[F[:, 1]] - V[F[:, 0]], V[F[:, 2]] - V[F[:, 0]]); ln = np.linalg.norm(fn, axis=1, keepdims=True)
    fa = fn / (ln + 1e-12); ct = math.cos(math.radians(angle))
    key = {tuple(np.round(v, 6)) for v in V}; vid = {}
    for i, v in enumerate(V): vid.setdefault(tuple(np.round(v, 6)), []).append(i)
    canon = np.zeros(len(V), int)
    for lst in vid.values(): canon[lst] = lst[0]
    adj = {}
    for t, f in enumerate(F):
        for c in f: adj.setdefault(canon[c], []).append(t)
    OV = []; ON = []
    for t, f in enumerate(F):
        for c in f:
            ts = [u for u in adj[canon[c]] if np.dot(fa[u], fa[t]) > ct]
            n = (fn[ts]).sum(0); n /= np.linalg.norm(n) + 1e-12
            OV.append(V[c]); ON.append(n)
    return np.array(OV), np.arange(len(OV)).reshape(-1, 3), np.array(ON)

def make(name):
    if name not in SHAPES: raise KeyError(name)
    V, F = SHAPES[name][1]()
    V = np.asarray(V, float); F = np.asarray(F)
    fn = np.cross(V[F[:, 1]] - V[F[:, 0]], V[F[:, 2]] - V[F[:, 0]]); F = F[np.linalg.norm(fn, axis=1) > 1e-10]
    return smooth_split(V, F)
