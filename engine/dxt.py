import numpy as np
def _blocks(img):
    h,w,_=img.shape
    return img.reshape(h//4,4,w//4,4,-1).transpose(0,2,1,3,4).reshape(-1,16,img.shape[2]).astype(np.float32)
def _to565(c):
    c=np.clip(np.rint(c),0,255).astype(np.int32)
    return ((c[:,0]*31+127)//255<<11)|((c[:,1]*63+127)//255<<5)|((c[:,2]*31+127)//255)
def _from565(v):
    return np.stack([((v>>11)&31)*255/31,((v>>5)&63)*255/63,(v&31)*255/31],1)
def color_blocks(rgb):
    B=rgb  # (n,16,3)
    mean=B.mean(1,keepdims=True);X=B-mean
    cov=np.einsum('nki,nkj->nij',X,X)
    # axe principal par itération de puissance
    v=np.ones((len(B),3),np.float32)
    for _ in range(8):
        v=np.einsum('nij,nj->ni',cov,v);v/=np.linalg.norm(v,axis=1,keepdims=True)+1e-9
    t=np.einsum('nki,ni->nk',X,v)
    lo=mean[:,0]+v*t.min(1,keepdims=True);hi=mean[:,0]+v*t.max(1,keepdims=True)
    c0=_to565(hi);c1=_to565(lo)
    sw=c0<c1;c0,c1=np.where(sw,c1,c0),np.where(sw,c0,c1)
    p0=_from565(c0);p1=_from565(c1)
    pal=np.stack([p0,p1,(2*p0+p1)/3,(p0+2*p1)/3],1)  # (n,4,3)
    d=((B[:,:,None,:]-pal[:,None,:,:])**2).sum(-1);idx=d.argmin(-1)
    eq=c0==c1;idx[eq]=0
    bits=np.zeros(len(B),np.uint64)
    for k in range(16):bits|=idx[:,k].astype(np.uint64)<<np.uint64(2*k)
    out=np.zeros((len(B),8),np.uint8)
    out[:,0]=c0&255;out[:,1]=c0>>8;out[:,2]=c1&255;out[:,3]=c1>>8
    for k in range(4):out[:,4+k]=(bits>>np.uint64(8*k))&np.uint64(255)
    return out
def alpha_blocks(a):
    n=len(a);out=np.zeros((n,8),np.uint8)
    a0=a.max(1);a1=a.min(1)
    out[:,0]=a0;out[:,1]=a1
    pal=np.stack([a0,a1]+[((7-i)*a0+i*a1)/7 for i in range(1,7)],1)
    idx=np.abs(a[:,:,None]-pal[:,None,:]).argmin(-1);idx[a0==a1]=0
    bits=np.zeros(n,np.uint64)
    for k in range(16):bits|=idx[:,k].astype(np.uint64)<<np.uint64(3*k)
    for k in range(6):out[:,2+k]=(bits>>np.uint64(8*k))&np.uint64(255)
    return out
def encode(img,fmt):
    """img: PIL image ; fmt 'DXT1' ou 'DXT5' ; renvoie bytes d'un niveau"""
    a=np.array(img.convert('RGBA'))
    B=_blocks(a)
    col=color_blocks(B[:,:,:3])
    if fmt=='DXT1':return col.tobytes()
    al=alpha_blocks(B[:,:,3])
    return np.concatenate([al,col],1).tobytes()
def encode_mips(img,fmt,levels):
    from PIL import Image
    out=[];im=img
    for l in range(levels):
        out.append(encode(im,fmt))
        im=im.resize((max(4,im.width//2),max(4,im.height//2)),Image.LANCZOS)
    return b''.join(out)

def decode(buf,w,h,fmt):
    a=np.frombuffer(buf,np.uint8);bs=8 if fmt=='DXT1' else 16
    nb=(w//4)*(h//4);a=a[:nb*bs].reshape(nb,bs)
    out=np.zeros((h//4,w//4,4,4,4),np.uint8)
    cb=a[:,bs-8:]
    c0=cb[:,0].astype(int)|cb[:,1].astype(int)<<8;c1=cb[:,2].astype(int)|cb[:,3].astype(int)<<8
    p0=_from565(c0);p1=_from565(c1);four=(c0>c1)|(fmt!='DXT1')
    p2=np.where(four[:,None],(2*p0+p1)/3,(p0+p1)/2);p3=np.where(four[:,None],(p0+2*p1)/3,0)
    pal=np.stack([p0,p1,p2,p3],1)
    bits=cb[:,4].astype(np.uint32)|cb[:,5].astype(np.uint32)<<8|cb[:,6].astype(np.uint32)<<16|cb[:,7].astype(np.uint32)<<24
    if fmt=='DXT5':
        a0=a[:,0].astype(float);a1=a[:,1].astype(float)
        ap=np.stack([a0,a1]+[np.where(a0>a1,((7-i)*a0+i*a1)/7,((5-i)*a0+i*a1)/5 if i<5 else (0 if i==5 else 255)) for i in range(1,7)],1)
        ab=np.zeros(nb,np.uint64)
        for k in range(6):ab|=a[:,2+k].astype(np.uint64)<<np.uint64(8*k)
    for k in range(16):
        idx=(bits>>(2*k))&3;col=pal[np.arange(nb),idx]
        y,x=k//4,k%4
        out[:,:,y,x,:3]=col.reshape(h//4,w//4,3)
        if fmt=='DXT5':out[:,:,y,x,3]=ap[np.arange(nb),((ab>>np.uint64(3*k))&np.uint64(7)).astype(int)].reshape(h//4,w//4)
        else:out[:,:,y,x,3]=255
    return out.transpose(0,2,1,3,4).reshape(h,w,4)
