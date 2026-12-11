//! estafeta-cli: enviar peticiones HTTP, WebSocket y gRPC, y ejecutar
//! colecciones desde la terminal (parecido a Newman para Postman).

use std::process::ExitCode;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use estafeta_core::{
    curl, grpc, postman, store, ws, BodyMode, Collection, HttpClient, KeyValue, Method, RawLang,
    Request, RequestKind, ResponseData, Settings, VarScope,
};

#[derive(Parser)]
#[command(name = "estafeta-cli", version, about = "Cliente de APIs Estafeta (línea de comandos)")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
    /// Tiempo máximo por petición, en segundos
    #[arg(long, global = true, default_value_t = 30)]
    timeout: u64,
    /// No verificar certificados TLS
    #[arg(short = 'k', long, global = true)]
    insecure: bool,
    /// Proxy HTTP (http://host:puerto). Sin esto se usa el del sistema
    #[arg(long, global = true, default_value = "")]
    proxy: String,
}

#[derive(Subcommand)]
enum Cmd {
    /// Envía una petición
    Send {
        /// URL (admite {{variables}})
        url: String,
        #[arg(short = 'X', long, default_value = "GET")]
        method: String,
        /// Header "Clave: valor" (se puede repetir)
        #[arg(short = 'H', long = "header")]
        headers: Vec<String>,
        /// Cuerpo raw
        #[arg(short = 'd', long = "data")]
        data: Option<String>,
        /// Entorno de Postman (.json) para las variables
        /// Entorno: archivo de Postman (.json) o nombre de un entorno guardado en la app
        #[arg(short = 'e', long)]
        env: Option<String>,
        /// Variable suelta clave=valor (se puede repetir)
        #[arg(long = "var")]
        vars: Vec<String>,
        /// Mostrar también los headers de la respuesta
        #[arg(short = 'i', long)]
        include: bool,
    },
    /// Ejecuta un comando cURL
    Curl {
        command: String,
        #[arg(short = 'i', long)]
        include: bool,
    },
    /// Abre un WebSocket, manda mensajes y muestra lo que llega
    Ws {
        /// URL ws:// o wss:// (admite {{variables}})
        url: String,
        /// Header "Clave: valor" (se puede repetir)
        #[arg(short = 'H', long = "header")]
        headers: Vec<String>,
        /// Mensaje de texto a enviar al conectar (se puede repetir)
        #[arg(short = 'm', long = "message")]
        messages: Vec<String>,
        /// Segundos a esperar mensajes después de enviar (0 = hasta que cierre el servidor)
        #[arg(short = 'w', long, default_value_t = 2)]
        wait: u64,
        /// Leer mensajes de la entrada estándar, uno por línea
        #[arg(short = 'i', long)]
        interactive: bool,
        /// Entorno: archivo de Postman (.json) o nombre de un entorno guardado en la app
        #[arg(short = 'e', long)]
        env: Option<String>,
        #[arg(long = "var")]
        vars: Vec<String>,
    },
    /// Llama a un método gRPC (sin método, lista los servicios)
    Grpc {
        /// Servidor: host:puerto, grpc://host:puerto o grpcs://host:puerto (TLS)
        target: String,
        /// Método: paquete.Servicio/Metodo
        method: Option<String>,
        /// Mensaje en JSON (con streaming del cliente, un arreglo es una lista de mensajes)
        #[arg(short = 'd', long = "data")]
        data: Option<String>,
        /// Metadato "clave: valor" (se puede repetir)
        #[arg(short = 'H', long = "header")]
        headers: Vec<String>,
        /// Archivo .proto (se puede repetir). Sin esto se usa la reflexión del servidor
        #[arg(long = "proto")]
        protos: Vec<String>,
        /// Carpeta para los import de los .proto (se puede repetir)
        #[arg(short = 'I', long = "import-path")]
        import_paths: Vec<String>,
        /// Mostrar el método y un mensaje de ejemplo en vez de llamarlo
        #[arg(long)]
        describe: bool,
        /// Entorno: archivo de Postman (.json) o nombre de un entorno guardado en la app
        #[arg(short = 'e', long)]
        env: Option<String>,
        #[arg(long = "var")]
        vars: Vec<String>,
    },
    /// Ejecuta todas las peticiones de una colección
    Run {
        /// Colección de Postman (.json) o nombre de una colección guardada en la app
        collection: String,
        /// Entorno: archivo de Postman (.json) o nombre de un entorno guardado en la app
        #[arg(short = 'e', long)]
        env: Option<String>,
        #[arg(long = "var")]
        vars: Vec<String>,
        /// Detenerse en el primer error
        #[arg(long)]
        bail: bool,
    },
}

