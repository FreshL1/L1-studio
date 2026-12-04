//! Serveur local (port de studio.py) : sert l'interface et toutes les routes /api/*.
use crate::assets;
use crate::engine::{forge, glyphs, img::Rgba, licence, meshio, ForgeError};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Router;
use base64::Engine;
use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const QUOTE: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~').remove(b'/');
const LIC_OPEN: &[&str] = &["/api/report-error", "/api/whatsnew", "/api/licence", "/api/licence-activate", "/api/licence-remove", "/api/update-check", "/api/update-install", "/api/restart"];
const SHAPE_EXT: [&str; 3] = [".obj", ".stl", ".glb"];
pub const DEFAULT_CONTACT: &str = "Pour acheter une clé : Discord .gg/l1market";

// ------------------------------------------------------------------ état
pub struct Paths {
    pub exe: PathBuf,
    pub exe_dir: PathBuf,
    pub exports: PathBuf,
    pub userdir: PathBuf,
    pub user_fonts: PathBuf,
    pub myshapes: PathBuf,
    pub myimages: PathBuf,
    pub projects: PathBuf,
    pub looks: PathBuf,
    pub autosave: PathBuf,
    pub ped: PathBuf,
    pub tmp: PathBuf,
}

impl Paths {
    pub fn new() -> Paths {
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("L1WeaponStudio.exe"));
        let exe_dir = exe.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
        let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| dirs_home());
        let userdir = base.join("L1 Weapon Studio");
        let tmp = std::env::temp_dir().join(format!("l1ws_{}", std::process::id()));
        let p = Paths {
            exports: exe_dir.join("exports"),
            user_fonts: userdir.join("polices"),
            myshapes: userdir.join("mes_formes"),
            myimages: userdir.join("mes_images"),
            projects: userdir.join("projets"),
            looks: userdir.join("mes_looks"),
            autosave: userdir.join("reprise_auto.l1w"),
            ped: userdir.join("ped_fivem.glb"),
            exe,
            exe_dir,
            userdir,
            tmp,
        };
        for d in [&p.user_fonts, &p.myshapes, &p.myimages, &p.projects, &p.looks, &p.tmp] {
            let _ = std::fs::create_dir_all(d);
        }
        if std::fs::create_dir_all(&p.exports).is_err() {
            // dossier de l'exe non inscriptible : exports dans le dossier utilisateur
        }
        p
    }
    fn exports_dir(&self) -> PathBuf {
        if std::fs::create_dir_all(&self.exports).is_ok() {
            self.exports.clone()
        } else {
            let d = self.userdir.join("exports");
            let _ = std::fs::create_dir_all(&d);
            d
        }
    }
    fn cfg_paths(&self) -> [PathBuf; 2] {
        [self.exe_dir.join("config.json"), self.userdir.join("config.json")]
    }
}

fn dirs_home() -> PathBuf {
    std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

#[derive(Default)]
struct St {
    data: Option<Arc<Vec<u8>>>,
    name: String,
    image: Option<PathBuf>,
    objects: HashMap<String, PathBuf>,
    masks: HashMap<String, PathBuf>,
    last: Option<Arc<Vec<u8>>>,
    last_name: String,
    last_v: u64,
    last_target: String,
    last_saved: Option<PathBuf>,
    img_cache: Option<(PathBuf, Arc<Rgba>)>,
}

pub struct App {
    pub paths: Paths,
    st: Mutex<St>,
    lic: licence::Store,
    lic_cache: Mutex<(Option<Value>, Option<Instant>)>,
    np: Mutex<Np>,
    thumbs: Mutex<HashMap<(PathBuf, u64), Vec<u8>>>,
    fonts: Mutex<HashMap<String, Arc<Vec<u8>>>>,
    /// l'appli vient d'être mise à jour (un .exe.old traînait au démarrage)
    just_updated: std::sync::atomic::AtomicBool,
}

#[derive(Default)]
struct Np {
    child: Option<std::process::Child>,
    last: Arc<Mutex<Value>>,
    started: Option<Instant>,
}

impl App {
    pub fn new() -> App {
        let paths = Paths::new();
        let lic = licence::Store::new(&paths.userdir);
        App {
            paths,
            st: Mutex::new(St::default()),
            lic,
            lic_cache: Mutex::new((None, None)),
            np: Mutex::new(Np { last: Arc::new(Mutex::new(json!({}))), ..Default::default() }),
            thumbs: Mutex::new(HashMap::new()),
            fonts: Mutex::new(HashMap::new()),
            just_updated: std::sync::atomic::AtomicBool::new(false),
        }
    }

    fn lic_status(&self, force: bool) -> Value {
        let mut c = self.lic_cache.lock().unwrap();
        let stale = c.1.map(|t| t.elapsed() > Duration::from_secs(20)).unwrap_or(true);
        if force || c.0.is_none() || stale {
            c.0 = Some(self.lic.status());
            c.1 = Some(Instant::now());
        }
        c.0.clone().unwrap()
    }

    fn load_cfg(&self) -> serde_json::Map<String, Value> {
        for p in self.paths.cfg_paths() {
            if let Some(m) = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice::<Value>(strip_bom(&b)).ok()).and_then(|v| v.as_object().cloned()) {
                return m;
            }
        }
        let mut m = serde_json::Map::new();
        m.insert("contact".into(), json!(DEFAULT_CONTACT));
        m.insert("discord_webhook".into(), json!(""));
        m
    }
    fn save_cfg(&self, upd: serde_json::Map<String, Value>) -> bool {
        let mut cur = self.load_cfg();
        for (k, v) in upd {
            cur.insert(k, v);
        }
        let body = serde_json::to_vec_pretty(&Value::Object(cur)).unwrap_or_default();
        for p in self.paths.cfg_paths() {
            if std::fs::write(&p, &body).is_ok() {
                return true;
            }
        }
        false
    }
    fn webhook(&self) -> String {
        let wh = self.load_cfg().get("discord_webhook").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
        if !wh.is_empty() && !wh.contains("XXXX") {
            return wh;
        }
        // webhook embarqué à la compilation (aucun config.json chez le client)
        // black_box : empêche le compilateur de pré-décoder l'URL (sinon elle finit en clair dans l'exe)
        let b: Vec<u8> = std::hint::black_box(crate::assets::WEBHOOK_OBF).iter().enumerate().map(|(i, x)| x ^ (0x5A ^ (i as u8).wrapping_mul(31))).collect();
        String::from_utf8(b).unwrap_or_default()
    }

    fn settings_path(&self) -> PathBuf {
        self.paths.userdir.join("reglages.json")
    }
    fn load_settings(&self) -> serde_json::Map<String, Value> {
        std::fs::read(self.settings_path()).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default()
    }
    fn save_settings(&self, d: &serde_json::Map<String, Value>) {
        let _ = std::fs::write(self.settings_path(), serde_json::to_vec(d).unwrap_or_default());
    }

    /// Police par nom de fichier : d'abord tes polices, puis celles fournies avec l'appli.
    pub fn font(&self, name: &str) -> Option<Arc<Vec<u8>>> {
        let name = basename(name);
        if let Some(b) = self.fonts.lock().unwrap().get(&name) {
            return Some(b.clone());
        }
        let user = self.paths.user_fonts.join(&name);
        let data = if user.is_file() { std::fs::read(&user).ok() } else { assets::FONTS.iter().find(|(n, _)| *n == name).map(|(_, b)| b.to_vec()) };
        let data = Arc::new(data?);
        self.fonts.lock().unwrap().insert(name, data.clone());
        Some(data)
    }

    fn font_list(&self) -> Vec<String> {
        let mut v: Vec<String> = assets::FONTS.iter().map(|(n, _)| n.to_string()).collect();
        if let Ok(rd) = std::fs::read_dir(&self.paths.user_fonts) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                let l = n.to_lowercase();
                if (l.ends_with(".ttf") || l.ends_with(".otf")) && !v.contains(&n) {
                    v.push(n);
                }
            }
        }
        v.sort();
        v
    }
}

fn strip_bom(b: &[u8]) -> &[u8] {
    b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b)
}

// ------------------------------------------------------------------ réponses
struct Resp {
    code: u16,
    ctype: String,
    body: Vec<u8>,
    extra: Vec<(String, String)>,
}

fn rj(code: u16, v: Value) -> Resp {
    Resp { code, ctype: "application/json".into(), body: serde_json::to_vec(&v).unwrap_or_default(), extra: vec![] }
}
fn rb(code: u16, body: Vec<u8>, ctype: &str) -> Resp {
    Resp { code, ctype: ctype.into(), body, extra: vec![] }
}
fn err(code: u16, msg: impl Into<String>) -> Resp {
    rj(code, json!({"error": msg.into()}))
}

enum E {
    Forge(String),
    Other(String),
}
impl From<ForgeError> for E {
    fn from(e: ForgeError) -> E {
        E::Forge(e.0)
    }
}
impl From<std::io::Error> for E {
    fn from(e: std::io::Error) -> E {
        E::Other(e.to_string())
    }
}
impl From<serde_json::Error> for E {
    fn from(e: serde_json::Error) -> E {
        E::Other(e.to_string())
    }
}
impl From<zip::result::ZipError> for E {
    fn from(e: zip::result::ZipError) -> E {
        E::Other(e.to_string())
    }
}
type RR = Result<Resp, E>;

fn quote(s: &str) -> String {
    utf8_percent_encode(s, QUOTE).to_string()
}
fn unquote(s: &str) -> String {
    percent_decode_str(s).decode_utf8_lossy().into_owned()
}
fn basename(s: &str) -> String {
    let s = s.replace('\\', "/");
    s.rsplit('/').next().unwrap_or("").to_string()
}
fn stem(s: &str) -> String {
    match s.rfind('.') {
        Some(i) if i > 0 => s[..i].to_string(),
        _ => s.to_string(),
    }
}
fn ext_of(s: &str) -> String {
    match s.rfind('.') {
        Some(i) if i > 0 => s[i..].to_lowercase(),
        _ => String::new(),
    }
}
pub fn safe_name(n: &str) -> String {
    let k: String = n.chars().map(|c| if c.is_alphanumeric() || "-_. ".contains(c) { c } else { '_' }).collect();
    let k = k.trim().to_string();
    if k.is_empty() {
        "replace".into()
    } else {
        k
    }
}
fn alnum_safe(n: &str, dflt: &str) -> String {
    let k: String = n.chars().filter(|c| c.is_alphanumeric() || " -_".contains(*c)).collect();
    let k = k.trim().to_string();
    if k.is_empty() {
        dflt.into()
    } else {
        k
    }
}
fn uniq_path(folder: &Path, base: &str, ext: &str) -> PathBuf {
    let mut f = format!("{}{}", base, ext);
    let mut k = 2;
    while folder.join(&f).exists() {
        f = format!("{} {}{}", base, k, ext);
        k += 1;
    }
    folder.join(f)
}
fn datauri(u: Option<&Value>) -> Option<Vec<u8>> {
    let u = u?.as_str()?;
    let (_, b) = u.split_once(',')?;
    base64::engine::general_purpose::STANDARD.decode(b.trim()).ok()
}
fn mtime(p: &Path) -> u64 {
    std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0)
}
fn parse_query(q: Option<&str>) -> HashMap<String, String> {
    let mut m = HashMap::new();
    for kv in q.unwrap_or("").split('&') {
        if kv.is_empty() {
            continue;
        }
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        m.entry(unquote(&k.replace('+', " "))).or_insert_with(|| unquote(&v.replace('+', " ")));
    }
    m
}
fn hdr(h: &HeaderMap, k: &str) -> Option<String> {
    h.get(k).and_then(|v| v.to_str().ok()).map(|s| s.to_string())
}
fn json_body(b: &[u8]) -> Value {
    if b.is_empty() {
        return json!({});
    }
    serde_json::from_slice(b).unwrap_or(json!({}))
}
fn list_dir(d: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(d).map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect()).unwrap_or_default();
    v.sort();
    v
}

