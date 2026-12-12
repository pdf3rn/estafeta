//! Sincroniza las colecciones, entornos y variables globales de un espacio
//! con un repositorio Git, usando el `git` instalado (y sus credenciales:
//! SSH o el gestor de credenciales del sistema).
//!
//! En el repo cada colección y cada entorno es un archivo JSON propio, así
//! los cambios de dos personas en colecciones distintas nunca chocan. Los
//! valores de las variables secretas no se suben: quedan vacíos en el repo y
//! cada equipo conserva los suyos.
//!
//! Para no pisar cambios ajenos, los cambios propios se guardan como un
//! commit sobre el último estado sincronizado (la «base») y después se
//! reacomodan encima de lo que haya en el repo, como haría `git pull --rebase`.

use std::path::{Path, PathBuf};
use std::process::Command;

use uuid::Uuid;

use crate::espacios::GitSync;
use crate::model::{Collection, Environment, KeyValue, Workspace};

/// Lo que se sincroniza de un espacio.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Contenido {
    pub collections: Vec<Collection>,
    pub environments: Vec<Environment>,
    pub globals: Vec<KeyValue>,
}

impl Contenido {
    pub fn from_workspace(ws: &Workspace) -> Self {
        Self {
            collections: ws.collections.clone(),
            environments: ws.environments.clone(),
            globals: ws.globals.clone(),
        }
    }
}

/// Qué hacer si los cambios propios chocan con los del repo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preferir {
    /// Mezclar y avisar si hay un choque.
    Mezclar,
    /// En un choque, quedarse con lo propio.
    Local,
    /// Descartar los cambios propios y traer lo del repo.
    Remoto,
}

#[derive(Debug)]
pub struct Resultado {
    /// Commit en el que quedó el espacio.
    pub head: String,
    /// Contenido final, con los valores secretos locales restaurados.
    pub contenido: Contenido,
    /// Si se subieron cambios propios.
    pub subido: bool,
    /// Si llegaron cambios del repo.
    pub recibido: bool,
}

#[derive(Debug)]
pub enum SyncError {
    /// `git` no está instalado.
    SinGit,
    /// Los cambios propios y los del repo tocan lo mismo.
    Choque(String),
    Otro(String),
}

impl std::fmt::Display for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SyncError::SinGit => write!(f, "No se encontró git en este equipo. Instalalo para sincronizar."),
            SyncError::Choque(m) => write!(f, "Tus cambios chocan con los del repo en {m}."),
            SyncError::Otro(m) => write!(f, "{m}"),
        }
    }
}

type R<T> = Result<T, SyncError>;

fn git_cmd(dir: &Path) -> Command {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir);
    // Que nunca se quede esperando una contraseña escrita a mano.
    c.env("GIT_TERMINAL_PROMPT", "0");
    if std::env::var_os("GIT_SSH_COMMAND").is_none() {
        c.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    }
    c.env("LC_ALL", "C");
    c
}

fn run(dir: &Path, args: &[&str]) -> R<(bool, String)> {
    let out = git_cmd(dir).args(args).output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            SyncError::SinGit
        } else {
            SyncError::Otro(format!("No se pudo ejecutar git: {e}"))
        }
    })?;
    let mut text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if !err.is_empty() {
            text = err;
        }
    }
    Ok((out.status.success(), text))
}

fn ok(dir: &Path, args: &[&str]) -> R<String> {
    match run(dir, args)? {
        (true, out) => Ok(out),
        (false, err) => Err(SyncError::Otro(explain(&err))),
    }
}

/// Pasa los errores de git más comunes a palabras simples.
fn explain(err: &str) -> String {
    let e = err.to_lowercase();
    let first = err.lines().last().unwrap_or(err).trim().to_string();
    if e.contains("could not read username") || e.contains("authentication failed") || e.contains("permission denied") {
        "El repo pidió credenciales y no hay ninguna guardada. Configurá una clave SSH o el gestor de credenciales de git.".into()
    } else if e.contains("repository not found") || e.contains("does not appear to be a git repository") || e.contains("not found") {
        "No se encontró el repo. Revisá la dirección y que tengas acceso.".into()
    } else if e.contains("could not resolve host") || e.contains("unable to access") {
        format!("No se pudo conectar con el repo: {first}")
    } else {
        first
    }
}

