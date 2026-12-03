import struct,sys,zlib
def read(d):
    cnt,nl,enc=struct.unpack('<III',d[4:16]);E=16;N=16+cnt*16
    name=lambda i:d[N+struct.unpack('<H',d[E+i*16:E+i*16+2])[0]:].split(b'\0')[0].decode()
    out=[]
    for i in range(cnt):
        o=E+i*16;lo,hi=struct.unpack('<II',d[o:o+8])
        if hi==0x7FFFFF00:
            s,c=struct.unpack('<II',d[o+8:o+16]);out.append((i,'DIR',name(i),s,c));continue
        cs=(lo>>16)|((hi&0xFF)<<16);ob=hi>>8;res=bool(ob&0x800000);off=(ob&0x7FFFFF)*512
        a,b=struct.unpack('<II',d[o+8:o+16])
        out.append((i,'RES' if res else 'FILE',name(i),off,cs,hex(a),hex(b)))
    return out
if __name__=="__main__":
  d=open(sys.argv[1],'rb').read()
  for e in read(d):print(e)

def rebuild(d, replace):
    """Reconstruit une archive RPF7 OPEN en remplaçant les données de certaines entrées.
    replace: {index: bytes} ; pour les RES: bytes avec en-tête RSC7 (sf/gf lus dans l'en-tête)."""
    cnt,nl,enc=struct.unpack('<III',d[4:16]);E=16;hdr_end=16+cnt*16+nl
    head=bytearray(d[:hdr_end])
    pos=(hdr_end+511)//512*512
    body=bytearray()
    for i in range(cnt):
        o=E+i*16;lo,hi=struct.unpack('<II',d[o:o+8])
        if hi==0x7FFFFF00:continue
        cs=(lo>>16)|((hi&0xFF)<<16);ob=hi>>8;res=bool(ob&0x800000);off=(ob&0x7FFFFF)*512
        a,b=struct.unpack('<II',d[o+8:o+16])
        if i in replace:
            data=replace[i]
            if res:
                cs_new=len(data);a,b=struct.unpack('<II',data[8:16])
            else:
                cs_new=0;a=len(data)   # stocké non compressé (ex. .rpf imbriqué)
        else:
            if res:
                ln=cs
                if cs==0xFFFFFF:h=d[off:off+16];ln=h[7]|(h[14]<<8)|(h[5]<<16)|(h[2]<<24)
                data=d[off:off+ln];cs_new=cs
            else:
                data=d[off:off+(cs or a)];cs_new=cs
        page=pos//512
        assert cs_new<0xFFFFFF
        nameoff=lo&0xFFFF
        lo=nameoff|((cs_new&0xFFFF)<<16);hi=((cs_new>>16)&0xFF)|((page|(0x800000 if res else 0))<<8)
        struct.pack_into('<IIII',head,o,lo,hi,a,b)
        body+=bytes(pos-(len(head)+len(body)) if False else 0)
        start=pos
        chunk=data+bytes((-len(data))%512)
        body_off=start-((hdr_end+511)//512*512)
        if len(body)<body_off:body+=bytes(body_off-len(body))
        body[body_off:body_off+len(chunk)]=chunk
        pos=start+len(chunk)
    head+=bytes((-len(head))%512)
    return bytes(head)+bytes(body)
