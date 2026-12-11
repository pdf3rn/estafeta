//! Eventos enviados por el servidor (SSE, `text/event-stream`).
//!
//! La petición se arma igual que una HTTP (método, encabezados, cuerpo y
//! autorización), así sirve también para APIs que responden con un flujo de
//! eventos a un POST. Los eventos se informan con los mismos tipos que el
//! WebSocket, para mostrarlos con la misma vista.

use std::time::Instant;

use futures_util::StreamExt;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::http::{describe_error, HttpClient};
use crate::model::{Auth, Request};
use crate::vars::VarScope;
use crate::ws::{WsCommand, WsDir, WsEvent, WsMessage, WsPayload};

/// Un evento ya armado.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SseEvent {
    /// Nombre del evento (`message` si el servidor no puso uno).
    pub event: String,
    pub data: String,
    pub id: Option<String>,
    /// Milisegundos de reconexión que pidió el servidor.
    pub retry: Option<u64>,
}

impl SseEvent {
    /// Texto para el registro: los datos, con el nombre delante si no es el común.
    pub fn display(&self) -> String {
        let mut s = String::new();
        if self.event != "message" {
            s.push_str(&format!("[{}] ", self.event));
        }
        s.push_str(&self.data);
        if let Some(id) = &self.id {
            s.push_str(&format!("  (id {id})"));
        }
        s
    }
}

/// Lector incremental del formato `text/event-stream`.
#[derive(Debug, Default)]
pub struct SseParser {
    pending: String,
    event: String,
    data: Vec<String>,
    id: Option<String>,
    retry: Option<u64>,
    /// Comentarios (líneas que empiezan con `:`), por si se quieren mostrar.
    pub comments: usize,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Agrega texto recibido y devuelve los eventos que quedaron completos.
    pub fn feed(&mut self, chunk: &str) -> Vec<SseEvent> {
        self.pending.push_str(chunk);
        let mut out = Vec::new();
        loop {
            // Una línea termina en \n, \r\n o \r.
            let Some(pos) = self.pending.find(['\n', '\r']) else { break };
            let line: String = self.pending[..pos].to_string();
            let mut skip = 1;
            if self.pending[pos..].starts_with("\r\n") {
                skip = 2;
            } else if self.pending[pos..].starts_with('\r') && pos + 1 == self.pending.len() {
                // Un \r al final puede ser la mitad de un \r\n: esperar más texto.
                break;
            }
            self.pending.drain(..pos + skip);
            if let Some(ev) = self.line(&line) {
                out.push(ev);
            }
        }
        out
    }

    /// Lo que quede al terminar la conexión (un evento sin línea en blanco final se descarta, como manda la norma).
    pub fn finish(&mut self) -> Option<SseEvent> {
        None
    }

    fn line(&mut self, line: &str) -> Option<SseEvent> {
        if line.is_empty() {
            return self.dispatch();
        }
        if line.starts_with(':') {
            self.comments += 1;
            return None;
        }
        let (field, value) = match line.split_once(':') {
            Some((f, v)) => (f, v.strip_prefix(' ').unwrap_or(v)),
            None => (line, ""),
        };
        match field {
            "event" => self.event = value.to_string(),
            "data" => self.data.push(value.to_string()),
            "id" if !value.contains('\0') => self.id = Some(value.to_string()),
            "retry" => self.retry = value.parse().ok(),
            _ => {}
        }
        None
    }

    fn dispatch(&mut self) -> Option<SseEvent> {
        let event = std::mem::take(&mut self.event);
        let retry = self.retry.take();
        if self.data.is_empty() {
            return None;
        }
        let data = std::mem::take(&mut self.data).join("\n");
        Some(SseEvent {
            event: if event.is_empty() { "message".into() } else { event },
            data,
            id: self.id.clone(),
            retry,
        })
    }
}

