"""Ajoute un texte 3D extrudé (avec trous) sur un YDR GTA V v165, avec un socle."""
import sys,struct,zlib,math
import numpy as np
from PIL import Image
from fontTools.ttLib import TTFont
from fontTools.pens.basePen import BasePen

# --- extraction des contours de glyphes avec fonttools (remplace matplotlib, bien plus léger) ---
class _PolyPen(BasePen):
    def __init__(self, gs, steps=10):
        super().__init__(gs); self.polys=[]; self.cur=[]; self.steps=steps
    def _moveTo(self, pt): self.cur=[pt]
    def _lineTo(self, pt): self.cur.append(pt)
    def _curveToOne(self, p1, p2, p3):
        p0=self.cur[-1]; s=self.steps
        for i in range(1, s+1):
            t=i/s; mt=1-t
            self.cur.append((mt**3*p0[0]+3*mt*mt*t*p1[0]+3*mt*t*t*p2[0]+t**3*p3[0],
                             mt**3*p0[1]+3*mt*mt*t*p1[1]+3*mt*t*t*p2[1]+t**3*p3[1]))
    def _qCurveToOne(self, p1, p2):
        p0=self.cur[-1]; s=self.steps
        for i in range(1, s+1):
            t=i/s; mt=1-t
            self.cur.append((mt*mt*p0[0]+2*mt*t*p1[0]+t*t*p2[0], mt*mt*p0[1]+2*mt*t*p1[1]+t*t*p2[1]))
    def _closePath(self):
        if len(self.cur)>2: self.polys.append(self.cur)
        self.cur=[]
    def _endPath(self): self._closePath()

_FT_CACHE={}
def _font(font):
    if font not in _FT_CACHE: _FT_CACHE[font]=TTFont(font)
    return _FT_CACHE[font]

def font_has_letters(font):
    try:
        f=_font(font); cmap=f.getBestCmap()
        return any(ord(c) in cmap for c in 'AEIOUaeiou0123456789')
    except Exception: return False

def _text_polys(txt, font):
    f=_font(font); gs=f.getGlyphSet(); cmap=f.getBestCmap(); upm=f['head'].unitsPerEm; hmtx=f['hmtx']; sc=1.0/upm; x=0.0; out=[]
    for ch in txt:
        gn=cmap.get(ord(ch))
        if gn is None: x+=0.3; continue
        pen=_PolyPen(gs)
        try: gs[gn].draw(pen)
        except Exception: pass
        for poly in pen.polys: out.append(np.array([(px*sc+x, py*sc) for px, py in poly], float))
        try: x+=hmtx[gn][0]*sc
        except Exception: x+=0.6
    return out

def _point_in_poly(poly, pt):
    x, y=pt; n=len(poly); inside=False; j=n-1
    for i in range(n):
        xi, yi=poly[i]; xj, yj=poly[j]
        if ((yi>y)!=(yj>y)) and (x < (xj-xi)*(y-yi)/(yj-yi+1e-20)+xi): inside=not inside
        j=i
    return inside

def dp_simplify(p,eps):
    if eps<=0 or len(p)<8:return p
    q=np.vstack([p,p[:1]])
    def rec(a,b):
        if b<=a+1:return [a]
        A,B=q[a],q[b];d=B-A;L=np.hypot(*d)
        seg=q[a+1:b]
        dist=np.abs(d[0]*(seg[:,1]-A[1])-d[1]*(seg[:,0]-A[0]))/L if L>1e-12 else np.hypot(seg[:,0]-A[0],seg[:,1]-A[1])
        k=int(np.argmax(dist))
        if dist[k]>eps:return rec(a,a+1+k)+rec(a+1+k,b)
        return [a]
    idx=rec(0,len(q)-1)
    r=p[idx]
    return r if len(r)>=3 else p