fn load_env(path: &Option<String>) -> Result<Vec<KeyValue>> {
    let Some(p) = path else { return Ok(Vec::new()) };
    if !std::path::Path::new(p).exists() {
        // No es un archivo: buscarlo entre los entornos guardados en la app.
        let ws = store::load(&store::workspace_path())?;
        return ws
            .environments
            .into_iter()
            .find(|e| e.name.eq_ignore_ascii_case(p))
            .map(|e| e.variables)
            .with_context(|| format!("no encontré el archivo ni un entorno guardado llamado «{p}»"));
    }
    let text = std::fs::read_to_string(p).with_context(|| format!("no se pudo leer {p}"))?;
    match postman::import(&text)? {
        postman::Imported::Environment(e) => Ok(e.variables),
        _ => bail!("{p} no es un entorno de Postman"),
    }
}

fn parse_vars(vars: &[String]) -> Vec<KeyValue> {
    vars.iter()
        .map(|v| {
            let (k, val) = v.split_once('=').unwrap_or((v, ""));
            KeyValue::new(k, val)
        })
        .collect()
}

fn print_response(r: &ResponseData, include: bool) {
    eprintln!(
        "{} {} {}  ·  {:.0} ms  ·  {} bytes",
        r.http_version,
        r.status,
        r.status_text,
        r.total_ms,
        r.body.len()
    );
    if include {
        for (k, v) in &r.headers {
            eprintln!("{k}: {v}");
        }
        eprintln!();
    }
    if r.is_binary() {
        eprintln!("(cuerpo binario de {} bytes, no se muestra)", r.body.len());
    } else {
        println!("{}", r.pretty_body());
    }
}

fn add_headers(req: &mut Request, headers: Vec<String>) -> Result<()> {
    for h in headers {
        let (k, v) = h.split_once(':').context("los headers van como 'Clave: valor'")?;
        req.headers.push(KeyValue::new(k.trim(), v.trim()));
    }
    Ok(())
}

fn hora() -> String {
    chrono::Local::now().format("%H:%M:%S%.3f").to_string()
}

async fn run_ws(req: Request, scope: VarScope, settings: &Settings, wait: u64, interactive: bool) -> Result<bool> {
    let target = ws::prepare(&req, None, &scope, settings)?;
    let (cmd_tx, cmd_rx) = tokio::sync::mpsc::unbounded_channel();
    let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel();
    let task = tokio::spawn(ws::run(target.clone(), cmd_rx, ev_tx));
    let mut ok = true;
    // esperar la conexión
    match ev_rx.recv().await {
        Some(ws::WsEvent::Connected { status, ms, .. }) => {
            eprintln!("conectado a {} (HTTP {status}, {ms:.0} ms)", target.url)
        }
        Some(ws::WsEvent::Error(e)) => bail!(e),
        other => bail!("la conexión terminó antes de abrirse: {other:?}"),
    }
    for m in &req.ws.saved {
        let _ = cmd_tx.send(ws::WsCommand::Text(scope.resolve(m)));
    }
    if interactive {
        let tx = cmd_tx.clone();
        tokio::spawn(async move {
            use tokio::io::AsyncBufReadExt;
            let mut lines = tokio::io::BufReader::new(tokio::io::stdin()).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                if tx.send(ws::WsCommand::Text(l)).is_err() {
                    break;
                }
            }
            // al terminar la entrada, se esperan las últimas respuestas
            tokio::time::sleep(std::time::Duration::from_secs(wait.max(1))).await;
            let _ = tx.send(ws::WsCommand::Close);
        });
    }
    let deadline = (!interactive && wait > 0).then(|| tokio::time::Instant::now() + std::time::Duration::from_secs(wait));
    let mut close_sent = false;
    loop {
        let ev = match deadline {
            Some(d) if !close_sent => match tokio::time::timeout_at(d, ev_rx.recv()).await {
                Ok(ev) => ev,
                Err(_) => {
                    close_sent = true;
                    let _ = cmd_tx.send(ws::WsCommand::Close);
                    continue;
                }
            },
            _ => ev_rx.recv().await,
        };
        match ev {
            None => break,
            Some(ws::WsEvent::Message(m)) => {
                let arrow = if m.dir == ws::WsDir::Sent { "→" } else { "←" };
                println!("{} {arrow} {}", hora(), m.display());
            }
            Some(ws::WsEvent::Closed { code, reason, by_server }) => {
                let quien = if by_server { "el servidor cerró" } else { "conexión cerrada" };
                eprintln!(
                    "{quien} (código {}{})",
                    code.map(|c| c.to_string()).unwrap_or_else(|| "-".into()),
                    if reason.is_empty() { String::new() } else { format!(", {reason}") }
                );
                break;
            }
            Some(ws::WsEvent::Error(e)) => {
                eprintln!("error: {e}");
                ok = false;
                break;
            }
            Some(ws::WsEvent::Connected { .. }) => {}
        }
    }
    drop(cmd_tx);
    let _ = task.await;
    Ok(ok)
}