// ------------------------------------------------------------------ démarrage
pub async fn start(app: Arc<App>) -> u16 {
    // port fixe de préférence (garde les réglages du navigateur intégré), sinon port libre
    let listener = match tokio::net::TcpListener::bind("127.0.0.1:47815").await {
        Ok(l) => l,
        Err(_) => tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("port"),
    };
    let port = listener.local_addr().unwrap().port();
    let router = Router::new().fallback(handler).with_state(app).layer(DefaultBodyLimit::disable());
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    port
}

async fn handler(State(app): State<Arc<App>>, method: Method, uri: Uri, headers: HeaderMap, body: Bytes) -> Response {
    let path = uri.path().to_string();
    let a2 = app.clone();
    let p2 = path.clone();
    let res = tokio::task::spawn_blocking(move || {
        let q = parse_query(uri.query());
        match route(&a2, &method, &p2, &q, &headers, &body) {
            Ok(r) => r,
            Err(E::Forge(m)) => err(400, m),
            Err(E::Other(m)) => bug(&a2, &p2, &m),
        }
    })
    .await;
    let r = match res {
        Ok(r) => r,
        Err(e) => bug(&app, &path, &format!("plantage interne ({})", e)),
    };
    let mut resp = (StatusCode::from_u16(r.code).unwrap_or(StatusCode::OK), r.body).into_response();
    let h = resp.headers_mut();
    h.insert("content-type", HeaderValue::from_str(&r.ctype).unwrap_or(HeaderValue::from_static("application/octet-stream")));
    h.insert("cache-control", HeaderValue::from_static("no-store"));
    for (k, v) in r.extra {
        if let (Ok(k), Ok(v)) = (HeaderName::from_bytes(k.as_bytes()), HeaderValue::from_str(&v)) {
            h.insert(k, v);
        }
    }
    resp
}

fn bug(app: &App, path: &str, msg: &str) -> Resp {
    let txt = format!(
        "L1 Weapon Studio - rapport de bug\n{}\nRoute : {}\nErreur : {}\n",
        chrono::Local::now().format("%Y-%m-%dT%H:%M:%S"),
        path,
        msg
    );
    let _ = std::fs::write(app.paths.exe_dir.join("_dernier_bug.txt"), &txt).or_else(|_| std::fs::write(app.paths.userdir.join("_dernier_bug.txt"), &txt));
    err(500, format!("Erreur inattendue : {} (détails enregistrés dans _dernier_bug.txt)", msg))
}

/// Envoie un message + fichiers sur un webhook Discord. Err((code HTTP, message)).
/// Réessaie tout seul si Discord demande d'attendre (429).
/// envoi d'une replace sur le Discord de Fresh (rpf/ydr + GIF ou image), avec .zip / parties si trop lourd
fn discord_send(url: &str, who: &str, name: &str, ext: &str, rpf_b: &[u8], gif_b: &[u8], img_b: &[u8]) -> Value {
    let safe = {
        let s: String = name.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '_' }).collect();
        let s = s.trim().to_string();
        if s.is_empty() {
            "arme".to_string()
        } else {
            s
        }
    };
            let head = format!(":gun: Nouvelle replace creee avec **L1 Weapon Studio** : **{}**\n{}", name, who);
            let gif_file = |v: &mut Vec<(String, Vec<u8>, &'static str)>| {
                if !gif_b.is_empty() {
                    v.push((format!("{}.gif", safe), gif_b.to_vec(), "image/gif"));
                } else if !img_b.is_empty() {
                    v.push((format!("{}.jpg", safe), img_b.to_vec(), "image/jpeg"));
                }
            };
            // 1) tout d'un coup (marche sur les serveurs boostés, ou si la replace est petite)
            let mut files = Vec::new();
            gif_file(&mut files);
            if !rpf_b.is_empty() {
                files.push((format!("{}.{}", safe, ext), rpf_b.to_vec(), "application/octet-stream"));
            }
            let total: usize = files.iter().map(|f| f.1.len()).sum();
            let first = if total > DC_LIMIT && !rpf_b.is_empty() { Err((413, String::new())) } else { discord_post(&url, &head, &files) };
            if first.is_ok() || rpf_b.is_empty() {
                return match first {
                    Ok(_) => json!({"ok": true}),
                    Err(m) => json!({"ok": false, "error": m.1}),
                };
            }
            if first.as_ref().err().map(|e| e.0) != Some(413) {
                return (json!({"ok": false, "error": first.err().unwrap().1}));
            }
            // 2) trop lourd : on compresse en .zip
            let zipped = {
                let mut cur = std::io::Cursor::new(Vec::new());
                {
                    let mut z = zip::ZipWriter::new(&mut cur);
                    let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).compression_level(Some(9));
                    if z.start_file(format!("{}.{}", safe, ext), o).is_err() { return json!({"ok": false, "error": "zip"}); }
                    if z.write_all(rpf_b).is_err() { return json!({"ok": false, "error": "zip"}); }
                    if z.finish().is_err() { return json!({"ok": false, "error": "zip"}); }
                }
                cur.into_inner()
            };
            let zname = format!("{}.zip", safe);
            let mut files = Vec::new();
            gif_file(&mut files);
            files.push((zname.clone(), zipped.clone(), "application/zip"));
            let ztotal: usize = files.iter().map(|f| f.1.len()).sum();
            match if ztotal > DC_LIMIT { Err((413, String::new())) } else { discord_post(&url, &head, &files) } {
                Ok(_) => return json!({"ok": true, "zip": true}),
                Err((c, m)) if c != 413 => return json!({"ok": false, "error": m}),
                _ => {}
            }
            // 3) toujours trop lourd : découpé en morceaux (.zip.001, .002…) envoyés à la suite
            for part in [9_000_000usize, 7_500_000] {
                let chunks: Vec<&[u8]> = zipped.chunks(part).collect();
                let n = chunks.len();
                if n > 25 {
                    break;
                }
                let mut ok = true;
                for (i, c) in chunks.iter().enumerate() {
                    let mut files = Vec::new();
                    if i == 0 {
                        gif_file(&mut files);
                    }
                    files.push((format!("{}.{:03}", zname, i + 1), c.to_vec(), "application/octet-stream"));
                    let txt = if i == 0 {
                        format!("{}\n:package: Fichier lourd : envoye en **{} parties**. Telecharge-les toutes dans le meme dossier puis ouvre le **.001** avec **7-Zip** (clic droit > 7-Zip > Extraire).", head, n)
                    } else {
                        format!(":package: **{}** : partie {}/{}", name, i + 1, n)
                    };
                    match discord_post(&url, &txt, &files) {
                        Ok(_) => std::thread::sleep(Duration::from_millis(700)),
                        Err((413, _)) if i == 0 => {
                            ok = false;
                            break;
                        }
                        Err((_, m)) => return json!({"ok": false, "error": format!("{} (partie {}/{})", m, i + 1, n)}),
                    }
                }
                if ok {
                    return (json!({"ok": true, "parts": n}));
                }
            }
            json!({"ok": false, "error": "Fichier trop lourd pour Discord, meme decoupe."})
        
}
/* v126 : replaces exportées en attente d'envoi (la page envoie avec le GIF ; sinon le serveur envoie seul après 45 s) */
struct DcPend {
    name: String,
    ext: String,
    data: Arc<Vec<u8>>,
    url: String,
    who: String,
}
fn dc_pend() -> &'static Mutex<HashMap<String, DcPend>> {
    static M: std::sync::OnceLock<Mutex<HashMap<String, DcPend>>> = std::sync::OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}
