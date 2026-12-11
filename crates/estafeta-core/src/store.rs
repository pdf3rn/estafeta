//! Guardado del espacio de trabajo en un archivo JSON local.

use std::path::{Path, PathBuf};

use crate::model::Workspace;

/// Carpeta de datos de la app (p. ej. ~/.local/share/estafeta en Linux).
/// Se puede cambiar con la variable de entorno ESTAFETA_DATA_DIR.
pub fn data_dir() -> PathBuf {
    if let Ok(d) = std::env::var("ESTAFETA_DATA_DIR") {
        return PathBuf::from(d);
    }
    directories::ProjectDirs::from("dev", "estafeta", "estafeta")
        .map(|p| p.data_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from(".estafeta"))
}

pub fn workspace_path() -> PathBuf {
    data_dir().join("workspace.json")
}

pub fn load(path: &Path) -> std::io::Result<Workspace> {
    match std::fs::read_to_string(path) {
        Ok(s) => serde_json::from_str(&s).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Workspace::default()),
        Err(e) => Err(e),
    }
}

/// Escritura atómica: primero a un .tmp y después se renombra.
pub fn save(path: &Path, ws: &Workspace) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    let data = serde_json::to_vec_pretty(ws).map_err(std::io::Error::other)?;
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}
