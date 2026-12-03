// Embarque l'interface, les polices et l'icône dans l'exe (une seule appli, aucun fichier à côté).
use std::fmt::Write as _;
use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest.parent().unwrap().to_path_buf();
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());

    let ui = root.join("ui");
    let fonts = root.join("fonts");
    println!("cargo:rerun-if-changed={}", ui.display());
    println!("cargo:rerun-if-changed={}", fonts.display());

    let mut names: Vec<String> = std::fs::read_dir(&fonts)
        .expect("dossier fonts/")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| {
            let l = n.to_lowercase();
            l.ends_with(".ttf") || l.ends_with(".otf")
        })
        .collect();
    names.sort();

    let mut s = String::new();
    s.push_str("pub static FONTS: &[(&str, &[u8])] = &[\n");
    for n in &names {
        writeln!(s, "    ({:?}, include_bytes!({:?})),", n, fonts.join(n).to_string_lossy()).unwrap();
    }
    s.push_str("];\n");
    writeln!(s, "pub static STUDIO_HTML: &[u8] = include_bytes!({:?});", ui.join("studio.html").to_string_lossy()).unwrap();
    writeln!(s, "pub static FAVICON_SVG: &[u8] = include_bytes!({:?});", ui.join("favicon.svg").to_string_lossy()).unwrap();
    writeln!(s, "pub static FAVICON_ICO: &[u8] = include_bytes!({:?});", ui.join("favicon.ico").to_string_lossy()).unwrap();
    writeln!(s, "pub static LOGO_ICON: &[u8] = include_bytes!({:?});", ui.join("logo_icon.png").to_string_lossy()).unwrap();
    writeln!(s, "pub static LOGO_FULL: &[u8] = include_bytes!({:?});", ui.join("logo_full.jpg").to_string_lossy()).unwrap();
    writeln!(s, "pub static LISEZMOI: &[u8] = include_bytes!({:?});", root.join("LISEZMOI.txt").to_string_lossy()).unwrap();
    println!("cargo:rerun-if-changed={}", root.join("LISEZMOI.txt").display());
    std::fs::write(out.join("assets_gen.rs"), s).unwrap();

    tauri_build::build();
}
