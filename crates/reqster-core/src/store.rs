//! Guardado del espacio de trabajo en un archivo JSON local.
//!
//! - Se escribe de forma atómica (archivo temporal, fsync y renombrar), así un
//!   corte de luz no deja el archivo a medias.
//! - Antes de pisar el archivo se guarda una copia de respaldo en `respaldos/`,
//!   como mucho una cada [`BACKUP_EVERY`], y se conservan las [`BACKUPS_KEPT`]
//!   más nuevas.
//! - Si al abrir el archivo está dañado, no se pisa: se le cambia el nombre y se
//!   usa el respaldo válido más nuevo.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::model::Workspace;

/// Cada cuánto, como mucho, se guarda un respaldo nuevo.
pub const BACKUP_EVERY: Duration = Duration::from_secs(10 * 60);
/// Cuántos respaldos se conservan.
pub const BACKUPS_KEPT: usize = 20;

/// Carpeta de datos de la app (p. ej. ~/.local/share/reqster en Linux).
/// Se puede cambiar con la variable de entorno REQSTER_DATA_DIR.
pub fn data_dir() -> PathBuf {
    if let Ok(d) = std::env::var("REQSTER_DATA_DIR") {
        return PathBuf::from(d);
    }
    directories::ProjectDirs::from("dev", "reqster", "reqster")
        .map(|p| p.data_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from(".reqster"))
}

/// Archivo del espacio de trabajo activo («Personal» si no hay otro).
pub fn workspace_path() -> PathBuf {
    crate::espacios::load_index().active().workspace_file()
}

/// Carpeta de respaldos junto al archivo del espacio de trabajo.
pub fn backup_dir(path: &Path) -> PathBuf {
    path.parent().unwrap_or(Path::new(".")).join("respaldos")
}

fn parse(s: &str) -> std::io::Result<Workspace> {
    let mut ws: Workspace =
        serde_json::from_str(s).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    ws.ensure_unique_ids();
    Ok(ws)
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Lee el espacio de trabajo. Si no existe, devuelve uno vacío.
pub fn load(path: &Path) -> std::io::Result<Workspace> {
    match std::fs::read_to_string(path) {
        Ok(s) => parse(&s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Workspace::default()),
        Err(e) => Err(e),
    }
}

/// Resultado de abrir el espacio de trabajo con recuperación.
#[derive(Debug)]
pub struct Loaded {
    pub workspace: Workspace,
    /// Aviso para mostrar al usuario si hubo que recuperar algo.
    pub notice: Option<String>,
    /// Si es falso, no conviene guardar encima (el archivo no se pudo leer ni
    /// apartar); la app trabaja solo en memoria.
    pub writable: bool,
}

/// Lee el espacio de trabajo y, si el archivo está dañado, lo aparta con otro
/// nombre y usa el respaldo válido más nuevo.
pub fn load_or_recover(path: &Path) -> Loaded {
    let text = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Loaded { workspace: Workspace::default(), notice: None, writable: true };
        }
        Err(e) => {
            // No es un problema del contenido (permisos, disco): no tocar nada.
            return Loaded {
                workspace: Workspace::default(),
                notice: Some(format!(
                    "No se pudo leer {}: {e}. Los cambios de esta sesión no se van a guardar.",
                    path.display()
                )),
                writable: false,
            };
        }
    };
    let err = match parse(&text) {
        Ok(ws) => return Loaded { workspace: ws, notice: None, writable: true },
        Err(e) => e,
    };

    // Archivo dañado: se aparta para no perderlo.
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let aside = path.with_file_name(format!("workspace.danado-{stamp}.json"));
    let moved = std::fs::rename(path, &aside).is_ok();
    let kept = if moved {
        format!("El archivo dañado quedó como {}.", file_name(&aside))
    } else {
        "No se pudo apartar el archivo dañado, así que los cambios de esta sesión no se van a guardar."
            .to_string()
    };

    for b in list_backups(path) {
        if let Ok(ws) = std::fs::read_to_string(&b).and_then(|s| parse(&s)) {
            return Loaded {
                workspace: ws,
                notice: Some(format!(
                    "El archivo de datos estaba dañado ({err}). Se recuperó el respaldo {}. {kept}",
                    file_name(&b)
                )),
                writable: moved,
            };
        }
    }
    Loaded {
        workspace: Workspace::default(),
        notice: Some(format!("El archivo de datos estaba dañado ({err}) y no había respaldos. {kept}")),
        writable: moved,
    }
}

