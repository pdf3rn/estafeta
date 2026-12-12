//! Ejecución de peticiones HTTP con reqwest (rustls, HTTP/2, cookies, gzip/brotli).

use std::time::{Duration, Instant};

use reqwest::header::{HeaderMap, HeaderName, HeaderValue, CONTENT_TYPE};
use serde::{Deserialize, Serialize};

use crate::model::{ApiKeyLocation, Auth, BodyMode, FormFieldKind, Request, Settings};
use crate::vars::VarScope;

#[derive(Debug, thiserror::Error)]
pub enum HttpError {
    #[error("URL inválida: {0}")]
    InvalidUrl(String),
    #[error("Header inválido «{0}»")]
    InvalidHeader(String),
    #[error("No se pudo leer el archivo {0}: {1}")]
    File(String, std::io::Error),
    #[error("JSON de variables GraphQL inválido: {0}")]
    GraphQlVariables(serde_json::Error),
    #[error("{0}")]
    Request(String),
    #[error("No se pudo crear el cliente HTTP: {0}")]
    Client(String),
}

fn describe(e: &reqwest::Error) -> String {
    use std::error::Error;
    let mut msg = if e.is_timeout() {
        "Se agotó el tiempo de espera".to_string()
    } else if e.is_connect() {
        "No se pudo conectar".to_string()
    } else if e.is_redirect() {
        "Demasiadas redirecciones".to_string()
    } else {
        "Error de la petición".to_string()
    };
    let mut src = e.source();
    while let Some(s) = src {
        msg.push_str(": ");
        msg.push_str(&s.to_string());
        src = s.source();
    }
    msg
}

/// Cliente reutilizable (mantiene pool de conexiones y cookies).
#[derive(Clone)]
pub struct HttpClient {
    client: reqwest::Client,
    /// Igual que `client` pero sin tiempo máximo total, para respuestas que
    /// llegan de a poco (eventos del servidor). Comparte las cookies.
    stream_client: reqwest::Client,
    settings: Settings,
}

