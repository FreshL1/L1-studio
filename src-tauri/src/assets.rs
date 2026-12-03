//! Fichiers embarqués dans l'exe (générés par build.rs).
include!(concat!(env!("OUT_DIR"), "/assets_gen.rs"));

/// Interface, avec le numéro de version de l'exe (Cargo.toml = seule source de vérité).
pub fn studio_html() -> Vec<u8> {
    let html = String::from_utf8_lossy(STUDIO_HTML);
    let major = env!("CARGO_PKG_VERSION").split('.').next().unwrap_or("0");
    let tag = "<div class=\"bv\">Version ";
    if let Some(i) = html.find(tag) {
        let rest = &html[i + tag.len()..];
        let n = rest.chars().take_while(|c| c.is_ascii_digit()).count();
        if n > 0 {
            return format!("{}{}{}", &html[..i + tag.len()], major, &rest[n..]).into_bytes();
        }
    }
    STUDIO_HTML.to_vec()
}
