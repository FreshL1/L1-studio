"""L1 Weapon Studio - moteur de création de replaces d'armes GTA V / FiveM.

Lit une archive .rpf (même imbriquée) ou un .ydr, applique un skin, masque des pièces,
ajoute un texte 3D (néon possible) et un pendentif, puis reconstruit le fichier.
"""
import os, re, struct, zlib, math, json, colorsys
import numpy as np
from PIL import Image

from . import rpf, ydr, dxt
from . import toy_shapes as T
from .hashes import joaat
from .glyphs import glyph_polys, bridge, earclip
from . import meshio, shapes
import base64

HERE = os.path.dirname(os.path.abspath(__file__))
H_DIFF = joaat('DiffuseSampler'); H_BUMP = joaat('BumpSampler')
H_REFL = joaat('reflectivePower'); H_BUMPI = joaat('Bumpiness'); H_EMIS = joaat('emissiveMultiplier')
H_SPECI = joaat('specularIntensityMult'); H_SPECF = joaat('specularFalloffMult')
OPEN = 0x4E45504F

class ForgeError(Exception):
    pass

# ------------------------------------------------------------------ archives
class Node:
    """Une archive RPF7 et ses sous-archives."""
    def __init__(self, data, name=''):
        if data[:4] != b'7FPR':
            raise ForgeError("Ce n'est pas une archive RPF7 (GTA V).")
        enc = struct.unpack_from('<I', data, 12)[0]
        if enc not in (OPEN, 0):
            raise ForgeError("Cette archive est chiffrée par le jeu. Ouvre-la dans OpenIV, exporte le .ydr de l'arme et importe-le ici.")
        self.data = data; self.name = name
        self.entries = rpf.read(data)
        self.children = {}
        for e in self.entries:
            if e[1] == 'FILE' and e[2].lower().endswith('.rpf'):
                off, cs, a = e[3], e[4], int(e[5], 16)
                sub = data[off:off + (cs or a)]
                if cs:
                    try: sub = zlib.decompress(sub, -15)
                    except zlib.error: pass
                if sub[:4] == b'7FPR':
                    self.children[e[0]] = Node(sub, e[2])

    def drawables(self, path=()):
        out = []
        for e in self.entries:
            if e[1] == 'RES' and e[2].lower().endswith('.ydr'):
                out.append((path, e[0], e[2], self.data[e[3]:e[3] + e[4]]))
        for idx, ch in self.children.items():
            out += ch.drawables(path + (idx,))
        return out

    def rebuild(self, repl, path=()):
        """repl : {(chemin, index): nouveaux octets}"""
        mine = {i: b for (p, i), b in repl.items() if p == path}
        for idx, ch in self.children.items():
            if any(p[:len(path) + 1] == path + (idx,) for (p, _) in repl):
                mine[idx] = ch.rebuild(repl, path + (idx,))
        return rpf.rebuild(self.data, mine) if mine else self.data


def open_file(data, name):
    """Retourne (racine ou None, liste des modèles)."""
    if data[:4] == b'7FPR':
        root = Node(data, name)
        ds = root.drawables()
        if not ds:
            raise ForgeError("Aucun modèle d'arme (.ydr) trouvé dans cette archive.")
        return root, ds
    if data[:4] == b'RSC7':
        return None, [((), 0, name, data)]
    raise ForgeError("Format non reconnu. Importe un .rpf (replace) ou un .ydr.")


# ------------------------------------------------------------------ lecture du modèle
SHADER_NAMES = ['default', 'normal', 'normal_spec', 'spec', 'emissive', 'emissivestrong', 'normal_spec_reflect',
                'weapon_normal_spec_palette', 'weapon_normal_spec_tnt', 'weapon_normal_spec_detail_palette',
                'weapon_normal_spec_detail_tnt', 'weapon_normal_spec_cutout_palette', 'weapon_emissive_tnt',
                'weapon_emissivestrong_alpha', 'weapon_normal_spec_alpha', 'normal_spec_alpha', 'cutout', 'alpha',
                'normal_alpha', 'normal_spec_cutout', 'normal_spec_detail', 'glass', 'glass_spec']
SH_BY_HASH = {joaat(n): n for n in SHADER_NAMES}
TYPE_SIZE = [2, 4, 4, 8, 4, 8, 12, 16, 4, 4, 4, 2, 4, 4, 4, 4]

def _decl(r, info):
    flags = r.u32(info, 0); types = r.u32(info, 8) | (r.u32(info, 12) << 32)
    comps = {}; off = 0
    for c in range(16):
        if (flags >> c) & 1:
            t = (types >> (c * 4)) & 15; comps[c] = (off, t); off += TYPE_SIZE[t]
    return flags, comps, off

def _param_slots(r, sh, value):
    """Adresses des emplacements de paramètres d'un shader qui pointent sur value."""
    pp = r.u64(sh, 0); cnt = r.u8(sh, 0x10)
    return [pp + k * 16 + 8 for k in range(cnt) if r.u8(pp, k * 16) == 0 and r.u64(pp, k * 16 + 8) == value]

def _shaders(r):
    D = 0x50000000; sg = r.u64(D, 0x10); shp = r.u64(sg, 0x10); n = r.u16(sg, 0x18)
    out = []
    for i in range(n):
        sh = r.u64(shp, i * 8); pp = r.u64(sh, 0); h = r.u32(sh, 8); cnt = r.u8(sh, 0x10)
        ents = []; ds = 0
        for k in range(cnt):
            t = r.u8(pp, k * 16); p = r.u64(pp, k * 16 + 8); ents.append((t, p)); ds += t * 16
        ho = cnt * 16 + ds
        params = {}
        for k, (t, p) in enumerate(ents):
            params[r.u32(pp, ho + k * 4)] = (t, p)
        out.append({'ptr': sh, 'hash': h, 'name': SH_BY_HASH.get(h, hex(h)), 'params': params})
    return out

def _tex_name(r, tp):
    try:
        if tp >> 28 != 5: return None
        return r.str(r.u64(tp, 0x28))
    except Exception:
        return None