#[allow(clippy::too_many_arguments)]
async fn run_grpc(req: Request, scope: VarScope, settings: &Settings, describe: bool) -> Result<bool> {
    let target = grpc::prepare(&req, None, &scope, settings)?;
    let schema = if req.grpc.use_reflection {
        let ch = grpc::connect(&target).await?;
        grpc::load_reflection(ch, &target).await?
    } else {
        grpc::load_protos(&req.grpc.proto_files, &req.grpc.import_paths)?
    };
    if req.grpc.method.trim().is_empty() {
        eprintln!("Métodos en {} (según {}):", target.display(), schema.source);
        for m in schema.methods() {
            println!("{}  ({}: {} → {})", m.full, m.kind_label(), m.input, m.output);
        }
        return Ok(true);
    }
    let name = scope.resolve(&req.grpc.method);
    let method = schema.find(&name).with_context(|| format!("no existe el método «{name}»"))?;
    if describe {
        let info = schema.methods().into_iter().find(|m| m.full.ends_with(&format!("/{}", method.name())));
        if let Some(i) = info {
            eprintln!("{} ({}: {} → {})", i.full, i.kind_label(), i.input, i.output);
        }
        println!("{}", schema.template(&name).unwrap_or_default());
        return Ok(true);
    }
    let r = grpc::invoke(&req, None, &scope, settings, Some(&schema)).await?;
    for m in &r.messages {
        println!("{m}");
    }
    let s = &r.status;
    eprintln!(
        "{} {}{}  ·  {:.0} ms  ·  {} mensaje(s)",
        s.code,
        s.name(),
        if s.message.is_empty() { String::new() } else { format!(": {}", s.message) },
        s.ms,
        r.messages.len()
    );
    for (k, v) in &s.trailers {
        eprintln!("  {k}: {v}");
    }
    Ok(s.ok())
}

fn find_collection(name_or_path: &str) -> Result<Collection> {
    if std::path::Path::new(name_or_path).exists() {
        let text = std::fs::read_to_string(name_or_path)?;
        return match postman::import(&text)? {
            postman::Imported::Collection(c) => Ok(c),
            _ => bail!("el archivo no es una colección"),
        };
    }
    let ws = store::load(&store::workspace_path())?;
    ws.collections
        .into_iter()
        .find(|c| c.name.eq_ignore_ascii_case(name_or_path))
        .with_context(|| format!("no encontré la colección «{name_or_path}»"))
}

