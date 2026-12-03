//! Licences L1 Weapon Studio (port de licence.py).
//! Une clé = infos (client, fin, PC autorisé) + signature Ed25519. L'appli ne contient que la clé PUBLIQUE.
use base64::Engine;
use chrono::{Duration, Local, NaiveDate, TimeZone, Utc};
use ed25519_dalek::{Signature, VerifyingKey};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::path::PathBuf;

const PREFIX: &str = "L1WS-";
const PUBLIC_KEY: &str = "04a073add10a50f147ae8eb813e509c7ebd6a2dc929b1b7c513e2fdb02e0453c";

fn epoch() -> NaiveDate {
    NaiveDate::from_ymd_opt(2024, 1, 1).unwrap()
}
fn epoch_dt() -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap()
}
fn now_min() -> i64 {
    (Utc::now() - epoch_dt()).num_seconds().div_euclid(60)
}
fn today() -> NaiveDate {
    Local::now().date_naive()
}

fn b32(data: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut out = String::new();
    let mut buf: u64 = 0;
    let mut bits = 0;
    for &b in data {
        buf = (buf << 8) | b as u64;
        bits += 8;
        while bits >= 5 {
            out.push(A[((buf >> (bits - 5)) & 31) as usize] as char);
            bits -= 5;
        }
    }
    if bits > 0 {
        out.push(A[((buf << (5 - bits)) & 31) as usize] as char);
    }
    out
}

#[cfg(windows)]
fn machine_guid() -> String {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY};
    winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(r"SOFTWARE\Microsoft\Cryptography", KEY_READ | KEY_WOW64_64KEY)
        .and_then(|k| k.get_value::<String, _>("MachineGuid"))
        .unwrap_or_default()
}
#[cfg(not(windows))]
fn machine_guid() -> String {
    std::fs::read_to_string("/etc/machine-id").map(|s| s.trim().to_string()).unwrap_or_default()
}

/// Code PC lisible (10 caractères) : le client l'envoie pour une clé liée à son PC.
pub fn machine_code() -> String {
    let h = Sha256::digest(format!("L1WS|{}", machine_guid()).as_bytes());
    let c: String = b32(&h).chars().take(10).collect();
    format!("{}-{}", &c[..5], &c[5..])
}

fn bind(code: &str) -> [u8; 6] {
    let code = code.trim().to_uppercase().replace(' ', "");
    if code.is_empty() {
        return [0; 6];
    }
    let h = Sha256::digest(format!("bind|{}", code).as_bytes());
    h[..6].try_into().unwrap()
}

fn verify(payload: &[u8], sig: &[u8]) -> bool {
    let pk: [u8; 32] = match hex32(PUBLIC_KEY) {
        Some(p) => p,
        None => return false,
    };
    let vk = match VerifyingKey::from_bytes(&pk) {
        Ok(v) => v,
        Err(_) => return false,
    };
    let sig: [u8; 64] = match sig.try_into() {
        Ok(s) => s,
        Err(_) => return false,
    };
    vk.verify_strict(payload, &Signature::from_bytes(&sig)).is_ok() || {
        use ed25519_dalek::Verifier;
        vk.verify(payload, &Signature::from_bytes(&sig)).is_ok()
    }
}

fn hex32(s: &str) -> Option<[u8; 32]> {
    let v: Vec<u8> = (0..32).map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16)).collect::<Result<_, _>>().ok()?;
    v.try_into().ok()
}

fn res(ok: bool, reason: Option<&str>, info: &Map<String, Value>) -> Value {
    let mut m = info.clone();
    m.insert("ok".into(), json!(ok));
    if let Some(r) = reason {
        m.insert("reason".into(), json!(r));
    }
    Value::Object(m)
}

