//! Ressources RSC7 (YDR / YTD) : décompression, segments système (0x5…) et graphique (0x6…).
use super::{bad, ferr, FResult};
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use std::io::{Read, Write};

pub fn size_from_flags(f: u32) -> usize {
    let s = [
        (f >> 27) & 1,
        ((f >> 26) & 1) << 1,
        ((f >> 25) & 1) << 2,
        ((f >> 24) & 1) << 3,
        ((f >> 17) & 0x7F) << 4,
        ((f >> 11) & 0x3F) << 5,
        ((f >> 7) & 0xF) << 6,
        ((f >> 5) & 3) << 7,
        ((f >> 4) & 1) << 8,
    ];
    (0x200usize << (f & 0xF)) * s.iter().map(|&x| x as usize).sum::<usize>()
}

/// Ressource chargée : en-tête + segments modifiables.
pub struct R {
    pub ver: u32,
    pub sf: u32,
    pub gf: u32,
    pub sys: Vec<u8>,
    pub gfx: Vec<u8>,
}

pub fn load(data: &[u8]) -> FResult<R> {
    if data.len() < 16 || &data[..4] != b"RSC7" {
        return ferr("Ce n'est pas une ressource GTA V (RSC7).");
    }
    let ver = u32::from_le_bytes(data[4..8].try_into().unwrap());
    let sf = u32::from_le_bytes(data[8..12].try_into().unwrap());
    let gf = u32::from_le_bytes(data[12..16].try_into().unwrap());
    let mut raw = Vec::new();
    DeflateDecoder::new(&data[16..])
        .read_to_end(&mut raw)
        .map_err(|_| super::ForgeError("Ressource GTA V illisible (décompression).".into()))?;
    let s = size_from_flags(sf);
    let g = size_from_flags(gf);
    if raw.len() != s + g {
        return ferr("Ressource GTA V abîmée (taille incohérente).");
    }
    let gfx = raw.split_off(s);
    Ok(R { ver, sf, gf, sys: raw, gfx })
}

impl R {
    #[inline]
    fn seg(&self, p: u64) -> FResult<(&Vec<u8>, usize)> {
        let t = p >> 28;
        let a = (p & 0x0FFF_FFFF) as usize;
        match t {
            5 => Ok((&self.sys, a)),
            6 => Ok((&self.gfx, a)),
            _ => Err(bad()),
        }
    }
    #[inline]
    fn seg_mut(&mut self, p: u64) -> FResult<(&mut Vec<u8>, usize)> {
        let t = p >> 28;
        let a = (p & 0x0FFF_FFFF) as usize;
        match t {
            5 => Ok((&mut self.sys, a)),
            6 => Ok((&mut self.gfx, a)),
            _ => Err(bad()),
        }
    }
    pub fn valid(&self, p: u64) -> bool {
        matches!(p >> 28, 5 | 6) && {
            let (b, a) = self.seg(p).unwrap();
            a < b.len()
        }
    }
    pub fn raw(&self, p: u64, o: usize, n: usize) -> FResult<&[u8]> {
        let (b, a) = self.seg(p)?;
        b.get(a + o..a + o + n).ok_or_else(bad)
    }
    pub fn u8(&self, p: u64, o: usize) -> FResult<u8> {
        Ok(self.raw(p, o, 1)?[0])
    }
    pub fn u16(&self, p: u64, o: usize) -> FResult<u16> {
        let s = self.raw(p, o, 2)?;
        Ok(u16::from_le_bytes([s[0], s[1]]))
    }
    pub fn u32(&self, p: u64, o: usize) -> FResult<u32> {
        let s = self.raw(p, o, 4)?;
        Ok(u32::from_le_bytes(s.try_into().unwrap()))
    }
    pub fn u64(&self, p: u64, o: usize) -> FResult<u64> {
        let s = self.raw(p, o, 8)?;
        Ok(u64::from_le_bytes(s.try_into().unwrap()))
    }
    pub fn f32(&self, p: u64, o: usize) -> FResult<f32> {
        let s = self.raw(p, o, 4)?;
        Ok(f32::from_le_bytes(s.try_into().unwrap()))
    }
    pub fn cstr(&self, p: u64) -> FResult<String> {
        let (b, a) = self.seg(p)?;
        let s = b.get(a..).ok_or_else(bad)?;
        let e = s.iter().position(|&c| c == 0).ok_or_else(bad)?;
        Ok(String::from_utf8_lossy(&s[..e]).into_owned())
    }
    pub fn write(&mut self, p: u64, o: usize, data: &[u8]) -> FResult<()> {
        let (b, a) = self.seg_mut(p)?;
        let dst = b.get_mut(a + o..a + o + data.len()).ok_or_else(bad)?;
        dst.copy_from_slice(data);
        Ok(())
    }
    pub fn w_u64(&mut self, p: u64, o: usize, v: u64) -> FResult<()> {
        self.write(p, o, &v.to_le_bytes())
    }
    pub fn w_u32(&mut self, p: u64, o: usize, v: u32) -> FResult<()> {
        self.write(p, o, &v.to_le_bytes())
    }
    pub fn w_u16(&mut self, p: u64, o: usize, v: u16) -> FResult<()> {
        self.write(p, o, &v.to_le_bytes())
    }
    pub fn w_f32(&mut self, p: u64, o: usize, v: f32) -> FResult<()> {
        self.write(p, o, &v.to_le_bytes())
    }

    /// Recompresse en fichier RSC7.
    pub fn save(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(16 + (self.sys.len() + self.gfx.len()) / 3);
        out.extend_from_slice(b"RSC7");
        out.extend_from_slice(&self.ver.to_le_bytes());
        out.extend_from_slice(&self.sf.to_le_bytes());
        out.extend_from_slice(&self.gf.to_le_bytes());
        let mut enc = DeflateEncoder::new(out, Compression::best());
        enc.write_all(&self.sys).unwrap();
        enc.write_all(&self.gfx).unwrap();
        enc.finish().unwrap()
    }
}