def _geoms(r):
    D = 0x50000000
    lod = r.u64(D, 0x50)
    if not lod: raise ForgeError("Aucun modèle 3D trouvé dans ce fichier.")
    mo = r.u64(r.u64(lod, 0), 0)
    gp = r.u64(mo, 8); gc = r.u16(mo, 0x10); smp = r.u64(mo, 0x20)
    gs = []
    for i in range(gc):
        ge = r.u64(gp, i * 8); vb = r.u64(ge, 0x18); ib = r.u64(ge, 0x38)
        vd = r.u64(vb, 0x10) or r.u64(vb, 0x20); vc = r.u32(vb, 0x18); st = r.u16(vb, 8)
        flags, comps, _ = _decl(r, r.u64(vb, 0x30))
        P = np.zeros((0, 3), np.float32)
        if 0 in comps and comps[0][1] == 6 and vc:
            b, a = r.seg(vd); raw = np.frombuffer(bytes(b[a:a + vc * st]), np.uint8).reshape(vc, st)
            P = raw[:, comps[0][0]:comps[0][0] + 12].copy().view(np.float32).reshape(vc, 3)
        ic = r.u32(ib, 8); ip = r.u64(ib, 0x10); I = np.zeros((0, 3), np.int64); UV = None
        if ic and ip:
            b2, a2 = r.seg(ip); I = np.frombuffer(bytes(b2[a2:a2 + ic * 2]), np.uint16).reshape(-1, 3).astype(np.int64)
        if 6 in comps and vc:
            b, a = r.seg(vd); raw = np.frombuffer(bytes(b[a:a + vc * st]), np.uint8).reshape(vc, st); o6, t6 = comps[6]
            if t6 == 5: UV = raw[:, o6:o6 + 8].copy().view(np.float32).reshape(vc, 2).astype(float)
            elif t6 == 1: UV = raw[:, o6:o6 + 4].copy().view(np.float16).reshape(vc, 2).astype(float)
        gs.append({'ptr': ge, 'tris': ic // 3, 'shader': r.u16(smp, i * 2), 'P': P, 'I': I, 'UV': UV, 'flags': flags, 'comps': comps, 'stride': st})
    return mo, gs

def describe(ydr_bytes):
    ver, sf, gf, S, G = ydr.load(ydr_bytes); r = ydr.R(S, G)
    shs = _shaders(r); mo, gs = _geoms(r)
    parts = []
    for i, g in enumerate(gs):
        sh = shs[g['shader']] if g['shader'] < len(shs) else None
        tex = None
        if sh and H_DIFF in sh['params']: tex = _tex_name(r, sh['params'][H_DIFF][1])
        parts.append({'index': i, 'triangles': g['tris'], 'shader': sh['name'] if sh else '?', 'texture': tex})
    allP = np.concatenate([g['P'] for g in gs if len(g['P'])]) if any(len(g['P']) for g in gs) else np.zeros((1, 3))
    return {'parts': parts, 'bbox': [allP.min(0).round(4).tolist(), allP.max(0).round(4).tolist()]}


def _hsv2rgb(hsv):
    h = hsv[..., 0] * 6.0; sat = hsv[..., 1]; val = hsv[..., 2]
    i = np.floor(h).astype(int); f = h - i; i = i % 6
    p_ = val * (1 - sat); q = val * (1 - sat * f); t = val * (1 - sat * (1 - f))
    r = np.select([i == 0, i == 1, i == 2, i == 3, i == 4, i == 5], [val, q, p_, p_, t, val])
    g = np.select([i == 0, i == 1, i == 2, i == 3, i == 4, i == 5], [t, val, val, q, p_, p_])
    b = np.select([i == 0, i == 1, i == 2, i == 3, i == 4, i == 5], [p_, p_, t, val, val, q])
    return np.stack([r, g, b], -1)


def _dilate(mask, it=2):
    m = mask.copy()
    for _ in range(it):
        d = m.copy()
        d[1:, :] |= m[:-1, :]; d[:-1, :] |= m[1:, :]; d[:, 1:] |= m[:, :-1]; d[:, :-1] |= m[:, 1:]
        m = d
    return m


def _cc(n, rows, cols):
    """Composantes connexes (union-find) — remplace scipy."""
    parent = np.arange(n, dtype=np.int64)
    def find(a):
        while parent[a] != a: parent[a] = parent[parent[a]]; a = parent[a]
        return a
    for a, b in zip(rows.tolist(), cols.tolist()):
        ra, rb = find(a), find(b)
        if ra != rb: parent[ra] = rb
    lab = np.array([find(i) for i in range(n)], dtype=np.int64)
    _, lab = np.unique(lab, return_inverse=True)
    return lab.reshape(-1)


def _tri_components(P, I):
    if not len(I): return np.zeros(0, int)
    key, wid = np.unique(np.round(P * 1e4).astype(np.int64), axis=0, return_inverse=True); wid = wid.reshape(-1)
    T_ = wid[I]; n = len(key)
    rows = np.concatenate([T_[:, 0], T_[:, 1]]); cols = np.concatenate([T_[:, 1], T_[:, 2]])
    lab = _cc(n, rows, cols)
    return lab[T_[:, 0]]

def components(gs, allP):
    mn, mx = allP.min(0), allP.max(0); L = mx[0] - mn[0]; H = mx[2] - mn[2]; cx = (mn[0] + mx[0]) / 2
    out = []
    for gi, g in enumerate(gs):
        if not len(g['I']) or not len(g['P']):
            out.append({'list': [], 'tri': np.zeros(0, int)}); continue
        lab = _tri_components(g['P'], g['I'])
        ids, cnt = np.unique(lab, return_counts=True); order = ids[np.argsort(-cnt)]
        thr = max(24, int(len(lab) * 0.01))
        big = [c for c in order if (lab == c).sum() >= thr][:24]
        remap = {c: k for k, c in enumerate(big)}; small = len(big)
        tri = np.array([remap.get(c, small) for c in lab])
        lst = []
        C = g['P'][g['I']].mean(1)
        for k in range(len(big) + (1 if (tri == small).any() else 0)):
            m = tri == k; c = C[m].mean(0)
            lst.append({'id': k, 'triangles': int(m.sum()), 'center': c.round(4).tolist(), 'label': None})
        # étiquettes devinées à partir de la position
        if lst:
            lst[0]['label'] = "Corps de l'arme" if gi == 0 else 'Pièce principale'
        used = set()
        for c in lst[1:]:
            if c['id'] == small: c['label'] = 'Petits détails'; continue
            x, y, z = c['center']
            if z < mn[2] + 0.42 * H and x < cx and 'Chargeur' not in used: lab_ = 'Chargeur'
            elif z > mx[2] - 0.22 * H and 'Viseur' not in used: lab_ = 'Viseur'
            elif x > mx[0] - 0.18 * L and 'Bout du canon' not in used: lab_ = 'Bout du canon'
            else: lab_ = None
            if lab_: used.add(lab_); c['label'] = lab_
        n = 1
        for c in lst:
            if not c['label']: c['label'] = 'Pièce %d' % n; n += 1
        out.append({'list': lst, 'tri': tri})
    return out


# ------------------------------------------------------------------ skins
def _fbm(w, h, base, octaves, seed):
    g = np.random.default_rng(seed); acc = np.zeros((h, w)); amp = 1; tot = 0
    for o in range(octaves):
        s = base * 2 ** o; small = (g.random((s + 1, s + 1)) * 255).astype(np.uint8)
        acc += amp * np.asarray(Image.fromarray(small).resize((w, h), Image.BICUBIC), float) / 255
        tot += amp; amp *= 0.5
    return acc / tot

def _age_tex(out, amt, seed):
    """Arme vieillie : usure globale sur la texture (HxWx3/4, float, en place).
    Le revêtement part par plaques (métal nu), patine qui assombrit, + rayures claires.
    Doit rester cohérent avec agePass() de l'aperçu (studio.html)."""
    if amt <= 0: return
    h, w = out.shape[:2]
    op = (out[..., 3] >= 8) if out.shape[2] == 4 else np.ones((h, w), bool)
    rgb = out[..., :3]
    lum = (0.299 * rgb[..., 0] + 0.587 * rgb[..., 1] + 0.114 * rgb[..., 2]) / 255.0
    # patine : assombrit selon un bruit basse fréquence
    gn = _fbm(w, h, 5, 3, seed + 131)
    grime = 1.0 - 0.18 * amt * np.clip((gn - 0.4) / 0.6, 0, 1)
    rgb *= np.where(op, grime, 1.0)[..., None]
    # métal nu : le revêtement part par plaques (bruit fin sous le seuil)
    m = _fbm(w, h, 12, 4, seed)
    thr = 0.1 + amt * 0.62
    s = np.clip((thr - m) / max(1e-3, thr) * 1.15, 0, 1) * op
    sl = 0.5 + 0.55 * lum
    metal = np.stack([160 * sl, 165 * sl, 172 * sl], axis=-1)
    rgb[:] = rgb * (1 - s)[..., None] + metal * s[..., None]
    # rayures : fines lignes de métal clair
    ref = max(w, h); nS = int(round(amt * 42)); lw = max(0.7, ref / 900.0)
    rg = np.random.default_rng((seed * 7 + 3) & 0xffffffff)
    for _ in range(nS):
        x0 = rg.random() * w; y0 = rg.random() * h
        an = (rg.random() - 0.5) * 1.1 + (0 if rg.random() < 0.5 else math.pi)
        ln = ref * (0.04 + rg.random() * 0.3); dx = math.cos(an); dy = math.sin(an); br = 0.5 + rg.random() * 0.5
        if ln < 1: continue
        t = 0.0
        while t < ln:
            cx = x0 + dx * t; cy = y0 + dy * t; ww = lw * (1 - abs(t / ln - 0.5) * 1.3)
            if ww > 0:
                for oy in range(-2, 3):
                    for ox in range(-2, 3):
                        px = int(round(cx + ox)); py = int(round(cy + oy))
                        if 0 <= px < w and 0 <= py < h and op[py, px]:
                            dd = abs((px - cx) * dy - (py - cy) * dx)
                            a = max(0.0, min(1.0, ww - dd)) * br * 0.8
                            if a > 0:
                                out[py, px, 0] = out[py, px, 0] * (1 - a) + 205 * a
                                out[py, px, 1] = out[py, px, 1] * (1 - a) + 211 * a
                                out[py, px, 2] = out[py, px, 2] * (1 - a) + 219 * a
            t += 0.5
    np.clip(out[..., :3], 0, 255, out[..., :3])

_CSS_COLS = {'noir': '#000000', 'blanc': '#ffffff', 'rouge': '#ff2030', 'vert': '#20c060', 'bleu': '#2040ff',
             'jaune': '#ffd400', 'orange': '#ff8a1f', 'rose': '#ff5fa2', 'violet': '#8a3df6', 'cyan': '#20c0e0',
             'gris': '#808080', 'or': '#ffc24a', 'argent': '#c8ccd4', 'marron': '#7a4a1f'}
def _hex(c, default='#d8d8e0'):
    if not isinstance(c, str) or not c.strip(): c = default
    c = c.strip().lower()
    c = _CSS_COLS.get(c, c).lstrip('#')
    if len(c) == 3: c = ''.join(ch * 2 for ch in c)            # #fff -> #ffffff
    try:
        if len(c) < 6: raise ValueError
        return np.array([int(c[i:i + 2], 16) for i in (0, 2, 4)], float)
    except ValueError:
        d = default.lstrip('#'); return np.array([int(d[i:i + 2], 16) for i in (0, 2, 4)], float)

def theme_map(theme, w, h, c1='#ff2030', c2='#2040ff', c3='#20c060', image=None, scale=1.0):
    yy, xx = np.mgrid[0:h, 0:w].astype(np.float32); u = xx / w; v = yy / h
    if theme == 'uni':
        return np.broadcast_to(_hex(c1), (h, w, 3)).copy()
    if theme == 'degrade':
        t = np.clip(u * 0.85 + v * 0.3, 0, 1)[..., None]
        return _hex(c1) * (1 - t) + _hex(c2) * t
    if theme == 'rgb':
        hue = np.mod((u + 0.45 * v) * 1.15 * scale, 1.0)
        return _hsv2rgb(np.dstack([hue, np.full_like(hue, 0.92), np.ones_like(hue)])) * 255
    if theme == 'carbone':
        s = max(4, int(10 * w / 2048 * scale)); cx, cy = xx // s, yy // s
        d = ((cx + cy) // 2) % 2; fu = (xx % s) / s; fv = (yy % s) / s
        hl = np.where(d == 0, np.sin(fv * np.pi), np.sin(fu * np.pi) * 0.75)
        return (_hex(c1) * 0.35 + 22)[None, None, :] * (0.55 + 0.6 * hl)[..., None]
    if theme in ('or', 'chrome'):
        base = np.array([214, 168, 58.]) if theme == 'or' else np.array([196, 200, 210.])
        n = _fbm(w, h, 3, 4, 7); br = np.asarray(Image.fromarray((np.random.default_rng(3).random((h, max(1, w // 10))) * 255).astype(np.uint8)).resize((w, h)), float) / 255
        k = 0.75 + 0.35 * n + 0.08 * (br - 0.5)
        return base[None, None, :] * k[..., None]
    if theme == 'camo':
        n1 = _fbm(w, h, max(2, int(4 * scale)), 4, 11); n2 = _fbm(w, h, max(2, int(6 * scale)), 4, 12)
        out = np.broadcast_to(_hex(c1), (h, w, 3)).copy()
        out[n1 > 0.52] = _hex(c2); out[(n2 > 0.58) & (n1 <= 0.62)] = _hex(c3)
        return out
    _CAMO_PAL = {'woodland': ['#3b4a2a', '#5a6b3c', '#4a3b28', '#15190f'],
                 'multicam': ['#8f8560', '#6f6a44', '#574d37', '#39412d'],
                 'urbain':   ['#aab0b6', '#d2d7dc', '#515660', '#2c2f35'],
                 'hiver':    ['#eef2f6', '#cdd5dd', '#a6b0bb', '#7a848f'],
                 'desert':   ['#cdb488', '#ad8f58', '#8c7142', '#6a5530']}
    if theme in _CAMO_PAL:
        pal = [_hex(c) for c in _CAMO_PAL[theme]]
        n1 = _fbm(w, h, max(2, int(4 * scale)), 4, 21); n2 = _fbm(w, h, max(2, int(6 * scale)), 4, 22); n3 = _fbm(w, h, max(2, int(5 * scale)), 4, 23)
        out = np.broadcast_to(pal[0], (h, w, 3)).copy()
        out[n1 > 0.50] = pal[1]; out[n2 > 0.56] = pal[2]; out[(n3 > 0.60) & (n1 < 0.55)] = pal[3]
        return out
    if theme in ('orrose', 'cuivre'):
        base = np.array([222, 150, 146.]) if theme == 'orrose' else np.array([188, 112, 66.])
        n = _fbm(w, h, 3, 4, 91); br = np.asarray(Image.fromarray((np.random.default_rng(97).random((h, max(1, w // 10))) * 255).astype(np.uint8)).resize((w, h)), float) / 255
        k = 0.75 + 0.35 * n + 0.08 * (br - 0.5)
        return base[None, None, :] * k[..., None]
    if theme == 'militaire':
        n = _fbm(w, h, max(2, int(4 * scale)), 4, 101); n2 = _fbm(w, h, max(2, int(6 * scale)), 3, 103)
        base = np.array([74, 80, 52.]); k = 0.8 + 0.25 * n
        patch = np.where(n2 > 0.62, 0.82, 1.0)
        return base[None, None, :] * (k * patch)[..., None]
    if theme == 'sang':
        n = _fbm(w, h, max(2, int(5 * scale)), 4, 111); n2 = _fbm(w, h, max(2, int(7 * scale)), 3, 113)
        base = np.array([92, 10, 10.]); clot = np.power(n, 1.6)
        spat = np.where(n2 > 0.72, 1.25, 1.0); k = (0.5 + 0.7 * clot) * spat
        return np.clip(base[None, None, :] * k[..., None], 0, 255)
    if theme == 'glace':
        n = _fbm(w, h, max(2, int(5 * scale)), 4, 121); n2 = _fbm(w, h, max(2, int(6 * scale)), 4, 123)
        base = np.array([176, 206, 228.]); crack = np.clip(np.abs(n - n2) * 7 - 1, 0, 1); k = 0.8 + 0.3 * n
        r = base[0] * k * (1 - crack * 0.5); g = base[1] * k * (1 - crack * 0.4); b = base[2] * k * (1 - crack * 0.2) + 40 * crack
        return np.clip(np.dstack([r, g, b]), 0, 255)
    if theme == 'neon':
        sc = 14 * scale; gx = np.abs(np.mod(u * sc, 1.0) - 0.5); gy = np.abs(np.mod(v * sc, 1.0) - 0.5)
        line = np.clip(1 - np.minimum(gx, gy) * 9, 0, 1); glow = np.power(line, 1.5)
        base = np.array([10, 12, 16.]); C1_ = np.array(_hex(c1))
        return base[None, None, :] + C1_[None, None, :] * glow[..., None]
    if theme == 'ocean':
        n = _fbm(w, h, max(2, int(5 * scale)), 4, 131); n2 = _fbm(w, h, max(2, int(6 * scale)), 3, 133)
        wave = 0.5 + 0.5 * np.sin((v * 14 * scale + (n - 0.5) * 4) * 6.2832)
        deep = np.array([8, 40, 78.]); surf = np.array([30, 120, 170.])
        t = wave * 0.7 + n2 * 0.3; foam = np.clip((t - 0.9) * 10, 0, None)
        col = deep[None, None, :] + (surf - deep)[None, None, :] * t[..., None] + np.array([180, 200, 200.])[None, None, :] * foam[..., None]
        return np.clip(col, 0, 255)
    if theme == 'doreroyal':
        n = _fbm(w, h, 3, 4, 141); n2 = _fbm(w, h, max(2, int(5 * scale)), 3, 143)
        base = np.array([196, 150, 40.]); k = 0.7 + 0.45 * n; sheen = np.power(np.clip(n2, 0, 1), 2) * 0.5
        r = np.clip(base[0] * k + 90 * sheen, 0, 255); g = np.clip(base[1] * k + 70 * sheen, 0, 255); b = base[2] * k + 20 * sheen
        return np.clip(np.dstack([r, g, b]), 0, 255)
    if theme == 'zebre':
        n = _fbm(w, h, max(2, int(5 * scale)), 3, 151)
        s = np.sin((u * 9 * scale + (n - 0.5) * 3) * 6.2832)
        stripe = np.where(s > 0, 245.0, 20.0)
        return np.dstack([stripe, stripe, stripe])
    if theme == 'foil':
        n = _fbm(w, h, max(2, int(4 * scale)), 4, 161); n2 = _fbm(w, h, max(2, int(6 * scale)), 4, 163)
        hue = np.mod((n * 1.5 + n2 * 1.2) * scale, 1.0); crink = 0.6 + 0.5 * n2
        c = _hsv2rgb(np.dstack([hue, np.full_like(hue, 0.55), np.ones_like(hue)]))
        return np.clip(c * 255 * crink[..., None], 0, 255)
    if theme == 'damas':
        n = _fbm(w, h, max(2, int(5 * scale)), 4, 31); n2 = _fbm(w, h, max(2, int(7 * scale)), 3, 37)
        warp = (n - 0.5) * 3.4 + (n2 - 0.5) * 1.3
        t = np.power(0.5 + 0.5 * np.sin((v * 20 * scale + warp) * 6.2832), 0.85)
        lo = np.array([34, 36, 42.]); hi = np.array([158, 164, 176.]); c1v = np.array(_hex(c1))
        return (lo + (hi - lo) * t[..., None]) * 0.78 + c1v * 0.22 * t[..., None]
    if theme == 'cameleon':
        n = _fbm(w, h, max(2, int(4 * scale)), 3, 51)
        hue = np.mod((u * 1.1 + v * 0.7 + n * 0.5) * scale, 1.0)
        return _hsv2rgb(np.dstack([hue, np.full_like(hue, 0.85), np.full_like(hue, 0.95)])) * 255
    if theme == 'petrole':
        n = _fbm(w, h, max(2, int(4 * scale)), 4, 61); n2 = _fbm(w, h, max(2, int(6 * scale)), 4, 67)
        hue = np.mod((n * 2 + n2) * scale, 1.0); film = np.power(n2, 1.5)
        c = _hsv2rgb(np.dstack([hue, np.full_like(hue, 0.7), np.ones_like(hue)]))
        return np.array([18, 18, 24.]) + c * 120 * film[..., None]
    if theme == 'toxique':
        n = _fbm(w, h, max(2, int(5 * scale)), 4, 71); n2 = _fbm(w, h, max(2, int(5 * scale)), 4, 73)
        glow = np.power(np.clip(1 - np.abs(n - n2) * 6, 0, 1), 2)
        base = np.array([12, 20, 10.]); green = np.array([80, 255, 30.])
        return base + (green - base) * glow[..., None]
    if theme == 'plasma':
        U = u * 6.2832 * scale; V = v * 6.2832 * scale
        p = np.sin(U) + np.sin(V * 0.8 + 1) + np.sin((U + V) * 0.5) + np.sin(np.hypot(U - 3, V - 3))
        t = (p + 4) / 8
        return _hsv2rgb(np.dstack([np.mod(0.72 + t * 0.35, 1.0), np.full_like(t, 0.8), 0.55 + 0.45 * t])) * 255
    if theme == 'thermique':
        n = _fbm(w, h, max(2, int(4 * scale)), 4, 81); n2 = _fbm(w, h, max(2, int(6 * scale)), 3, 83)
        t = np.clip(n * 0.7 + n2 * 0.3, 0, 1)
        stops = np.array([[8, 8, 60], [20, 60, 200], [20, 200, 180], [240, 230, 40], [240, 80, 20], [255, 255, 240]], float)
        f = t * (len(stops) - 1); i = np.clip(f.astype(int), 0, len(stops) - 2); g = (f - i)[..., None]
        return stops[i] + (stops[i + 1] - stops[i]) * g
    if theme == 'holo':
        band = (u * 3 + v * 2) * scale
        hue = np.mod(band + 0.15 * np.sin(v * 18 * scale), 1.0)
        rgb = _hsv2rgb(np.dstack([hue, np.full_like(hue, 0.55), np.ones_like(hue)]))
        line = (0.85 + 0.15 * np.sin((u + v) * 260 * scale))[..., None]
        return rgb * 255 * line
    if theme == 'nacre':
        n = _fbm(w, h, 3, 4, 21)
        sh = 0.5 + 0.5 * np.sin((u * 3 + v * 2) * scale * 3.1416 + n * 3.0)
        hue = np.mod((u * 0.3 + v * 0.2) * scale + 0.08 * np.sin(v * 10), 1.0)
        irid = _hsv2rgb(np.dstack([hue, np.full_like(hue, 0.18), np.ones_like(hue)])) * 255
        base = _hex(c1) * 0.6 + 150
        k = (0.7 + 0.3 * sh)[..., None]
        return (base[None, None, :] * 0.6 + irid * 0.4) * k
    if theme == 'givre':
        n = _fbm(w, h, 4, 4, 31); n2 = _fbm(w, h, 6, 4, 32)
        frost = (0.6 + 0.4 * n)[..., None]; crack = np.clip((n2 - 0.62) * 6, 0, 1)[..., None]
        ice = np.array([200, 220, 235.])
        c = _hex(c1)[None, None, :] * 0.3 + ice[None, None, :] * 0.7
        return c * frost + 255 * crack * np.array([0.5, 0.5, 0.6])[None, None, :]
    if theme == 'brosse':
        n = _fbm(w, h, 8, 3, 41)
        streak = (0.8 + 0.2 * np.sin(yy * 2.0 + n * 6.0) + 0.05 * np.sin(yy * 0.5))[..., None]
        base = _hex(c1) * 0.5 + np.array([110, 112, 118.])
        return base[None, None, :] * streak
    if theme == 'velours':
        n = _fbm(w, h, 6, 3, 51)
        sheen = (0.42 + 0.55 * np.power(np.clip(np.sin(v * 3.14159), 0, 1), 0.6) + 0.14 * (n - 0.5))[..., None]
        return _hex(c1)[None, None, :] * sheen
    if theme == 'ecailles':
        sc = 14 * scale; U = u * sc; V = v * sc * 1.4; row = np.floor(V); cx = U + np.where(row % 2 != 0, 0.5, 0.0)
        fx = cx - np.floor(cx) - 0.5; fy = V - row - 0.5; d = np.sqrt(fx * fx + fy * fy * 1.6)
        shade = np.clip(1.2 - d * 1.8, 0.35, 1.15)[..., None]; edge = np.clip((d - 0.34) * 7, 0, 1)[..., None]; hi = np.clip((0.18 - d) * 5, 0, 1)[..., None]
        C1_ = _hex(c1); C2_ = _hex(c2)
        return C1_[None, None, :] * shade * (1 - edge) + C2_[None, None, :] * edge + 255 * hi * 0.3
    if theme == 'marbreor':
        n = _fbm(w, h, 3, 4, 61); n2 = _fbm(w, h, 4, 4, 62); gold = np.array([255, 205, 90.])
        marb = (0.6 + 0.4 * np.sin((u * 4 * scale + n * 3.0) * 3.14159))[..., None]
        c = _hex(c1)[None, None, :] * marb + 30 * (1 - marb)
        vein = np.abs(np.sin((u * 7 * scale + n2 * 4.0) * 3.14159)); m = np.clip((vein - 0.88) * 9, 0, 1)[..., None]
        return c * (1 - m) + gold[None, None, :] * m
    if theme == 'prisme':
        sc = 9 * scale; gx = u * sc; gy = v * sc; cellx = np.floor(gx); celly = np.floor(gy); fx = gx - cellx; fy = gy - celly
        tri = (fx + fy > 1).astype(float)
        hue = np.mod(cellx * 0.13 + celly * 0.21 + tri * 0.07, 1.0)
        rgb = _hsv2rgb(np.dstack([hue, np.full_like(hue, 0.5), np.ones_like(hue)]))
        return rgb * 255 * (0.75 + 0.25 * tri)[..., None]
    if theme == 'lave':
        n = _fbm(w, h, 4, 4, 71); n2 = _fbm(w, h, 5, 3, 72)
        rock = np.array([22, 18, 16.]); hot = np.array([255, 120, 20.]); bright = np.array([255, 230, 120.])
        e = np.abs(n - 0.5); crack = np.clip((0.07 - e) * 14, 0, 1); glow = (crack * (0.6 + 0.4 * n2))[..., None]; core = np.clip((0.03 - e) * 30, 0, 1)[..., None]
        return rock[None, None, :] + hot[None, None, :] * glow + bright[None, None, :] * core * 0.6
    if theme == 'circuit':
        sc = 22 * scale; gx = u * sc; gy = v * sc; cx = gx - np.floor(gx); cy = gy - np.floor(gy)
        C1_ = _hex(c1); C2_ = _hex(c2); base = C1_ * 0.18 + 8
        line = ((np.minimum(cx, 1 - cx) < 0.08) | (np.minimum(cy, 1 - cy) < 0.08)).astype(float)
        hh = np.mod(np.floor(gx) * 73 + np.floor(gy) * 131, 7)
        on = np.where(hh < 4, line, 0.0)
        node = ((cx > 0.4) & (cx < 0.6) & (cy > 0.4) & (cy < 0.6) & (hh == 0)).astype(float)
        g = np.maximum(on * 0.8, node)[..., None]
        return base[None, None, :] + C2_[None, None, :] * g
    if theme == 'damier':
        sc = max(2, int(round(8 * scale)))
        cx = np.floor(xx / (w / sc)); cy = np.floor(yy / (h / sc)); d = np.mod(cx + cy, 2)
        return np.where(d[..., None] > 0, _hex(c1), _hex(c2))
    if theme == 'fissure':
        n = _fbm(w, h, 4, 4, 81); e = np.abs(n - 0.5); crack = np.clip((0.05 - e) * 18, 0, 1)[..., None]
        return _hex(c1)[None, None, :] * (1 - crack * 0.85)
    if theme in ('bois', 'tigre', 'marbre', 'pixel', 'hydro', 'galaxie', 'drapeau', 'fibre', 'diamant', 'flammes', 'serpent', 'liquide', 'eclairs', 'leopard'):
        C1 = _hex(c1); C2 = _hex(c2); C3 = _hex(c3)
        def turb(fr, oc):
            acc = np.zeros_like(u); amp = 1.0; f = fr
            for _ in range(oc):
                acc = acc + amp * np.sin(u * f + np.cos(v * f * 0.7) * 2.0) * np.cos(v * f * 1.1 + np.sin(u * f * 0.6) * 2.0)
                f *= 2.0; amp *= 0.5
            return acc
        if theme == 'bois':
            t = 0.5 + 0.5 * np.sin(u * 22 * scale + turb(6 * scale, 3) * 2.2)
            grain = 0.9 + 0.1 * np.sin(u * 200 * scale)
            col = (C2[None, None, :] + (C1 - C2)[None, None, :] * t[..., None]) * grain[..., None]
            return np.clip(col, 0, 255)
        if theme == 'tigre':
            st = np.sin(v * 14 * scale + np.sin(u * 5.0) * 2.2 + turb(4 * scale, 2) * 0.6)
            out = np.broadcast_to(C1, (h, w, 3)).astype(float).copy(); out[st > 0.4] = C2
            return out
        if theme == 'marbre':
            t = 0.5 + 0.5 * np.sin((u * 5 * scale + turb(5 * scale, 4) * 1.3) * 3.1416)
            col = C1[None, None, :] * (1 - t[..., None]) + C2[None, None, :] * t[..., None]
            vein = np.abs(np.sin((u * 9 * scale + turb(7 * scale, 3) * 1.6) * 3.1416))
            m = np.clip((vein - 0.9) * 10, 0, 1)
            return np.clip(col * (1 - m[..., None]) + C3[None, None, :] * m[..., None], 0, 255)
        if theme == 'pixel':
            cs = max(3, int(w / 48 / max(scale, 0.2))); cx = (xx // cs).astype(np.int64); cy = (yy // cs).astype(np.int64)
            hsh = (cx * 374761393 + cy * 668265263) & 0xffffffff
            hsh = ((hsh ^ (hsh >> 13)) * 1274126177) & 0xffffffff
            idx = (hsh >> 16) % 4
            pal = np.stack([C1, C2, C3, C1 * 0.4 + 8]); return pal[idx]
        if theme == 'hydro':
            a = np.sin(u * 30 * scale) + np.sin(v * 26 * scale + turb(5 * scale, 3) * 2.0) + np.sin((u + v) * 18 * scale)
            t = (a / 3.0) * 0.5 + 0.5
            col = C1[None, None, :] * (1 - t[..., None]) + C2[None, None, :] * t[..., None]
            acc = np.clip((np.sin(a * 2.3) - 0.8) * 5, 0, 1)
            return np.clip(col * (1 - acc[..., None]) + C3[None, None, :] * acc[..., None], 0, 255)
        if theme == 'galaxie':
            neb = turb(4 * scale, 4) * 0.5 + 0.5
            col = C1[None, None, :] * (1 - neb[..., None]) + C2[None, None, :] * neb[..., None]
            glow = np.clip(turb(7 * scale, 3) * 0.5 + 0.5, 0, 1)
            col = col + C3[None, None, :] * (glow[..., None] ** 2) * 0.6
            star = np.clip((np.sin(u * 140) * np.sin(v * 140) * np.sin((u + v) * 90) - 0.97) * 60, 0, 1)
            return np.clip(col + 255 * star[..., None], 0, 255)
        if theme == 'drapeau':
            band = np.clip((u * 3).astype(int), 0, 2); pal = np.stack([C1, C2, C3]); return pal[band]
        if theme == 'fibre':
            k = 0.82 + 0.12 * np.sin(v * 300 * scale + turb(2 * scale, 2) * 3.0) + 0.06 * np.sin(v * 1300 * scale)
            return np.clip(C1[None, None, :] * k[..., None], 0, 255)
        if theme == 'diamant':
            sc = 10 * scale; px = (u * sc) % 1.0; py = (v * sc + ((u * sc).astype(int) % 2) * 0.5) % 1.0
            dd = np.abs(px - 0.5) + np.abs(py - 0.5); edge = np.clip((0.5 - dd) * 4, 0, 1)
            k = 0.5 + 0.7 * edge; return np.clip(C1[None, None, :] * k[..., None], 0, 255)
        if theme == 'flammes':
            fr = np.clip((1 - v) + turb(5 * scale, 4) * 0.28 - 0.15, 0, 1)
            yel = np.array([255, 230, 90.]); red = C2 if np.any(C2) else np.array([200, 30, 20.])
            col = np.where(fr[..., None] > 0.6, yel[None, None, :] * ((fr[..., None] - 0.6) / 0.4) + C1[None, None, :] * (1 - (fr[..., None] - 0.6) / 0.4),
                           C1[None, None, :] * (fr[..., None] / 0.6) + red[None, None, :] * 0)
            base = C1[None, None, :] * (1 - fr[..., None]) + red[None, None, :] * np.clip(fr[..., None] * 1.6, 0, 1)
            hot = np.clip((fr - 0.62) / 0.38, 0, 1)
            return np.clip(base * (1 - hot[..., None]) + yel[None, None, :] * hot[..., None], 0, 255)
        if theme == 'serpent':
            sc = 16 * scale; cx = (u * sc); cy = (v * sc * 1.6 + (np.floor(u * sc) % 2) * 0.5)
            fx = cx - np.floor(cx) - 0.5; fy = cy - np.floor(cy) - 0.5; d = np.sqrt(fx * fx + fy * fy)
            shade = np.clip(1.1 - d * 2.2, 0.3, 1.1); edge = np.clip((d - 0.35) * 6, 0, 1)
            col = C1[None, None, :] * shade[..., None]
            return np.clip(col * (1 - edge[..., None]) + C2[None, None, :] * edge[..., None], 0, 255)
        if theme == 'liquide':
            n = turb(5 * scale, 4); hi = np.clip(np.abs(n) * 1.4, 0, 1)
            col = C1[None, None, :] * (0.55 + 0.5 * hi[..., None])
            spec = np.clip((np.abs(np.sin(n * 3.1416)) - 0.7) * 4, 0, 1)
            return np.clip(col + C3[None, None, :] * spec[..., None] * 0.8, 0, 255)
        if theme == 'eclairs':
            r = np.abs(turb(4 * scale, 4)); bolt = np.clip((0.12 - r) * 14, 0, 1)
            col = C1[None, None, :] * (0.5 + 0.3 * (turb(3 * scale, 2) * 0.5 + 0.5)[..., None])
            return np.clip(col * (1 - bolt[..., None]) + C3[None, None, :] * bolt[..., None], 0, 255)
        if theme == 'leopard':
            n1 = turb(5 * scale, 3) * 0.5 + 0.5; n2 = turb(9 * scale, 2) * 0.5 + 0.5
            out = np.broadcast_to(C1, (h, w, 3)).astype(float).copy()
            ring = (n1 > 0.52) & (n1 < 0.72); out[ring] = C3; out[n2 > 0.66] = C2
            return out
    if theme == 'image' and image is not None:
        im = Image.open(image).convert('RGB').resize((w, h), Image.LANCZOS)
        return np.asarray(im, float)
    raise ForgeError("Thème inconnu : %s" % theme)

def theme_map2(theme, theme2, mix, w, h, c1='#ff2030', c2='#2040ff', c3='#20c060', image=None, scale=1.0):
    a = theme_map(theme, w, h, c1, c2, c3, image, scale)
    try: m = float(mix or 0)
    except Exception: m = 0.0
    if not theme2 or theme2 in ('aucun', '', 'image') or m <= 0:
        return a
    try:
        b = theme_map(theme2, w, h, c1, c2, c3, image, scale)
    except Exception:
        return a
    m = max(0.0, min(1.0, m))
    return np.asarray(a, float) * (1 - m) + np.asarray(b, float) * m

def _has_data(r, tp):
    """Vraie texture avec ses pixels dans le fichier (pas une simple référence par nom vers le jeu ou un .ytd)."""
    try:
        dp = r.u64(tp, 0x70)
        if dp >> 28 != 6: return False
        r.seg(dp); return True
    except Exception: return False

def _tex_get(r, tp):
    if not _has_data(r, tp): return None
    w, h = r.u16(tp, 0x50), r.u16(tp, 0x52); fmt = r.u32(tp, 0x58); lv = r.u8(tp, 0x5D); dp = r.u64(tp, 0x70)
    if w < 32 or h < 32 or not dp: return None
    fcc = struct.pack('<I', fmt); b, a = r.seg(dp)
    if fcc in (b'DXT1', b'DXT5'):
        bs = 8 if fcc == b'DXT1' else 16
        return dxt.decode(bytes(b[a:a + (w // 4) * (h // 4) * bs]), w, h, fcc.decode())
    if fmt == 21:
        return np.frombuffer(bytes(b[a:a + w * h * 4]), np.uint8).reshape(h, w, 4)[..., [2, 1, 0, 3]].copy()
    return None

def _tex_put(r, tp, rgba):
    w, h = r.u16(tp, 0x50), r.u16(tp, 0x52); fmt = r.u32(tp, 0x58); lv = r.u8(tp, 0x5D); dp = r.u64(tp, 0x70)
    fcc = struct.pack('<I', fmt); b, a = r.seg(dp); img = Image.fromarray(np.clip(rgba, 0, 255).astype(np.uint8), 'RGBA')
    if fcc in (b'DXT1', b'DXT5'): enc = dxt.encode_mips(img, fcc.decode(), lv)
    else:
        lvl = []; im = img
        for _ in range(lv):
            lvl.append(np.asarray(im)[..., [2, 1, 0, 3]].tobytes()); im = im.resize((max(1, im.width // 2), max(1, im.height // 2)), Image.LANCZOS)
        enc = b''.join(lvl)
    if a + len(enc) > len(b): enc = enc[:len(b) - a]
    b[a:a + len(enc)] = enc

def _shade(orig):
    L = orig[..., :3].astype(float).mean(2) / 255
    mean = max(L[L > 0.02].mean() if (L > 0.02).any() else 0.5, 0.05)
    return np.clip(L / mean, 0.15, 1.8)

def _uv_mask(g, comp_tri, cid, w, h):
    from PIL import ImageDraw
    m = Image.new('L', (w, h), 0); d = ImageDraw.Draw(m)
    if g['UV'] is None: return np.zeros((h, w), bool)
    for t in g['I'][comp_tri == cid]:
        uv = g['UV'][t]; base = np.floor(uv.mean(0)); uv = uv - base
        d.polygon([(float(u) * w, float(v) * h) for u, v in uv], fill=255)
    return _dilate(np.asarray(m) > 0, 2)

def _retexture(r, tp, opts, image):
    w, h = r.u16(tp, 0x50), r.u16(tp, 0x52); fmt = r.u32(tp, 0x58); lv = r.u8(tp, 0x5D); dp = r.u64(tp, 0x70)
    if w < 32 or h < 32 or not dp: return 'trop petite'
    fcc = struct.pack('<I', fmt)
    b, a = r.seg(dp)
    if fcc in (b'DXT1', b'DXT5'):
        bs = 8 if fcc == b'DXT1' else 16
        size0 = (w // 4) * (h // 4) * bs
        orig = dxt.decode(bytes(b[a:a + size0]), w, h, fcc.decode())
    elif fmt == 21:
        orig = np.frombuffer(bytes(b[a:a + w * h * 4]), np.uint8).reshape(h, w, 4)[..., [2, 1, 0, 3]]
    else:
        return 'format non géré'
    L = orig[..., :3].astype(float).mean(2) / 255
    mean = max(L[L > 0.02].mean() if (L > 0.02).any() else 0.5, 0.05)
    shade = np.clip(L / mean, 0.15, 1.8)
    detail = float(opts.get('detail', 0.6))
    col = theme_map2(opts['theme'], opts.get('theme2'), opts.get('mix'), w, h, opts.get('c1', '#ff2030'), opts.get('c2', '#2040ff'), opts.get('c3', '#20c060'), image, float(opts.get('scale', 1.0)))
    out = col * ((1 - detail) + detail * shade)[..., None]
    rgba = np.dstack([np.clip(out, 0, 255), orig[..., 3]]).astype(np.uint8)
    img = Image.fromarray(rgba, 'RGBA')
    if fcc in (b'DXT1', b'DXT5'):
        enc = dxt.encode_mips(img, fcc.decode(), lv)
    else:
        lvl = []; im = img
        for _ in range(lv):
            lvl.append(np.asarray(im)[..., [2, 1, 0, 3]].tobytes()); im = im.resize((max(1, im.width // 2), max(1, im.height // 2)), Image.LANCZOS)
        enc = b''.join(lvl)
    if a + len(enc) > len(b): enc = enc[:len(b) - a]
    b[a:a + len(enc)] = enc
    return 'ok'


# ------------------------------------------------------------------ pendentifs
def _link(c, i, r_=0.0021, t=0.0007):
    p = T.torus(tuple(c), r_, t, axis='y' if i % 2 == 0 else 'x', nu=14, nv=6)
    V = [np.array(c) + (np.array(v) - np.array(c)) * [1, 1, 1.35] for v in p[0]]
    return (V, p[1], p[2], p[3], p[4])

def _tube(pts, r=0.00055, nv=8):
    pts = [np.array(p, float) for p in pts]; V = []; N = []; I = []
    for k, p in enumerate(pts):
        d = pts[min(k + 1, len(pts) - 1)] - pts[max(k - 1, 0)]; d /= np.linalg.norm(d)
        u = np.cross(d, [1., 0, 0]); u /= np.linalg.norm(u) + 1e-12; w = np.cross(d, u)
        for j in range(nv):
            a = 2 * math.pi * j / nv; n = u * math.cos(a) + w * math.sin(a); V.append(p + n * r); N.append(n)
    for k in range(len(pts) - 1):
        for j in range(nv):
            p = k * nv + j; q = k * nv + (j + 1) % nv; I += [p, p + nv, q, q, p + nv, q + nv]
    return (V, N, [(0.5, 0.5)] * len(V), [np.array([1., 0, 0])] * len(V), I)

def _extrude(poly, y0, y1, cx, cz):
    p = np.array(poly)
    a = 0.5 * np.sum(p[:, 0] * np.roll(p[:, 1], -1) - np.roll(p[:, 0], -1) * p[:, 1])
    if a < 0: p = p[::-1]
    tris = earclip(p); V = []; N = []; I = []
    for y, s in ((y0, -1), (y1, 1)):
        b = len(V); V += [np.array([cx + u, y, cz + v]) for u, v in p]; N += [np.array([0, s, 0.])] * len(p); I += [b + i for t in tris for i in t]
    for k in range(len(p)):
        a_, b_ = p[k], p[(k + 1) % len(p)]; e = b_ - a_; n2 = np.array([e[1], -e[0]]); n2 /= np.linalg.norm(n2) + 1e-12
        nn = np.array([n2[0], 0, n2[1]]); b0 = len(V)
        for (u, v) in (a_, b_):
            for y in (y0, y1): V.append(np.array([cx + u, y, cz + v])); N.append(nn)
        I += [b0, b0 + 1, b0 + 2, b0 + 1, b0 + 3, b0 + 2]
    return (V, N, [(0.5, 0.5)] * len(V), [np.array([1., 0, 0])] * len(V), I)

def pendant_parts(kind, A, side_y, o, font):
    """Retourne une liste (couleur RGB, pièces, reflet)."""
    hx = lambda c: tuple(int(x) for x in _hex(c))
    c1, c2, c3 = o.get('c1', '#e8b83c'), o.get('c2', '#141418'), o.get('c3', '#d0202e')
    if kind in ('chaine', 'chaine_fine'):
        f = 0.65 if kind == 'chaine_fine' else 1.0; metal = []
        n = int(o.get('links', 4)) * (2 if kind == 'chaine_fine' else 1) + 2; pitch = 0.0052 * 0.75 * f
        for i in range(n): metal.append(_link((A[0], 0, A[2] - 0.0018 * f - i * pitch), i, 0.0021 * f, 0.0007 * f))
        zb = A[2] - 0.0018 * f - (n - 1) * pitch - 0.0034 * f
        metal.append(T.torus((A[0], 0, zb), 0.0024 * f, 0.0007 * f, axis='y' if n % 2 == 0 else 'x', nu=16, nv=6))
        return [(hx(c1), metal, 0.85)]
    if kind == 'cordon':
        cord = []; xa = A[0]; L = 0.010 + 0.004 * float(o.get('links', 4))
        P0 = np.array([xa, side_y + 0.0005, A[2] - 0.0015]); P1 = np.array([xa, side_y - 0.0015, A[2] - 0.0015 - L])
        pts = [P0 + (P1 - P0) * s_ + np.array([0.0005 * math.sin(s_ * math.pi), -0.0010 * math.sin(s_ * math.pi), 0]) for s_ in np.linspace(0, 1, 22)]
        cord.append(_tube(pts)); cord.append(T.torus((xa, side_y + 0.0002, A[2] - 0.0012), 0.0018, 0.0006, axis='x', nu=14, nv=6))
        cord.append(T.superellipsoid(tuple(P1 - [0, 0, 0.0004]), (0.0012, 0.0012, 0.0012), 1, 1, 10, 8))
        return [(hx(o.get('cordon', c3)), cord, 0.5)]
    if kind == 'L1':
        metal = []; face = []; edge = []
        n = int(o.get('links', 4)); pitch = 0.0052 * 0.75
        for i in range(n): metal.append(_link((A[0], 0, A[2] - 0.0018 - i * pitch), i))
        ztop = A[2] - 0.0018 - (n - 1) * pitch - 0.0028
        txt = o.get('text', 'L1') or 'L1'
        groups = glyph_polys(txt, font, 0.0, 0.0)
        allp = np.concatenate([g[0] for g in groups]); mn = allp.min(0); mx = allp.max(0)
        H = 0.022 * float(o.get('size', 1.0)); sc = H / (mx[1] - mn[1]); cu = (mn + mx) / 2
        cz = ztop - H / 2 - 0.0008
        for o_, hs in groups:
            poly = bridge(o_, hs) if hs else o_
            q = (poly - cu) * sc
            edge.append(_extrude(q, -0.0016, 0.0016, A[0], cz))
            for sgn in (-1, 1):
                qq = q.copy()
                if sgn > 0: qq[:, 0] *= -1
                y0, y1 = (0.0016, 0.0019) if sgn > 0 else (-0.0019, -0.0016)
                face.append(_extrude(qq, y0, y1, A[0], cz))
        # anneau qui relie la chaîne au haut des lettres
        metal.append(T.torus((A[0], 0, ztop + 0.0002), 0.0018, 0.0006, axis='y', nu=14, nv=6))
        return [(hx(c1), metal, 0.85), (hx(c1), face, 0.6), (hx(c2), edge, 0.4)]
    if kind == 'drapeau':
        cord = []; bands = [[], [], []]
        W, Hh, t = 0.030 * float(o.get('size', 1.0)), 0.020 * float(o.get('size', 1.0)), 0.0005
        xa = A[0]; yh = side_y - 0.0035
        zt = A[2] - 0.016 - 0.004 * float(o.get('links', 4)) / 4; zl = zt - Hh
        P0 = np.array([xa, side_y + 0.0005, A[2] - 0.0015]); P1 = np.array([xa, yh - 0.0016, zt + 0.0002])
        pts = [P0 + (P1 - P0) * s + np.array([0.0006 * math.sin(s * math.pi), -0.0012 * math.sin(s * math.pi), 0]) for s in np.linspace(0, 1, 18)]
        cord.append(_tube(pts)); cord.append(T.superellipsoid((xa, yh - 0.0016, zt + 0.0001), (0.0011, 0.0011, 0.0011), 1, 1, 10, 8))
        cord.append(T.torus((xa, side_y + 0.0002, A[2] - 0.0012), 0.0018, 0.0006, axis='x', nu=14, nv=6))
        def panel(u0, u1, nu=12, nv=10):
            V = []; I = []
            g = lambda u, zz: 0.0026 * math.sin(u / W * 2 * math.pi * 1.05) * (u / W * 0.7 + 0.3) + 0.0004 * math.sin((zz - zl) / Hh * math.pi * 2)
            for side in (-1, 1):
                b0 = len(V)
                for i in range(nv + 1):
                    zz = zl + Hh * i / nv
                    for j in range(nu + 1):
                        u = u0 + (u1 - u0) * j / nu; V.append(np.array([xa + g(u, zz) + side * t, yh - 0.0016 - u, zz]))
                for i in range(nv):
                    for j in range(nu):
                        p = b0 + i * (nu + 1) + j; q = p + nu + 1
                        I += [p, p + 1, q, p + 1, q + 1, q] if side > 0 else [p, q, p + 1, p + 1, q, q + 1]
            N = T._normals(V, I)
            return (V, list(N), [(0.5, 0.5)] * len(V), [np.array([1., 0, 0])] * len(V), I)
        for k in range(3): bands[k].append(panel(k * W / 3, (k + 1) * W / 3))
        cc = o.get('cordon', c3)
        return [(hx(cc), cord, 0.6), (hx(c1), bands[0], 0.35), (hx(c2), bands[1], 0.35), (hx(c3), bands[2], 0.35)]
    if kind == 'couronne':
        gold = []; ruby = []; saph = []
        n = int(o.get('links', 4)); pitch = 0.0052 * 0.75
        for i in range(n): gold.append(_link((A[0], 0, A[2] - 0.0018 - i * pitch), i))
        R = 0.0105 * float(o.get('size', 1.0)); H = 0.0085 * float(o.get('size', 1.0))
        top = A[2] - 0.0018 - (n - 1) * pitch - 0.0028
        ctop = top - R * 1.0; cz = ctop - H; C = np.array([A[0], 0, cz])
        Rx = T._rot('x', math.pi / 2)
        def rot_part(p, Rm, c):
            V = [Rm @ (np.array(v) - c) + c for v in p[0]]; N = [Rm @ np.array(nn) for nn in p[1]]; return (V, N, p[2], p[3], p[4])
        def hring(c, Rr, rr): return rot_part(T.torus(tuple(c), Rr, rr, axis='y', nu=40, nv=10), Rx, np.array(c, float))
        def band(c, Rr, t, h, n=48):
            V = []; N = []; I = []; c = np.array(c, float)
            for rr, sg in ((Rr + t / 2, 1), (Rr - t / 2, -1)):
                b0 = len(V)
                for i in range(n + 1):
                    a = 2 * math.pi * i / n; d = np.array([math.cos(a), math.sin(a), 0]); V += [c + d * rr, c + d * rr + [0, 0, h]]; N += [d * sg, d * sg]
                for i in range(n):
                    k = b0 + 2 * i; I += [k, k + 2, k + 1, k + 1, k + 2, k + 3] if sg > 0 else [k, k + 1, k + 2, k + 1, k + 3, k + 2]
            return (V, N, [(0.5, 0.5)] * len(V), [np.array([1., 0, 0])] * len(V), I)
        gold += [band(C, R, 0.0018, H), hring(C, R, 0.0015), hring(C + [0, 0, H], R, 0.0012)]
        gold.append(T.torus((A[0], 0, ctop), R * 0.95, 0.0011, axis='y', a0=0, a1=math.pi, nu=26, nv=8))
        for k in range(6):
            a = 2 * math.pi * k / 6 + math.pi / 6; d = np.array([math.cos(a), math.sin(a), 0])
            base = C + d * R + [0, 0, H]; tip = base + d * 0.0015 + [0, 0, 0.0075]
            mid = (base + tip) / 2; ax = tip - base; Lx = np.linalg.norm(ax); ax /= Lx
            Rt = T._rot('z', a) @ T._rot('y', math.atan2(np.linalg.norm(ax[:2]), ax[2]))
            gold.append(T.superellipsoid(tuple(mid), (0.0026, 0.0016, Lx / 2), 1.0, 1.6, 14, 10, R=Rt))
            gold.append(T.superellipsoid(tuple(tip + [0, 0, 0.0012]), (0.0016, 0.0016, 0.0016), 1, 1, 10, 8))
        for k in range(6):
            a = 2 * math.pi * k / 6; d = np.array([math.cos(a), math.sin(a), 0])
            (ruby if k % 2 == 0 else saph).append(T.superellipsoid(tuple(C + d * (R + 0.0011) + [0, 0, H / 2]), (0.0012, 0.0022, 0.0022), 1, 1, 12, 8, R=T._rot('z', a)))
        return [(hx(c1), gold, 0.8), (hx(c3), ruby, 0.9), (hx(c2), saph, 0.9)]
    return []


# ------------------------------------------------------------------ ajout de géométrie (texte 3D, pendentif)
_SLOTM = {8: (4, 1), 7: (5, 2), 6: (7, 4), 5: (11, 6), 4: (17, 7), 3: (24, 1), 2: (25, 1), 1: (26, 1), 0: (27, 1)}

def _pages_of(f):
    out = []
    for m in range(8, -1, -1):
        sh, b = _SLOTM[m]; out += [m] * ((f >> sh) & ((1 << b) - 1))
    return out

def _prep_seg(buf, f, m_t, shift=None):
    """Regroupe les petites pages de fin en pages de taille m_t (même contenu, mêmes adresses).
    shift : nouvelle taille de base (plus grande) si celle du modèle est trop petite."""
    s0 = f & 0xF; s1 = s0 if shift is None else shift; d = s1 - s0
    base = 0x200 << s1; old = _pages_of(f); sizes = [(0x200 << s0) << m for m in old]; pages = [m - d for m in old]
    tail = 0
    while tail < len(pages) and pages[-1 - tail] < m_t: tail += 1
    if tail:
        t = sum(sizes[len(sizes) - tail:]); k = -(-t // (base << m_t))
        pages = pages[:len(pages) - tail] + [m_t] * k
    need = sum(base << m for m in pages)
    if len(buf) < need: buf.extend(bytes(need - len(buf)))
    return pages

def _flags_of(f, pages, shift=None):
    pages = sorted(pages, reverse=True)
    while True:
        for m in range(9):
            if pages.count(m) > (1 << _SLOTM[m][1]) - 1:
                if m == 8: raise ForgeError("Trop d'ajouts pour ce modèle. Réduis la taille ou la complexité.")
                i = pages.index(m); pages[i:i + 2] = [m + 1]; break
        else: break
    nf = f & 0xF0000000 | ((f & 0xF) if shift is None else shift)
    for m in range(9): nf |= pages.count(m) << _SLOTM[m][0]
    return nf

def _add3d(S, G, r, sf, gf, text=None, extras=(), drop=(), retex=(), ytd_out=None, ytd_names=()):
    D = 0x50000000
    class Seg:
        def __init__(s, buf, base, pg): s.buf = buf; s.base = base; s.cur = len(buf); s.pend = len(buf) + pg; s.pg = pg; s.npages = 1
        def alloc(s, n, al=16):
            off = (s.cur + al - 1) // al * al
            if off + n > s.pend:
                if n > s.pg: raise ForgeError('Pièce trop détaillée (%d octets).' % n)
                off = s.pend; s.pend += s.pg; s.npages += 1
            s.cur = off + n
            if len(s.buf) < s.pend: s.buf.extend(bytes(s.pend - len(s.buf)))
            return s.base + off
        def put(s, data, al=16): p = s.alloc(len(data), al); o = p - s.base; s.buf[o:o + len(data)] = data; return p
    # IMPORTANT : on ne change jamais la taille de base des pages (sinon FiveM : « Invalid fixup »)
    sh_s = sf & 0xF; base_sys = 0x200 << sh_s; base_gfx = 0x200 << (gf & 0xF)
    m_s = 4
    while (base_sys << m_s) < 0x64000 and m_s < 8: m_s += 1      # pages assez grandes pour un morceau de 6000 sommets
    if (base_sys << m_s) < 0x64000: m_s = 6                      # base minuscule : pages moyennes, morceaux plus petits
    _old_len = len(S)
    sys_pages = _prep_seg(S, sf, m_s, sh_s); gfx_pages = _pages_of(gf); sh_g = gf & 0xF
    SYS = Seg(S, 0x50000000, base_sys << m_s)
    if len(S) > _old_len:     # on remplit d'abord la place libre de la page regroupée
        SYS.cur = _old_len; SYS.pend = len(S); SYS.npages = 0
    def w(p, o, fmt, *v): b, a = r.seg(p); struct.pack_into('<' + fmt, b, a + o, *v)
    def rd(p, o, n): b, a = r.seg(p); return bytes(b[a + o:a + o + n])
    # textures unies
    sgp = r.u64(D, 0x10); td = r.u64(sgp, 8)
    _T = json.load(open(os.path.join(os.path.dirname(__file__), 'texdict_tpl.json')))
    if ytd_out is not None and not td:
        # textures dans le .ytd de la replace : ici seulement des références par nom (comme le modèle d'origine)
        ref = None
        for sh in _shaders(r):
            for t_, p_ in sh['params'].values():
                if t_ == 0 and p_ and p_ >> 28 == 5 and not _has_data(r, p_) and _tex_name(r, p_): ref = rd(p_, 0, 0x40); break
            if ref: break
        if ref is None: ref = bytes.fromhex(_T['tex'])[:0x40]
        colors = []
        if text: colors += [('l1s_face', text['face_tex'] if text.get('face_tex') is not None else text['face']), ('l1s_side', text['side'])]
        colors += [('l1s_part_%d' % k, ex[0]) for k, ex in enumerate(extras)]
        have = {joaat(n.lower()) for n in ytd_names}; newtex = {}
        for key, rgb in colors:
            nm = key; k2 = 2
            while joaat(nm) in have: nm = '%s_%d' % (key, k2); k2 += 1
            have.add(joaat(nm)); ytd_out.append((nm, rgb))
            t = bytearray(ref[:0x40]) + bytes(0x50); struct.pack_into('<Q', t, 0x28, SYS.put(nm.encode() + b'\0')); newtex[key] = SYS.put(bytes(t))
        GFX = None; gfx_new = 0; m_g = 0
    else:
      ytd_out = None
    if ytd_out is None:
     if not td and (text or extras):
         raise ForgeError("Cette replace n'a ni textures dans le modèle ni fichier .ytd : impossible d'y ajouter du texte ou des formes sans risquer un crash FiveM.")
     if not td:      # (ne sert plus : seulement si aucune texture à créer)
         hdr = bytearray.fromhex(_T['dict']); hdr[0x20:0x40] = bytes(0x20)
         td = SYS.put(bytes(hdr)); w(sgp, 8, 'Q', td)
     tpl = rd(r.u64(r.u64(td, 0x30), 0), 0, 0x90) if r.u16(td, 0x38) else bytes.fromhex(_T['tex'])
     _have0 = r.u16(td, 0x38)
     colors = []
     if text: colors += [('l1s_face', text['face_tex'] if text.get('face_tex') is not None else text['face']), ('l1s_side', text['side'])]
     colors += [('l1s_part_%d' % k, ex[0]) for k, ex in enumerate(extras)]
     colors += [('l1s_skin_%d' % k, img) for k, (_, img) in enumerate(retex)]
     newtex = {}
     _have = {r.u32(r.u64(td, 0x20), i * 4) for i in range(_have0)}
     def _uniq(nm):
         k = 2; out = nm
         while joaat(out) in _have: out = '%s_%d' % (nm, k); k += 1
         _have.add(joaat(out)); return out
     colors = [(n_, _uniq(n_), c_) for n_, c_ in colors]; uname = {}
     def _levels(rgb):
         lv = []
         if isinstance(rgb, np.ndarray):
             im_ = Image.fromarray(np.clip(rgb, 0, 255).astype(np.uint8)[..., :3], 'RGB').convert('RGBA'); s_ = im_.width
             while s_ >= 1: lv.append(np.asarray(im_.resize((s_, s_), Image.LANCZOS))[..., [2, 1, 0, 3]].tobytes()); s_ //= 2
             tw = im_.width
         else:
             s_ = 8; tw = 8
             while s_ >= 1: lv.append(bytes([rgb[2], rgb[1], rgb[0], 255]) * (s_ * s_)); s_ //= 2
         return lv, tw
     built = [(key, name) + _levels(rgb) for key, name, rgb in colors]
     cap_g = (base_gfx << 8) - 4096
     for j_, (k_, n_, lv_, tw_) in enumerate(built):      # texture trop grande pour une page : on retire les plus grands niveaux
         while len(lv_) > 1 and len(b''.join(lv_)) > cap_g: lv_ = lv_[1:]; tw_ //= 2
         built[j_] = (k_, n_, lv_, tw_)
     need = max([len(b''.join(lv)) for _, _, lv, _ in built] or [0]) + 4096; m_g = 0
     if built and (base_gfx << 6) < need:
         pass
     while (base_gfx << m_g) < need and m_g < 8: m_g += 1
     if built: gfx_pages = _prep_seg(G, gf, m_g, sh_g)
     GFX = Seg(G, 0x60000000, base_gfx << m_g)
     for key, name, lv, tw in built:
         dp = GFX.put(b''.join(lv), 4096); np_ = SYS.put(name.encode() + b'\0')
         t = bytearray(tpl); struct.pack_into('<Q', t, 0x28, np_); struct.pack_into('<HHHH', t, 0x50, tw, tw, 1, tw * 4); struct.pack_into('<I', t, 0x58, 21)
         t[0x5D] = len(lv); struct.pack_into('<Q', t, 0x70, dp); newtex[key] = SYS.put(bytes(t)); uname[key] = name
     if newtex:
         hp = r.u64(td, 0x20); tc = r.u16(td, 0x38)
         items = sorted([(r.u32(hp, i * 4), r.u64(r.u64(td, 0x30), i * 8)) for i in range(tc)] + [(joaat(uname[n]), p) for n, p in newtex.items()])
         n = len(items); w(td, 0x20, 'Q', SYS.put(b''.join(struct.pack('<I', h) for h, _ in items))); w(td, 0x28, 'HH', n, n)
         w(td, 0x30, 'Q', SYS.put(b''.join(struct.pack('<Q', p) for _, p in items))); w(td, 0x38, 'HH', n, n)
     for k, (slots, _) in enumerate(retex):
         for sl in slots: w(sl, 0, 'Q', newtex['l1s_skin_%d' % k])
    # shaders
    sg = r.u64(D, 0x10); shp = r.u64(sg, 0x10); nsh = r.u16(sg, 0x18); shaders = [r.u64(shp, i * 8) for i in range(nsh)]
    def clone_block(shdr, blk, pp, cnt, diff, vec):
        blk = bytearray(blk); blen = len(blk); newpp = SYS.alloc(blen)
        ds = sum(blk[k * 16] * 16 for k in range(cnt)); ho = cnt * 16 + ds
        for k in range(cnt):
            t = blk[k * 16]; p = struct.unpack_from('<Q', blk, k * 16 + 8)[0]; h = struct.unpack_from('<I', blk, ho + k * 4)[0]
            if t == 0:
                if h == H_DIFF: p = diff
                elif not (0x50000000 <= p < 0x50000000 + len(S)): p = 0
                elif p and not _has_data(r, p):
                    # référence par nom (texture du .ytd ou du jeu) : une copie par shader,
                    # FiveM ne supporte pas qu'un même objet soit relié deux fois (« Invalid fixup »)
                    p = SYS.put(rd(p, 0, 0x40) + bytes(0x50))   # place d'une texture complète (0x90), le reste à zéro
            elif pp <= p < pp + blen:
                if h in vec: struct.pack_into('<f', blk, p - pp, vec[h])
                p = newpp + (p - pp)
            struct.pack_into('<Q', blk, k * 16 + 8, p)
        o = newpp - 0x50000000; S[o:o + blen] = blk
        sh = bytearray(shdr); struct.pack_into('<Q', sh, 0, newpp); return SYS.put(bytes(sh))
    def clone_local(src, diff, vec):
        pp = r.u64(src, 0); cnt = r.u8(src, 0x10); blen = r.u16(src, 0x16)
        return clone_block(rd(src, 0, 0x30), rd(pp, 0, blen), pp, cnt, diff, vec)
    em = json.load(open(os.path.join(HERE, 'emissive.json')))
    def clone_emis(diff, mult):
        return clone_block(bytes.fromhex(em['shader']), bytes.fromhex(em['block']), em['pp'], em['cnt'], diff, {H_EMIS: mult})
    newsh = []
    if text:
        newsh.append(clone_emis(newtex['l1s_face'], text['emis']) if text['emis'] > 0 else clone_local(shaders[0], newtex['l1s_face'], {H_REFL: text['refl'], H_BUMPI: 0.0}))
        newsh.append(clone_local(shaders[0], newtex['l1s_side'], {H_REFL: text['refl'], H_BUMPI: 0.0}))
    for k, ex in enumerate(extras): newsh.append(clone_local(shaders[0], newtex['l1s_part_%d' % k], {H_REFL: ex[2], H_BUMPI: 0.0}))
    tags = []
    if newsh:
        allsh = shaders + newsh; w(sg, 0x10, 'Q', SYS.put(b''.join(struct.pack('<Q', p) for p in allsh))); w(sg, 0x18, 'HH', len(allsh), len(allsh))
    # géométries
    mo = r.u64(r.u64(r.u64(D, 0x50), 0), 0); gp = r.u64(mo, 8); gc = r.u16(mo, 0x10)
    geos_all = [r.u64(gp, i * 8) for i in range(gc)]; keep = [i for i in range(gc) if i not in drop]
    if not keep and not (text or extras): raise ForgeError("Tu ne peux pas masquer toutes les pièces.")
    geos = [geos_all[i] for i in keep]
    g0 = geos_all[0]; vb0 = r.u64(g0, 0x18); ib0 = r.u64(g0, 0x38)
    newg = []
    if text or extras:
        flags, comps, _ = _decl(r, r.u64(vb0, 0x30))
        ok = (flags & 0x5f) == 0x5f and comps.get(0) == (0, 6) and comps.get(3) == (20, 6) and comps.get(6) == (36, 5)
        if not ok: raise ForgeError("Le texte 3D et les pendentifs ne sont pas encore compatibles avec ce modèle (format de sommets différent).")
        vd0 = r.u64(vb0, 0x10) or r.u64(vb0, 0x20); st0 = r.u16(vb0, 8)
        ref = bytes(np.frombuffer(rd(vd0, 0, st0), np.uint8)[:44])
        decl60 = SYS.put(bytes.fromhex('5f4000003c0000079669995555555577'))
        def add_geom(vbytes, idx, shi, vmin, vmax):
            vdp = SYS.put(vbytes); idp = SYS.put(struct.pack('<%dH' % len(idx), *idx)); nv = len(vbytes) // 60
            vbs = bytearray(rd(vb0, 0, 0x80)); struct.pack_into('<H', vbs, 8, 60); struct.pack_into('<Q', vbs, 0x10, vdp); struct.pack_into('<I', vbs, 0x18, nv)
            if struct.unpack_from('<Q', vbs, 0x20)[0]: struct.pack_into('<Q', vbs, 0x20, vdp)
            struct.pack_into('<Q', vbs, 0x30, decl60); vbp = SYS.put(bytes(vbs))
            ibs = bytearray(rd(ib0, 0, 0x60)); struct.pack_into('<I', ibs, 0x08, len(idx)); struct.pack_into('<Q', ibs, 0x10, idp); ibp = SYS.put(bytes(ibs))
            ge = bytearray(rd(g0, 0, 0xA0)); struct.pack_into('<Q', ge, 0x18, vbp); struct.pack_into('<Q', ge, 0x38, ibp)
            struct.pack_into('<II', ge, 0x58, len(idx), len(idx) // 3); struct.pack_into('<H', ge, 0x60, nv); struct.pack_into('<H', ge, 0x70, 60); struct.pack_into('<Q', ge, 0x78, vdp)
            return (SYS.put(bytes(ge)), shi, vmin, vmax)
        def pack(parts, uvb=None):
            Vv = []; Nn = []; II = []
            UU = []
            for p in parts: b0 = len(Vv); Vv += list(p[0]); Nn += list(p[1]); II += [b0 + k for k in p[2]]; UU += list(p[3]) if len(p) > 3 else [(0.5, 0.5)] * len(p[0])
            Vv = np.array(Vv, float); Nn = np.array(Nn, float); II = np.array(II).reshape(-1, 3)
            c = np.cross(Vv[II[:, 1]] - Vv[II[:, 0]], Vv[II[:, 2]] - Vv[II[:, 0]]); bad = (c * Nn[II].mean(1)).sum(1) < 0; II[bad] = II[bad][:, [0, 2, 1]]
            out = bytearray()
            for k in range(len(Vv)):
                v = bytearray(ref); struct.pack_into('<3f', v, 0, *Vv[k]); struct.pack_into('<3f', v, 20, *Nn[k]); v[32:36] = b'\xff\xff\xff\xff'; struct.pack_into('<2f', v, 36, *(tuple(UU[k]) if uvb is None else ((uvb[1] - Vv[k][1]) / max(uvb[1] - uvb[0], 1e-6), (uvb[3] - Vv[k][2]) / max(uvb[3] - uvb[2], 1e-6))))
                out += v + struct.pack('<4f', 1, 0, 0, -1)
            return bytes(out), II.ravel().tolist(), Vv.min(0), Vv.max(0)
        lim = min(int(SYS.pg * 0.85) // 60, 60000)
        def split(p):
            if len(p[0]) <= lim: return [p]
            I = np.array(p[2]).reshape(-1, 3); out = []; step = max(1, lim // 3)
            for s0 in range(0, len(I), step):
                ch = I[s0:s0 + step]; u, inv = np.unique(ch.reshape(-1), return_inverse=True)
                out.append(([p[0][j] for j in u], [p[1][j] for j in u], inv.tolist()) + (([p[3][j] for j in u],) if len(p) > 3 else ()))
            return out
        def emit(parts, shi, tag='', uvb=None):
            chunk = []; nv = 0
            parts = [q for p in parts for q in split(p)]
            for p in parts + [None]:
                if p is None or (nv + len(p[0]) > lim and chunk):
                    if chunk: vb_, ii, a_, b_ = pack(chunk, uvb); newg.append(add_geom(vb_, ii, shi, a_, b_)); tags.append(tag)
                    chunk = []; nv = 0
                if p is not None: chunk.append(p); nv += len(p[0])
        k0 = nsh
        if text:
            allv = np.array([v for f in text['faces'] for v in f[0]]); uvb = (allv[:, 1].min(), allv[:, 1].max(), allv[:, 2].min(), allv[:, 2].max())
            emit(text['faces'], k0, 'texte', uvb); emit(text['sides'], k0 + 1, 'texte'); k0 += 2
        for k, ex in enumerate(extras):
            emit([(p[0], p[1], p[4], p[2]) for p in ex[1]], k0 + k, ex[3] if len(ex) > 3 else 'pendant')
    # modèle
    bb = r.u64(mo, 0x18); smp = r.u64(mo, 0x20)
    oldbb = [struct.unpack_from('<8f', rd(bb, i * 32, 32)) for i in range(gc + 1 if gc > 1 else 1)]
    per0 = [(np.array(b[:3]), np.array(b[4:7])) for b in (oldbb[1:] if gc > 1 else oldbb)]; per = [per0[i] for i in keep]
    allbb = per + [(g[2], g[3]) for g in newg]; gmin = np.min([b[0] for b in allbb], 0); gmax = np.max([b[1] for b in allbb], 0)
    ent = [(gmin, gmax)] + allbb
    allg = geos + [g[0] for g in newg]; smap = [r.u16(smp, i * 2) for i in keep] + [g[1] for g in newg]; n = len(allg)
    w(mo, 0x08, 'Q', SYS.put(b''.join(struct.pack('<Q', g) for g in allg))); w(mo, 0x10, 'HH', n, n)
    w(mo, 0x18, 'Q', SYS.put(b''.join(struct.pack('<8f', *a, a[0], *b, b[0]) for a, b in ent)))
    w(mo, 0x20, 'Q', SYS.put(struct.pack('<%dH' % n, *smap))); w(mo, 0x2E, 'H', n)
    bmin = list(struct.unpack_from('<4f', rd(D, 0x30, 16))); bmax = list(struct.unpack_from('<4f', rd(D, 0x40, 16)))
    for k in range(3): bmin[k] = float(gmin[k]); bmax[k] = float(gmax[k])
    w(D, 0x30, '3f', *bmin[:3]); w(D, 0x40, '3f', *bmax[:3]); cen = [(bmin[k] + bmax[k]) / 2 for k in range(3)]; w(D, 0x20, '4f', *cen, math.dist(bmin[:3], bmax[:3]) / 2)
    gfx_new = GFX.npages if (newtex and GFX is not None) else 0
    bound = len(sys_pages) + len(gfx_pages) + SYS.npages + gfx_new + 2
    pi = bytearray(rd(r.u64(D, 0x08), 0, 0x10)) + bytes(8 * bound); pip = SYS.put(bytes(pi)); w(D, 0x08, 'Q', pip)
    nsf = _flags_of(sf, sys_pages + [m_s] * SYS.npages, sh_s); ngf = _flags_of(gf, gfx_pages + [m_g] * gfx_new, sh_g) if GFX is not None else gf
    w(pip, 8, 'BB', len(_pages_of(nsf)), len(_pages_of(ngf)))
    S.extend(bytes(ydr.size_from_flags(nsf) - len(S)))
    if ydr.size_from_flags(nsf) != len(S) or ydr.size_from_flags(ngf) != len(G): raise ForgeError("Erreur interne de taille de pages.")
    elements = {}
    for k, tg in enumerate(tags): elements.setdefault(tg, []).append(len(keep) + k)
    return nsf, ngf, elements


FINISH = {'mat': 0.0, 'satine': 0.25, 'brillant': 0.8, 'miroir': 1.8}

def text_motif(motif, c1, c2, n=32):
    if motif in (None, '', 'uni'): return None
    a = np.array(_hex(c1), float); b = np.array(_hex(c2), float)
    y = np.linspace(0, 1, n)[:, None, None] * np.ones((1, n, 1)); x = np.linspace(0, 1, n)[None, :, None] * np.ones((n, 1, 1))
    if motif == 'degrade_v': img = a * (1 - y) + b * y
    elif motif == 'degrade_h': img = a * (1 - x) + b * x
    elif motif == 'arcenciel':
        h = x[..., 0] * 0.85; import colorsys
        img = np.array([[colorsys.hsv_to_rgb(hh, 0.9, 1.0) for hh in row] for row in h]) * 255
    elif motif in ('or', 'chrome', 'or_rose'):
        base = {'or': ((255, 236, 150), (196, 140, 30), (120, 75, 10)), 'chrome': ((255, 255, 255), (170, 178, 190), (70, 75, 85)),
                'or_rose': ((255, 215, 200), (215, 140, 120), (130, 70, 60))}[motif]
        t = (np.sin(y * np.pi * 2.6 + 0.4) * 0.5 + 0.5); hi, mid, lo = (np.array(c, float) for c in base)
        img = np.where(t > 0.5, mid + (hi - mid) * (t - 0.5) * 2, lo + (mid - lo) * t * 2)
    elif motif == 'rayures':
        img = np.where((np.floor((x + y) * 6) % 2) == 0, a, b)
    else: return None
    return np.clip(img, 0, 255)

def _text_geom(o, font, P):
    txt = (o.get('text') or '').strip()
    if not txt: return None
    groups = glyph_polys(txt, font, 0.0025 if o.get('simplify', True) else 0.0, 0.00025)
    if not groups: raise ForgeError("Cette police ne contient pas ces lettres.")
    allp = np.concatenate([g[0] for g in groups]); mn = allp.min(0); mx = allp.max(0)
    height = float(o.get('height', 3.0)) / 100; thick = float(o.get('thick', 4.5)) / 1000
    xmin, xmax = P[:, 0].min(), P[:, 0].max(); L = xmax - xmin
    bx = xmin + L * float(o.get('pos', 0.30))
    near = P[np.abs(P[:, 0] - bx) < max(0.006, L * 0.03)]
    top = near[:, 2].max() if len(near) else P[:, 2].max()
    bz = top - 0.002 + float(o.get('up', 0.0)) / 100
    sc = height / (mx[1] - mn[1]); cu = (mn[0] + mx[0]) / 2
    X = np.array([1., 0, 0])
    to3 = lambda u, v, x: np.array([bx + x, -(u - cu) * sc, bz + (v - mn[1]) * sc])
    faces = []; sides = []
    for o_, hs in groups:
        poly = bridge(o_, hs) if hs else o_; tris = earclip(poly)
        for sgn in (-1, 1):
            Vv = [to3(u, v, sgn * thick / 2) for u, v in poly]; faces.append((Vv, [X * sgn] * len(Vv), [i for t in tris for i in t]))
        for loop in [o_] + hs:
            Vv = []; Nn = []; II = []
            for k in range(len(loop)):
                a, b = loop[k], loop[(k + 1) % len(loop)]; e = b - a; n2 = np.array([e[1], -e[0]]); ln = np.linalg.norm(n2)
                if ln < 1e-9: continue
                n2 /= ln; nn = np.array([0, -n2[0], n2[1]]); b0 = len(Vv)
                for (u, v) in (a, b):
                    for x in (-thick / 2, thick / 2): Vv.append(to3(u, v, x)); Nn.append(nn)
                II += [b0, b0 + 1, b0 + 2, b0 + 1, b0 + 3, b0 + 2]
            sides.append((Vv, Nn, II))
    neon = bool(o.get('neon', True))
    return {'faces': faces, 'sides': sides, 'face': tuple(int(x) for x in _hex(o.get('color', '#ff2030'))),
            'side': tuple(int(x) for x in _hex(o.get('side', '#141418'))), 'emis': float(o.get('glow', 5.0)) if neon else 0.0,
            'refl': FINISH.get(o.get('finish'), float(o.get('refl', 0.3))),
            'face_tex': text_motif(o.get('motif', 'uni'), o.get('color', '#ff2030'), o.get('c2', '#ffd400'))}


def _move_parts(parts, mv):
    if not mv: return parts
    d = np.array([float(x) for x in mv])
    return [([np.array(v) + d for v in p[0]],) + tuple(p[1:]) for p in parts]

def _move_text(text, mv):
    if not mv: return
    d = np.array([float(x) for x in mv])
    for key in ('faces', 'sides'):
        text[key] = [([np.array(v) + d for v in p[0]],) + tuple(p[1:]) for p in text[key]]

def _rotate_parts(parts, rot, pivot):
    if not rot or not any(float(a) for a in rot): return parts
    rx, ry, rz = [math.radians(float(a)) for a in rot]; R = T._rot('z', rz) @ T._rot('y', ry) @ T._rot('x', rx); c = np.array(pivot, float)
    return [([R @ (np.array(v) - c) + c for v in p[0]], [R @ np.array(n) for n in p[1]]) + tuple(p[2:]) for p in parts]

def _rotate_text(text, rot):
    if not rot or not any(float(a) for a in rot): return
    allv = np.array([v for f in text['faces'] for v in f[0]]); c = (allv.min(0) + allv.max(0)) / 2
    for key in ('faces', 'sides'): text[key] = _rotate_parts(text[key], rot, c)

def _atlas(rich, F, default=(216, 216, 216)):
    """Texture-atlas des couleurs du modèle + UV par coin (ordre F.reshape(-1))."""
    MATS, FM, UV, VC = rich['MATS'], rich['FM'], rich['UV'], rich['VC']
    keys = []; q = 16
    for t, f in enumerate(F):
        if VC is not None and (VC[f] >= 0).all(): keys.append(('c',) + tuple(int(round(x / q)) for x in VC[f].mean(0))); continue
        m = MATS[FM[t]] if FM[t] < len(MATS) else {'color': None, 'image': None}
        if m.get('image') is not None and UV is not None: keys.append(('i', int(FM[t])))
        else:
            c = m.get('color') or default; keys.append(('c',) + tuple(int(round(x / q)) for x in c))
    uk = list(dict.fromkeys(keys)); n = len(uk)
    if n > 256:
        q = 32; keys = [k if k[0] == 'i' else ('c',) + tuple(int(round(x * 16 / q)) for x in k[1:]) for k in keys]; uk = list(dict.fromkeys(keys)); n = len(uk)
    g = int(math.ceil(math.sqrt(n))); img = any(k[0] == 'i' for k in uk)
    A = 512 if img else 16
    while not img and A < g * 8 and A < 256: A *= 2
    Tt = A // g; atlas = np.zeros((A, A, 3), float); pos = {}
    for i, k in enumerate(uk):
        r_, c_ = divmod(i, g); x0, y0 = c_ * Tt, r_ * Tt; pos[k] = (x0, y0)
        if k[0] == 'i':
            m = MATS[k[1]]; im = np.asarray(m['image'].resize((Tt, Tt), Image.LANCZOS), float)
            fac = np.array(meshio._lin2srgb(m.get('factor', [1, 1, 1]))) / 255; atlas[y0:y0 + Tt, x0:x0 + Tt] = im * fac
        else: atlas[y0:y0 + Tt, x0:x0 + Tt] = np.clip(np.array(k[1:], float) * q, 0, 255)
    cuv = np.zeros((len(F) * 3, 2))
    for t, f in enumerate(F):
        k = keys[t]; x0, y0 = pos[k]
        if k[0] == 'i':
            uv = UV[f].copy(); uv -= np.floor(uv.min(0)); uv = np.clip(uv, 0, 1)
            cuv[t * 3:t * 3 + 3] = np.c_[(x0 + 0.5 + uv[:, 0] * (Tt - 1)) / A, (y0 + 0.5 + uv[:, 1] * (Tt - 1)) / A]
        else: cuv[t * 3:t * 3 + 3] = [(x0 + Tt / 2) / A, (y0 + Tt / 2) / A]
    return atlas, cuv

def _object_part(path, ob, P, k, anchor=None, target=18000):
    _object_part.cut = False
    NN = None; CUV = None; atlas = None
    if ob.get('shape'):
        try: V, F, NN = shapes.make(ob['shape'])
        except KeyError: raise ForgeError("Forme inconnue : %s" % ob['shape'])
        F = np.arange(len(V)).reshape(-1, 3)
        if ob.get('depth', 1.0) != 1.0 and not ob.get('scale'): ob = dict(ob, scale=[1, float(ob['depth']), 1])
    else:
        try:
            data = open(path, 'rb').read()
            rich = None
            if ob.get('keep_colors', True):
                try: rich = meshio.load_rich(data, path, os.path.join(os.path.dirname(path), '_textures'))
                except meshio.MeshError: raise
                except Exception: rich = None          # couleurs illisibles : on garde la forme en couleur unie
            if rich is not None:
                _object_part.cut = len(rich['F']) > target
                rich = meshio.simplify_rich(rich, target)   # objet trop détaillé : allégé automatiquement
                V, F = rich['V'], rich['F']
                has = rich['VC'] is not None or any(m.get('image') is not None or m.get('color') is not None for m in rich['MATS'])
                if has and len(F) <= 20000:
                    try:
                        atlas, CUV = _atlas(rich, F, tuple(int(x) for x in _hex(ob.get('color', '#e8b83c'))))
                        V, F, NN = shapes.smooth_split(V, F)
                    except Exception:
                        atlas = CUV = NN = None
            else:
                V, F = meshio.load_mesh(data, path)
                _object_part.cut = len(F) > target
                V, F = meshio.simplify(V, F, target)[:2]
        except meshio.MeshError as e:
            raise ForgeError(str(e))
    if len(F) > 20000:
        raise ForgeError("L'objet importé est trop détaillé (%d triangles, maximum 20 000). Simplifie-le, par exemple avec « Décimer » dans Blender." % len(F))
    V = V - (V.min(0) + V.max(0)) / 2
    if ob.get('yup', True) and not ob.get('shape'):      # Y-haut (Blender export) -> Z-haut (GTA)
        V = V[:, [0, 2, 1]] * [1, -1, 1]
        if NN is not None: NN = NN[:, [0, 2, 1]] * [1, -1, 1]
    size = float(ob.get('size', 3.0)) / 100; ext = (V.max(0) - V.min(0)).max() or 1
    V = V * (size / ext)
    sc = np.array([float(x) for x in (ob.get('scale') or [1, 1, 1])], float); sc = np.where(np.abs(sc) < 0.02, 0.02, sc)
    if (sc != 1).any():
        V = V * sc
        if NN is not None: NN = NN / sc; NN /= np.linalg.norm(NN, axis=1, keepdims=True) + 1e-12
    rx, ry, rz = [math.radians(float(a)) for a in ob.get('rot', [0, 0, 0])]
    Rm = T._rot('z', rz) @ T._rot('y', ry) @ T._rot('x', rx); V = V @ Rm.T
    if NN is not None: NN = NN @ Rm.T
    if anchor is not None: base = np.array(anchor, float) - [0, 0, V[:, 2].max() - 0.0004]
    elif _vertical(P):   # chargeur : collé sur le flanc, au milieu
        base = np.array([(P[:, 0].min() + P[:, 0].max()) / 2, P[:, 1].min() - V[:, 1].max() - 0.0008, (P[:, 2].min() + P[:, 2].max()) / 2])
    else:
        A, _ = _attach_point(P, {'pos': 0.6}); base = np.array([A[0], 0.0, A[2] - (V[:, 2].max())])
    base = base + np.array([float(x) for x in ob.get('move', [0, 0, 0])])
    V = V + base
    I = F.reshape(-1).tolist(); N = NN if NN is not None else T._normals(list(V), I)
    UVv = None
    if CUV is not None:
        UVv = np.zeros((len(V), 2)); UVv[np.arange(len(V))] = CUV       # sommets séparés : un par coin, même ordre
    parts = []
    maxv = 6000; tris = F
    for s0 in range(0, len(tris), maxv // 3):
        ch = tris[s0:s0 + maxv // 3]; u, inv = np.unique(ch.reshape(-1), return_inverse=True)
        uvs = [tuple(x) for x in UVv[u]] if UVv is not None else [(0.5, 0.5)] * len(u)
        parts.append((list(V[u]), list(N[u]), uvs, [np.array([1., 0, 0])] * len(u), inv.tolist()))
    rgb = atlas if atlas is not None else tuple(int(x) for x in _hex(ob.get('color', '#d8d8e0')))
    return (rgb, parts, FINISH.get(ob.get('finish'), float(ob.get('refl', 0.6))), 'objet_%d' % k)

_ACC = ('_at_', '_mag', 'mag1', 'mag2', 'boxmag', '_clip', '_drum', '_ammo', '_supp', '_scope', '_flsh', '_comp', '_grip', '_rail', '_barrel', '_proj', '_shell')

def model_kind(name, bbox=None):
    n = name.lower()
    if any(k in n for k in ('mag', '_clip', '_drum', '_ammo')): return 'chargeur'
    if any(k in n for k in _ACC): return 'accessoire'
    if bbox:
        ex = [bbox[1][i] - bbox[0][i] for i in range(3)]
        if ex[2] > ex[0] * 1.3: return 'chargeur'      # plus haut que long : chargeur / pièce verticale
    return 'arme'

def pick_main(models):
    """L'arme principale : pas un _hi, pas un accessoire/chargeur, la plus longue (axe X)."""
    cand = [m for m in models if not m['name'].lower().endswith('_hi.ydr')] or models
    def score(m):
        b = m.get('bbox'); L = (b[1][0] - b[0][0]) if b else 0
        n = m['name'].lower()
        acc = any(k in n for k in _ACC) or any(k in n for k in ('mag', '_clip', '_drum', '_ammo'))
        return (not acc, model_kind(m['name'], b) == 'arme', L, sum(p.get('triangles', 0) for p in m.get('parts', [])))
    return max(cand, key=score)['name']

def _vertical(P):
    """Modèle plus haut que long (chargeur seul, pièce verticale)."""
    ex = P.max(0) - P.min(0); return ex[2] > ex[0] * 1.3

def _attach_point(P, o):
    if _vertical(P):     # chargeur : on accroche sous la semelle, au centre
        xc = (P[:, 0].min() + P[:, 0].max()) / 2
        return np.array([xc, 0.0, P[:, 2].min() + float(o.get('down', 0.0)) / 100]), P[:, 1].min()
    xmin, xmax = P[:, 0].min(), P[:, 0].max(); L = xmax - xmin
    x = xmin + L * float(o.get('pos', 0.62))
    sl = P[np.abs(P[:, 0] - x) < max(0.004, L * 0.02)]
    if not len(sl): sl = P
    zc = (P[:, 2].min() + P[:, 2].max()) / 2
    upper = sl[sl[:, 2] > zc - L * 0.15]
    z = (upper if len(upper) else sl)[:, 2].min() + float(o.get('down', 0.0)) / 100
    side = sl[np.abs(sl[:, 2] - z) < 0.02]
    side_y = (side if len(side) else sl)[:, 1].min()
    return np.array([x, 0.0, z]), side_y


# ------------------------------------------------------------------ .ytd (textures à part)
def ytd_names(by):
    v, sf, gf, S, G = ydr.load(by); r = ydr.R(S, G); td = 0x50000000
    return [_tex_name(r, r.u64(r.u64(td, 0x30), i * 8)) or '' for i in range(r.u16(td, 0x38))]

def ytd_apply(by, recolor=None, add=()):
    """recolor : {nom en minuscules: fonction(orig RGBA) -> RGBA} ; add : [(nom, couleur ou image)]."""
    ver, sf, gf, S, G = ydr.load(by); r = ydr.R(S, G); td = 0x50000000; done = []
    n0 = r.u16(td, 0x38); lst = r.u64(td, 0x30)
    for i in range(n0):
        t = r.u64(lst, i * 8); nm = (_tex_name(r, t) or '').lower()
        if recolor and nm in recolor:
            orig = _tex_get(r, t)
            if orig is None: continue
            _tex_put(r, t, recolor[nm](orig)); done.append(nm)
    if add:
        class Seg:
            def __init__(s, buf, base, pg): s.buf = buf; s.base = base; s.cur = len(buf); s.pend = len(buf) + pg; s.pg = pg; s.npages = 1
            def alloc(s, n, al=16):
                off = (s.cur + al - 1) // al * al
                if off + n > s.pend:
                    if n > s.pg: raise ForgeError('Texture trop grande (%d octets).' % n)
                    off = s.pend; s.pend += s.pg; s.npages += 1
                s.cur = off + n
                if len(s.buf) < s.pend: s.buf.extend(bytes(s.pend - len(s.buf)))
                return s.base + off
            def put(s, data, al=16): p = s.alloc(len(data), al); o = p - s.base; s.buf[o:o + len(data)] = data; return p
        def w(p, o, fmt, *v): b, a = r.seg(p); struct.pack_into('<' + fmt, b, a + o, *v)
        def rd(p, o, n): b, a = r.seg(p); return bytes(b[a + o:a + o + n])
        lv_all = []
        for nm, rgb in add:
            lv = []
            if isinstance(rgb, np.ndarray):
                im_ = Image.fromarray(np.clip(rgb, 0, 255).astype(np.uint8)[..., :3], 'RGB').convert('RGBA'); s_ = im_.width; tw = s_
                while s_ >= 1: lv.append(np.asarray(im_.resize((s_, s_), Image.LANCZOS))[..., [2, 1, 0, 3]].tobytes()); s_ //= 2
            else:
                s_ = 8; tw = 8
                while s_ >= 1: lv.append(bytes([int(rgb[2]), int(rgb[1]), int(rgb[0]), 255]) * (s_ * s_)); s_ //= 2
            capg = ((0x200 << (gf & 0xF)) << 8) - 4096
            while len(lv) > 1 and len(b''.join(lv)) > capg: lv = lv[1:]; tw //= 2
            lv_all.append((nm, lv, tw))
        sh_s = sf & 0xF; m_s = 0
        while ((0x200 << sh_s) << m_s) < 0x4000 and m_s < 4: m_s += 1
        sh_g = gf & 0xF; need = max(len(b''.join(lv)) for _, lv, _ in lv_all) + 4096; m_g = 0
        while ((0x200 << sh_g) << m_g) < need and m_g < 8: m_g += 1
        sys_pages = _prep_seg(S, sf, m_s, sh_s); gfx_pages = _prep_seg(G, gf, m_g, sh_g)
        SYS = Seg(S, 0x50000000, (0x200 << sh_s) << m_s); GFX = Seg(G, 0x60000000, (0x200 << sh_g) << m_g)
        tpl = rd(r.u64(lst, 0), 0, 0x90); newp = []
        for nm, lv, tw in lv_all:
            dp = GFX.put(b''.join(lv), 4096); np_ = SYS.put(nm.encode() + b'\0')
            t = bytearray(tpl); struct.pack_into('<Q', t, 0x28, np_); struct.pack_into('<HHHH', t, 0x50, tw, tw, 1, tw * 4); struct.pack_into('<I', t, 0x58, 21)
            t[0x5D] = len(lv); struct.pack_into('<Q', t, 0x70, dp); newp.append((joaat(nm.lower()), SYS.put(bytes(t))))
        hp = r.u64(td, 0x20)
        items = sorted([(r.u32(hp, i * 4), r.u64(lst, i * 8)) for i in range(n0)] + newp)
        n = len(items); w(td, 0x20, 'Q', SYS.put(b''.join(struct.pack('<I', h) for h, _ in items))); w(td, 0x28, 'HH', n, n)
        w(td, 0x30, 'Q', SYS.put(b''.join(struct.pack('<Q', p) for _, p in items))); w(td, 0x38, 'HH', n, n)
        pm = r.u64(td, 0x08)
        if pm:
            bound = len(sys_pages) + len(gfx_pages) + SYS.npages + GFX.npages + 2
            pi = bytearray(rd(pm, 0, 0x10)) + bytes(8 * bound); pip = SYS.put(bytes(pi)); w(td, 0x08, 'Q', pip)
        sf = _flags_of(sf, sys_pages + [m_s] * SYS.npages, sh_s); gf = _flags_of(gf, gfx_pages + [m_g] * GFX.npages, sh_g)
        if pm: w(r.u64(td, 0x08), 8, 'BB', len(_pages_of(sf)), len(_pages_of(gf)))
        S.extend(bytes(ydr.size_from_flags(sf) - len(S))); G.extend(bytes(ydr.size_from_flags(gf) - len(G)))
    comp = zlib.compressobj(9, zlib.DEFLATED, -15); body = comp.compress(bytes(S) + bytes(G)) + comp.flush()
    return b'RSC7' + struct.pack('<III', ver, sf, gf) + body, done


# ------------------------------------------------------------------ traitement d'un modèle

def _decal_layer(path, w, h):
    """Calque RGBA d'une image posée, à la taille de la texture (lissé en alpha prémultiplié si la taille change)."""
    im = Image.open(path).convert('RGBA')
    if im.size == (w, h):
        return np.asarray(im).astype(float)
    a = np.asarray(im).astype(float); pm = a.copy(); pm[..., :3] *= a[..., 3:4] / 255.0
    ch = [np.asarray(Image.fromarray(pm[..., i].astype(np.float32), 'F').resize((w, h), Image.BILINEAR)) for i in range(4)]
    out = np.stack(ch, -1); al = np.clip(out[..., 3:4], 0, 255)
    out[..., :3] = np.where(al > 0.5, out[..., :3] * 255.0 / np.maximum(al, 1e-3), 0); out[..., 3:4] = al
    return np.clip(out, 0, 255)


def _blend_decal(base3, L, mode='normal', relief=0.0, shade=None):
    """Pose le calque L sur base3 avec le mode de fusion choisi ; « relief » garde les ombres et rayures de la texture."""
    a = L[..., 3:4] / 255.0; T = L[..., :3]
    relief = float(relief or 0)
    if relief > 0 and shade is not None:
        sel = shade > 0.02; m = max(float(shade[sel].mean()) if sel.any() else 0.5, 0.05)
        k = np.clip((shade + 0.03) / (m + 0.03), 0.15, 1.8)
        T = np.minimum(255.0, T * ((1 - relief) + relief * k)[..., None])
    B = base3
    if mode == 'mul': R = B * T / 255.0
    elif mode == 'ovl': R = np.where(B < 128, 2 * B * T / 255.0, 255 - 2 * (255 - B) * (255 - T) / 255.0)
    elif mode == 'scr': R = 255 - (255 - B) * (255 - T) / 255.0
    elif mode == 'add': R = np.minimum(255.0, B + T)
    elif mode == 'eng': R = np.clip(B + (T - 128.0) * 1.3, 0, 255)
    else: R = T
    return B * (1 - a) + R * a

def process(ydr_bytes, opts, fonts_dir, image_path=None, with_additions=True, objects=None, masks=None, ytd=None):
    ver, sf, gf, S, G = ydr.load(ydr_bytes); r = ydr.R(S, G)
    report = []
    shs = _shaders(r)
    # 1) skin
    skin = opts.get('skin') or {}
    mo, gs = _geoms(r)
    work = {}; retex = []; ytd_recolor = {}; ytd_add = [] if ytd is not None else None
    def tex_of(si):
        if si >= len(shs): return None
        p = shs[si]['params'].get(H_DIFF)
        if not p or p[0] != 0 or not p[1] or p[1] >> 28 != 5: return None
        return p[1]
    if skin.get('theme', 'aucun') != 'aucun':
        if skin['theme'] == 'image' and not image_path: raise ForgeError("Choisis une image pour le skin.")
        for sh in shs:
            p = sh['params'].get(H_DIFF)
            if not p or p[0] != 0 or not p[1] or p[1] in work or p[1] >> 28 != 5: continue
            orig = _tex_get(r, p[1])
            if orig is None and ytd is not None and (_tex_name(r, p[1]) or '').lower() in ytd:
                # texture rangée dans le .ytd de la replace : on la recolore là-bas
                th = dict(skin)
                def fn(o_, th=th):
                    h2, w2 = o_.shape[:2]; d_ = float(th.get('detail', 0.6))
                    c_ = theme_map2(th['theme'], th.get('theme2'), th.get('mix'), w2, h2, th.get('c1', '#ff2030'), th.get('c2', '#2040ff'), th.get('c3', '#20c060'), image_path, float(th.get('scale', 1.0)))
                    out_ = o_.astype(float); out_[..., :3] = c_ * ((1 - d_) + d_ * _shade(o_))[..., None]; return out_
                ytd_recolor[(_tex_name(r, p[1]) or '').lower()] = fn; work[p[1]] = None
                report.append('texture %s : recolorée dans le .ytd' % _tex_name(r, p[1])); continue
            if orig is None and _has_data(r, p[1]):
                report.append('texture %s : non modifiable' % _tex_name(r, p[1])); work[p[1]] = None; continue
            if orig is None and ytd is not None:
                report.append('texture %s : texture du jeu, non modifiable' % _tex_name(r, p[1])); work[p[1]] = None; continue
            if orig is None:
                report.append('texture %s : texture du jeu, non modifiable' % _tex_name(r, p[1])); work[p[1]] = None; continue
            if orig is None:
                # (désactivé : créer une texture dans un modèle qui n'en a pas fait planter FiveM)
                n_ = 512 if skin['theme'] in ('image', 'camo', 'woodland', 'multicam', 'urbain', 'hiver', 'desert', 'carbone', 'or', 'chrome', 'rgb', 'holo', 'nacre', 'givre', 'brosse', 'velours', 'ecailles', 'marbreor', 'prisme', 'lave', 'circuit', 'damier', 'fissure', 'damas', 'cameleon', 'petrole', 'toxique', 'plasma', 'thermique') else 128
                col = theme_map2(skin['theme'], skin.get('theme2'), skin.get('mix'), n_, n_, skin.get('c1', '#ff2030'), skin.get('c2', '#2040ff'), skin.get('c3', '#20c060'), image_path, float(skin.get('scale', 1.0)))
                retex.append(([sl for sh2 in shs for sl in _param_slots(r, sh2['ptr'], p[1])], np.clip(col, 0, 255)))
                work[p[1]] = None; report.append('texture %s : remplacée' % _tex_name(r, p[1])); continue
            h_, w_ = orig.shape[:2]; detail = float(skin.get('detail', 0.6))
            col = theme_map2(skin['theme'], skin.get('theme2'), skin.get('mix'), w_, h_, skin.get('c1', '#ff2030'), skin.get('c2', '#2040ff'), skin.get('c3', '#20c060'), image_path, float(skin.get('scale', 1.0)))
            out = orig.astype(float); out[..., :3] = col * ((1 - detail) + detail * _shade(orig))[..., None]
            work[p[1]] = [orig, out]
    layers = opts.get('layers', True)
    def tex_by_name(name):
        seen = []
        for sh in shs:
            for h_, (t_, p_) in sh['params'].items():
                if t_ == 0 and p_ and p_ >> 28 == 5 and p_ not in seen and _tex_name(r, p_) == name: seen.append(p_)
        return seen
    shade_src = {}
    def get_work(tp):
        if tp not in work:
            orig = _tex_get(r, tp)
            if orig is None: return None
            work[tp] = [orig, orig.astype(float)]
        if work[tp] is None: return None   # texture rangée dans le .ytd : gérée par le chemin ytd, pas ici
        if tp not in shade_src: shade_src[tp] = work[tp][1][..., :3].mean(2) / 255
        return work[tp]
    for pa in (opts.get('paint') or []) if layers else []:
        mpath = (masks or {}).get(pa.get('mask'))
        if not mpath: continue
        for tp in tex_by_name(pa.get('tex')):
            wk = get_work(tp)
            if wk is None: continue
            orig, out = wk; h_, w_ = orig.shape[:2]
            m = np.asarray(Image.open(mpath).convert('L').resize((w_, h_), Image.NEAREST)) > 127
            detail = float(pa.get('detail', 0.6)); col = _hex(pa.get('color', '#ff0000'))
            Lm = shade_src[tp][m]
            if not Lm.size: continue
            k = np.clip((Lm + 0.03) / (np.median(np.round(Lm * 255) / 255) + 0.03), 0.15, 1.8)
            if pa.get('glow'):
                g = 1.16 * (0.88 + 0.2 * np.clip(k, 0.6, 1.1))
                out[m, :3] = np.clip(col * g[:, None], 0, 255)
            else:
                out[m, :3] = col * ((1 - detail) + detail * k)[:, None]
    for de in (opts.get('decals') or []) if layers else []:
        lpath = (masks or {}).get(de.get('layer'))
        if not lpath: continue
        for tp in tex_by_name(de.get('tex')):
            wk = get_work(tp)
            if wk is None: continue
            orig, out = wk; h_, w_ = orig.shape[:2]
            L = _decal_layer(lpath, w_, h_)
            out[..., :3] = _blend_decal(out[..., :3], L, de.get('mode', 'normal'), de.get('relief', 0), shade_src.get(tp))
    # couleurs / images posées sur une texture rangée dans le .ytd
    if ytd is not None and layers:
        def paint_fn(pa, prev):
            def f(o_):
                o_ = prev(o_) if prev else o_.astype(float)
                mpath = (masks or {}).get(pa.get('mask')); h2, w2 = o_.shape[:2]
                m = np.asarray(Image.open(mpath).convert('L').resize((w2, h2), Image.NEAREST)) > 127
                L = o_[..., :3].mean(2) / 255; Lm = L[m]
                if Lm.size:
                    k = np.clip((Lm + 0.03) / (np.median(np.round(Lm * 255) / 255) + 0.03), 0.15, 1.8); d_ = float(pa.get('detail', 0.6))
                    col_ = _hex(pa.get('color', '#ff0000'))
                    if pa.get('glow'):
                        o_[m, :3] = np.clip(col_ * (1.16 * (0.88 + 0.2 * np.clip(k, 0.6, 1.1)))[:, None], 0, 255)
                    else:
                        o_[m, :3] = col_ * ((1 - d_) + d_ * k)[:, None]
                return o_
            return f
        def decal_fn(de, prev):
            def f(o_):
                shade = o_[..., :3].astype(float).mean(2) / 255
                o_ = prev(o_) if prev else o_.astype(float); h2, w2 = o_.shape[:2]
                L = _decal_layer((masks or {}).get(de.get('layer')), w2, h2)
                o_[..., :3] = _blend_decal(o_[..., :3], L, de.get('mode', 'normal'), de.get('relief', 0), shade); return o_
            return f
        mine = {}
        for sh in shs:
            for t_, p_ in sh['params'].values():
                if t_ == 0 and p_ and p_ >> 28 == 5 and not _has_data(r, p_): mine[(_tex_name(r, p_) or '').lower()] = 1
        for pa in opts.get('paint') or []:
            nm = (pa.get('tex') or '').lower()
            if nm in mine and nm in ytd and (masks or {}).get(pa.get('mask')): ytd_recolor[nm] = paint_fn(pa, ytd_recolor.get(nm))
        for de in opts.get('decals') or []:
            nm = (de.get('tex') or '').lower()
            if nm in mine and nm in ytd and (masks or {}).get(de.get('layer')): ytd_recolor[nm] = decal_fn(de, ytd_recolor.get(nm))
    # 1b) arme vieillie : usure globale par-dessus skin + couleurs + stickers
    aging = opts.get('aging') or {}
    _age_amt = float(aging.get('amt', 0) or 0) / 100.0
    if _age_amt > 0 and layers:
        _age_seed = int(aging.get('seed', 1) or 1)
        # textures directes : s'assurer qu'elles sont chargées, puis vieillir
        for sh in shs:
            p = sh['params'].get(H_DIFF)
            if p and p[0] == 0 and p[1] and p[1] >> 28 == 5: get_work(p[1])
        for tp, wk in work.items():
            if wk is None: continue
            _age_tex(wk[1], _age_amt, _age_seed)
        # textures rangées dans le .ytd de la replace
        if ytd is not None:
            def _age_fn(prev):
                def f(o_):
                    o_ = prev(o_) if prev else o_.astype(float)
                    _age_tex(o_, _age_amt, _age_seed); return o_
                return f
            _aged_nm = set()
            for sh in shs:
                for t_, p_ in sh['params'].values():
                    if t_ == 0 and p_ and p_ >> 28 == 5 and not _has_data(r, p_):
                        nm = (_tex_name(r, p_) or '').lower()
                        if nm in ytd and nm not in _aged_nm: _aged_nm.add(nm); ytd_recolor[nm] = _age_fn(ytd_recolor.get(nm))
    for tp, wk in work.items():
        if wk is None: continue
        orig, out = wk; _tex_put(r, tp, out); report.append('texture %s : ok' % _tex_name(r, tp))
    # 2) matière
    mat = dict(opts.get('material') or {})
    if mat.get('refl') is not None:
        # la brillance passe aussi par le reflet spéculaire : beaucoup de pièces (silencieux, chargeurs,
        # accessoires…) n'ont pas « reflectivePower », seulement ces deux réglages
        g = min(1.0, max(0.0, float(mat['refl']) / 1.8))
        mat['speci'] = 0.15 + g * 2.35; mat['specf'] = 8.0 + g * 600.0
    for sh in shs:
        for h, key in ((H_REFL, 'refl'), (H_BUMPI, 'bump'), (H_SPECI, 'speci'), (H_SPECF, 'specf')):
            if key in mat and mat[key] is not None and h in sh['params']:
                t, p = sh['params'][h]
                if t > 0 and p: b, a = r.seg(p); struct.pack_into('<f', b, a, float(mat[key]))
    # 2b) finition par pièce : brillance/reflets propres à chaque pièce (shader de sa géométrie)
    pfin = opts.get('part_finish') or {}
    for gi, fin in pfin.items():
        try: gi = int(gi)
        except Exception: continue
        if gi < 0 or gi >= len(gs) or not isinstance(fin, dict) or fin.get('refl') is None: continue
        si = gs[gi].get('shader')
        if si is None or si >= len(shs): continue
        sh = shs[si]
        tx = fin.get('tex')
        if tx:  # garde de sécurité : la texture du shader doit correspondre (modèles hi/lo)
            pd = sh['params'].get(H_DIFF); nm = (_tex_name(r, pd[1]) if pd and pd[1] else '') or ''
            if nm.lower() != str(tx).lower(): continue
        refl = float(fin['refl']); g = min(1.0, max(0.0, refl / 1.8))
        for h, val in ((H_REFL, refl), (H_SPECI, 0.15 + g * 2.35), (H_SPECF, 8.0 + g * 600.0)):
            if h in sh['params']:
                t, p = sh['params'][h]
                if t > 0 and p: b, a = r.seg(p); struct.pack_into('<f', b, a, float(val))
    # 3) pièces masquées + ajouts
    drop = tuple(int(i) for i in opts.get('hide', []))
    P = np.concatenate([g['P'] for i, g in enumerate(gs) if len(g['P']) and i not in drop] or [np.zeros((1, 3))])
    text = None; extras = []; chain_end = None
    if with_additions:
        to = opts.get('text') or {}
        if to.get('enabled') and (to.get('text') or '').strip():
            text = _text_geom(to, os.path.join(fonts_dir, to.get('font', 'Poppins-BoldItalic.ttf')), P)
        if text: _rotate_text(text, to.get('rot')); _move_text(text, to.get('move'))
        po = opts.get('pendant') or {}
        if po.get('kind', 'aucun') != 'aucun':
            A, side_y = _attach_point(P, po)
            ex = pendant_parts(po['kind'], A, side_y, po, os.path.join(fonts_dir, po.get('font', 'InterDisplay-BlackItalic.otf')))
            mv = po.get('move')
            fr = FINISH.get(po.get('finish'))
            extras += [(c, _move_parts(_rotate_parts(pp, po.get('rot'), A), mv), rf if fr is None else fr, 'pendant') for c, pp, rf in ex]
            if po['kind'] in ('chaine', 'chaine_fine', 'cordon'):
                allv = np.array([v for e in extras if e[3] == 'pendant' for p_ in e[1] for v in p_[0]])
                A2 = np.array(A, float) + (np.array([float(x) for x in mv]) if mv else 0)
                chain_end = allv[np.argmax(np.linalg.norm(allv - A2, axis=1))]
    obl = []
    if with_additions:
        for k, ob in enumerate(opts.get('objects') or []):
            path = (objects or {}).get(ob.get('id'))
            if not path and not ob.get('shape'): continue
            obl.append((k, ob, path))
    info = {'keep': [i for i in range(len(gs)) if i not in drop], 'elements': {}}
    if drop or text or extras or retex or obl:
        # Objets importés trop lourds pour la place dispo : on les allège un peu plus à chaque essai.
        S0, G0, ya0 = bytes(S), bytes(G), list(ytd_add or [])
        for target in (18000, 10000, 6000, 3500, 2000, 1200):
            ex = list(extras)
            heavy = False
            for k, ob, path in obl:
                part = _object_part(path, ob, P, k, chain_end if ob.get('hang', True) else None, target)
                heavy = heavy or getattr(_object_part, 'cut', False)
                ex.append(part)
            S[:] = S0; G[:] = G0
            if ytd_add is not None: ytd_add[:] = ya0
            try:
                sf2, gf2, els = _add3d(S, G, r, sf, gf, text, ex, drop, retex, ytd_add, ytd or ())
            except ForgeError as e:
                if heavy and 'Trop d' in str(e) and target > 1200: continue
                raise
            sf, gf, info['elements'] = sf2, gf2, els
            if heavy: report.append("Objet importé très détaillé : allégé automatiquement (%d triangles max)." % target)
            break
    info['ytd'] = {'recolor': ytd_recolor, 'add': ytd_add or []}
    comp = zlib.compressobj(9, zlib.DEFLATED, -15); body = comp.compress(bytes(S) + bytes(G)) + comp.flush()
    return b'RSC7' + struct.pack('<III', ver, sf, gf) + body, report, info


def build(data, name, opts, fonts_dir, image_path=None, objects=None, masks=None):
    """Construit la replace complète. opts['target'] = nom du modèle principal."""
    root, ds = open_file(data, name)
    target = (opts.get('target') or '').lower()
    base = target.replace('_hi.ydr', '.ydr')
    repl = {}; reports = []
    # .ytd présents à côté des modèles
    ytds = {}
    if root is not None:
        def walk(node, path=()):
            for e in node.entries:
                if e[1] == 'RES' and e[2].lower().endswith('.ytd'): ytds[(path, e[2].lower())] = (path, e[0], node.data[e[3]:e[3] + e[4]])
            for i_, ch in node.children.items(): walk(ch, path + (i_,))
        walk(root)
    ytd_names_cache = {k: [n_.lower() for n_ in ytd_names(v[2])] for k, v in ytds.items()}
    def ytd_for(path, nm):
        n_ = nm.lower()[:-4]; cands = [n_, re.sub(r'_mag\d*$', '', n_), re.sub(r'_mag\d*$', '', n_.replace('_hi', '')) + ('_hi' if n_.endswith('_hi') else '')]
        for c in cands:
            if (path, c + '.ytd') in ytds: return (path, c + '.ytd')
        return None
    ytd_ops = {}
    for path, idx, nm, by in ds:
        n = nm.lower(); main = (n == target or n.replace('_hi.ydr', '.ydr') == base) if target else True
        o = dict(opts)
        if not main:
            o = {'skin': opts.get('skin') if opts.get('skin_all', True) else None, 'material': opts.get('material'),
                 'paint': opts.get('paint'), 'decals': opts.get('decals'), 'layers': opts.get('layers', True),
                 'aging': opts.get('aging')}
        yk = ytd_for(path, nm)
        all_names = sorted({n_ for v in ytd_names_cache.values() for n_ in v}) if ytds else None
        new, rep, info = process(by, o, fonts_dir, image_path, with_additions=main, objects=objects, masks=masks,
                                 ytd=(all_names if ytds else None))
        repl[(path, idx)] = new; reports.append((nm, rep))
        yi = info.get('ytd') or {}
        for k_ in ytds:            # recolorations : sur tous les .ytd qui ont la texture
            ytd_ops.setdefault(k_, {'recolor': {}, 'add': []})['recolor'].update(yi.get('recolor') or {})
        if yk and yi.get('add'): ytd_ops.setdefault(yk, {'recolor': {}, 'add': []})['add'] += yi['add']
        if n == target: infos = info
    for k_, op in ytd_ops.items():
        if not op['recolor'] and not op['add']: continue
        pth, i_, yb = ytds[k_]
        newy, done = ytd_apply(yb, op['recolor'], op['add']); repl[(pth, i_)] = newy
        reports.append((k_[1], ['%d texture(s) recolorée(s), %d ajoutée(s)' % (len(done), len(op['add']))]))
    infos = dict(locals().get('infos', {})); infos.pop('ytd', None)      # (images et fonctions : pas pour l'interface)
    if root is None:
        return list(repl.values())[0], reports, infos
    return root.rebuild(repl), reports, infos
