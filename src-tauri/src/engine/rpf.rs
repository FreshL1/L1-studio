//! Archive RPF7 (format GTA V) : lecture de la table et reconstruction.
use super::{bad, FResult};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Dir,
    Res,
    File,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub index: usize,
    pub kind: Kind,
    pub name: String,
    pub off: usize,
    /// taille compressée (0 = stocké)
    pub cs: usize,
    pub a: u32,
    pub b: u32,
}

fn u16le(d: &[u8], o: usize) -> FResult<u16> {
    d.get(o..o + 2).map(|s| u16::from_le_bytes([s[0], s[1]])).ok_or_else(bad)
}
fn u32le(d: &[u8], o: usize) -> FResult<u32> {
    d.get(o..o + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]])).ok_or_else(bad)
}

pub fn read(d: &[u8]) -> FResult<Vec<Entry>> {
    let cnt = u32le(d, 4)? as usize;
    let e0 = 16usize;
    let n0 = 16 + cnt * 16;
    let name = |i: usize| -> FResult<String> {
        let no = u16le(d, e0 + i * 16)? as usize;
        let s = d.get(n0 + no..).ok_or_else(bad)?;
        let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
        Ok(String::from_utf8_lossy(&s[..end]).into_owned())
    };
    let mut out = Vec::with_capacity(cnt);
    for i in 0..cnt {
        let o = e0 + i * 16;
        let lo = u32le(d, o)?;
        let hi = u32le(d, o + 4)?;
        let a = u32le(d, o + 8)?;
        let b = u32le(d, o + 12)?;
        if hi == 0x7FFF_FF00 {
            out.push(Entry { index: i, kind: Kind::Dir, name: name(i)?, off: a as usize, cs: b as usize, a, b });
            continue;
        }
        let cs = ((lo >> 16) | ((hi & 0xFF) << 16)) as usize;
        let ob = hi >> 8;
        let res = ob & 0x80_0000 != 0;
        let off = ((ob & 0x7F_FFFF) as usize) * 512;
        out.push(Entry { index: i, kind: if res { Kind::Res } else { Kind::File }, name: name(i)?, off, cs, a, b });
    }
    Ok(out)
}

/// Longueur réelle d'une ressource (gère la taille 0xFFFFFF stockée dans l'en-tête RSC7).
pub fn res_len(d: &[u8], e: &Entry) -> usize {
    if e.cs == 0xFF_FFFF {
        if let Some(h) = d.get(e.off..e.off + 16) {
            return (h[7] as usize) | ((h[14] as usize) << 8) | ((h[5] as usize) << 16) | ((h[2] as usize) << 24);
        }
    }
    e.cs
}

/// Reconstruit une archive RPF7 OPEN en remplaçant les données de certaines entrées.
pub fn rebuild(d: &[u8], replace: &HashMap<usize, Vec<u8>>) -> FResult<Vec<u8>> {
    let cnt = u32le(d, 4)? as usize;
    let nl = u32le(d, 8)? as usize;
    let e0 = 16usize;
    let hdr_end = 16 + cnt * 16 + nl;
    let mut head = d.get(..hdr_end).ok_or_else(bad)?.to_vec();
    let body_start = (hdr_end + 511) / 512 * 512;
    let mut pos = body_start;
    let mut body: Vec<u8> = Vec::new();
    for i in 0..cnt {
        let o = e0 + i * 16;
        let lo = u32le(d, o)?;
        let hi = u32le(d, o + 4)?;
        if hi == 0x7FFF_FF00 {
            continue;
        }
        let cs = ((lo >> 16) | ((hi & 0xFF) << 16)) as usize;
        let ob = hi >> 8;
        let res = ob & 0x80_0000 != 0;
        let off = ((ob & 0x7F_FFFF) as usize) * 512;
        let mut a = u32le(d, o + 8)?;
        let mut b = u32le(d, o + 12)?;
        let data: Vec<u8>;
        let cs_new: usize;
        if let Some(nd) = replace.get(&i) {
            data = nd.clone();
            if res {
                cs_new = data.len();
                a = u32le(&data, 8)?;
                b = u32le(&data, 12)?;
            } else {
                cs_new = 0;
                a = data.len() as u32; // stocké non compressé (ex. .rpf imbriqué)
            }
        } else if res {
            let mut ln = cs;
            if cs == 0xFF_FFFF {
                let h = d.get(off..off + 16).ok_or_else(bad)?;
                ln = (h[7] as usize) | ((h[14] as usize) << 8) | ((h[5] as usize) << 16) | ((h[2] as usize) << 24);
            }
            data = d.get(off..off + ln).ok_or_else(bad)?.to_vec();
            cs_new = cs;
        } else {
            let n = if cs != 0 { cs } else { a as usize };
            data = d.get(off..off + n).ok_or_else(bad)?.to_vec();
            cs_new = cs;
        }
        if cs_new >= 0xFF_FFFF {
            return Err(super::ForgeError("Fichier trop gros pour l'archive (limite RPF).".into()));
        }
        let page = (pos / 512) as u32;
        let nameoff = lo & 0xFFFF;
        let lo2 = nameoff | (((cs_new as u32) & 0xFFFF) << 16);
        let hi2 = (((cs_new as u32) >> 16) & 0xFF) | ((page | if res { 0x80_0000 } else { 0 }) << 8);
        head[o..o + 4].copy_from_slice(&lo2.to_le_bytes());
        head[o + 4..o + 8].copy_from_slice(&hi2.to_le_bytes());
        head[o + 8..o + 12].copy_from_slice(&a.to_le_bytes());
        head[o + 12..o + 16].copy_from_slice(&b.to_le_bytes());
        let pad = (512 - data.len() % 512) % 512;
        let body_off = pos - body_start;
        if body.len() < body_off {
            body.resize(body_off, 0);
        }
        body.truncate(body_off);
        body.extend_from_slice(&data);
        body.extend(std::iter::repeat(0u8).take(pad));
        pos += data.len() + pad;
    }
    let hp = (512 - head.len() % 512) % 512;
    head.extend(std::iter::repeat(0u8).take(hp));
    head.extend_from_slice(&body);
    Ok(head)
}
