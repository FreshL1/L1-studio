"""Formes arrondies (superellipsoïdes, tores) -> parties (V,N,U,T,I) en coordonnées modèle GTA (X avant, Z haut)."""
import math
import numpy as np
def _normals(V,I):
    V=np.array(V);I=np.array(I).reshape(-1,3);N=np.zeros_like(V)
    fn=np.cross(V[I[:,1]]-V[I[:,0]],V[I[:,2]]-V[I[:,0]])
    for k in range(3):np.add.at(N,I[:,k],fn)
    N/=np.linalg.norm(N,axis=1,keepdims=True)+1e-12
    return N
def _rot(ax,ang):
    c,s=math.cos(ang),math.sin(ang)
    if ax=='y':return np.array([[c,0,s],[0,1,0],[-s,0,c]])
    if ax=='z':return np.array([[c,-s,0],[s,c,0],[0,0,1]])
    return np.array([[1,0,0],[0,c,-s],[0,s,c]])
def superellipsoid(center,half,e1=0.35,e2=0.35,nu=28,nv=18,R=None):
    a,b,c=half;V=[];I=[]
    sp=lambda w,e:math.copysign(abs(w)**e,w)
    for i in range(nv+1):
        eta=-math.pi/2+math.pi*i/nv
        for j in range(nu+1):
            om=-math.pi+2*math.pi*j/nu
            x=a*sp(math.cos(eta),e1)*sp(math.cos(om),e2);y=b*sp(math.cos(eta),e1)*sp(math.sin(om),e2);z=c*sp(math.sin(eta),e1)
            V.append([x,y,z])
    for i in range(nv):
        for j in range(nu):
            p=i*(nu+1)+j;q=p+nu+1;I+=[p,p+1,q,p+1,q+1,q]
    V=np.array(V)
    if R is not None:V=V@R.T
    V+=np.array(center)
    N=_normals(V,I)
    UVs=[(j/nu,i/nv) for i in range(nv+1) for j in range(nu+1)]
    return (list(V),list(N),UVs,[np.array([1.,0,0])]*len(V),I)
def torus(center,R,r,axis='y',a0=0,a1=2*math.pi,nu=40,nv=12):
    V=[];I=[]
    for i in range(nu+1):
        u=a0+(a1-a0)*i/nu
        for j in range(nv+1):
            v=2*math.pi*j/nv;x=(R+r*math.cos(v))*math.cos(u);z=(R+r*math.cos(v))*math.sin(u);y=r*math.sin(v)
            V.append([x,y,z])
    for i in range(nu):
        for j in range(nv):
            p=i*(nv+1)+j;q=p+nv+1;I+=[p,q,p+1,q,q+1,p+1]
    V=np.array(V)
    if axis=='x':V=V@_rot('z',math.pi/2).T
    V+=np.array(center)
    N=_normals(V,I)
    UVs=[(i/nu,j/nv) for i in range(nu+1) for j in range(nv+1)]
    return (list(V),list(N),UVs,[np.array([1.,0,0])]*len(V),I)