fn identity_args(dir: &Path) -> R<Vec<String>> {
    let mut a = vec!["-c".to_string(), "commit.gpgsign=false".to_string()];
    let (_, email) = run(dir, &["config", "user.email"])?;
    if email.trim().is_empty() {
        a.extend(["-c".into(), "user.name=Reqster".into(), "-c".into(), "user.email=reqster@localhost".into()]);
    }
    Ok(a)
}

fn with_identity<'a>(id: &'a [String], args: &[&'a str]) -> Vec<&'a str> {
    let mut v: Vec<&str> = id.iter().map(|s| s.as_str()).collect();
    v.extend_from_slice(args);
    v
}

// ------------------------------------------------------------ archivos

const COLECCIONES: &str = "colecciones";
const ENTORNOS: &str = "entornos";
const GLOBALES: &str = "globales.json";
const MANIFIESTO: &str = "reqster.json";

fn blank_secrets(kvs: &mut [KeyValue]) {
    for k in kvs.iter_mut().filter(|k| k.secret) {
        k.value.clear();
    }
}

fn restore_secrets(kvs: &mut [KeyValue], local: Option<&[KeyValue]>) {
    let Some(local) = local else { return };
    for k in kvs.iter_mut().filter(|k| k.secret && k.value.is_empty()) {
        if let Some(l) = local.iter().find(|l| l.key == k.key && l.secret) {
            k.value = l.value.clone();
        }
    }
}

fn pretty<T: serde::Serialize>(v: &T) -> R<Vec<u8>> {
    let mut s = serde_json::to_vec_pretty(v).map_err(|e| SyncError::Otro(e.to_string()))?;
    s.push(b'\n');
    Ok(s)
}

fn io(e: std::io::Error) -> SyncError {
    SyncError::Otro(format!("No se pudo escribir en la copia local del repo: {e}"))
}

/// Escribe el contenido en la carpeta del repo, reemplazando lo anterior.
fn write_files(dir: &Path, c: &Contenido) -> R<()> {
    for sub in [COLECCIONES, ENTORNOS] {
        let p = dir.join(sub);
        if p.exists() {
            std::fs::remove_dir_all(&p).map_err(io)?;
        }
        std::fs::create_dir_all(&p).map_err(io)?;
    }
    std::fs::write(
        dir.join(MANIFIESTO),
        b"{\n  \"app\": \"Reqster\",\n  \"formato\": 1\n}\n",
    )
    .map_err(io)?;
    for col in &c.collections {
        let mut col = col.clone();
        blank_secrets(&mut col.variables);
        std::fs::write(dir.join(COLECCIONES).join(format!("{}.json", col.id)), pretty(&col)?).map_err(io)?;
    }
    for env in &c.environments {
        let mut env = env.clone();
        blank_secrets(&mut env.variables);
        std::fs::write(dir.join(ENTORNOS).join(format!("{}.json", env.id)), pretty(&env)?).map_err(io)?;
    }
    let mut globals = c.globals.clone();
    blank_secrets(&mut globals);
    std::fs::write(dir.join(GLOBALES), pretty(&globals)?).map_err(io)?;
    Ok(())
}

fn read_dir_json<T: serde::de::DeserializeOwned>(dir: &Path) -> R<Vec<T>> {
    let mut files: Vec<PathBuf> = match std::fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect(),
        Err(_) => return Ok(Vec::new()),
    };
    files.sort();
    let mut out = Vec::new();
    for f in files {
        let text = std::fs::read_to_string(&f).map_err(io)?;
        let v = serde_json::from_str(&text).map_err(|e| {
            SyncError::Otro(format!(
                "El archivo {} del repo no es válido: {e}",
                f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
            ))
        })?;
        out.push(v);
    }
    Ok(out)
}

