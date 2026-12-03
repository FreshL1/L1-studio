"""Lecture d'objets 3D importés : OBJ, STL (binaire/texte), GLB."""
import struct, json
import numpy as np

class MeshError(Exception):
    pass

def load_mesh(data, name):
    n = name.lower()
    if n.endswith('.obj'): return _obj(data)
    if n.endswith('.stl'): return _stl(data)
    if n.endswith('.glb'): return _glb(data)
    raise MeshError("Format d'objet non géré. Utilise un fichier .obj, .stl ou .glb.")

def _obj(data):
    V = []; F = []
    for line in data.decode('utf-8', 'ignore').splitlines():
        p = line.split()
        if not p: continue
        if p[0] == 'v' and len(p) >= 4: V.append([float(p[1]), float(p[2]), float(p[3])])
        elif p[0] == 'f' and len(p) >= 4:
            idx = []
            for t in p[1:]:
                i = int(t.split('/')[0]); idx.append(i - 1 if i > 0 else len(V) + i)
            for k in range(1, len(idx) - 1): F.append([idx[0], idx[k], idx[k + 1]])
    if not V or not F: raise MeshError("Le fichier .obj ne contient pas de forme.")
    return np.array(V, float), np.array(F, int)

def _stl(data):
    if data[:5].lower() == b'solid' and b'facet' in data[:2000]:
        V = []
        for line in data.decode('utf-8', 'ignore').splitlines():
            p = line.split()
            if p and p[0] == 'vertex': V.append([float(x) for x in p[1:4]])
        V = np.array(V, float)
    else:
        n = struct.unpack_from('<I', data, 80)[0]
        arr = np.frombuffer(data, np.uint8, n * 50, 84).reshape(n, 50)
        V = arr[:, 12:48].copy().view(np.float32).reshape(-1, 3).astype(float)
    F = np.arange(len(V)).reshape(-1, 3)
    # soudure des sommets identiques
    key, inv = np.unique(np.round(V, 6), axis=0, return_inverse=True)
    return key, inv.reshape(-1)[F]

def _scene_roots(js):
    """Nœuds racines de la scène (sans compter deux fois les enfants)."""
    nodes = js.get('nodes', [])
    if js.get('scenes'):
        sc = js['scenes'][min(js.get('scene', 0), len(js['scenes']) - 1)]
        if sc.get('nodes'): return {'nodes': sc['nodes']}
    kids = {c for n in nodes for c in n.get('children', [])}
    return {'nodes': [i for i in range(len(nodes)) if i not in kids]}

def _glb(data):
    if data[:4] != b'glTF': raise MeshError("Fichier .glb invalide.")
    off = 12; js = None; binb = b''
    while off < len(data):
        ln, typ = struct.unpack_from('<II', data, off); chunk = data[off + 8:off + 8 + ln]
        if typ == 0x4E4F534A: js = json.loads(chunk)
        elif typ == 0x004E4942: binb = chunk
        off += 8 + ln
    CT = {5126: ('f4', 4), 5125: ('u4', 4), 5123: ('u2', 2), 5121: ('u1', 1), 5122: ('i2', 2), 5120: ('i1', 1)}
    NC = {'SCALAR': 1, 'VEC2': 2, 'VEC3': 3, 'VEC4': 4}
    def acc(i):
        a = js['accessors'][i]; bv = js['bufferViews'][a['bufferView']]
        dt, sz = CT[a['componentType']]; nc = NC[a['type']]
        start = bv.get('byteOffset', 0) + a.get('byteOffset', 0); stride = bv.get('byteStride', sz * nc) or sz * nc
        raw = np.frombuffer(binb, np.uint8, (a['count'] - 1) * stride + sz * nc, start)
        rows = np.lib.stride_tricks.as_strided(raw, (a['count'], sz * nc), (stride, 1)).copy()
        out = np.frombuffer(rows.tobytes(), dt).reshape(a['count'], nc).astype(float)
        if a.get('normalized'):
            out /= {5121: 255.0, 5123: 65535.0, 5120: 127.0, 5122: 32767.0}.get(a['componentType'], 1.0)
        return out
    def qmat(node):
        if 'matrix' in node: return np.array(node['matrix'], float).reshape(4, 4).T
        t = node.get('translation', [0, 0, 0]); s = node.get('scale', [1, 1, 1]); q = node.get('rotation', [0, 0, 0, 1])
        x, y, z, w = q
        R = np.array([[1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)], [2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)], [2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)]])
        M = np.eye(4); M[:3, :3] = R * np.array(s); M[:3, 3] = t; return M
    used = set(js.get('extensionsRequired', [])) | set(js.get('extensionsUsed', []))
    if 'KHR_draco_mesh_compression' in used or 'EXT_meshopt_compression' in used:
        raise MeshError("Ce .glb est compressé (Draco/Meshopt). Ouvre-le dans Blender puis réexporte-le en .glb SANS compression (décoche « Compression »).")
    for a in js.get('accessors', []):
        if 'bufferView' not in a and not a.get('sparse'): pass
    Vs = []; Fs = []; base = 0
    def walk(ni, M):
        nonlocal base
        node = js['nodes'][ni]; M = M @ qmat(node)
        if 'mesh' in node:
            for prim in js['meshes'][node['mesh']]['primitives']:
                if prim.get('mode', 4) != 4: continue
                P = acc(prim['attributes']['POSITION']).astype(float)
                P = (np.c_[P, np.ones(len(P))] @ M.T)[:, :3]
                I = acc(prim['indices']).reshape(-1).astype(int) if 'indices' in prim else np.arange(len(P))
                Vs.append(P); Fs.append(I.reshape(-1, 3) + base); base += len(P)
        for c in node.get('children', []): walk(c, M)
    scene = _scene_roots(js)
    for ni in scene['nodes']: walk(ni, np.eye(4))
    if not Vs: raise MeshError("Le fichier .glb ne contient pas de forme.")
    return np.concatenate(Vs), np.concatenate(Fs)