async fn run(cli: Cli) -> Result<bool> {
    let settings = Settings {
        timeout_secs: cli.timeout,
        verify_tls: !cli.insecure,
        proxy: cli.proxy.clone(),
        ..Default::default()
    };
    let client = HttpClient::new(&settings)?;
    match cli.cmd {
        Cmd::Send { url, method, headers, data, env, vars, include } => {
            let mut req = Request::new(
                Method::parse(&method).with_context(|| format!("método desconocido: {method}"))?,
                url,
            );
            add_headers(&mut req, headers)?;
            if let Some(d) = data {
                req.body.mode = BodyMode::Raw;
                req.body.raw_lang =
                    if d.trim_start().starts_with(['{', '[']) { RawLang::Json } else { RawLang::Text };
                req.body.raw = d;
            }
            let scope = VarScope::new().layer(&load_env(&env)?).layer(&parse_vars(&vars));
            let r = client.send(&req, None, &scope).await?;
            print_response(&r, include);
            Ok(r.status < 400)
        }
        Cmd::Curl { command, include } => {
            let req = curl::from_curl(&command)?;
            let r = client.send(&req, None, &VarScope::new()).await?;
            print_response(&r, include);
            Ok(r.status < 400)
        }
        Cmd::Ws { url, headers, messages, wait, interactive, env, vars } => {
            let mut req = Request {
                url,
                kind: RequestKind::WebSocket,
                ..Default::default()
            };
            add_headers(&mut req, headers)?;
            req.ws.saved = messages;
            let scope = VarScope::new().layer(&load_env(&env)?).layer(&parse_vars(&vars));
            run_ws(req, scope, &settings, wait, interactive).await
        }
        Cmd::Grpc { target, method, data, headers, protos, import_paths, describe, env, vars } => {
            let mut req = Request {
                url: target,
                kind: RequestKind::Grpc,
                ..Default::default()
            };
            add_headers(&mut req, headers)?;
            req.grpc.method = method.unwrap_or_default();
            req.grpc.message = data.unwrap_or_default();
            req.grpc.use_reflection = protos.is_empty();
            req.grpc.proto_files = protos;
            req.grpc.import_paths = import_paths;
            let scope = VarScope::new().layer(&load_env(&env)?).layer(&parse_vars(&vars));
            run_grpc(req, scope, &settings, describe).await
        }
        Cmd::Run { collection, env, vars, bail: stop } => {
            let c = find_collection(&collection)?;
            let scope = VarScope::new()
                .layer(&c.variables)
                .layer(&load_env(&env)?)
                .layer(&parse_vars(&vars));
            eprintln!("▶ {} ({} peticiones)\n", c.name, c.requests().len());
            let (mut ok, mut fail) = (0, 0);
            let mut total_ms = 0.0;
            for (name, req) in c.requests() {
                let auth = c.effective_auth(req.id);
                match req.kind {
                    RequestKind::WebSocket => {
                        println!("- {:<7} {:<40} omitida (WebSocket)", "WS", name);
                        continue;
                    }
                    RequestKind::Grpc => {
                        match grpc::invoke(req, Some(&auth), &scope, &settings, None).await {
                            Ok(r) => {
                                total_ms += r.status.ms;
                                let good = r.status.ok();
                                if good { ok += 1 } else { fail += 1 }
                                println!(
                                    "{} {:<7} {:<40} {:<3} {:>7.0} ms",
                                    if good { "✓" } else { "✗" },
                                    "gRPC",
                                    name,
                                    r.status.name(),
                                    r.status.ms
                                );
                                if !good && stop {
                                    break;
                                }
                            }
                            Err(e) => {
                                fail += 1;
                                println!("✗ {:<7} {:<40} {e}", "gRPC", name);
                                if stop {
                                    break;
                                }
                            }
                        }
                        continue;
                    }
                    RequestKind::Http => {}
                }
                match client.send(req, Some(&auth), &scope).await {
                    Ok(r) => {
                        total_ms += r.total_ms;
                        let good = r.status < 400;
                        if good {
                            ok += 1
                        } else {
                            fail += 1
                        }
                        println!(
                            "{} {:<7} {:<40} {:<3} {:>7.0} ms",
                            if good { "✓" } else { "✗" },
                            req.method.as_str(),
                            name,
                            r.status,
                            r.total_ms
                        );
                        if !good && stop {
                            break;
                        }
                    }
                    Err(e) => {
                        fail += 1;
                        println!("✗ {:<7} {:<40} {e}", req.method.as_str(), name);
                        if stop {
                            break;
                        }
                    }
                }
            }
            println!("\n{ok} correctas, {fail} con error, {total_ms:.0} ms en total");
            Ok(fail == 0)
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli).await {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::from(2)
        }
    }
}
