//! Fichiers embarqués dans l'exe (générés par build.rs).
include!(concat!(env!("OUT_DIR"), "/assets_gen.rs"));

pub fn studio_html() -> Vec<u8> {
    STUDIO_HTML.to_vec()
}