# ------------------------------------------------------------------ couleurs et textures du modèle
def load_rich(data, name, resdir=None):
    """Retourne dict V, F, UV (par sommet ou None), FM (matériau par face), MATS [{color, image}], VC (couleur par sommet ou None)."""
    n = name.lower()
    if n.endswith('.glb'): return _glb_rich(data)
    if n.endswith('.obj') and resdir:
        r = _obj_rich(data, resdir)
        if r is not None: return r
    V, F = load_mesh(data, name)
    out = {'V': V, 'F': F, 'UV': None, 'FM': np.zeros(len(F), int), 'MATS': [{'color': None, 'image': None}], 'VC': None}
    if n.endswith('.obj'): _obj_vcolors(data, out)
    return out

def _obj_vcolors(data, out):
    """Couleurs par sommet écrites dans les lignes « v x y z r g b » (export Blender/MeshLab)."""
    C = []
    for line in data.decode('utf-8', 'ignore').splitlines():
        p = line.split()
        if p and p[0] == 'v':
            C.append([float(x) for x in p[4:7]] if len(p) >= 7 else None)
    if C and all(c is not None for c in C):
        C = np.array(C, float)
        out['VC'] = C * (255 if C.max() <= 1.0 else 1)

def _lin2srgb(c):
    c = np.clip(np.asarray(c, float), 0, 1)
    return np.where(c <= 0.0031308, c * 12.92, 1.055 * c ** (1 / 2.4) - 0.055) * 255