/* v124 : envois Discord en cours -> la fermeture de la fenêtre attend qu'ils soient finis */
static DC_BUSY: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static DC_HOLD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}
/// vrai tant qu'un envoi Discord est en cours (ou annoncé par l'interface il y a moins de 90 s)
pub fn discord_pending() -> bool {
    use std::sync::atomic::Ordering::SeqCst;
    DC_BUSY.load(SeqCst) > 0 || now_secs() < DC_HOLD.load(SeqCst) || !dc_pend().lock().unwrap().is_empty()
}
struct DcGuard;
impl DcGuard {
    fn new() -> DcGuard {
        DC_BUSY.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        DC_HOLD.store(0, std::sync::atomic::Ordering::SeqCst);
        DcGuard
    }
}
impl Drop for DcGuard {
    fn drop(&mut self) {
        DC_BUSY.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}
/// au-delà, Discord (serveur non boosté) refuse : on passe directement au .zip / aux parties
const DC_LIMIT: usize = 9_800_000;
fn discord_post(url: &str, content: &str, files: &[(String, Vec<u8>, &str)]) -> Result<(), (u16, String)> {
    let bnd = format!("----L1D{}", rand_hex(8));
    let mut data = format!("--{}\r\nContent-Disposition: form-data; name=\"content\"\r\n\r\n{}\r\n", bnd, content).into_bytes();
    for (i, (fname, bytes, ctype)) in files.iter().enumerate() {
        data.extend_from_slice(format!("--{}\r\nContent-Disposition: form-data; name=\"files[{}]\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n", bnd, i, fname, ctype).as_bytes());
        data.extend_from_slice(bytes);
        data.extend_from_slice(b"\r\n");
    }
    data.extend_from_slice(format!("--{}--\r\n", bnd).as_bytes());
    let mut last_net = false;
    for _ in 0..4 {
        last_net = false;
        let res = ureq::post(url)
            .set("Content-Type", &format!("multipart/form-data; boundary={}", bnd))
            .set("User-Agent", "L1WeaponStudio")
            .timeout(Duration::from_secs(300))
            .send_bytes(&data);
        match res {
            Ok(_) => return Ok(()),
            Err(ureq::Error::Status(429, r)) => {
                let wait = r.header("Retry-After").and_then(|v| v.parse::<f64>().ok()).unwrap_or(2.0).clamp(0.5, 30.0);
                std::thread::sleep(Duration::from_millis((wait * 1000.0) as u64 + 200));
            }
            Err(ureq::Error::Status(413, _)) => return Err((413, "Fichier trop lourd pour Discord.".into())),
            Err(ureq::Error::Status(c, _)) => return Err((c, format!("Discord a refuse l'envoi ({}).", c))),
            Err(_) => {
                // gros fichier : Discord coupe souvent la connexion au lieu de répondre 413
                if data.len() > DC_LIMIT {
                    return Err((413, "Fichier trop lourd pour Discord.".into()));
                }
                last_net = true;
                std::thread::sleep(Duration::from_secs(3));
            }
        }
    }
    if last_net {
        return Err((0, "Pas de connexion a Discord.".into()));
    }
    Err((429, "Discord est surcharge, reessaie dans un instant.".into()))
}
/// Range une forme/chaîne importée dans « mes_formes » (textures et .mtl dans _textures).
fn store_shape(app: &App, name: &str, body: &[u8]) -> Result<Value, String> {
    let ext = ext_of(name);
    if [".mtl", ".png", ".jpg", ".jpeg", ".bmp", ".tga"].contains(&ext.as_str()) {
        let td = app.paths.myshapes.join("_textures");
        std::fs::create_dir_all(&td).map_err(|e| e.to_string())?;
        std::fs::write(td.join(name), body).map_err(|e| e.to_string())?;
        return Ok(json!({"resource": name}));
    }
    if !SHAPE_EXT.contains(&ext.as_str()) {
        return Err("Format non pris en charge : utilise .obj, .stl ou .glb (depuis Blender : Fichier > Exporter).".into());
    }
    let nf = meshio::load_mesh(body, name).map_err(|e| e.0)?.1.len();
    if nf > 1_500_000 {
        return Err(format!("Forme beaucoup trop lourde ({} triangles). Allège-la avec « Décimer » dans Blender.", nf));
    }
    let safe = alnum_safe(&stem(name), "forme");
    let mut fnm = format!("{}{}", safe, ext);
    let mut k = 2;
    while app.paths.myshapes.join(&fnm).exists() {
        fnm = format!("{} {}{}", safe, k, ext);
        k += 1;
    }
    std::fs::write(app.paths.myshapes.join(&fnm), body).map_err(|e| e.to_string())?;
    Ok(json!({"name": fnm, "triangles": nf, "allege": nf > 18000}))
}

fn route(app: &App, method: &Method, p: &str, q: &HashMap<String, String>, h: &HeaderMap, body: &[u8]) -> RR {
    // version de dev uniquement : test sans licence (n'existe pas dans l'exe livré)
    #[cfg(debug_assertions)]
    let dev = std::env::var_os("L1_DEV_NOLIC").is_some();
    #[cfg(not(debug_assertions))]
    let dev = false;
    if !dev && p.starts_with("/api/") && !LIC_OPEN.contains(&p) && !app.lic_status(false)["ok"].as_bool().unwrap_or(false) {
        return Ok(rj(403, json!({"error": "Licence requise : active ta clé pour utiliser L1 Weapon Studio.", "licence": true})));
    }
    if method == Method::GET {
        get(app, p, q)
    } else if method == Method::POST {
        post(app, p, q, h, body)
    } else {
        Ok(err(404, "introuvable"))
    }
}

// ------------------------------------------------------------------ GET
fn get(app: &App, p: &str, q: &HashMap<String, String>) -> RR {
    let qn = basename(q.get("n").map(|s| s.as_str()).unwrap_or(""));
    match p {
        "/api/licence" => {
            let mut s = app.lic_status(false);
            s["contact"] = json!(app.load_cfg().get("contact").cloned().unwrap_or(json!("")));
            Ok(rj(200, s))
        }
        "/api/cfg" => {
            let wh = app.webhook();
            let on = !wh.is_empty() && wh.to_lowercase().contains("discord");
            // le webhook embarqué n'est jamais renvoyé à la page (on ne montre que celui du config.json)
            let shown = app.load_cfg().get("discord_webhook").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
            let shown = if shown.contains("XXXX") { String::new() } else { shown };
            Ok(rj(200, json!({"webhook": shown, "discord_on": on})))
        }
        "/" | "/index.html" => Ok(rb(200, assets::studio_html(), "text/html; charset=utf-8")),
        "/favicon.svg" => Ok(rb(200, assets::FAVICON_SVG.to_vec(), "image/svg+xml")),
        "/favicon.ico" => Ok(rb(200, assets::FAVICON_ICO.to_vec(), "image/x-icon")),
        "/logo_icon.png" => Ok(rb(200, assets::LOGO_ICON.to_vec(), "image/png")),
        "/logo_full.jpg" => Ok(rb(200, assets::LOGO_FULL.to_vec(), "image/jpeg")),
        "/logo_cut.png" => Ok(rb(200, assets::LOGO_CUT.to_vec(), "image/png")),
        "/api/last" => {
            let v: u64 = q.get("v").and_then(|s| s.parse().ok()).unwrap_or(0);
            let mut st = app.st.lock().unwrap();
            if st.last.is_none() {
                match st.data.clone() {
                    None => return Ok(rb(204, vec![], "text/plain")),
                    Some(d) => {
                        st.last = Some(d);
                        st.last_name = st.name.clone();
                        st.last_v += 1;
                    }
                }
            }
            if v == st.last_v {
                return Ok(rb(204, vec![], "text/plain"));
            }
            let mut r = rb(200, st.last.as_ref().unwrap().to_vec(), "application/octet-stream");
            r.extra = vec![("X-Version".into(), st.last_v.to_string()), ("X-Name".into(), quote(&st.last_name)), ("X-Target".into(), quote(&st.last_target))];
            Ok(r)
        }
        "/api/now-playing" => Ok(rj(200, now_playing(app))),
        "/api/fivem-folder" => Ok(rj(200, json!({"folder": app.load_settings().get("fivem").cloned().unwrap_or(json!(""))}))),
        "/api/ped-outfit" => {
            let f = app.paths.userdir.join("ped_tenue.json");
            Ok(rb(200, std::fs::read(f).unwrap_or_else(|_| b"[]".to_vec()), "application/json"))
        }
        "/api/ped" => match std::fs::read(&app.paths.ped) {
            Ok(b) => Ok(rb(200, b, "model/gltf-binary")),
            Err(_) => Ok(err(404, "pas de ped")),
        },
        // perso fourni avec l'app : « Joe Ex4 personnage 2 » par JoeAbouAbdallah (Sketchfab), CC BY 4.0
        "/api/ped-default" => Ok(rb(200, include_bytes!("../assets/perso_defaut.glb").to_vec(), "model/gltf-binary")),
        "/api/myshapes" => Ok(rj(200, json!(list_dir(&app.paths.myshapes).into_iter().filter(|f| SHAPE_EXT.iter().any(|e| f.to_lowercase().ends_with(e))).collect::<Vec<_>>()))),
        "/api/myshape-thumb" => {
            let f = app.paths.myshapes.join(&qn);
            if f.is_file() {
                return Ok(match thumb(app, &f) {
                    Some(png) => rb(200, png, "image/png"),
                    None => err(404, "aperçu impossible"),
                });
            }
            Ok(err(404, "introuvable"))
        }
        "/api/replace" => match app.st.lock().unwrap().data.clone() {
            Some(d) => Ok(rb(200, d.to_vec(), "application/octet-stream")),
            None => Ok(err(404, "aucune replace")),
        },
        "/api/projects" => {
            let mut out: Vec<(String, u64)> = list_dir(&app.paths.projects)
                .into_iter()
                .filter(|f| f.to_lowercase().ends_with(".l1w"))
                .map(|f| (f[..f.len() - 4].to_string(), mtime(&app.paths.projects.join(&f))))
                .collect();
            out.sort_by(|a, b| b.1.cmp(&a.1));
            Ok(rj(200, json!(out.into_iter().map(|(n, m)| json!({"name": n, "mtime": m})).collect::<Vec<_>>())))
        }
        "/api/autosave" => {
            let f = &app.paths.autosave;
            if !f.is_file() {
                return Ok(rj(200, json!({"exists": false})));
            }
            if q.get("dl").map(|s| !s.is_empty()).unwrap_or(false) {
                return Ok(rb(200, std::fs::read(f)?, "application/octet-stream"));
            }
            let meta = (|| -> Option<Value> {
                let mut z = zip::ZipArchive::new(std::fs::File::open(f).ok()?).ok()?;
                let mut s = String::new();
                z.by_name("projet.json").ok()?.read_to_string(&mut s).ok()?;
                let pj: Value = serde_json::from_str(&s).ok()?;
                Some(json!({"exists": true, "name": pj.get("name").and_then(|x| x.as_str()).unwrap_or(""), "mtime": mtime(f)}))
            })();
            Ok(rj(200, meta.unwrap_or(json!({"exists": false}))))
        }
        "/api/project-thumb" => {
            let f = app.paths.projects.join(format!("{}.l1w", qn));
            let img = (|| -> Option<Vec<u8>> {
                let mut z = zip::ZipArchive::new(std::fs::File::open(&f).ok()?).ok()?;
                let mut b = vec![];
                z.by_name("apercu.jpg").ok()?.read_to_end(&mut b).ok()?;
                Some(b)
            })();
            Ok(match img {
                Some(b) => rb(200, b, "image/jpeg"),
                None => err(404, "pas d'aperçu"),
            })
        }
        "/api/looks" => {
            let mut out = vec![];
            for f in list_dir(&app.paths.looks) {
                if !f.to_lowercase().ends_with(".json") {
                    continue;
                }
                if let Some(j) = std::fs::read(app.paths.looks.join(&f)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) {
                    let n = f[..f.len() - 5].to_string();
                    let label = j.get("label").and_then(|x| x.as_str()).filter(|s| !s.is_empty()).map(|s| s.to_string()).unwrap_or_else(|| n.clone());
                    out.push(json!({"name": n, "label": label, "form": j.get("form"), "thumb": j.get("thumb")}));
                }
            }
            Ok(rj(200, json!(out)))
        }
        "/api/myimages" => {
            let mut out = vec![];
            for f in list_dir(&app.paths.myimages) {
                if !f.to_lowercase().ends_with(".json") {
                    continue;
                }
                if let Some(j) = std::fs::read(app.paths.myimages.join(&f)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) {
                    let n = f[..f.len() - 5].to_string();
                    let label = j.get("label").and_then(|x| x.as_str()).filter(|s| !s.is_empty()).map(|s| s.to_string()).unwrap_or_else(|| n.clone());
                    out.push(json!({"name": n, "label": label, "fx": j.get("fx"), "size": j.get("size"), "both": j.get("both"), "thumb": j.get("thumb")}));
                }
            }
            Ok(rj(200, json!(out)))
        }
        "/api/myimage" => {
            let f = app.paths.myimages.join(&qn);
            if f.is_file() {
                return Ok(rb(200, std::fs::read(f)?, "image/png"));
            }
            Ok(err(404, "introuvable"))
        }
        "/api/fonts" => Ok(rj(200, json!(app.font_list()))),
        "/api/update-check" => Ok(rj(200, update_check())),
        "/api/whatsnew" => {
            let just = app.just_updated.swap(false, std::sync::atomic::Ordering::SeqCst);
            let major = VERSION.split('.').next().unwrap_or("0").to_string();
            Ok(rj(200, json!({"version": major, "just_updated": just, "notes": whats_new(&major)})))
        }
        #[cfg(debug_assertions)]
        "/api/_geom" => {
            let o: Value = serde_json::from_str(q.get("o").map(|s| s.as_str()).unwrap_or("{}")).unwrap_or(json!({}));
            let fname = q.get("f").cloned().unwrap_or_default();
            let font = app.font(&fname);
            Ok(rj(200, forge::debug_geom(q.get("k").map(|s| s.as_str()).unwrap_or("text"), &o, font.as_deref().map(|v| v.as_slice()))))
        }
        // version de dev uniquement : carte de style brute pour comparer avec l'aperçu
        #[cfg(debug_assertions)]
        "/api/_theme" => {
            let g = |k: &str, d: &str| q.get(k).cloned().unwrap_or_else(|| d.to_string());
            let w: usize = g("w", "64").parse().unwrap_or(64);
            let hh: usize = g("h", "64").parse().unwrap_or(64);
            let sc: f64 = g("s", "1").parse().unwrap_or(1.0);
            let m = crate::engine::theme::theme_col(&g("t", "camo"), w, hh, &g("c1", "#ff2030"), &g("c2", "#2040ff"), &g("c3", "#20c060"), sc, None);
            Ok(rj(200, json!(m.iter().map(|x| x.round() as i32).collect::<Vec<_>>())))
        }
        "/api/open-exports" => {
            let ex = app.paths.exports_dir();
            let mut d = match q.get("dir") {
                Some(s) if !s.is_empty() => ex.join(safe_name(s)),
                _ => ex.clone(),
            };
            if !d.is_dir() {
                d = ex;
            }
            open_folder(&d);
            Ok(rj(200, json!({"ok": true})))
        }
        _ if p.starts_with("/fonts/") => match app.font(&unquote(&p[7..])) {
            Some(b) => Ok(rb(200, b.to_vec(), "font/otf")),
            None => Ok(err(404, "introuvable")),
        },
        _ => Ok(err(404, "introuvable")),
    }
}

fn open_folder(d: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("explorer").arg(d).creation_flags(0x0800_0000).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("xdg-open").arg(d).spawn();
    }
}

