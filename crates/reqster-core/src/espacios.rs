//! Espacios de trabajo: cada uno guarda sus colecciones, entornos e
//! historial en su propia carpeta. La lista vive en `espacios.json` dentro de
//! la carpeta de datos. El primero se llama «Personal» y usa la carpeta de
//! datos directamente, así los datos de versiones anteriores siguen ahí.

use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::store::data_dir;

/// Sincronización de un espacio con un repositorio Git.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GitSync {
    /// Dirección del repositorio remoto (https, ssh o una ruta local).
    pub remote: String,
    pub branch: String,
    /// Sincronizar solo, al cambiar algo y cada pocos minutos.
    pub auto: bool,
    /// Commit del que salió el estado actual del espacio. Sirve de base para
    /// mezclar los cambios propios con los del repo sin pisar nada.
    pub base: Option<String>,
    pub last_sync: Option<DateTime<Local>>,
    pub last_error: Option<String>,
}

impl Default for GitSync {
    fn default() -> Self {
        Self {
            remote: String::new(),
            branch: "main".into(),
            auto: true,
            base: None,
            last_sync: None,
            last_error: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Espacio {
    pub id: Uuid,
    pub name: String,
    /// Carpeta relativa a la de datos. Vacía para «Personal».
    #[serde(default)]
    pub dir: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<GitSync>,
}

impl Espacio {
    pub fn folder(&self) -> PathBuf {
        if self.dir.is_empty() {
            data_dir()
        } else {
            data_dir().join(&self.dir)
        }
    }

    pub fn workspace_file(&self) -> PathBuf {
        self.folder().join("workspace.json")
    }

    /// Copia local del repositorio Git.
    pub fn repo_dir(&self) -> PathBuf {
        self.folder().join("repo-git")
    }

    /// «Personal» no se puede borrar: es la carpeta de datos misma.
    pub fn is_personal(&self) -> bool {
        self.dir.is_empty()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Indice {
    pub active: Uuid,
    pub spaces: Vec<Espacio>,
}

impl Default for Indice {
    fn default() -> Self {
        let id = Uuid::new_v4();
        Self { active: id, spaces: vec![Espacio { id, name: "Personal".into(), dir: String::new(), git: None }] }
    }
}

impl Indice {
    pub fn active(&self) -> &Espacio {
        self.spaces.iter().find(|e| e.id == self.active).unwrap_or(&self.spaces[0])
    }

    pub fn get(&self, id: Uuid) -> Option<&Espacio> {
        self.spaces.iter().find(|e| e.id == id)
    }

    pub fn get_mut(&mut self, id: Uuid) -> Option<&mut Espacio> {
        self.spaces.iter_mut().find(|e| e.id == id)
    }

    /// Agrega un espacio nuevo (sin activarlo) y devuelve su id.
    pub fn add(&mut self, name: &str) -> Uuid {
        let id = Uuid::new_v4();
        self.spaces.push(Espacio { id, name: name.trim().to_string(), dir: format!("espacios/{id}"), git: None });
        id
    }

    /// Quita un espacio de la lista y borra su carpeta. «Personal» no se borra.
    pub fn remove(&mut self, id: Uuid) -> std::io::Result<bool> {
        let Some(pos) = self.spaces.iter().position(|e| e.id == id) else { return Ok(false) };
        if self.spaces[pos].is_personal() || self.spaces.len() == 1 {
            return Ok(false);
        }
        let folder = self.spaces[pos].folder();
        self.spaces.remove(pos);
        if self.active == id {
            self.active = self.spaces[0].id;
        }
        if folder.starts_with(data_dir().join("espacios")) && folder.exists() {
            std::fs::remove_dir_all(&folder)?;
        }
        Ok(true)
    }

    fn fix(&mut self) {
        if self.spaces.is_empty() {
            *self = Indice::default();
        }
        if !self.spaces.iter().any(|e| e.is_personal()) {
            self.spaces.insert(0, Espacio { id: Uuid::new_v4(), name: "Personal".into(), dir: String::new(), git: None });
        }
        if self.get(self.active).is_none() {
            self.active = self.spaces[0].id;
        }
    }
}

pub fn index_path() -> PathBuf {
    data_dir().join("espacios.json")
}

/// Lee la lista de espacios. Si no existe o no se puede leer, arranca con
/// «Personal».
pub fn load_index() -> Indice {
    load_index_from(&index_path())
}

pub fn load_index_from(path: &Path) -> Indice {
    let mut ix: Indice = std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    ix.fix();
    ix
}

pub fn save_index(ix: &Indice) -> std::io::Result<()> {
    save_index_to(&index_path(), ix)
}

pub fn save_index_to(path: &Path, ix: &Indice) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let data = serde_json::to_vec_pretty(ix).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(&data)?;
        f.sync_all()?;
    }
    std::fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_has_personal_and_fixes_bad_active() {
        let dir = std::env::temp_dir().join(format!("reqster-espacios-{}", Uuid::new_v4()));
        let p = dir.join("espacios.json");
        let mut ix = load_index_from(&p);
        assert_eq!(ix.spaces.len(), 1);
        assert_eq!(ix.active().name, "Personal");
        assert!(ix.active().is_personal());
        let id = ix.add(" Trabajo ");
        assert_eq!(ix.get(id).unwrap().name, "Trabajo");
        assert_eq!(ix.get(id).unwrap().dir, format!("espacios/{id}"));
        ix.active = Uuid::new_v4();
        save_index_to(&p, &ix).unwrap();
        let back = load_index_from(&p);
        assert_eq!(back.spaces.len(), 2);
        assert_eq!(back.active().name, "Personal");
        let _ = std::fs::remove_dir_all(dir);
    }
}