def _glb_rich(data):
    from PIL import Image
    import io
    off = 12; js = None; binb = b''
    while off < len(data):
        ln, typ = struct.unpack_from('<II', data, off); chunk = data[off + 8:off + 8 + ln]
        if typ == 0x4E4F534A: js = json.loads(chunk)
        elif typ == 0x004E4942: binb = chunk
        off += 8 + ln
    V, F = _glb(data)   # mêmes positions et ordre que la lecture simple
    CT = {5126: ('f4', 4), 5125: ('u4', 4), 5123: ('u2', 2), 5121: ('u1', 1), 5122: ('i2', 2), 5120: ('i1', 1)}
    NC = {'SCALAR': 1, 'VEC2': 2, 'VEC3': 3, 'VEC4': 4}
    def acc(i):
        a = js['accessors'][i]; bv = js['bufferViews'][a['bufferView']]
        dt, sz = CT[a['componentType']]; nc = NC[a['type']]
        start = bv.get('byteOffset', 0) + a.get('byteOffset', 0); stride = bv.get('byteStride', sz * nc) or sz * nc
        raw = np.frombuffer(binb, np.uint8, (a['count'] - 1) * stride + sz * nc, start)
        rows = np.lib.stride_tricks.as_strided(raw, (a['count'], sz * nc), (stride, 1)).copy()
        out = np.frombuffer(rows.tobytes(), dt).reshape(a['count'], nc).astype(float)
        if a.get('normalized') or (a['componentType'] in (5121, 5123) and nc >= 2 and 'COLOR' in str(a.get('name', ''))):
            out /= 255.0 if a['componentType'] == 5121 else 65535.0
        return out
    imgs = {}
    def image(ti):
        if ti in imgs: return imgs[ti]
        im = None
        try:
            src = js['textures'][ti]['source']; bv = js['bufferViews'][js['images'][src]['bufferView']]
            raw = binb[bv.get('byteOffset', 0):bv.get('byteOffset', 0) + bv['byteLength']]
            im = Image.open(io.BytesIO(raw)).convert('RGB')
        except Exception: im = None
        imgs[ti] = im; return im
    MATS = []; matidx = {}
    def mat(mi):
        if mi in matidx: return matidx[mi]
        m = js.get('materials', [])[mi] if mi is not None and mi < len(js.get('materials', [])) else {}
        pbr = m.get('pbrMetallicRoughness', {}); fac = pbr.get('baseColorFactor', [1, 1, 1, 1])
        im = image(pbr['baseColorTexture']['index']) if 'baseColorTexture' in pbr else None
        col = tuple(_lin2srgb(fac[:3])) if 'baseColorFactor' in pbr else None
        MATS.append({'color': col, 'image': im, 'factor': fac[:3]}); matidx[mi] = len(MATS) - 1; return matidx[mi]
    UVs = []; VCs = []; FMs = []; has_uv = False; has_vc = False
    def walk(ni):
        nonlocal has_uv, has_vc
        node = js['nodes'][ni]
        if 'mesh' in node:
            for prim in js['meshes'][node['mesh']]['primitives']:
                if prim.get('mode', 4) != 4: continue
                at = prim['attributes']; nv = js['accessors'][at['POSITION']]['count']
                nf = (js['accessors'][prim['indices']]['count'] if 'indices' in prim else nv) // 3
                if 'TEXCOORD_0' in at: UVs.append(acc(at['TEXCOORD_0'])[:, :2]); has_uv = True
                else: UVs.append(np.full((nv, 2), 0.5))
                if 'COLOR_0' in at:
                    a = js['accessors'][at['COLOR_0']]; c = acc(at['COLOR_0'])[:, :3]
                    if a['componentType'] == 5121: c = c / 255.0
                    elif a['componentType'] == 5123: c = c / 65535.0
                    VCs.append(_lin2srgb(c)); has_vc = True
                else: VCs.append(None)
                FMs.append(np.full(nf, mat(prim.get('material')), int))
        for c in node.get('children', []): walk(c)
    scene = _scene_roots(js)
    for ni in scene['nodes']: walk(ni)
    UV = np.concatenate(UVs) if has_uv else None
    VC = None
    if has_vc:
        VC = np.concatenate([c if c is not None else np.full((len(u), 3), -1.0) for c, u in zip(VCs, UVs)])
    return {'V': V, 'F': F, 'UV': UV, 'FM': np.concatenate(FMs) if FMs else np.zeros(len(F), int), 'MATS': MATS or [{'color': None, 'image': None}], 'VC': VC}


def _find(resdir, fname):
    import os
    base = os.path.basename(fname.replace('\\', '/')).lower()
    try:
        for f in os.listdir(resdir):
            if f.lower() == base: return os.path.join(resdir, f)
    except OSError: pass
    return None

def _obj_rich(data, resdir):
    """OBJ + MTL (+ textures) : couleurs Kd et images map_Kd."""
    from PIL import Image
    txt = data.decode('utf-8', 'ignore').splitlines()
    mats = {}; libs = [l.split(None, 1)[1].strip() for l in txt if l.startswith('mtllib ') and len(l.split(None, 1)) > 1]
    for lib in libs:
        path = _find(resdir, lib)
        if not path: continue
        cur = None
        for l in open(path, encoding='utf-8', errors='ignore').read().splitlines():
            p = l.split()
            if not p: continue
            if p[0] == 'newmtl': cur = ' '.join(p[1:]); mats[cur] = {'color': None, 'image': None}
            elif cur and p[0] == 'Kd' and len(p) >= 4: mats[cur]['color'] = tuple(min(255, max(0, float(x) * 255)) for x in p[1:4])
            elif cur and p[0] == 'map_Kd':
                tp = _find(resdir, p[-1])
                if tp:
                    try: mats[cur]['image'] = Image.open(tp).convert('RGB')
                    except Exception: pass
    if not mats: return None
    V = []; VT = []; Vc = []; UVc = []; FM = []; names = list(mats); cur = -1
    for l in txt:
        p = l.split()
        if not p: continue
        if p[0] == 'v' and len(p) >= 4: V.append([float(p[1]), float(p[2]), float(p[3])])
        elif p[0] == 'vt' and len(p) >= 3: VT.append([float(p[1]), 1 - float(p[2])])
        elif p[0] == 'usemtl': nm = ' '.join(p[1:]); cur = names.index(nm) if nm in names else -1
        elif p[0] == 'f' and len(p) >= 4:
            cs = []
            for t in p[1:]:
                q = t.split('/'); vi = int(q[0]); vi = vi - 1 if vi > 0 else len(V) + vi
                ti = None
                if len(q) > 1 and q[1]: ti = int(q[1]); ti = ti - 1 if ti > 0 else len(VT) + ti
                cs.append((vi, ti))
            for k in range(1, len(cs) - 1):
                for vi, ti in (cs[0], cs[k], cs[k + 1]):
                    Vc.append(V[vi]); UVc.append(VT[ti] if ti is not None and ti < len(VT) else [0.5, 0.5])
                FM.append(cur if cur >= 0 else len(names))
    if not Vc: return None
    MATS = [mats[n_] for n_ in names] + [{'color': None, 'image': None}]
    return {'V': np.array(Vc, float), 'F': np.arange(len(Vc)).reshape(-1, 3), 'UV': np.array(UVc, float), 'FM': np.array(FM, int), 'MATS': MATS, 'VC': None}