// ------------------------------------------------------------------ musique du PC (Windows)
const NP_PS: &str = r#"
$ErrorActionPreference='SilentlyContinue'
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$g=([System.WindowsRuntimeSystemExtensions].GetMethods()|?{$_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'})[0]
function Aw($t,$r){$x=$g.MakeGenericMethod($r).Invoke($null,@($t));$x.Wait(-1)|Out-Null;$x.Result}
[Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager,Windows.Media.Control,ContentType=WindowsRuntime]|Out-Null
$m=Aw ([Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager]::RequestAsync()) ([Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager])
while($true){
 $o=@{}
 try{$s=$m.GetCurrentSession();if($s){$p=Aw ($s.TryGetMediaPropertiesAsync()) ([Windows.Media.Control.GlobalSystemMediaTransportControlsSessionMediaProperties]);
  $o=@{title=$p.Title;artist=$p.Artist;app=$s.SourceAppUserModelId;status=[string]$s.GetPlaybackInfo().PlaybackStatus}}}catch{}
 [Console]::Out.WriteLine(($o|ConvertTo-Json -Compress));[Console]::Out.Flush();Start-Sleep -Milliseconds 1500}
"#;

#[cfg(windows)]
fn now_playing(app: &App) -> Value {
    use std::io::BufRead;
    use std::os::windows::process::CommandExt;
    let mut np = app.np.lock().unwrap();
    let alive = np.child.as_mut().map(|c| matches!(c.try_wait(), Ok(None))).unwrap_or(false);
    if !alive {
        if np.started.map(|t| t.elapsed() < Duration::from_secs(20)).unwrap_or(false) {
            return np.last.lock().unwrap().clone();
        }
        np.started = Some(Instant::now());
        let child = std::process::Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", NP_PS])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .stdin(std::process::Stdio::null())
            .creation_flags(0x0800_0000)
            .spawn();
        match child {
            Ok(mut c) => {
                if let Some(out) = c.stdout.take() {
                    let last = np.last.clone();
                    std::thread::spawn(move || {
                        for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                            let t = line.trim();
                            if let Ok(v) = serde_json::from_str::<Value>(if t.is_empty() { "{}" } else { t }) {
                                *last.lock().unwrap() = v;
                            }
                        }
                    });
                }
                np.child = Some(c);
            }
            Err(_) => np.child = None,
        }
    }
    let v = np.last.lock().unwrap().clone();
    v
}
#[cfg(not(windows))]
fn now_playing(_: &App) -> Value {
    json!({})
}

pub fn stop_now_playing(app: &App) {
    if let Some(mut c) = app.np.lock().unwrap().child.take() {
        let _ = c.kill();
    }
}

#[cfg(windows)]
fn media_key(k: &str) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, KEYEVENTF_KEYUP};
    let vk: u8 = match k {
        "play" => 0xB3,
        "next" => 0xB0,
        "prev" => 0xB1,
        _ => return false,
    };
    unsafe {
        keybd_event(vk, 0, 0, 0);
        keybd_event(vk, 0, KEYEVENTF_KEYUP, 0);
    }
    true
}
#[cfg(not(windows))]
fn media_key(_: &str) -> bool {
    false
}

// ------------------------------------------------------------------ aperçu des formes (96 px)
fn thumb(app: &App, path: &Path) -> Option<Vec<u8>> {
    let key = (path.to_path_buf(), mtime(path));
    if let Some(b) = app.thumbs.lock().unwrap().get(&key) {
        return Some(b.clone());
    }
    let data = std::fs::read(path).ok()?;
    let (mut v, f) = meshio::load_mesh(&data, &path.to_string_lossy()).ok()?;
    let mut mn = [f64::MAX; 3];
    let mut mx = [f64::MIN; 3];
    for p in &v {
        for k in 0..3 {
            mn[k] = mn[k].min(p[k]);
            mx[k] = mx[k].max(p[k]);
        }
    }
    let mut m = 0f64;
    for p in v.iter_mut() {
        for k in 0..3 {
            p[k] -= (mn[k] + mx[k]) / 2.0;
            m = m.max(p[k].abs());
        }
    }
    if m == 0.0 {
        m = 1.0;
    }
    let (a, b) = (0.6f64, -0.45f64);
    let ry = [[a.cos(), 0.0, a.sin()], [0.0, 1.0, 0.0], [-a.sin(), 0.0, a.cos()]];
    let rx = [[1.0, 0.0, 0.0], [0.0, b.cos(), -b.sin()], [0.0, b.sin(), b.cos()]];
    let r = crate::engine::toy::mm(&rx, &ry);
    let w: Vec<[f64; 3]> = v.iter().map(|p| crate::engine::toy::mv(&r, [p[0] / m, p[1] / m, p[2] / m])).collect();
    let s = 96usize;
    let mut im = Rgba::new(s, s);
    let ln = {
        let l = [0.3f64, 0.5, 0.8];
        let n = (l[0] * l[0] + l[1] * l[1] + l[2] * l[2]).sqrt();
        [l[0] / n, l[1] / n, l[2] / n]
    };
    let mut order: Vec<(f64, usize)> = f.iter().enumerate().map(|(i, t)| ((w[t[0]][2] + w[t[1]][2] + w[t[2]][2]) / 3.0, i)).collect();
    order.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let sf = s as f64;
    for (_, i) in order {
        let t = f[i];
        let (p0, p1, p2) = (w[t[0]], w[t[1]], w[t[2]]);
        let n = crate::engine::toy::cross(crate::engine::toy::sub(p1, p0), crate::engine::toy::sub(p2, p0));
        let nl = crate::engine::toy::norm(n) + 1e-12;
        let l = ((n[0] * ln[0] + n[1] * ln[1] + n[2] * ln[2]) / nl).abs();
        let c = (70.0 + 170.0 * l) as i64;
        let col = [c.clamp(0, 255) as u8, ((c as f64 * 0.82) as i64).clamp(0, 255) as u8, ((c as f64 * 0.45) as i64).clamp(0, 255) as u8];
        let pts: Vec<(f64, f64)> = [p0, p1, p2].iter().map(|p| (sf / 2.0 + p[0] * sf * 0.44, sf / 2.0 - p[1] * sf * 0.44)).collect();
        let mut mask = vec![false; s * s];
        crate::engine::img::fill_polygon(&mut mask, s, s, &pts);
        for (k, &on) in mask.iter().enumerate() {
            if on {
                im.data[k * 4..k * 4 + 4].copy_from_slice(&[col[0], col[1], col[2], 255]);
            }
        }
    }
    let png = im.png();
    app.thumbs.lock().unwrap().insert(key, png.clone());
    Some(png)
}

// ------------------------------------------------------------------ projets (.l1w)
fn write_project(app: &App, dst: &Path, pj: &mut Value) -> Result<(), E> {
    let thumb = datauri(pj.get("thumb"));
    if let Some(o) = pj.as_object_mut() {
        o.remove("thumb");
    }
    let (data, name, objects, image) = {
        let st = app.st.lock().unwrap();
        (st.data.clone(), st.name.clone(), st.objects.clone(), st.image.clone())
    };
    let data = data.ok_or_else(|| E::Forge("Importe d'abord une arme.".into()))?;
    let tmp = dst.with_extension("l1w.tmp");
    {
        let f = std::fs::File::create(&tmp)?;
        let mut z = zip::ZipWriter::new(f);
        let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        z.start_file(format!("replace/{}", basename(&name)), o)?;
        z.write_all(&data)?;
        if let Some(obs) = pj.get("objects").and_then(|x| x.as_array()) {
            for ob in obs {
                let oid = match ob.get("id") {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Number(n)) => n.to_string(),
                    _ => String::new(),
                };
                if oid.is_empty() {
                    continue;
                }
                let src = if let Some(rest) = oid.strip_prefix("lib:") { Some(app.paths.myshapes.join(basename(rest))) } else { objects.get(&oid).cloned() };
                if let Some(src) = src {
                    if src.is_file() {
                        let ext = src.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
                        z.start_file(format!("objets/{}{}", safe_name(&oid.replace(':', "_")), ext), o)?;
                        z.write_all(&std::fs::read(&src)?)?;
                    }
                }
            }
        }
        let theme_img = pj.get("form").and_then(|f| f.get("skTheme")).and_then(|x| x.as_str()) == Some("image");
        if let Some(ip) = image {
            if theme_img && ip.is_file() {
                z.start_file("skin.img", o)?;
                z.write_all(&std::fs::read(&ip)?)?;
            }
        }
        if let Some(t) = thumb {
            z.start_file("apercu.jpg", o)?;
            z.write_all(&t)?;
        }
        z.start_file("projet.json", o)?;
        z.write_all(&serde_json::to_vec(pj)?)?;
        z.finish()?;
    }
    std::fs::rename(&tmp, dst).or_else(|_| {
        let _ = std::fs::remove_file(dst);
        std::fs::rename(&tmp, dst)
    })?;
    Ok(())
}