// ------------------------------------------------------------------ clés bloquées à distance
// Liste des n° de clé bloqués (revoked.txt sur GitHub, gardée en copie sur le PC).
static REVOKED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Lit un revoked.txt : un n° de clé (6 caractères hexa) par ligne, « # » = commentaire.
pub fn parse_revoked(txt: &str) -> Vec<String> {
    txt.lines()
        .filter_map(|l| l.split('#').next())
        .filter_map(|l| l.split_whitespace().next())
        .map(|t| t.to_lowercase())
        .filter(|t| t.len() == 6 && t.chars().all(|c| c.is_ascii_hexdigit()))
        .collect()
}
pub fn set_revoked(ids: Vec<String>) {
    *REVOKED.lock().unwrap() = ids;
}
fn is_revoked(id: &str) -> bool {
    !id.is_empty() && REVOKED.lock().unwrap().iter().any(|r| r == &id.to_lowercase())
}

/// Vérifie une clé. Renvoie {ok, reason, name, plan, issued, expires, …}.
pub fn read_key(key: &str, day: Option<NaiveDate>) -> Value {
    let mut r = read_key_raw(key, day);
    let id = r.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
    if r["ok"].as_bool().unwrap_or(false) && is_revoked(&id) {
        r["ok"] = json!(false);
        r["revoked"] = json!(true);
        r["reason"] = json!("Cette licence a été désactivée. Contacte L1 sur Discord : .gg/l1market");
    }
    r
}

fn read_key_raw(key: &str, day: Option<NaiveDate>) -> Value {
    let k: String = key.split_whitespace().collect();
    if !k.to_uppercase().starts_with(PREFIX) {
        return json!({"ok": false, "reason": "Ce n'est pas une clé L1 Weapon Studio."});
    }
    let b = k[PREFIX.len()..].trim_end_matches('=');
    let raw = match base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(b) {
        Ok(r) => r,
        Err(_) => return json!({"ok": false, "reason": "Clé incomplète : recopie-la en entier."}),
    };
    if raw.len() < 16 + 64 {
        return json!({"ok": false, "reason": "Clé incomplète : recopie-la en entier."});
    }
    let (payload, sig) = raw.split_at(raw.len() - 64);
    if !verify(payload, sig) {
        return json!({"ok": false, "reason": "Clé invalide."});
    }
    let my_bind = bind(&machine_code());
    let u32at = |o: usize| u32::from_le_bytes(payload[o..o + 4].try_into().unwrap()) as i64;
    let u16at = |o: usize| u16::from_le_bytes(payload[o..o + 2].try_into().unwrap()) as i64;
    let name_at = |o: usize| -> String {
        let n = *payload.get(o).unwrap_or(&0) as usize;
        String::from_utf8_lossy(payload.get(o + 1..(o + 1 + n).min(payload.len())).unwrap_or(&[])).into_owned()
    };
    let hexs = |s: &[u8]| s.iter().map(|b| format!("{:02x}", b)).collect::<String>();
    let mut info = Map::new();
    if payload[0] == 2 {
        if payload.len() < 20 {
            return json!({"ok": false, "reason": "Clé invalide."});
        }
        let pl = payload[1];
        let (iss, exp) = (u32at(2), u32at(6));
        let bd = &payload[10..16];
        let fmt = |m: i64| (epoch_dt() + Duration::minutes(m)).with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string();
        info.insert("name".into(), json!(name_at(19)));
        info.insert("plan".into(), json!(if pl != 0 { "pro" } else { "standard" }));
        info.insert("issued".into(), json!(fmt(iss)));
        info.insert("id".into(), json!(hexs(&payload[16..19])));
        info.insert("expires".into(), if exp != 0 { json!(fmt(exp)) } else { Value::Null });
        let bound = bd != [0u8; 6];
        info.insert("bound".into(), json!(bound));
        if bound && bd != my_bind {
            return res(false, Some("Cette clé est liée à un autre PC."), &info);
        }
        let left = exp - now_min();
        if exp != 0 && left < 0 {
            info.insert("expired".into(), json!(true));
            return res(false, Some("Ta licence de test a expiré."), &info);
        }
        if exp != 0 {
            info.insert("seconds_left".into(), json!((left * 60).max(0)));
        }
        return res(true, None, &info);
    }
    if payload.len() < 16 {
        return json!({"ok": false, "reason": "Clé invalide."});
    }
    let pl = payload[1];
    let (iss, exp) = (u16at(2), u16at(4));
    let bd = &payload[6..12];
    let day_str = |d: i64| (epoch() + Duration::days(d)).format("%Y-%m-%d").to_string();
    info.insert("name".into(), json!(name_at(15)));
    info.insert("plan".into(), json!(if pl != 0 { "pro" } else { "standard" }));
    info.insert("issued".into(), json!(day_str(iss)));
    info.insert("id".into(), json!(hexs(&payload[12..15])));
    info.insert("expires".into(), if exp != 0 { json!(day_str(exp)) } else { Value::Null });
    let bound = bd != [0u8; 6];
    info.insert("bound".into(), json!(bound));
    if bound && bd != my_bind {
        return res(false, Some("Cette clé est liée à un autre PC."), &info);
    }
    let t = day.unwrap_or_else(today);
    let since = (t - epoch()).num_days();
    if exp != 0 && since > exp {
        info.insert("expired".into(), json!(true));
        let r = format!("Ta licence a expiré le {}.", (epoch() + Duration::days(exp)).format("%d/%m/%Y"));
        return res(false, Some(&r), &info);
    }
    if exp != 0 {
        info.insert("days_left".into(), json!(exp - since));
        info.insert("seconds_left".into(), json!((exp - since) * 86400));
    }
    res(true, None, &info)
}