/// Lee el contenido del repo, en el orden local cuando se puede, y con los
/// valores secretos que había en este equipo.
fn read_files(dir: &Path, local: &Contenido) -> R<Contenido> {
    let mut collections: Vec<Collection> = read_dir_json(&dir.join(COLECCIONES))?;
    let mut environments: Vec<Environment> = read_dir_json(&dir.join(ENTORNOS))?;
    let mut globals: Vec<KeyValue> = match std::fs::read_to_string(dir.join(GLOBALES)) {
        Ok(t) => serde_json::from_str(&t).map_err(|e| SyncError::Otro(format!("globales.json no es válido: {e}")))?,
        Err(_) => Vec::new(),
    };
    for c in &mut collections {
        let l = local.collections.iter().find(|x| x.id == c.id).map(|x| x.variables.as_slice());
        restore_secrets(&mut c.variables, l);
    }
    for e in &mut environments {
        let l = local.environments.iter().find(|x| x.id == e.id).map(|x| x.variables.as_slice());
        restore_secrets(&mut e.variables, l);
    }
    restore_secrets(&mut globals, Some(&local.globals));
    let pos_c = |id: Uuid| local.collections.iter().position(|c| c.id == id).unwrap_or(usize::MAX);
    collections.sort_by(|a, b| pos_c(a.id).cmp(&pos_c(b.id)).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    let pos_e = |id: Uuid| local.environments.iter().position(|e| e.id == id).unwrap_or(usize::MAX);
    environments.sort_by(|a, b| pos_e(a.id).cmp(&pos_e(b.id)).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(Contenido { collections, environments, globals })
}

/// Primera vez con un repo que ya tiene datos: se queda con todo lo del repo
/// y suma lo local que no está ahí.
fn union(remote: Contenido, local: &Contenido) -> Contenido {
    let mut out = remote;
    for c in &local.collections {
        if !out.collections.iter().any(|x| x.id == c.id) {
            out.collections.push(c.clone());
        }
    }
    for e in &local.environments {
        if !out.environments.iter().any(|x| x.id == e.id) {
            out.environments.push(e.clone());
        }
    }
    for g in &local.globals {
        if !out.globals.iter().any(|x| x.key == g.key) {
            out.globals.push(g.clone());
        }
    }
    out
}

/// Junta lo que llegó del repo con lo que hay ahora en el espacio. `antes`
/// es lo que se mandó a sincronizar: si algo cambió en el espacio desde
/// entonces, esa versión local se conserva y se sube la próxima vez.
pub fn aplicar(actual: &Contenido, antes: &Contenido, nuevo: &Contenido) -> Contenido {
    Contenido {
        collections: merge_by_id(&actual.collections, &antes.collections, &nuevo.collections, |c| c.id),
        environments: merge_by_id(&actual.environments, &antes.environments, &nuevo.environments, |e| e.id),
        globals: if actual.globals == antes.globals { nuevo.globals.clone() } else { actual.globals.clone() },
    }
}

fn merge_by_id<T: Clone + PartialEq>(actual: &[T], antes: &[T], nuevo: &[T], id: impl Fn(&T) -> Uuid) -> Vec<T> {
    let find = |v: &[T], k: Uuid| v.iter().find(|x| id(x) == k).cloned();
    let mut out = Vec::new();
    for n in nuevo {
        let k = id(n);
        match (find(actual, k), find(antes, k)) {
            // Sin tocar desde que se mandó: vale lo del repo.
            (Some(a), Some(b)) if a == b => out.push(n.clone()),
            // Se editó mientras tanto: queda lo local.
            (Some(a), _) => out.push(a),
            // Se borró acá mientras tanto.
            (None, Some(_)) => {}
            // Nuevo en el repo.
            (None, None) => out.push(n.clone()),
        }
    }
    for a in actual {
        let k = id(a);
        if nuevo.iter().any(|n| id(n) == k) {
            continue;
        }
        match find(antes, k) {
            // Se borró en el repo y acá no se tocó.
            Some(b) if b == *a => {}
            // Nuevo acá, o editado acá después.
            _ => out.push(a.clone()),
        }
    }
    out
}

// ---------------------------------------------------------------- git

fn ensure_repo(dir: &Path, remote: &str) -> R<()> {
    std::fs::create_dir_all(dir).map_err(io)?;
    if !dir.join(".git").exists() {
        ok(dir, &["init", "-q"])?;
    }
    let (has, current) = run(dir, &["remote", "get-url", "origin"])?;
    if !has {
        ok(dir, &["remote", "add", "origin", remote])?;
    } else if current != remote {
        ok(dir, &["remote", "set-url", "origin", remote])?;
    }
    Ok(())
}

fn rev(dir: &Path, r: &str) -> R<Option<String>> {
    let (found, out) = run(dir, &["rev-parse", "--verify", "-q", &format!("{r}^{{commit}}")])?;
    Ok(found.then_some(out).filter(|s| !s.is_empty()))
}

fn is_ancestor(dir: &Path, a: &str, b: &str) -> R<bool> {
    Ok(run(dir, &["merge-base", "--is-ancestor", a, b])?.0)
}

/// Deja el árbol de trabajo en `at` (o vacío si es None), sin rama.
fn checkout(dir: &Path, at: Option<&str>) -> R<()> {
    // Si quedó una reorganización a medias de otra vez, se descarta.
    if dir.join(".git").join("rebase-merge").exists() || dir.join(".git").join("rebase-apply").exists() {
        let _ = run(dir, &["rebase", "--abort"]);
    }
    match at {
        Some(c) => {
            ok(dir, &["checkout", "-q", "-f", "--detach", c])?;
        }
        None => {
            if rev(dir, "HEAD")?.is_some() {
                let tmp = format!("reqster-nuevo-{}", Uuid::new_v4().simple());
                ok(dir, &["checkout", "-q", "-f", "--orphan", &tmp])?;
                let _ = run(dir, &["rm", "-rfq", "--cached", "."]);
            }
        }
    }
    ok(dir, &["clean", "-fdq"])?;
    Ok(())
}

/// Hace un commit con lo que haya cambiado. Devuelve si hubo cambios.
fn commit_all(dir: &Path, id: &[String], msg: &str) -> R<bool> {
    ok(dir, &["add", "-A"])?;
    let (same, _) = run(dir, &["diff", "--cached", "--quiet"])?;
    let unborn = rev(dir, "HEAD")?.is_none();
    if same && !unborn {
        return Ok(false);
    }
    ok(dir, &with_identity(id, &["commit", "-q", "--allow-empty", "-m", msg]))?;
    Ok(true)
}

/// Archivos en conflicto, con el nombre de la colección o entorno si se puede.
fn conflict_names(dir: &Path) -> String {
    let (_, out) = run(dir, &["diff", "--name-only", "--diff-filter=U"]).unwrap_or((false, String::new()));
    let names: Vec<String> = out
        .lines()
        .map(|f| {
            let what = if f.starts_with(COLECCIONES) {
                "la colección"
            } else if f.starts_with(ENTORNOS) {
                "el entorno"
            } else {
                return f.to_string();
            };
            // Se busca el nombre en la versión del repo.
            let (_, text) = run(dir, &["show", &format!("REBASE_HEAD:{f}")]).unwrap_or((false, String::new()));
            let name = serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .and_then(|v| v.get("name").and_then(|n| n.as_str()).map(String::from))
                .unwrap_or_else(|| f.to_string());
            format!("{what} «{name}»")
        })
        .collect();
    if names.is_empty() {
        "los mismos archivos".into()
    } else {
        names.join(", ")
    }
}

/// Reacomoda HEAD encima de `onto`.
fn rebase(dir: &Path, id: &[String], onto: &str, preferir: Preferir) -> R<()> {
    let mut args = vec!["rebase", "-q"];
    if preferir == Preferir::Local {
        // En un rebase, «theirs» son los commits que se reacomodan: los propios.
        args.extend(["-X", "theirs"]);
    }
    args.push(onto);
    let (done, _) = run(dir, &with_identity(id, &args))?;
    if done {
        return Ok(());
    }
    let names = conflict_names(dir);
    let _ = run(dir, &["rebase", "--abort"]);
    Err(SyncError::Choque(names))
}

/// Sincroniza el espacio con el repo. `local` es el contenido actual del
/// espacio; `cfg.base`, el último commit sincronizado.
pub fn sync(dir: &Path, cfg: &GitSync, local: &Contenido, preferir: Preferir, espacio: &str) -> R<Resultado> {
    let remote = cfg.remote.trim();
    if remote.is_empty() {
        return Err(SyncError::Otro("Falta la dirección del repo.".into()));
    }
    let branch = if cfg.branch.trim().is_empty() { "main" } else { cfg.branch.trim() };
    ensure_repo(dir, remote)?;
    let id = identity_args(dir)?;
    ok(dir, &["fetch", "-q", "--prune", "origin"])?;
    let tracking = format!("refs/remotes/origin/{branch}");
    let mut upstream = rev(dir, &tracking)?;
    let base = match &cfg.base {
        Some(b) => rev(dir, b)?,
        None => None,
    };
    let msg = format!("Reqster: cambios en «{espacio}»");

    if preferir == Preferir::Remoto {
        let Some(up) = &upstream else {
            return Err(SyncError::Otro(format!("La rama {branch} todavía no existe en el repo.")));
        };
        checkout(dir, Some(up))?;
        let contenido = read_files(dir, local)?;
        let _ = run(dir, &["checkout", "-q", "-B", branch]);
        return Ok(Resultado { head: up.clone(), contenido, subido: false, recibido: true });
    }

    let mut first_merge = None;
    match (&base, &upstream) {
        (Some(b), _) => checkout(dir, Some(b))?,
        (None, Some(up)) => {
            // Primera vez con un repo que ya tiene datos.
            checkout(dir, Some(up))?;
            let remoto = read_files(dir, local)?;
            first_merge = Some(union(remoto, local));
        }
        (None, None) => checkout(dir, None)?,
    }
    let to_write = first_merge.as_ref().unwrap_or(local);
    write_files(dir, to_write)?;
    let committed = commit_all(dir, &id, &msg)?;

    // Hasta dos intentos, por si alguien subió algo justo en el medio.
    let mut pushed = false;
    for intento in 0..2 {
        let head = rev(dir, "HEAD")?.unwrap_or_default();
        if let Some(up) = &upstream {
            if !is_ancestor(dir, up, &head)? {
                rebase(dir, &id, up, preferir)?;
            }
        }
        let head = rev(dir, "HEAD")?.unwrap_or_default();
        if upstream.as_deref() == Some(head.as_str()) {
            break;
        }
        let (done, err) = run(dir, &["push", "-q", "origin", &format!("HEAD:refs/heads/{branch}")])?;
        if done {
            pushed = true;
            break;
        }
        let rejected = err.contains("rejected") || err.contains("fetch first") || err.contains("non-fast-forward");
        if intento == 1 || !rejected {
            return Err(SyncError::Otro(explain(&err)));
        }
        ok(dir, &["fetch", "-q", "--prune", "origin"])?;
        upstream = rev(dir, &tracking)?;
    }

    let head = rev(dir, "HEAD")?.unwrap_or_default();
    let contenido = read_files(dir, local)?;
    let recibido = contenido != *local;
    let _ = run(dir, &["checkout", "-q", "-B", branch]);
    Ok(Resultado { head, contenido, subido: pushed && (committed || first_merge.is_some()), recibido })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Item, Method, Request};

    fn git_available() -> bool {
        Command::new("git").arg("--version").output().is_ok()
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("reqster-git-{name}-{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn bare() -> PathBuf {
        let d = tmp("remoto");
        let out = Command::new("git").args(["init", "-q", "--bare", "-b", "main"]).arg(&d).output().unwrap();
        assert!(out.status.success());
        d
    }

    fn coleccion(nombre: &str, url: &str) -> Collection {
        let mut c = Collection::new(nombre);
        c.items.push(Item::Request(Request { name: "R".into(), method: Method::Get, url: url.into(), ..Default::default() }));
        c
    }

    fn cfg(remote: &Path, base: Option<String>) -> GitSync {
        GitSync { remote: remote.to_string_lossy().into_owned(), base, ..Default::default() }
    }

    #[test]
    fn two_machines_share_changes_without_losing_any() {
        if !git_available() {
            return;
        }
        let remote = bare();
        let (a_dir, b_dir) = (tmp("a"), tmp("b"));

        // A sube una colección y un entorno con una variable secreta.
        let mut a = Contenido::default();
        a.collections.push(coleccion("Usuarios", "http://x/users"));
        let mut env = Environment::new("Prod");
        env.variables.push(KeyValue { secret: true, ..KeyValue::new("token", "s3creto") });
        a.environments.push(env);
        let ra = sync(&a_dir, &cfg(&remote, None), &a, Preferir::Mezclar, "Equipo").unwrap();
        assert!(ra.subido);
        let a_base = ra.head.clone();
        // El secreto no se sube.
        let subido = std::fs::read_to_string(a_dir.join(ENTORNOS).join(format!("{}.json", a.environments[0].id))).unwrap();
        assert!(!subido.contains("s3creto"));
        // Pero A lo conserva.
        assert_eq!(ra.contenido.environments[0].variables[0].value, "s3creto");

        // B tenía algo propio y se conecta: queda la unión.
        let mut b = Contenido::default();
        b.collections.push(coleccion("Pagos", "http://x/pay"));
        let rb = sync(&b_dir, &cfg(&remote, None), &b, Preferir::Mezclar, "Equipo").unwrap();
        assert_eq!(rb.contenido.collections.len(), 2);
        assert!(rb.recibido);
        let mut b = rb.contenido.clone();
        let b_base = rb.head.clone();

        // A cambia «Usuarios» y B cambia «Pagos» al mismo tiempo.
        let mut a2 = ra.contenido.clone();
        a2.collections[0].name = "Usuarios v2".into();
        b.collections.iter_mut().find(|c| c.name == "Pagos").unwrap().name = "Pagos v2".into();
        let rb2 = sync(&b_dir, &cfg(&remote, Some(b_base)), &b, Preferir::Mezclar, "Equipo").unwrap();
        assert!(rb2.subido);
        let ra2 = sync(&a_dir, &cfg(&remote, Some(a_base)), &a2, Preferir::Mezclar, "Equipo").unwrap();
        let names: Vec<&str> = ra2.contenido.collections.iter().map(|c| c.name.as_str()).collect();
        assert!(names.contains(&"Usuarios v2"), "{names:?}");
        assert!(names.contains(&"Pagos v2"), "{names:?}");
        // El orden local se respeta: la de A primero.
        assert_eq!(names[0], "Usuarios v2");

        // Los dos cambian la misma colección: choque.
        let a_base = ra2.head.clone();
        let rb3 = sync(&b_dir, &cfg(&remote, Some(rb2.head.clone())), &rb2.contenido, Preferir::Mezclar, "Equipo").unwrap();
        let mut b3 = rb3.contenido.clone();
        b3.collections.iter_mut().find(|c| c.name == "Usuarios v2").unwrap().name = "Usuarios B".into();
        sync(&b_dir, &cfg(&remote, Some(rb3.head.clone())), &b3, Preferir::Mezclar, "Equipo").unwrap();
        let mut a3 = ra2.contenido.clone();
        a3.collections[0].name = "Usuarios A".into();
        match sync(&a_dir, &cfg(&remote, Some(a_base.clone())), &a3, Preferir::Mezclar, "Equipo") {
            Err(SyncError::Choque(m)) => assert!(m.contains("Usuarios"), "{m}"),
            other => panic!("se esperaba un choque: {other:?}"),
        }
        // Quedarse con lo propio.
        let mine = sync(&a_dir, &cfg(&remote, Some(a_base.clone())), &a3, Preferir::Local, "Equipo").unwrap();
        assert_eq!(mine.contenido.collections[0].name, "Usuarios A");
        // Y del otro lado, traer lo del repo descarta lo local.
        let theirs = sync(&b_dir, &cfg(&remote, None), &b3, Preferir::Remoto, "Equipo").unwrap();
        assert!(theirs.contenido.collections.iter().any(|c| c.name == "Usuarios A"));

        for d in [remote, a_dir, b_dir] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn apply_keeps_edits_made_while_syncing() {
        let a = coleccion("A", "http://a");
        let b = coleccion("B", "http://b");
        let antes = Contenido { collections: vec![a.clone(), b.clone()], ..Default::default() };
        // En el repo: A cambió, B se borró y apareció C.
        let mut a_repo = a.clone();
        a_repo.name = "A repo".into();
        let c = coleccion("C", "http://c");
        let nuevo = Contenido { collections: vec![a_repo.clone(), c.clone()], ..Default::default() };
        // Mientras tanto, acá se editó B y se agregó D.
        let mut b_local = b.clone();
        b_local.name = "B local".into();
        let d = coleccion("D", "http://d");
        let actual = Contenido { collections: vec![a.clone(), b_local.clone(), d.clone()], ..Default::default() };
        let out = aplicar(&actual, &antes, &nuevo);
        let names: Vec<&str> = out.collections.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["A repo", "C", "B local", "D"]);
        // Sin cambios locales, queda exactamente lo del repo.
        assert_eq!(aplicar(&antes, &antes, &nuevo), nuevo);
    }

    #[test]
    fn nothing_to_push_when_unchanged() {
        if !git_available() {
            return;
        }
        let remote = bare();
        let dir = tmp("quieto");
        let mut c = Contenido::default();
        c.collections.push(coleccion("Una", "http://x"));
        let r1 = sync(&dir, &cfg(&remote, None), &c, Preferir::Mezclar, "E").unwrap();
        let r2 = sync(&dir, &cfg(&remote, Some(r1.head.clone())), &r1.contenido, Preferir::Mezclar, "E").unwrap();
        assert!(!r2.subido);
        assert!(!r2.recibido);
        assert_eq!(r1.head, r2.head);
        let _ = std::fs::remove_dir_all(remote);
        let _ = std::fs::remove_dir_all(dir);
    }
}