fn describe_models(ds: &[forge::Drawable]) -> Vec<Value> {
    ds.iter()
        .map(|d| {
            let mut m = match forge::describe(&d.bytes) {
                Ok(v) => v,
                Err(e) => json!({"parts": [], "bbox": null, "error": e.0}),
            };
            m["name"] = json!(d.name);
            m
        })
        .collect()
}

// ------------------------------------------------------------------ POST
fn post(app: &App, p: &str, q: &HashMap<String, String>, h: &HeaderMap, body: &[u8]) -> RR {
    let fname = |d: &str| unquote(&hdr(h, "X-Filename").unwrap_or_else(|| d.to_string()));
    match p {
        "/api/licence-activate" => {
            let txt = String::from_utf8_lossy(body).to_string();
            let key = find_key(&txt).unwrap_or_else(|| txt.trim().to_string());
            let r = licence::read_key(&key, None);
            if !r["ok"].as_bool().unwrap_or(false) {
                let reason = r.get("reason").and_then(|x| x.as_str()).filter(|s| !s.is_empty()).unwrap_or("Clé invalide.");
                return Ok(rj(400, json!({"error": reason, "code": licence::machine_code()})));
            }
            app.lic.save(&key.split_whitespace().collect::<String>());
            let mut s = app.lic_status(true);
            let url = app.webhook();
            if url.contains("webhooks") {
                let msg = format!(":key: **Licence activee** sur un PC\n{}", client_line(app));
                std::thread::spawn(move || {
                    let _ = discord_post(&url, &msg, &[]);
                });
            }
            s["contact"] = json!(app.load_cfg().get("contact").cloned().unwrap_or(json!("")));
            Ok(rj(200, s))
        }
        "/api/report-error" => {
            let j = json_body(body);
            let g = |k: &str, n: usize| -> String { j.get(k).and_then(|x| x.as_str()).unwrap_or("").chars().take(n).collect() };
            let wh = [g("src", 120), g("line", 12)].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(":");
            report_error(app, "Interface", &g("msg", 400), &format!("{}\n{}", wh, g("stack", 900)), &g("ctx", 200));
            Ok(rj(200, json!({"ok": true})))
        }
        "/api/licence-remove" => {
            app.lic.clear();
            app.lic_status(true);
            Ok(rj(200, json!({"ok": true})))
        }
        "/api/gif" => {
            let j = json_body(body);
            let delay = j.get("delay").and_then(|x| x.as_f64()).filter(|&d| d > 0.0).unwrap_or(70.0) as u32;
            let mut frames = vec![];
            for fd in j.get("frames").and_then(|x| x.as_array()).map(|a| a.as_slice()).unwrap_or(&[]) {
                let s = fd.as_str().unwrap_or("");
                let b64 = s.split_once(',').map(|x| x.1).unwrap_or(s);
                if let Some(im) = base64::engine::general_purpose::STANDARD.decode(b64.trim()).ok().and_then(|b| Rgba::decode(&b)) {
                    frames.push(im);
                }
            }
            if frames.is_empty() {
                return Ok(err(400, "Aucune image à encoder."));
            }
            match crate::engine::img::gif(&frames, delay) {
                Some(g) => Ok(rb(200, g, "image/gif")),
                None => Err(E::Other("encodage GIF impossible".into())),
            }
        }
        "/api/removebg" => {
            let key = hdr(h, "X-L1-Key").unwrap_or_default().trim().to_string();
            if key.is_empty() {
                return Ok(err(400, "Clé remove.bg manquante."));
            }
            if body.is_empty() {
                return Ok(err(400, "Aucune image reçue."));
            }
            let bnd = format!("----L1Boundary{}", rand_hex(8));
            let mut data = format!(
                "--{b}\r\nContent-Disposition: form-data; name=\"size\"\r\n\r\nauto\r\n--{b}\r\nContent-Disposition: form-data; name=\"image_file\"; filename=\"img.png\"\r\nContent-Type: image/png\r\n\r\n",
                b = bnd
            )
            .into_bytes();
            data.extend_from_slice(body);
            data.extend_from_slice(format!("\r\n--{}--\r\n", bnd).as_bytes());
            let res = ureq::post("https://api.remove.bg/v1.0/removebg")
                .set("X-Api-Key", &key)
                .set("Content-Type", &format!("multipart/form-data; boundary={}", bnd))
                .timeout(Duration::from_secs(60))
                .send_bytes(&data);
            match res {
                Ok(r) => {
                    let mut out = vec![];
                    r.into_reader().read_to_end(&mut out)?;
                    Ok(rb(200, out, "image/png"))
                }
                Err(ureq::Error::Status(code, r)) => {
                    let mut msg = "Erreur remove.bg.".to_string();
                    if let Some(j) = r.into_string().ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()) {
                        if let Some(t) = j.get("errors").and_then(|e| e.get(0)).and_then(|e| e.get("title")).and_then(|t| t.as_str()) {
                            msg = t.to_string();
                        }
                    }
                    match code {
                        401 | 403 => msg = "Clé remove.bg invalide ou refusée.".into(),
                        402 => msg = "Quota remove.bg épuisé pour ce mois.".into(),
                        429 => msg = "Trop de demandes remove.bg, réessaie dans un instant.".into(),
                        _ => {}
                    }
                    Ok(err(if [400, 401, 402, 403, 429].contains(&code) { code } else { 502 }, msg))
                }
                Err(_) => Ok(err(503, "Pas de connexion au service remove.bg. Vérifie internet.")),
            }
        }
        "/api/setcfg" => {
            let j = json_body(body);
            let mut upd = serde_json::Map::new();
            if let Some(v) = j.get("discord_webhook") {
                let wh = v.as_str().unwrap_or("").trim().to_string();
                if !wh.is_empty() && !wh.contains("discord.com/api/webhooks") && !wh.contains("discordapp.com/api/webhooks") {
                    return Ok(rj(200, json!({"ok": false, "error": "Ce lien n'est pas un webhook Discord valide."})));
                }
                upd.insert("discord_webhook".into(), json!(wh));
            }
            let ok = if upd.is_empty() { true } else { app.save_cfg(upd) };
            Ok(rj(200, json!({"ok": ok})))
        }
        "/api/discord-hold" => {
            DC_HOLD.store(now_secs() + 90, std::sync::atomic::Ordering::SeqCst);
            Ok(rj(200, json!({"ok": true})))
        }
        "/api/discord" => {
            let _busy = DcGuard::new();
            let j = json_body(body);
            let dec = |k: &str| -> Result<Vec<u8>, ()> {
                match j.get(k).and_then(|x| x.as_str()) {
                    Some(s) if !s.is_empty() => base64::engine::general_purpose::STANDARD.decode(s).map_err(|_| ()),
                    _ => Ok(vec![]),
                }
            };
            let (rpf_b, gif_b, img_b) = match (dec("rpf"), dec("gif"), dec("img")) {
                (Ok(a), Ok(b), Ok(c)) => (a, b, c),
                _ => return Ok(rj(200, json!({"ok": false, "error": "donnees illisibles"}))),
            };
            // replace gardée par le serveur à l'export
            if let Some(pid) = j.get("pid").and_then(|x| x.as_str()) {
                let p = dc_pend().lock().unwrap().remove(pid);
                return Ok(rj(200, match p {
                    None => json!({"ok": true, "already": true}),
                    Some(p) => discord_send(&p.url, &p.who, &p.name, &p.ext, &p.data, &gif_b, &img_b),
                }));
            }
            let url = app.webhook();
            if url.is_empty() || !url.contains("webhooks") {
                return Ok(rj(200, json!({"skip": true})));
            }
            let name: String = j.get("name").and_then(|x| x.as_str()).unwrap_or("Arme").trim().chars().take(80).collect();
            let name = if name.is_empty() { "Arme".to_string() } else { name };
            let ext = match j.get("ext").and_then(|x| x.as_str()) {
                Some("ydr") => "ydr",
                _ => "rpf",
            };
            Ok(rj(200, discord_send(&url, &client_line(app), &name, ext, &rpf_b, &gif_b, &img_b)))
        }
        "/api/open" => {
            let name = fname("replace.rpf");
            let (_, ds) = forge::open_file(body, &name)?;
            let models = describe_models(&ds);
            let default = forge::pick_main(&models);
            let mut st = app.st.lock().unwrap();
            st.data = Some(Arc::new(body.to_vec()));
            st.name = name;
            st.last = None;
            st.last_target = default.clone();
            Ok(rj(200, json!({"models": models, "default": default})))
        }
        "/api/myshape" | "/api/myshape-del" => {
            let name = basename(&fname("forme.obj"));
            if p == "/api/myshape-del" {
                let f = app.paths.myshapes.join(&name);
                if !name.is_empty() && f.is_file() {
                    let _ = std::fs::remove_file(f);
                }
                return Ok(rj(200, json!({"ok": true})));
            }
            match store_shape(app, &name, body) {
                Ok(v) => Ok(rj(200, v)),
                Err(m) => Ok(err(400, m)),
            }
        }
        "/api/myshape-zip" => {
            // un .zip plein de chaînes : on range d'abord les textures/.mtl, puis chaque modèle
            let mut z = match zip::ZipArchive::new(std::io::Cursor::new(body)) {
                Ok(z) => z,
                Err(_) => return Ok(err(400, "Ce .zip est illisible.")),
            };
            let mut items: Vec<(String, Vec<u8>)> = Vec::new();
            for i in 0..z.len() {
                let mut f = z.by_index(i)?;
                if f.is_dir() || f.size() > 200_000_000 {
                    continue;
                }
                let nm = basename(&f.name().replace('\\', "/"));
                if nm.is_empty() || nm.starts_with('.') || nm.starts_with("__MACOSX") {
                    continue;
                }
                let e = ext_of(&nm);
                if !SHAPE_EXT.contains(&e.as_str()) && ![".mtl", ".png", ".jpg", ".jpeg", ".bmp", ".tga"].contains(&e.as_str()) {
                    continue;
                }
                let mut b = Vec::new();
                f.read_to_end(&mut b)?;
                items.push((nm, b));
            }
            items.sort_by_key(|(n, _)| SHAPE_EXT.contains(&ext_of(n).as_str()));
            let (mut names, mut errs) = (Vec::new(), Vec::new());
            for (nm, b) in &items {
                match store_shape(app, nm, b) {
                    Ok(v) => {
                        if let Some(n) = v.get("name") {
                            names.push(n.clone());
                        }
                    }
                    Err(m) => errs.push(format!("{} : {}", nm, m)),
                }
            }
            Ok(rj(200, json!({"names": names, "errors": errs})))
        }
        "/api/project-save" => {
            if app.st.lock().unwrap().data.is_none() {
                return Ok(err(400, "Importe d'abord une arme."));
            }
            let mut pj = json_body(body);
            let nm = safe_name(&fname("projet"));
            let path = app.paths.projects.join(format!("{}.l1w", nm));
            write_project(app, &path, &mut pj)?;
            Ok(rj(200, json!({"name": nm})))
        }
        "/api/autosave" => {
            if app.st.lock().unwrap().data.is_none() {
                return Ok(rj(200, json!({"ok": false})));
            }
            let mut pj = json_body(body);
            let path = app.paths.autosave.clone();
            Ok(match write_project(app, &path, &mut pj) {
                Ok(_) => rj(200, json!({"ok": true})),
                Err(E::Forge(m)) | Err(E::Other(m)) => rj(200, json!({"ok": false, "error": m})),
            })
        }
        "/api/apply-update" => apply_update(app, body),
        "/api/update-install" => update_install(app),
        "/api/restart" => {
            restart_soon(app);
            Ok(rj(200, json!({"ok": true})))
        }
        "/api/project-open" => {
            let qn = basename(q.get("n").map(|s| s.as_str()).unwrap_or(""));
            let raw = if !qn.is_empty() { std::fs::read(app.paths.projects.join(format!("{}.l1w", qn)))? } else { body.to_vec() };
            let mut z = match zip::ZipArchive::new(std::io::Cursor::new(raw)) {
                Ok(z) => z,
                Err(_) => return Ok(err(400, "Ce n'est pas un projet L1 Weapon Studio (.l1w).")),
            };
            let mut s = String::new();
            z.by_name("projet.json")?.read_to_string(&mut s)?;
            let mut pj: Value = serde_json::from_str(&s)?;
            let names: Vec<String> = z.file_names().map(|s| s.to_string()).collect();
            let rep = match names.iter().find(|n| n.starts_with("replace/") && !n.ends_with('/')) {
                Some(r) => r.clone(),
                None => return Ok(err(400, "La replace manque dans le projet.")),
            };
            let mut data = vec![];
            z.by_name(&rep)?.read_to_end(&mut data)?;
            let name = basename(&rep);
            let (_, ds) = forge::open_file(&data, &name)?;
            let models = describe_models(&ds);
            let files: HashMap<String, String> = names.iter().filter(|n| n.starts_with("objets/")).map(|n| (stem(&basename(n)), n.clone())).collect();
            let mut st = app.st.lock().unwrap();
            st.data = Some(Arc::new(data));
            st.name = name.clone();
            st.last = None;
            st.masks.clear();
            if let Some(obs) = pj.get_mut("objects").and_then(|x| x.as_array_mut()) {
                for ob in obs.iter_mut() {
                    let oid = match ob.get("id") {
                        Some(Value::String(s)) => s.clone(),
                        Some(Value::Number(n)) => n.to_string(),
                        _ => String::new(),
                    };
                    if oid.is_empty() {
                        continue;
                    }
                    let zn = files.get(&safe_name(&oid.replace(':', "_"))).cloned();
                    if let Some(rest) = oid.strip_prefix("lib:") {
                        let dst = app.paths.myshapes.join(basename(rest));
                        if let Some(zn) = zn {
                            if !dst.exists() {
                                let mut b = vec![];
                                z.by_name(&zn)?.read_to_end(&mut b)?;
                                std::fs::write(&dst, b)?;
                            }
                        }
                    } else if let Some(zn) = zn {
                        let nid = format!("o{}", st.objects.len() + 1);
                        let dst = app.paths.tmp.join(format!("{}{}", nid, ext_of(&zn)));
                        let mut b = vec![];
                        z.by_name(&zn)?.read_to_end(&mut b)?;
                        std::fs::write(&dst, b)?;
                        st.objects.insert(nid.clone(), dst);
                        ob["id"] = json!(nid);
                    }
                }
            }
            if names.iter().any(|n| n == "skin.img") {
                let mut b = vec![];
                z.by_name("skin.img")?.read_to_end(&mut b)?;
                let ip = app.paths.tmp.join(format!("skin_{}.img", rand_hex(4)));
                std::fs::write(&ip, b)?;
                st.image = Some(ip);
            }
            let default = forge::pick_main(&models);
            st.last_target = default.clone();
            Ok(rj(200, json!({"models": models, "default": default, "name": name, "project": pj})))
        }
        "/api/project-del" => {
            let nm = basename(&fname(""));
            let f = app.paths.projects.join(format!("{}.l1w", nm));
            if !nm.is_empty() && f.is_file() {
                let _ = std::fs::remove_file(f);
            }
            Ok(rj(200, json!({"ok": true})))
        }
        "/api/look-save" => {
            let j = json_body(body);
            let nm = safe_name(&fname("look"));
            let base = stem(&basename(&uniq_path(&app.paths.looks, &nm, ".json").to_string_lossy()));
            std::fs::write(app.paths.looks.join(format!("{}.json", base)), serde_json::to_vec(&j)?)?;
            Ok(rj(200, json!({"name": base})))
        }
        "/api/look-del" => {
            let nm = basename(&fname(""));
            let f = app.paths.looks.join(format!("{}.json", nm));
            if !nm.is_empty() && f.is_file() {
                let _ = std::fs::remove_file(f);
            }
            Ok(rj(200, json!({"ok": true})))
        }
        "/api/myimage" => {
            let mut j = json_body(body);
            let nm = safe_name(&fname("image"));
            let png = datauri(j.get("png"));
            if let Some(o) = j.as_object_mut() {
                o.remove("png");
            }
            let png = match png {
                Some(p) if !p.is_empty() => p,
                _ => return Ok(err(400, "Image vide.")),
            };
            let base = stem(&basename(&uniq_path(&app.paths.myimages, &nm, ".json").to_string_lossy()));
            std::fs::write(app.paths.myimages.join(format!("{}.png", base)), png)?;
            std::fs::write(app.paths.myimages.join(format!("{}.json", base)), serde_json::to_vec(&j)?)?;
            Ok(rj(200, json!({"name": base})))
        }
        "/api/myimage-del" => {
            let nm = basename(&fname(""));
            for ext in [".png", ".json"] {
                let f = app.paths.myimages.join(format!("{}{}", nm, ext));
                if !nm.is_empty() && f.is_file() {
                    let _ = std::fs::remove_file(f);
                }
            }
            Ok(rj(200, json!({"ok": true})))
        }
        "/api/pack-file" => {
            let d = app.paths.exports_dir().join(safe_name(q.get("dir").map(|s| s.as_str()).unwrap_or("pack")));
            std::fs::create_dir_all(&d)?;
            let nm = safe_name(&basename(&fname("fichier")));
            std::fs::write(d.join(nm), body)?;
            Ok(rj(200, json!({"ok": true})))
        }
        "/api/media" => Ok(rj(200, json!({"ok": media_key(q.get("k").map(|s| s.as_str()).unwrap_or(""))}))),
        "/api/fivem-pick" => {
            let f = rfd::FileDialog::new()
                .set_title("Choisis le dossier ou mettre tes replaces (le dossier stream de ta ressource FiveM, ou tes mods)")
                .pick_folder()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            if f.is_empty() {
                return Ok(rj(200, json!({"folder": ""})));
            }
            let mut d = app.load_settings();
            d.insert("fivem".into(), json!(f));
            app.save_settings(&d);
            Ok(rj(200, json!({"folder": f})))
        }
        "/api/fivem-install" => {
            let folder = app.load_settings().get("fivem").and_then(|x| x.as_str()).unwrap_or("").to_string();
            if folder.is_empty() || !Path::new(&folder).is_dir() {
                return Ok(rj(400, json!({"error": "Choisis d'abord ton dossier FiveM.", "need_folder": true})));
            }
            let src = app.st.lock().unwrap().last_saved.clone();
            let src = match src {
                Some(s) if s.is_file() => s,
                _ => return Ok(err(400, "Exporte d'abord la replace.")),
            };
            let fname = src.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
            let dst = Path::new(&folder).join(&fname);
            if let Err(e) = std::fs::copy(&src, &dst) {
                return Ok(err(400, format!("Copie impossible : {}", e)));
            }
            Ok(rj(200, json!({"ok": true, "dst": dst.to_string_lossy(), "name": fname})))
        }
        "/api/fivem-clear" => {
            let mut d = app.load_settings();
            d.remove("fivem");
            app.save_settings(&d);
            Ok(rj(200, json!({"ok": true})))
        }
        "/api/ytd-decode" => {
            if body.len() < 4 || &body[..4] != b"RSC7" {
                return Ok(err(400, "Ce n'est pas un fichier .ytd de GTA."));
            }
            let mut out = vec![];
            for (nm, im) in forge::ytd_textures(body)? {
                let im = if im.w.max(im.h) > 2048 {
                    let k = 2048.0 / im.w.max(im.h) as f64;
                    im.resize_lanczos(((im.w as f64 * k).round() as usize).max(1), ((im.h as f64 * k).round() as usize).max(1))
                } else {
                    im
                };
                let png = base64::engine::general_purpose::STANDARD.encode(im.png());
                out.push(json!({"name": nm, "w": im.w, "h": im.h, "png": format!("data:image/png;base64,{}", png)}));
            }
            if out.is_empty() {
                return Ok(err(400, "Aucune texture lisible dans ce .ytd."));
            }
            Ok(rj(200, json!(out)))
        }
        "/api/ped-outfit" => {
            let d = if body.is_empty() { b"[]".to_vec() } else { body.to_vec() };
            serde_json::from_slice::<Value>(&d)?;
            std::fs::write(app.paths.userdir.join("ped_tenue.json"), d)?;
            Ok(rj(200, json!({"ok": true})))
        }
        "/api/ped" => {
            if body.len() < 4 || &body[..4] != b"glTF" {
                return Ok(err(400, "Il faut un fichier .glb (glTF binaire) exporté depuis Blender."));
            }
            std::fs::write(&app.paths.ped, body)?;
            Ok(rj(200, json!({"ok": true})))
        }
        "/api/font" => {
            let name = basename(&fname("police.ttf"));
            let ext = ext_of(&name);
            if ext != ".ttf" && ext != ".otf" {
                return Ok(err(400, "Choisis un fichier de police .ttf ou .otf (si tu as un .zip, extrais-le d'abord)."));
            }
            let safe = alnum_safe(&stem(&name), "police");
            if !glyphs::font_has_letters(body) {
                return Ok(err(400, "Cette police est illisible ou ne contient pas de lettres."));
            }
            let fnm = format!("{}{}", safe, ext);
            std::fs::write(app.paths.user_fonts.join(&fnm), body)?;
            app.fonts.lock().unwrap().remove(&fnm);
            Ok(rj(200, json!({"name": fnm})))
        }
        "/api/object" | "/api/mask" => {
            let name = fname("objet.obj");
            let is_obj = p == "/api/object";
            let mut st = app.st.lock().unwrap();
            let oid = if is_obj { format!("o{}", st.objects.len() + 1) } else { format!("m{}", st.masks.len() + 1) };
            let ext = if is_obj { ext_of(&name) } else { ".png".into() };
            let path = app.paths.tmp.join(format!("{}{}", oid, ext));
            if is_obj {
                let nf = match meshio::load_mesh(body, &name) {
                    Ok((_, f)) => f.len(),
                    Err(e) => return Ok(err(400, e.0)),
                };
                std::fs::write(&path, body)?;
                st.objects.insert(oid.clone(), path);
                if nf > 1_500_000 {
                    return Ok(err(400, format!("Objet beaucoup trop lourd ({} triangles). Allège-le avec « Décimer » dans Blender.", nf)));
                }
                return Ok(rj(200, json!({"id": oid, "triangles": nf})));
            }
            std::fs::write(&path, body)?;
            st.masks.insert(oid.clone(), path);
            Ok(rj(200, json!({"id": oid})))
        }
        "/api/image" => {
            let path = app.paths.tmp.join(format!("skin_{}.img", rand_hex(4)));
            std::fs::write(&path, body)?;
            let mut st = app.st.lock().unwrap();
            st.image = Some(path);
            st.img_cache = None;
            Ok(rj(200, json!({"ok": true})))
        }
        "/api/build" => build(app, q, body),
        _ => Ok(err(404, "introuvable")),
    }
}