impl HttpClient {
    pub fn new(settings: &Settings) -> Result<Self, HttpError> {
        let redirect = if settings.follow_redirects {
            reqwest::redirect::Policy::limited(settings.max_redirects)
        } else {
            reqwest::redirect::Policy::none()
        };
        let jar = std::sync::Arc::new(reqwest::cookie::Jar::default());
        let builder = |redirect: reqwest::redirect::Policy, total_timeout: bool| -> Result<reqwest::Client, HttpError> {
            let mut b = reqwest::Client::builder()
                .cookie_provider(jar.clone())
                .redirect(redirect)
                .connect_timeout(Duration::from_secs(settings.timeout_secs.clamp(1, 30)))
                .tls_danger_accept_invalid_certs(!settings.verify_tls)
                .user_agent(concat!("Reqster/", env!("CARGO_PKG_VERSION")));
            if total_timeout && settings.timeout_secs > 0 {
                b = b.timeout(Duration::from_secs(settings.timeout_secs));
            }
            if !settings.proxy.trim().is_empty() {
                let p = reqwest::Proxy::all(settings.proxy.trim())
                    .map_err(|e| HttpError::Client(e.to_string()))?;
                b = b.proxy(p);
            }
            b.build().map_err(|e| HttpError::Client(e.to_string()))
        };
        let stream_redirect = if settings.follow_redirects {
            reqwest::redirect::Policy::limited(settings.max_redirects)
        } else {
            reqwest::redirect::Policy::none()
        };
        let client = builder(redirect, true)?;
        let stream_client = builder(stream_redirect, false)?;
        Ok(Self {
            client,
            stream_client,
            settings: settings.clone(),
        })
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Ejecuta una petición. `auth` es la autenticación ya resuelta (ver
    /// `Collection::effective_auth`); si es `None` se usa la de la petición.
    pub async fn send(
        &self,
        req: &Request,
        auth: Option<&Auth>,
        scope: &VarScope,
    ) -> Result<ResponseData, HttpError> {
        let mut prepared = prepare(req, auth, scope)?;
        let rb = build_request(&self.client, &mut prepared)?;

        let start = Instant::now();
        let resp = rb.send().await.map_err(|e| HttpError::Request(describe(&e)))?;
        let ttfb = start.elapsed();
        let status = resp.status();
        let version = format!("{:?}", resp.version());
        let final_url = resp.url().to_string();
        let headers: Vec<(String, String)> = resp
            .headers()
            .iter()
            .map(|(k, v)| (k.to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned()))
            .collect();
        let cookies: Vec<CookieData> = resp
            .cookies()
            .map(|c| CookieData {
                name: c.name().to_string(),
                value: c.value().to_string(),
                domain: c.domain().unwrap_or_default().to_string(),
                path: c.path().unwrap_or_default().to_string(),
                http_only: c.http_only(),
                secure: c.secure(),
            })
            .collect();
        let body = resp
            .bytes()
            .await
            .map_err(|e| HttpError::Request(describe(&e)))?
            .to_vec();
        let total = start.elapsed();

        Ok(ResponseData {
            status: status.as_u16(),
            status_text: status.canonical_reason().unwrap_or("").to_string(),
            http_version: version,
            final_url,
            headers,
            cookies,
            body,
            ttfb_ms: ttfb.as_secs_f64() * 1000.0,
            total_ms: total.as_secs_f64() * 1000.0,
            sent: SentRequest {
                method: prepared.method,
                url: prepared.url.to_string(),
                headers: prepared
                    .headers
                    .iter()
                    .map(|(k, v)| (k.to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned()))
                    .collect(),
            },
        })
    }
}

fn build_request(client: &reqwest::Client, prepared: &mut Prepared) -> Result<reqwest::RequestBuilder, HttpError> {
    let method = reqwest::Method::from_bytes(prepared.method.as_bytes())
        .map_err(|_| HttpError::Request("método inválido".into()))?;
    let mut rb = client.request(method, prepared.url.clone()).headers(prepared.headers.clone());
    if let Some((u, p)) = &prepared.basic {
        rb = rb.basic_auth(u, Some(p));
    }
    Ok(match std::mem::replace(&mut prepared.body, PreparedBody::None) {
        PreparedBody::None => rb,
        PreparedBody::Bytes(b) => rb.body(b),
        PreparedBody::Multipart(parts) => {
            let mut form = reqwest::multipart::Form::new();
            for p in parts {
                form = match p {
                    MultipartPart::Text(k, v) => form.text(k, v),
                    MultipartPart::File(k, name, bytes) => {
                        form.part(k, reqwest::multipart::Part::bytes(bytes).file_name(name))
                    }
                };
            }
            rb.multipart(form)
        }
    })
}

impl HttpClient {
    /// Envía la petición y devuelve la respuesta sin leer el cuerpo, con el
    /// cliente sin tiempo máximo total. Lo usan los eventos del servidor.
    pub async fn send_streaming(
        &self,
        req: &Request,
        auth: Option<&Auth>,
        scope: &VarScope,
        extra_headers: &[(&str, &str)],
    ) -> Result<reqwest::Response, HttpError> {
        let mut prepared = prepare(req, auth, scope)?;
        for (k, v) in extra_headers {
            let name = HeaderName::from_bytes(k.as_bytes()).map_err(|_| HttpError::InvalidHeader(k.to_string()))?;
            if !prepared.headers.contains_key(&name) {
                let val = HeaderValue::from_str(v).map_err(|_| HttpError::InvalidHeader(k.to_string()))?;
                prepared.headers.insert(name, val);
            }
        }
        let rb = build_request(&self.stream_client, &mut prepared)?;
        rb.send().await.map_err(|e| HttpError::Request(describe(&e)))
    }
}

/// Descripción legible de un error de reqwest.
pub fn describe_error(e: &reqwest::Error) -> String {
    describe(e)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CookieData {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    pub http_only: bool,
    pub secure: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SentRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResponseData {
    pub status: u16,
    pub status_text: String,
    pub http_version: String,
    pub final_url: String,
    pub headers: Vec<(String, String)>,
    pub cookies: Vec<CookieData>,
    pub body: Vec<u8>,
    pub ttfb_ms: f64,
    pub total_ms: f64,
    pub sent: SentRequest,
}

impl ResponseData {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn content_type(&self) -> &str {
        self.header("content-type").unwrap_or("")
    }

    pub fn is_json(&self) -> bool {
        let ct = self.content_type().to_ascii_lowercase();
        ct.contains("json")
            || (ct.is_empty()
                && matches!(self.body.iter().find(|b| !b.is_ascii_whitespace()), Some(b'{') | Some(b'[')))
    }

    pub fn body_text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// Cuerpo formateado: JSON con sangría si se puede, si no el texto tal cual.
    /// Cuerpo con formato: JSON con sangría (respetando el orden y los
    /// números tal como vinieron), y XML o HTML con una etiqueta por línea.
    /// Si no se puede leer, se muestra tal cual.
    pub fn pretty_body(&self) -> String {
        let text = self.body_text();
        match self.syntax() {
            "json" => crate::formato::pretty_json(&text).unwrap_or(text),
            "html" => {
                let xml = !self.content_type().to_ascii_lowercase().contains("html");
                crate::formato::pretty_markup(&text, xml).unwrap_or(text)
            }
            _ => text,
        }
    }

    /// Lenguaje para el resaltado de sintaxis de la respuesta.
    pub fn syntax(&self) -> &'static str {
        let head = &self.body[..self.body.len().min(64 * 1024)];
        let head = String::from_utf8_lossy(head);
        if self.is_json() {
            return "json";
        }
        crate::formato::syntax_for(self.content_type(), &head)
    }

    pub fn is_binary(&self) -> bool {
        let ct = self.content_type().to_ascii_lowercase();
        if ct.starts_with("image/") || ct.starts_with("audio/") || ct.starts_with("video/")
            || ct.contains("pdf") || ct.contains("zip")
        {
            return true;
        }
        // un corte de UTF-8 al final del fragmento no cuenta como binario
        matches!(std::str::from_utf8(&self.body[..self.body.len().min(4096)]), Err(e) if e.error_len().is_some())
    }
}

enum MultipartPart {
    Text(String, String),
    File(String, String, Vec<u8>),
}

enum PreparedBody {
    None,
    Bytes(Vec<u8>),
    Multipart(Vec<MultipartPart>),
}

struct Prepared {
    method: String,
    url: reqwest::Url,
    headers: HeaderMap,
    basic: Option<(String, String)>,
    body: PreparedBody,
}

/// Aplica variables y arma URL, headers, auth y body.
fn prepare(req: &Request, auth: Option<&Auth>, scope: &VarScope) -> Result<Prepared, HttpError> {
    let mut url_str = scope.resolve(req.url_with_path_vars().trim());
    if url_str.is_empty() {
        return Err(HttpError::InvalidUrl("la URL está vacía".into()));
    }
    if !url_str.contains("://") {
        url_str = format!("http://{url_str}");
    }
    let mut url =
        reqwest::Url::parse(&url_str).map_err(|e| HttpError::InvalidUrl(format!("{url_str} ({e})")))?;

    let mut headers = HeaderMap::new();
    for h in req.headers.iter().filter(|h| h.enabled && !h.key.trim().is_empty()) {
        let k = scope.resolve(h.key.trim());
        let v = scope.resolve(&h.value);
        let name = HeaderName::from_bytes(k.as_bytes()).map_err(|_| HttpError::InvalidHeader(k.clone()))?;
        let val = HeaderValue::from_str(&v).map_err(|_| HttpError::InvalidHeader(format!("{k}: {v}")))?;
        headers.append(name, val);
    }

    let mut basic = None;
    let auth = auth.unwrap_or(&req.auth);
    match auth {
        Auth::Inherit | Auth::None => {}
        Auth::Bearer { token } => {
            let v = format!("Bearer {}", scope.resolve(token));
            headers.insert(
                reqwest::header::AUTHORIZATION,
                HeaderValue::from_str(&v).map_err(|_| HttpError::InvalidHeader("Authorization".into()))?,
            );
        }
        Auth::Basic { username, password } => {
            basic = Some((scope.resolve(username), scope.resolve(password)));
        }
        Auth::ApiKey { key, value, location } => {
            let k = scope.resolve(key);
            let v = scope.resolve(value);
            if !k.is_empty() {
                match location {
                    ApiKeyLocation::Header => {
                        let name = HeaderName::from_bytes(k.as_bytes())
                            .map_err(|_| HttpError::InvalidHeader(k.clone()))?;
                        let val = HeaderValue::from_str(&v)
                            .map_err(|_| HttpError::InvalidHeader(format!("{k}: {v}")))?;
                        headers.insert(name, val);
                    }
                    ApiKeyLocation::Query => {
                        url.query_pairs_mut().append_pair(&k, &v);
                    }
                }
            }
        }
    }

    let set_ct = |headers: &mut HeaderMap, ct: &str| {
        if !headers.contains_key(CONTENT_TYPE) {
            headers.insert(CONTENT_TYPE, HeaderValue::from_str(ct).expect("content-type válido"));
        }
    };

    let b = &req.body;
    let body = match b.mode {
        BodyMode::None => PreparedBody::None,
        BodyMode::Raw => {
            set_ct(&mut headers, b.raw_lang.content_type());
            PreparedBody::Bytes(scope.resolve(&b.raw).into_bytes())
        }
        BodyMode::UrlEncoded => {
            set_ct(&mut headers, "application/x-www-form-urlencoded");
            let mut ser = url::form_urlencoded::Serializer::new(String::new());
            for kv in b.urlencoded.iter().filter(|k| k.enabled && !k.key.is_empty()) {
                ser.append_pair(&scope.resolve(&kv.key), &scope.resolve(&kv.value));
            }
            PreparedBody::Bytes(ser.finish().into_bytes())
        }
        BodyMode::FormData => {
            let mut parts = Vec::new();
            for f in b.form_data.iter().filter(|f| f.enabled && !f.key.is_empty()) {
                let k = scope.resolve(&f.key);
                match f.kind {
                    FormFieldKind::Text => parts.push(MultipartPart::Text(k, scope.resolve(&f.value))),
                    FormFieldKind::File => {
                        let path = scope.resolve(&f.value);
                        let bytes = std::fs::read(&path).map_err(|e| HttpError::File(path.clone(), e))?;
                        let name = std::path::Path::new(&path)
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "archivo".into());
                        parts.push(MultipartPart::File(k, name, bytes));
                    }
                }
            }
            PreparedBody::Multipart(parts)
        }
        BodyMode::Binary => {
            let path = scope.resolve(&b.binary_path);
            if path.trim().is_empty() {
                PreparedBody::None
            } else {
                set_ct(&mut headers, "application/octet-stream");
                PreparedBody::Bytes(std::fs::read(&path).map_err(|e| HttpError::File(path.clone(), e))?)
            }
        }
        BodyMode::GraphQl => {
            set_ct(&mut headers, "application/json");
            let vars_txt = scope.resolve(&b.graphql_variables);
            let variables: serde_json::Value = if vars_txt.trim().is_empty() {
                serde_json::json!({})
            } else {
                serde_json::from_str(&vars_txt).map_err(HttpError::GraphQlVariables)?
            };
            let payload = serde_json::json!({
                "query": scope.resolve(&b.graphql_query),
                "variables": variables,
            });
            PreparedBody::Bytes(serde_json::to_vec(&payload).expect("json"))
        }
    };

    Ok(Prepared {
        method: req.method.as_str().to_string(),
        url,
        headers,
        basic,
        body,
    })
}

/// Headers y autenticación resueltos como pares de texto, para WebSocket y
/// gRPC. Devuelve `(headers, params extra para la URL)`; la API Key en query
/// va en el segundo.
pub fn header_pairs(
    req: &Request,
    auth: Option<&Auth>,
    scope: &VarScope,
) -> Result<(Vec<(String, String)>, Vec<(String, String)>), HttpError> {
    use base64::Engine;
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut query = Vec::new();
    for h in req.headers.iter().filter(|h| h.enabled && !h.key.trim().is_empty()) {
        let k = scope.resolve(h.key.trim());
        HeaderName::from_bytes(k.as_bytes()).map_err(|_| HttpError::InvalidHeader(k.clone()))?;
        headers.push((k, scope.resolve(&h.value)));
    }
    let set = |headers: &mut Vec<(String, String)>, k: &str, v: String| {
        headers.retain(|(hk, _)| !hk.eq_ignore_ascii_case(k));
        headers.push((k.to_string(), v));
    };
    match auth.unwrap_or(&req.auth) {
        Auth::Inherit | Auth::None => {}
        Auth::Bearer { token } => set(&mut headers, "authorization", format!("Bearer {}", scope.resolve(token))),
        Auth::Basic { username, password } => {
            let raw = format!("{}:{}", scope.resolve(username), scope.resolve(password));
            let enc = base64::engine::general_purpose::STANDARD.encode(raw);
            set(&mut headers, "authorization", format!("Basic {enc}"));
        }
        Auth::ApiKey { key, value, location } => {
            let k = scope.resolve(key);
            if !k.is_empty() {
                match location {
                    ApiKeyLocation::Header => {
                        HeaderName::from_bytes(k.as_bytes()).map_err(|_| HttpError::InvalidHeader(k.clone()))?;
                        set(&mut headers, &k.to_ascii_lowercase(), scope.resolve(value));
                    }
                    ApiKeyLocation::Query => query.push((k, scope.resolve(value))),
                }
            }
        }
    }
    Ok((headers, query))
}