/// Licence enregistrée sur le PC (%APPDATA%\L1 Weapon Studio\licence.json).
pub struct Store {
    path: PathBuf,
}

impl Store {
    pub fn new(folder: &std::path::Path) -> Store {
        Store { path: folder.join("licence.json") }
    }
    fn load(&self) -> Map<String, Value> {
        std::fs::read(&self.path).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default()
    }
    fn write(&self, d: &Map<String, Value>) {
        let _ = std::fs::write(&self.path, serde_json::to_vec(d).unwrap_or_default());
    }
    pub fn save(&self, key: &str) {
        let mut d = self.load();
        d.insert("key".into(), json!(key));
        let seen = d.get("seen").and_then(|s| s.as_str()).unwrap_or("").to_string();
        let t = today().format("%Y-%m-%d").to_string();
        d.insert("seen".into(), json!(if seen > t { seen } else { t }));
        self.write(&d);
    }
    pub fn clear(&self) {
        let _ = std::fs::remove_file(&self.path);
    }
    pub fn status(&self) -> Value {
        let mut d = self.load();
        let key = d.get("key").and_then(|k| k.as_str()).unwrap_or("").to_string();
        if key.is_empty() {
            return json!({"ok": false, "reason": "", "code": machine_code()});
        }
        let t = today();
        let ts = t.format("%Y-%m-%d").to_string();
        let seen = d.get("seen").and_then(|s| s.as_str()).unwrap_or("").to_string();
        // PC remis à une date passée pour prolonger une licence limitée
        if !seen.is_empty() && ts < seen {
            if let Ok(sd) = NaiveDate::parse_from_str(&seen, "%Y-%m-%d") {
                if (sd - t).num_days() > 1 {
                    let r = read_key(&key, None);
                    if r.get("expires").map(|e| !e.is_null()).unwrap_or(false) {
                        return json!({"ok": false, "reason": "La date de ton PC est incorrecte : remets-la à l'heure.", "code": machine_code()});
                    }
                }
            }
        }
        let mut r = read_key(&key, Some(t));
        if let Some(o) = r.as_object_mut() {
            o.insert("code".into(), json!(machine_code()));
        }
        if r["ok"].as_bool().unwrap_or(false) && ts > seen {
            d.insert("seen".into(), json!(ts));
            self.write(&d);
        }
        r
    }
}