def glyph_polys(txt,font='Poppins-BoldItalic.ttf',eps=0.0,min_area=0.0):
    polys=[]
    for p in _text_polys(txt,font):
        if len(p)>1 and np.allclose(p[0],p[-1]):p=p[:-1]
        # enlève points doublons consécutifs
        keep=[0]+[i for i in range(1,len(p)) if np.linalg.norm(p[i]-p[keep[-1] if False else i-1])>1e-6]
        p=dp_simplify(p[keep],eps)
        if abs(0.5*np.sum(p[:,0]*np.roll(p[:,1],-1)-np.roll(p[:,0],-1)*p[:,1]))<min_area:continue
        polys.append(p)
    area=lambda p:0.5*np.sum(p[:,0]*np.roll(p[:,1],-1)-np.roll(p[:,0],-1)*p[:,1])
    if not polys:return []
    ar=[area(p) for p in polys];osign=np.sign(ar[int(np.argmax(np.abs(ar)))])
    outers=[p if a_>0 else p[::-1] for p,a_ in zip(polys,ar) if np.sign(a_)==osign]
    holes=[p if a_<0 else p[::-1] for p,a_ in zip(polys,ar) if np.sign(a_)!=osign]
    groups=[(o,[]) for o in outers]
    for h in holes:
        cands=[i for i,(o,_) in enumerate(groups) if _point_in_poly(o,h[0])]
        if not cands:continue
        i=min(cands,key=lambda i:abs(area(groups[i][0])));groups[i][1].append(h)
    return groups
def seg_inter(a,b,c,d):
    def cr(o,u,v):return (u[0]-o[0])*(v[1]-o[1])-(u[1]-o[1])*(v[0]-o[0])
    d1=cr(c,d,a);d2=cr(c,d,b);d3=cr(a,b,c);d4=cr(a,b,d)
    return (d1*d2<0) and (d3*d4<0)
def bridge(o,holes):
    poly=[tuple(x) for x in o]
    for h in sorted(holes,key=lambda h:-h[:,0].max()):
        hi=int(np.argmax(h[:,0]));H=h[hi]
        edges=[(poly[i],poly[(i+1)%len(poly)]) for i in range(len(poly))]
        for hh in holes:edges+=[(tuple(hh[i]),tuple(hh[(i+1)%len(hh)])) for i in range(len(hh))]
        best=None;bd=1e9
        for k,O in enumerate(poly):
            dd=np.hypot(O[0]-H[0],O[1]-H[1])
            if dd>=bd:continue
            if any(seg_inter(H,O,a,b) for a,b in edges if not (np.allclose(a,O) or np.allclose(b,O) or np.allclose(a,H) or np.allclose(b,H))):continue
            best=k;bd=dd
        hr=[tuple(x) for x in np.roll(h,-hi,axis=0)]
        poly=poly[:best+1]+hr+[hr[0],poly[best]]+poly[best+1:]
    return np.array(poly)
def earclip(p):
    idx=list(range(len(p)));tris=[]
    def cr(o,u,v):return (u[0]-o[0])*(v[1]-o[1])-(u[1]-o[1])*(v[0]-o[0])
    guard=0
    while len(idx)>3 and guard<200000:
        guard+=1;found=False
        for k in range(len(idx)):
            i0,i1,i2=idx[k-1],idx[k],idx[(k+1)%len(idx)];a,b,c=p[i0],p[i1],p[i2]
            if cr(a,b,c)<=1e-12:continue
            ok=True
            for j in idx:
                if j in (i0,i1,i2):continue
                q=p[j]
                if np.allclose(q,a) or np.allclose(q,b) or np.allclose(q,c):continue
                if cr(a,b,q)>=0 and cr(b,c,q)>=0 and cr(c,a,q)>=0:ok=False;break
            if ok:tris.append((i0,i1,i2));idx.pop(k);found=True;break
        if not found:  # polygone dégénéré : on force
            tris.append((idx[-1],idx[0],idx[1]));idx.pop(0)
    if len(idx)==3:tris.append(tuple(idx))
    return tris