/// Respaldos existentes, del más nuevo al más viejo.
pub fn list_backups(path: &Path) -> Vec<PathBuf> {
    let dir = backup_dir(path);
    let mut v: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("workspace-") && n.ends_with(".json"))
                })
                .collect()
        })
        .unwrap_or_default();
    // Los nombres llevan la fecha en orden año-mes-día-hora, así que ordenan solos.
    v.sort();
    v.reverse();
    v
}

/// Copia el archivo actual a la carpeta de respaldos si el último respaldo es
/// más viejo que [`BACKUP_EVERY`], y borra los que sobran.
fn rotate_backup(path: &Path) -> std::io::Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let dir = backup_dir(path);
    if let Some(last) = list_backups(path).first() {
        let age = std::fs::metadata(last)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .unwrap_or(Duration::MAX);
        if age < BACKUP_EVERY {
            return Ok(());
        }
    }
    std::fs::create_dir_all(&dir)?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S%.3f");
    std::fs::copy(path, dir.join(format!("workspace-{stamp}.json")))?;
    for old in list_backups(path).into_iter().skip(BACKUPS_KEPT) {
        let _ = std::fs::remove_file(old);
    }
    Ok(())
}

/// Escritura atómica: primero a un .tmp (con fsync) y después se renombra.
pub fn save(path: &Path, ws: &Workspace) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let data = serde_json::to_vec_pretty(ws).map_err(std::io::Error::other)?;
    // Si el contenido no cambió, no hace falta escribir.
    if std::fs::read(path).is_ok_and(|old| old == data) {
        return Ok(());
    }
    if let Err(e) = rotate_backup(path) {
        eprintln!("no se pudo guardar el respaldo: {e}");
    }
    let tmp = path.with_extension("json.tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(&data)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        if let Ok(d) = std::fs::File::open(dir) {
            let _ = d.sync_all();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("reqster-store-{name}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn save_keeps_backup_and_recovers() {
        let dir = tmpdir("rec");
        let path = dir.join("workspace.json");
        let mut ws = Workspace::default();
        ws.settings.timeout_secs = 11;
        save(&path, &ws).unwrap();
        ws.settings.timeout_secs = 22;
        save(&path, &ws).unwrap();
        // El primer guardado no tenía archivo previo; el segundo deja un respaldo.
        assert_eq!(list_backups(&path).len(), 1);
        // Un tercero dentro de los 10 minutos no agrega otro.
        ws.settings.timeout_secs = 33;
        save(&path, &ws).unwrap();
        assert_eq!(list_backups(&path).len(), 1);

        std::fs::write(&path, b"{ roto").unwrap();
        let l = load_or_recover(&path);
        assert!(l.writable);
        assert!(l.notice.unwrap().contains("respaldo"));
        assert_eq!(l.workspace.settings.timeout_secs, 11);
        // El dañado se apartó, no se borró.
        let aside = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .any(|e| e.file_name().to_string_lossy().starts_with("workspace.danado-"));
        assert!(aside);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn corrupt_without_backup_starts_empty_but_keeps_file() {
        let dir = tmpdir("nobk");
        let path = dir.join("workspace.json");
        std::fs::write(&path, b"no es json").unwrap();
        let l = load_or_recover(&path);
        assert!(l.notice.is_some());
        assert!(l.writable);
        assert!(l.workspace.collections.is_empty());
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