def simplify(V, F, target=18000, FM=None, UV=None, VC=None):
    """Allège un objet trop détaillé (regroupement de sommets sur une grille).
    Garde les matériaux, les UV et les couleurs. Retourne V, F, FM, UV, VC."""
    V = np.asarray(V, float); F = np.asarray(F, int)
    if len(F) <= target: return V, F, FM, UV, VC
    nf = len(F)
    fm = np.zeros(nf, int) if FM is None else np.asarray(FM, int)
    lo = V.min(0); ext = float((V.max(0) - lo).max()) or 1.0
    corner = F.reshape(-1)                         # sommet de chaque coin
    cfm = np.repeat(fm, 3)

    def attempt(res, uvq):
        cell = np.floor((V[corner] - lo) / ext * res).astype(np.int64)
        cols = [cell[:, 0], cell[:, 1], cell[:, 2], cfm]
        if uvq:                                    # ne pas mélanger les coutures de texture
            uq = np.floor(np.asarray(UV)[corner] * uvq).astype(np.int64); cols += [uq[:, 0], uq[:, 1]]
        key = np.stack(cols, 1)
        _, inv = np.unique(key, axis=0, return_inverse=True)
        inv = inv.reshape(-1)
        NF = inv.reshape(-1, 3)
        ok = (NF[:, 0] != NF[:, 1]) & (NF[:, 1] != NF[:, 2]) & (NF[:, 0] != NF[:, 2])
        NF = NF[ok]; nfm = fm[ok]
        if len(NF):
            srt = np.sort(NF, 1); _, first = np.unique(srt, axis=0, return_index=True)
            first = np.sort(first); NF = NF[first]; nfm = nfm[first]
        return inv, NF, nfm

    best = None
    for uvq in ([8, 0] if UV is not None else [0]):
        lo_r, hi_r = 3, 1024
        while lo_r <= hi_r:                        # grille la plus fine qui passe sous la limite
            mid = (lo_r + hi_r) // 2
            r = attempt(mid, uvq)
            if len(r[1]) <= target: best = r; lo_r = mid + 1
            else: hi_r = mid - 1
        if best is not None: break
    if best is None: best = attempt(3, 0)
    inv, NF, nfm = best
    n = int(inv.max()) + 1 if len(inv) else 0
    cnt = np.bincount(inv, minlength=n).astype(float)[:, None]; cnt[cnt == 0] = 1
    def avg(A):
        A = np.asarray(A, float)[corner]
        return np.stack([np.bincount(inv, A[:, k], n) for k in range(A.shape[1])], 1) / cnt
    NV = avg(V)
    NUV = avg(UV) if UV is not None else None
    NVC = None
    if VC is not None:
        vc = np.asarray(VC, float)[corner]; good = (vc[:, 0] >= 0).astype(float)
        c2 = np.bincount(inv, good, n)[:, None]; s = np.stack([np.bincount(inv, vc[:, k] * good, n) for k in range(3)], 1)
        NVC = np.where(c2 > 0, s / np.maximum(c2, 1), -1.0)
    used = np.unique(NF); remap = -np.ones(n, int); remap[used] = np.arange(len(used))
    NF = remap[NF]; NV = NV[used]
    if NUV is not None: NUV = NUV[used]
    if NVC is not None: NVC = NVC[used]
    return NV, NF, (nfm if FM is not None else None), NUV, NVC

def simplify_rich(r, target=18000):
    if len(r['F']) <= target: return r
    V, F, FM, UV, VC = simplify(r['V'], r['F'], target, r['FM'], r['UV'], r['VC'])
    return dict(r, V=V, F=F, FM=FM, UV=UV, VC=VC)
