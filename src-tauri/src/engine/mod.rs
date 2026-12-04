//! Moteur L1 Weapon Studio (port Rust de engine/*.py).
pub mod drawn;
pub mod dxt;
pub mod forge;
pub mod glyphs;
pub mod hashes;
pub mod img;
pub mod licence;
pub mod meshio;
pub mod rpf;
pub mod shapes;
pub mod theme;
pub mod toy;
pub mod ydr;

use std::fmt;

/// Erreur « métier » : son message est montré tel quel à l'utilisateur.
#[derive(Debug, Clone)]
pub struct ForgeError(pub String);

impl fmt::Display for ForgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ForgeError {}

pub type FResult<T> = Result<T, ForgeError>;

pub fn ferr<T>(msg: impl Into<String>) -> FResult<T> {
    Err(ForgeError(msg.into()))
}

/// Lecture hors limites d'un fichier abîmé : message générique.
pub fn bad() -> ForgeError {
    ForgeError("Fichier illisible ou abîmé (lecture hors limites).".into())
}
