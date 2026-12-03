import struct,zlib,sys
def size_from_flags(f):
    s=[(f>>27)&1,((f>>26)&1)<<1,((f>>25)&1)<<2,((f>>24)&1)<<3,((f>>17)&0x7F)<<4,((f>>11)&0x3F)<<5,((f>>7)&0xF)<<6,((f>>5)&3)<<7,((f>>4)&1)<<8]
    return (0x200<<(f&0xF))*sum(s)
def pages(f):
    base=0x200<<(f&0xF)
    cnt=[((f>>4)&1,base<<8),((f>>5)&3,base<<7),((f>>7)&0xF,base<<6),((f>>11)&0x3F,base<<5),((f>>17)&0x7F,base<<4),((f>>24)&1,base<<3),((f>>25)&1,base<<2),((f>>26)&1,base<<1),((f>>27)&1,base)]
    return [(c,sz) for c,sz in cnt if c]
def load(data):
    assert data[:4]==b'RSC7'
    ver,sf,gf=struct.unpack('<III',data[4:16])
    raw=zlib.decompress(data[16:],-15)
    S=size_from_flags(sf);G=size_from_flags(gf)
    assert len(raw)==S+G,(len(raw),S,G)
    return ver,sf,gf,bytearray(raw[:S]),bytearray(raw[S:])
class R:
    def __init__(s,sys_,gfx):s.sys=sys_;s.gfx=gfx
    def seg(s,p):
        t=p>>28;a=p&0x0FFFFFFF
        if t==5:return s.sys,a
        if t==6:return s.gfx,a
        raise ValueError(hex(p))
    def u64(s,p,o=0):b,a=s.seg(p);return struct.unpack_from('<Q',b,a+o)[0]
    def u32(s,p,o=0):b,a=s.seg(p);return struct.unpack_from('<I',b,a+o)[0]
    def u16(s,p,o=0):b,a=s.seg(p);return struct.unpack_from('<H',b,a+o)[0]
    def u8(s,p,o=0):b,a=s.seg(p);return b[a+o]
    def f32(s,p,o=0):b,a=s.seg(p);return struct.unpack_from('<f',b,a+o)[0]
    def raw(s,p,o,n):b,a=s.seg(p);return bytes(b[a+o:a+o+n])
    def str(s,p):b,a=s.seg(p);e=b.index(0,a);return b[a:e].decode()
