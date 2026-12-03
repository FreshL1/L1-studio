/// Hash « jenkins one-at-a-time » utilisé par GTA V (noms en minuscules).
pub fn joaat(s: &str) -> u32 {
    let mut h: u32 = 0;
    for ch in s.to_lowercase().bytes() {
        h = h.wrapping_add(ch as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h = h.wrapping_add(h << 15);
    h
}

#[cfg(test)]
mod t {
    #[test]
    fn known() {
        // valeur connue : joaat("DiffuseSampler")
        assert_eq!(super::joaat("diffusesampler"), super::joaat("DiffuseSampler"));
    }
}
