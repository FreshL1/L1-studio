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
    writeln!(s, "pub static LOGO_CUT: &[u8] = include_bytes!({:?});", ui.join("logo_cut.png").to_string_lossy()).unwrap();
    writeln!(s, "pub static LISEZMOI: &[u8] = include_bytes!({:?});", root.join("LISEZMOI.txt").to_string_lossy()).unwrap();
    println!("cargo:rerun-if-changed={}", root.join("LISEZMOI.txt").display());

    // Webhook Discord de Fresh : lu dans config.json (local, jamais commité) ou L1_WEBHOOK,
    // puis embarqué (brouillé) dans l'exe pour que les exports des clients arrivent sur Discord.
    println!("cargo:rerun-if-changed={}", root.join("config.json").display());
    println!("cargo:rerun-if-env-changed=L1_WEBHOOK");
    let wh = std::env::var("L1_WEBHOOK").ok().filter(|s| !s.trim().is_empty()).or_else(|| {
        let c = std::fs::read_to_string(root.join("config.json")).ok()?;
        let i = c.find("\"discord_webhook\"")? + "\"discord_webhook\"".len();
        let rest = &c[i..];
        let a = rest.find('"')? + 1;
        let b = a + rest[a..].find('"')?;
        Some(rest[a..b].to_string())
    });
    let wh = wh.map(|s| s.trim().to_string()).filter(|s| s.contains("/api/webhooks/") && !s.contains("XXXX")).unwrap_or_default();
    let obf: Vec<String> = wh.bytes().enumerate().map(|(i, b)| (b ^ (0x5A ^ (i as u8).wrapping_mul(31))).to_string()).collect();
    writeln!(s, "pub static WEBHOOK_OBF: &[u8] = &[{}];", obf.join(",")).unwrap();
    std::fs::write(out.join("assets_gen.rs"), s).unwrap();

    tauri_build::build();
}