fn find_key(s: &str) -> Option<String> {
    let low = s.to_uppercase();
    let i = low.find("L1WS-")?;
    let rest: String = s[i + 5..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect();
    if rest.is_empty() {
        return None;
    }
    Some(format!("{}{}", &s[i..i + 5], rest))
}

fn rand_hex(n: usize) -> String {
    let mut b = vec![0u8; n];
    let _ = getrandom::getrandom(&mut b);
    b.iter().map(|x| format!("{:02x}", x)).collect()
}

fn build(app: &App, q: &HashMap<String, String>, body: &[u8]) -> RR {
    let (data, name, image_p, mut objs, masks, cached) = {
        let st = app.st.lock().unwrap();
        match st.data.clone() {
            None => return Ok(err(400, "Importe d'abord une arme.")),
            Some(d) => (d, st.name.clone(), st.image.clone(), st.objects.clone(), st.masks.clone(), st.img_cache.clone()),
        }
    };
    let opts: Value = if body.is_empty() { json!({}) } else { serde_json::from_slice(body)? };
    for f in list_dir(&app.paths.myshapes) {
        objs.insert(format!("lib:{}", f), app.paths.myshapes.join(&f));
    }
    // image du skin (décodée une fois)
    let image: Option<Arc<Rgba>> = match &image_p {
        None => None,
        Some(p) => match cached {
            Some((cp, im)) if &cp == p => Some(im),
            _ => {
                let im = std::fs::read(p).ok().and_then(|b| Rgba::decode(&b)).map(Arc::new);
                if let Some(im) = &im {
                    app.st.lock().unwrap().img_cache = Some((p.clone(), im.clone()));
                }
                im
            }
        },
    };
    let layers = forge::load_layers(&opts, &masks);
    let font = |n: &str| app.font(n);
    let ctx = forge::Ctx { font: &font, image: image.as_deref(), objects: &objs, layers: &layers };
    let out = forge::build(&data, &name, &opts, &ctx)?;
    let target = opts.get("target").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let out_data = Arc::new(out.data);
    let mut saved = String::new();
    let mut packdir = String::new();
    let mut dc_id = String::new();
    if q.get("save").map(|s| !s.is_empty()).unwrap_or(false) {
        let en = opts.get("export_name").and_then(|x| x.as_str()).unwrap_or("");
        let base = if en.is_empty() { safe_name(&format!("{}_L1", stem(&name))) } else { safe_name(en) };
        let ext = if data.len() >= 4 && &data[..4] == b"RSC7" { ".ydr" } else { ".rpf" };
        let mut folder = app.paths.exports_dir();
        if q.get("pack").map(|s| !s.is_empty()).unwrap_or(false) {
            packdir = base.clone();
            folder = folder.join(&base);
            std::fs::create_dir_all(&folder)?;
        }
        let path = folder.join(format!("{}{}", base, ext));
        std::fs::write(&path, out_data.as_slice())?;
        saved = path.to_string_lossy().to_string();
        app.st.lock().unwrap().last_saved = Some(path);
        let url = app.webhook();
        if q.get("dc").map(|s| s == "1").unwrap_or(false) && url.contains("webhooks") {
            let pid = rand_hex(6);
            let nm: String = base.chars().take(80).collect();
            dc_pend().lock().unwrap().insert(pid.clone(), DcPend { name: nm, ext: ext.trim_start_matches('.').to_string(), data: out_data.clone(), url, who: client_line(app) });
            dc_id = pid.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(45));
                let p = dc_pend().lock().unwrap().remove(&pid);
                if let Some(p) = p {
                    let _busy = DcGuard::new();
                    let _ = discord_send(&p.url, &p.who, &p.name, &p.ext, &p.data, &[], &[]);
                }
            });
        }
    }
    {
        let mut st = app.st.lock().unwrap();
        st.last = Some(out_data.clone());
        st.last_name = name.clone();
        st.last_v += 1;
        st.last_target = target;
    }
    let reports: Vec<Value> = out.reports.iter().map(|(n, r)| json!([n, r])).collect();
    let mut r = rb(200, out_data.to_vec(), "application/octet-stream");
    r.extra = vec![
        ("X-Saved".into(), quote(&saved)),
        ("X-PackDir".into(), quote(&packdir)),
        ("X-Dc".into(), quote(&dc_id)),
        ("X-Report".into(), quote(&serde_json::to_string(&reports)?)),
        ("X-Elements".into(), quote(&serde_json::to_string(&out.info)?)),
    ];
    Ok(r)
}