/// Envía la petición y va informando los eventos hasta que el servidor
/// cierre, haya un error o llegue `WsCommand::Close` (o se cierre `cmds`).
pub async fn run(
    client: HttpClient,
    req: Request,
    auth: Option<Auth>,
    scope: VarScope,
    mut cmds: UnboundedReceiver<WsCommand>,
    events: UnboundedSender<WsEvent>,
) {
    let start = Instant::now();
    let send = client.send_streaming(&req, auth.as_ref(), &scope, &[("Accept", "text/event-stream")]);
    let resp = tokio::select! {
        r = send => r,
        _ = wait_close(&mut cmds) => {
            let _ = events.send(WsEvent::Closed { code: None, reason: String::new(), by_server: false });
            return;
        }
    };
    let resp = match resp {
        Ok(r) => r,
        Err(e) => {
            let _ = events.send(WsEvent::Error(e.to_string()));
            return;
        }
    };
    let status = resp.status();
    let headers: Vec<(String, String)> = resp
        .headers()
        .iter()
        .map(|(k, v)| (k.to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned()))
        .collect();
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    if !status.is_success() {
        // Leer un poco del cuerpo para explicar el error.
        let body = resp.text().await.unwrap_or_default();
        let mut body: String = body.chars().take(500).collect();
        if !body.is_empty() {
            body = format!(": {body}");
        }
        let _ = events.send(WsEvent::Error(format!(
            "El servidor respondió {} {}{body}",
            status.as_u16(),
            status.canonical_reason().unwrap_or("")
        )));
        return;
    }
    let ct = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
        .map(|(_, v)| v.to_ascii_lowercase())
        .unwrap_or_default();
    let _ = events.send(WsEvent::Connected { status: status.as_u16(), headers, ms });
    if !ct.contains("text/event-stream") {
        let _ = events.send(WsEvent::Message(WsMessage::new(
            WsDir::Received,
            WsPayload::Text(format!(
                "[aviso] La respuesta no es text/event-stream ({}); se lee igual.",
                if ct.is_empty() { "sin tipo" } else { &ct }
            )),
        )));
    }

    let mut parser = SseParser::new();
    let mut stream = resp.bytes_stream();
    // Bytes de un carácter UTF-8 partido entre dos fragmentos.
    let mut carry: Vec<u8> = Vec::new();
    loop {
        tokio::select! {
            chunk = stream.next() => match chunk {
                Some(Ok(bytes)) => {
                    carry.extend_from_slice(&bytes);
                    let valid = match std::str::from_utf8(&carry) {
                        Ok(_) => carry.len(),
                        Err(e) if e.error_len().is_none() => e.valid_up_to(),
                        Err(_) => carry.len(),
                    };
                    let text = String::from_utf8_lossy(&carry[..valid]).into_owned();
                    carry.drain(..valid);
                    for ev in parser.feed(&text) {
                        let msg = WsMessage::new(WsDir::Received, WsPayload::Text(ev.display()));
                        if events.send(WsEvent::Message(msg)).is_err() {
                            return;
                        }
                    }
                }
                Some(Err(e)) => {
                    let _ = events.send(WsEvent::Error(format!("Se cortó el flujo: {}", describe_error(&e))));
                    return;
                }
                None => {
                    let _ = events.send(WsEvent::Closed { code: None, reason: String::new(), by_server: true });
                    return;
                }
            },
            _ = wait_close(&mut cmds) => {
                let _ = events.send(WsEvent::Closed { code: None, reason: String::new(), by_server: false });
                return;
            }
        }
    }
}

/// Termina cuando llega `Close` o se cierra el canal de comandos.
async fn wait_close(cmds: &mut UnboundedReceiver<WsCommand>) {
    loop {
        match cmds.recv().await {
            None | Some(WsCommand::Close) => return,
            Some(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_events_split_across_chunks() {
        let mut p = SseParser::new();
        let mut evs = p.feed(": hola\nevent: tick\ndata: 1\n");
        assert!(evs.is_empty());
        evs.extend(p.feed("\ndata: lin"));
        evs.extend(p.feed("ea a\r\ndata: linea b\r\nid: 7\r\n\r\n"));
        evs.extend(p.feed("data: sin nombre\n\n"));
        assert_eq!(evs.len(), 3);
        assert_eq!(evs[0], SseEvent { event: "tick".into(), data: "1".into(), id: None, retry: None });
        assert_eq!(evs[1].data, "linea a\nlinea b");
        assert_eq!(evs[1].id.as_deref(), Some("7"));
        assert_eq!(evs[2].event, "message");
        // el id se mantiene hasta que el servidor mande otro
        assert_eq!(evs[2].id.as_deref(), Some("7"));
        assert_eq!(p.comments, 1);
    }

    #[test]
    fn cr_at_end_waits_for_lf() {
        let mut p = SseParser::new();
        assert!(p.feed("data: x\r").is_empty());
        assert!(p.feed("\n").is_empty());
        let e = p.feed("\r\n");
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].data, "x");
    }

    #[test]
    fn empty_data_is_not_dispatched() {
        let mut p = SseParser::new();
        assert!(p.feed("event: solo\n\n").is_empty());
        assert_eq!(p.feed("data:\n\n")[0].data, "");
    }
}