// ------------------------------------------------------------------ mise à jour en 1 clic
/// Accepte un .l1up (zip) contenant le nouvel exe, ou l'exe directement.
/// Filtres de sécurité : jamais de clé privée / générateur / .key, jamais config.json, pas de chemin piégé.
fn apply_update(app: &App, raw: &[u8]) -> RR {
    let forbidden = |low: &str| ["cle_privee", "generateur", "generator", ".key"].iter().any(|k| low.contains(k));
    let mut new_exe: Option<Vec<u8>> = None;
    if raw.len() > 2 && &raw[..2] == b"MZ" {
        new_exe = Some(raw.to_vec());
    } else {
        let mut z = match zip::ZipArchive::new(std::io::Cursor::new(raw)) {
            Ok(z) => z,
            Err(_) => return Ok(err(400, "Ce n'est pas un fichier de mise a jour valide (.l1up).")),
        };
        for i in 0..z.len() {
            let mut f = z.by_index(i)?;
            let name = f.name().replace('\\', "/");
            if name.ends_with('/') {
                continue;
            }
            let mut parts: Vec<&str> = name.split('/').filter(|x| !x.is_empty() && *x != ".").collect();
            if parts.first() == Some(&"fichiers") {
                parts.remove(0);
            }
            let norm = parts.join("/");
            if norm.is_empty() || parts.contains(&"..") || norm.contains(':') {
                continue;
            }
            let low = norm.to_lowercase();
            if forbidden(&low) || low == "config.json" || low.ends_with("/config.json") {
                continue;
            }
            if parts.len() == 1 && low.ends_with(".exe") {
                let mut b = vec![];
                f.read_to_end(&mut b)?;
                if b.len() > 2 && &b[..2] == b"MZ" {
                    new_exe = Some(b);
                }
            }
        }
    }
    let new_exe = match new_exe {
        Some(b) => b,
        None => return Ok(err(400, "Aucun fichier valide dans ce fichier de mise a jour (il faut le nouvel L1WeaponStudio.exe).")),
    };
    install_exe(app, &new_exe)?;
    Ok(rj(200, json!({"ok": true, "count": 1, "restart": true})))
}

/// Remplace l'exe en cours par `new_exe` (l'ancien devient .exe.old, supprimé au prochain lancement).
fn install_exe(app: &App, new_exe: &[u8]) -> Result<(), E> {
    if new_exe.len() < 2 || &new_exe[..2] != b"MZ" {
        return Err(E::Forge("Le fichier de mise à jour n'est pas un programme valide.".into()));
    }
    let exe = &app.paths.exe;
    let old = exe.with_extension("exe.old");
    let tmp = exe.with_extension("exe.new");
    std::fs::write(&tmp, &new_exe).map_err(|e| E::Other(format!("écriture impossible dans le dossier de l'appli ({})", e)))?;
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old).map_err(|e| E::Other(format!("remplacement impossible ({})", e)))?;
    if let Err(e) = std::fs::rename(&tmp, exe) {
        let _ = std::fs::rename(&old, exe);
        return Err(E::Other(format!("remplacement impossible ({})", e)));
    }
    Ok(())
}

// ------------------------------------------------------------------ mise à jour automatique (GitHub Releases)
/// Seules les releases PUBLIÉES comptent (les brouillons / pré-versions sont ignorés) :
/// on peut donc travailler sur une MAJ sans que les clients la reçoivent.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES_API: &str = "https://api.github.com/repos/FreshL1/L1-studio/releases/latest";
const ASSET_EXE: &str = "L1WeaponStudio.exe";

/// Bloc « NOUVEAU EN VERSION N » du LISEZMOI embarqué.
fn whats_new(major: &str) -> String {
    let txt = String::from_utf8_lossy(assets::LISEZMOI);
    let head = format!("NOUVEAU EN VERSION {}", major);
    let Some(i) = txt.find(&head) else { return String::new() };
    let rest = &txt[i..];
    let end = rest[head.len()..].find("NOUVEAU EN VERSION ").map(|k| k + head.len()).unwrap_or(rest.len());
    rest[..end].trim().to_string()
}

fn version_num(v: &str) -> Vec<u64> {
    v.trim().trim_start_matches(|c| c == 'v' || c == 'V').split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty()).map(|s| s.parse().unwrap_or(0)).collect()
}
fn newer(remote: &str, local: &str) -> bool {
    let (mut a, mut b) = (version_num(remote), version_num(local));
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    a > b
}
fn local_version() -> String {
    // version de dev : on peut simuler une ancienne version pour tester la MAJ
    #[cfg(debug_assertions)]
    if let Ok(v) = std::env::var("L1_FAKE_VERSION") {
        return v;
    }
    VERSION.to_string()
}
fn updates_enabled() -> bool {
    // jamais de MAJ auto sur une version de dev (sinon elle s'écraserait pendant qu'on travaille dessus)
    if cfg!(debug_assertions) {
        return std::env::var_os("L1_FAKE_VERSION").is_some();
    }
    std::env::var_os("L1_NO_UPDATE").is_none()
}

fn http_get(url: &str, secs: u64) -> Result<ureq::Response, String> {
    ureq::get(url)
        .set("User-Agent", "L1WeaponStudio-updater")
        .set("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(secs))
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(c, _) => format!("GitHub a répondu {}", c),
            _ => "pas de connexion à GitHub".to_string(),
        })
}

/// Infos sur la dernière release publiée.
fn latest_release() -> Result<Value, String> {
    let s = http_get(RELEASES_API, 8)?.into_string().map_err(|e| e.to_string())?;
    let j: Value = serde_json::from_str(&s).map_err(|e| e.to_string())?;
    let tag = j.get("tag_name").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let assets = j.get("assets").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    let find = |n: &str| assets.iter().find(|a| a.get("name").and_then(|x| x.as_str()) == Some(n)).cloned();
    let exe = find(ASSET_EXE);
    let sha = find(&format!("{}.sha256", ASSET_EXE));
    Ok(json!({
        "tag": tag,
        "name": j.get("name").cloned().unwrap_or(json!("")),
        "notes": j.get("body").cloned().unwrap_or(json!("")),
        "page": j.get("html_url").cloned().unwrap_or(json!("")),
        "exe_url": exe.as_ref().and_then(|a| a.get("browser_download_url").cloned()).unwrap_or(json!(null)),
        "exe_size": exe.as_ref().and_then(|a| a.get("size").cloned()).unwrap_or(json!(0)),
        "sha_url": sha.as_ref().and_then(|a| a.get("browser_download_url").cloned()).unwrap_or(json!(null)),
    }))
}

fn update_check() -> Value {
    let cur = local_version();
    if !updates_enabled() {
        return json!({"current": cur, "available": false, "disabled": true});
    }
    match latest_release() {
        Ok(r) => {
            let tag = r["tag"].as_str().unwrap_or("");
            let avail = !tag.is_empty() && r["exe_url"].is_string() && newer(tag, &cur);
            json!({"current": cur, "latest": tag, "available": avail, "name": r["name"], "notes": r["notes"], "page": r["page"], "size": r["exe_size"]})
        }
        Err(e) => json!({"current": cur, "available": false, "error": e}),
    }
}

fn update_install(app: &App) -> RR {
    if !updates_enabled() {
        return Ok(err(400, "Mise à jour automatique désactivée sur cette version."));
    }
    let r = latest_release().map_err(E::Forge)?;
    let tag = r["tag"].as_str().unwrap_or("").to_string();
    if !newer(&tag, &local_version()) {
        return Ok(rj(200, json!({"ok": false, "error": "Tu as déjà la dernière version."})));
    }
    let url = match r["exe_url"].as_str() {
        Some(u) if u.starts_with("https://github.com/") || u.starts_with("https://objects.githubusercontent.com/") => u.to_string(),
        _ => return Ok(err(400, "La nouvelle version n'a pas de fichier L1WeaponStudio.exe.")),
    };
    let mut data = vec![];
    http_get(&url, 600).map_err(E::Forge)?.into_reader().take(400 * 1024 * 1024).read_to_end(&mut data)?;
    let want = r["exe_size"].as_u64().unwrap_or(0);
    if want != 0 && data.len() as u64 != want {
        return Ok(err(400, "Téléchargement incomplet, réessaie."));
    }
    // empreinte SHA-256 publiée avec la release : le fichier doit correspondre exactement
    if let Some(su) = r["sha_url"].as_str() {
        let txt = http_get(su, 30).map_err(E::Forge)?.into_string().unwrap_or_default();
        let expect = txt.split_whitespace().next().unwrap_or("").to_lowercase();
        use sha2::Digest;
        let got: String = sha2::Sha256::digest(&data).iter().map(|b| format!("{:02x}", b)).collect();
        if expect.len() != 64 || expect != got {
            return Ok(err(400, "Le fichier téléchargé est abîmé (empreinte incorrecte). Réessaie."));
        }
    }
    install_exe(app, &data)?;
    Ok(rj(200, json!({"ok": true, "version": tag, "restart": true})))
}

/// Relance l'appli (après une mise à jour).
fn restart_soon(app: &App) {
    let exe = app.paths.exe.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        let _ = std::process::Command::new(&exe).arg("--restarted").spawn();
        std::process::exit(0);
    });
}

/// Erreurs des clients envoyées sur le Discord de Fresh (1 fois par erreur, 8 max par lancement).
/// Jamais en version de dev (sauf L1_REPORT_TEST=1) pour ne pas polluer le salon.
static REPORTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
pub fn report_error(app: &App, kind: &str, msg: &str, detail: &str, ctx: &str) {
    if cfg!(debug_assertions) && std::env::var("L1_REPORT_TEST").ok().as_deref() != Some("1") {
        return;
    }
    let msg = msg.trim();
    if msg.is_empty() {
        return;
    }
    {
        let mut seen = match REPORTS.try_lock() {
            Ok(s) => s,
            Err(_) => return,
        };
        if seen.len() >= 8 || seen.iter().any(|m| m == msg) {
            return;
        }
        seen.push(msg.to_string());
    }
    let url = app.webhook();
    if !url.contains("webhooks") {
        return;
    }
    let clean = |s: &str| s.replace("```", "'''");
    let mut txt = format!(
        ":rotating_light: **Erreur ({})** · L1 Weapon Studio v{}\n{}\n{}```\n{}\n{}\n```",
        kind,
        VERSION,
        client_line(app),
        if ctx.trim().is_empty() { String::new() } else { format!(":pushpin: {}\n", clean(ctx.trim())) },
        clean(msg),
        clean(detail.trim())
    );
    if txt.chars().count() > 1950 {
        txt = txt.chars().take(1940).collect::<String>() + "\n```";
    }
    let _ = discord_post(&url, &txt, &[]);
}

/// Plantage du moteur (panic Rust) : signalé sur Discord avant de continuer.
pub fn install_crash_report(app: std::sync::Arc<App>) {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = if let Some(s) = info.payload().downcast_ref::<&str>() {
            s.to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "plantage".to_string()
        };
        let at = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        report_error(&app, "Moteur", &msg, &at, "");
        prev(info);
    }));
}
/// « Client : Nom · cle n° xxxxxx · PC ABCDE-FGHIJ (liee / NON liee) » pour les messages Discord.
fn client_line(app: &App) -> String {
    let l = app.lic.status();
    let g = |k: &str| l.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let name = g("name");
    let name = if name.trim().is_empty() { "(sans nom)".to_string() } else { name.replace('*', "").replace('`', "") };
    let bound = l.get("bound").and_then(|x| x.as_bool()).unwrap_or(false);
    format!(
        ":bust_in_silhouette: Client : **{}** · cle n° `{}` · PC `{}`{}",
        name,
        if g("id").is_empty() { "?".to_string() } else { g("id") },
        licence::machine_code(),
        if bound { "" } else { " · :warning: cle non liee a un PC" }
    )
}

/// Clés bloquées à distance : revoked.txt sur GitHub, relu au lancement puis toutes les 2 h.
/// Copie gardée sur le PC : couper internet ne débloque pas une clé.
fn watch_revoked(cache: PathBuf) {
    if let Ok(t) = std::fs::read_to_string(&cache) {
        licence::set_revoked(licence::parse_revoked(&t));
    }
    let url = std::env::var("L1_REVOKED_URL")
        .ok()
        .filter(|u| cfg!(debug_assertions) && !u.is_empty())
        .unwrap_or_else(|| "https://raw.githubusercontent.com/FreshL1/L1-studio/main/revoked.txt".to_string());
    std::thread::spawn(move || loop {
        match ureq::get(&format!("{}?t={}", url, rand_hex(4))).set("User-Agent", "L1WeaponStudio").timeout(Duration::from_secs(15)).call() {
            Ok(r) => {
                if let Ok(t) = r.into_string() {
                    licence::set_revoked(licence::parse_revoked(&t));
                    let _ = std::fs::write(&cache, t);
                }
            }
            Err(ureq::Error::Status(404, _)) => {
                licence::set_revoked(Vec::new());
                let _ = std::fs::remove_file(&cache);
            }
            Err(_) => {}
        }
        std::thread::sleep(Duration::from_secs(2 * 3600));
    });
}
/// Logo L1 sur le bureau : la MAJ remplace l'exe au même endroit, donc Windows garde
/// l'ancienne icône en cache -> on la rafraîchit. Au 1er lancement, raccourci sur le
/// bureau (sauf si l'exe y est déjà). Jamais en debug.
fn desktop_icon(app: &App, updated: bool) {
    #[cfg(all(windows, not(debug_assertions)))]
    {
        use std::os::windows::process::CommandExt;
        const NO_WINDOW: u32 = 0x0800_0000;
        let mark = app.paths.userdir.join("bureau_v103.ok");
        let first = !mark.exists();
        if !updated && !first {
            return;
        }
        let _ = std::fs::write(&mark, b"1");
        let exe = app.paths.exe.to_string_lossy().replace('\'', "''");
        let ps = format!(
            "$d=[Environment]::GetFolderPath('Desktop');$e='{exe}';\
             if({first} -and ((Split-Path $e) -ne $d)){{$s=(New-Object -ComObject WScript.Shell).CreateShortcut((Join-Path $d 'L1 Weapon Studio.lnk'));\
             $s.TargetPath=$e;$s.WorkingDirectory=(Split-Path $e);$s.IconLocation=$e+',0';$s.Description='L1 Weapon Studio';$s.Save()}};\
             try{{Add-Type -Namespace L1 -Name S -MemberDefinition '[DllImport(\"shell32.dll\",CharSet=CharSet.Unicode)] public static extern void SHChangeNotify(int e,uint f,string a,IntPtr b);';\
             [L1.S]::SHChangeNotify(0x2000,5,$e,[IntPtr]::Zero);\
             Get-ChildItem $d -Filter *.lnk|%{{[L1.S]::SHChangeNotify(0x2000,5,$_.FullName,[IntPtr]::Zero)}};\
             [L1.S]::SHChangeNotify(0x08000000,0,$null,[IntPtr]::Zero)}}catch{{}};\
             ie4uinit.exe -show",
            exe = exe,
            first = if first { "$true" } else { "$false" }
        );
        let _ = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-EncodedCommand", &base64::engine::general_purpose::STANDARD.encode(ps.encode_utf16().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>())])
            .creation_flags(NO_WINDOW)
            .spawn();
    }
    #[cfg(not(all(windows, not(debug_assertions))))]
    let _ = (app, updated);
}

/// Au démarrage : supprime l'ancien exe laissé par une mise à jour.
pub fn cleanup_old(app: &App) {
    let old = app.paths.exe.with_extension("exe.old");
    if old.exists() {
        app.just_updated.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    desktop_icon(app, old.exists());
    watch_revoked(app.paths.userdir.join("cles_bloquees.txt"));
    for _ in 0..10 {
        if !old.exists() || std::fs::remove_file(&old).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    let _ = SystemTime::now();
}
