//! Estado de la aplicación y lógica (sin dibujo).

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use reqster_core::{
    ApiKeyLocation, Auth, BodyMode, Collection, Environment, Folder, FormField, FormFieldKind,
    HistoryEntry, HttpClient, Item, KeyValue, Method, RawLang, Request, RequestKind, ResponseData,
    VarScope, Workspace, codegen, curl, grpc, intercambio, script, store, ws,
};
use gpui_kit::component::{
    WindowExt as _,
    input::{EditorState, InputEvent, InputState, TextareaState},
};
use gpui_kit::*;
use uuid::Uuid;

use crate::kv::{KvEditor, KvEvent};

actions!(reqster, [SendRequest, SaveRequest, NewTab, CloseTab]);

pub enum RespState {
    Ok(Box<ResponseData>),
    Err(String),
    Cancelled,
}

/// Estado de la conexión WebSocket de una pestaña.
pub enum WsInfo {
    Idle,
    Connecting,
    Open {
        status: u16,
        ms: f64,
    },
    Closed {
        code: Option<u16>,
        reason: String,
        by_server: bool,
    },
    Failed(String),
}

/// Estado del esquema gRPC (métodos disponibles) de una pestaña.
pub enum SchemaState {
    Idle,
    Loading,
    Ready(Arc<grpc::GrpcSchema>),
    Failed(String),
}

/// Resultado (parcial o final) de una llamada gRPC.
#[derive(Default)]
pub struct GrpcView {
    pub headers: Vec<(String, String)>,
    pub messages: Vec<String>,
    pub status: Option<grpc::GrpcStatus>,
    pub error: Option<String>,
    pub cancelled: bool,
}

pub struct Tab {
    pub uid: Uuid,
    pub req: Request,
    pub coll: Option<Uuid>,
    pub dirty: bool,
    pub sending: bool,
    pub job: Option<tokio::task::AbortHandle>,
    pub response: Option<RespState>,
    /// Scripts y pruebas del último envío (sin el cuerpo de la respuesta).
    pub exchange: Option<Box<script::Exchange>>,
    // WebSocket
    pub ws_tx: Option<tokio::sync::mpsc::UnboundedSender<ws::WsCommand>>,
    pub ws_info: WsInfo,
    pub ws_log: Vec<ws::WsMessage>,
    /// Encabezados de la última conexión; se conservan después de cerrar.
    pub ws_handshake: Vec<(String, String)>,
    // gRPC
    pub schema: SchemaState,
    pub grpc: Option<GrpcView>,
}

impl Tab {
    pub fn new(req: Request, coll: Option<Uuid>) -> Self {
        Self {
            uid: Uuid::new_v4(),
            req,
            coll,
            dirty: false,
            sending: false,
            job: None,
            response: None,
            exchange: None,
            ws_tx: None,
            ws_info: WsInfo::Idle,
            ws_log: Vec::new(),
            ws_handshake: Vec::new(),
            schema: SchemaState::Idle,
            grpc: None,
        }
    }

    pub fn ws_open(&self) -> bool {
        self.ws_tx.is_some()
    }

    pub fn title(&self) -> String {
        if self.req.name == Request::default().name && !self.req.url.trim().is_empty() {
            let u = self.req.url.trim();
            let short: String = u.chars().take(28).collect();
            if short.len() < u.len() { format!("{short}…") } else { short }
        } else {
            self.req.name.clone()
        }
    }
}

pub struct RunRow {
    pub name: String,
    pub method: Method,
    pub kind: RequestKind,
    pub status: Option<u16>,
    /// Código de estado gRPC (0 = OK).
    pub grpc_code: Option<i32>,
    pub skipped: bool,
    pub ms: f64,
    pub error: Option<String>,
    /// Vuelta (desde 0) cuando se recorre varias veces.
    pub iteration: usize,
    pub passed: usize,
    pub failed: usize,
    /// Pruebas que fallaron, con su mensaje.
    pub failures: Vec<String>,
    /// Cambios de variables que dejaron los scripts, para guardarlos.
    pub changes: Vec<script::VarChange>,
}

impl RunRow {
    pub fn ok(&self) -> bool {
        self.failed == 0
            && match self.kind {
                RequestKind::Grpc => self.grpc_code == Some(0),
                _ => matches!(self.status, Some(s) if s < 400),
            }
    }
}

pub struct Runner {
    pub collection: String,
    pub total: usize,
    pub rounds: usize,
    pub rows: Vec<RunRow>,
    pub done: bool,
}

/// Qué edita el diálogo de entorno.
#[derive(Clone, Copy, PartialEq)]
pub enum EnvTarget {
    New,
    Env(Uuid),
    Globals,
    CollectionVars(Uuid),
}

pub struct Reqster {
    pub focus: FocusHandle,
    pub ws: Workspace,
    pub ws_path: PathBuf,
    /// Falso si el archivo de datos no se pudo leer ni apartar: no se guarda encima.
    pub ws_writable: bool,
    /// Aviso de recuperación para mostrar al abrir.
    pub startup_notice: Option<String>,
    pub rt: Arc<tokio::runtime::Runtime>,
    pub client: Arc<HttpClient>,
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub dark: bool,

    pub req_section: usize,
    pub resp_section: usize,
    pub side_section: usize,
    pub collapsed: HashSet<Uuid>,

    // Editores ligados a la pestaña activa
    pub url: Entity<InputState>,
    pub params: Entity<KvEditor>,
    pub headers: Entity<KvEditor>,
    pub raw: Entity<EditorState>,
    pub form: Entity<KvEditor>,
    pub binary: Entity<InputState>,
    pub gql_query: Entity<EditorState>,
    pub gql_vars: Entity<EditorState>,
    pub auth_token: Entity<InputState>,
    pub auth_user: Entity<InputState>,
    pub auth_pass: Entity<InputState>,
    pub auth_key: Entity<InputState>,
    pub auth_value: Entity<InputState>,
    pub resp_body: Entity<EditorState>,
    /// Código generado en el diálogo "Generar código".
    pub code_view: Entity<EditorState>,
    pub code_lang: codegen::Lang,
    pub ws_msg: Entity<EditorState>,
    pub grpc_msg: Entity<EditorState>,
    pub grpc_protos: Entity<TextareaState>,
    pub grpc_imports: Entity<TextareaState>,
    pub pre_script: Entity<EditorState>,
    pub test_script: Entity<EditorState>,
    /// 0 = script previo, 1 = pruebas.
    pub script_section: usize,

    // Entradas de los diálogos
    pub dlg_name: Entity<InputState>,
    pub dlg_name2: Entity<InputState>,
    pub dlg_text: Entity<TextareaState>,
    pub dlg_kv: Entity<KvEditor>,
    pub dlg_coll: Option<Uuid>,
    pub dlg_env: EnvTarget,
    pub dlg_flag_a: bool,
    pub dlg_flag_b: bool,
    pub dlg_pre: Entity<EditorState>,
    pub dlg_test: Entity<EditorState>,
    pub dlg_rounds: Entity<InputState>,
    pub dlg_data: Entity<InputState>,

    pub runner: Option<Runner>,
    _subs: Vec<Subscription>,
}

fn input(window: &mut Window, cx: &mut App, ph: &str) -> Entity<InputState> {
    let ph = ph.to_string();
    cx.new(|cx| InputState::new(window, cx).placeholder(ph))
}

fn editor(window: &mut Window, cx: &mut App, lang: &str) -> Entity<EditorState> {
    let lang = lang.to_string();
    cx.new(|cx| EditorState::new(window, cx).language(lang))
}

impl Reqster {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let ws_path = store::workspace_path();
        let loaded = store::load_or_recover(&ws_path);
        if let Some(n) = &loaded.notice {
            eprintln!("{n}");
        }
        let ws_writable = loaded.writable;
        let startup_notice = loaded.notice;
        let ws = loaded.workspace;
        let rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("runtime de tokio"),
        );
        let client = {
            let _g = rt.enter();
            Arc::new(HttpClient::new(&ws.settings).unwrap_or_else(|_| {
                HttpClient::new(&Default::default()).expect("cliente HTTP")
            }))
        };

        let url = input(window, cx, "https://api.ejemplo.com/recurso o {{base_url}}/ruta");
        let params = cx.new(|cx| KvEditor::new("params", "Clave", "Valor", window, cx));
        let headers = cx.new(|cx| KvEditor::new("headers", "Encabezado", "Valor", window, cx));
        let form = cx.new(|cx| KvEditor::new("form", "Campo", "Valor (@ruta para archivo)", window, cx));
        let raw = editor(window, cx, "json");
        let binary = input(window, cx, "Ruta del archivo a enviar");
        let gql_query = editor(window, cx, "graphql");
        let gql_vars = editor(window, cx, "json");
        let auth_token = input(window, cx, "Token");
        let auth_user = input(window, cx, "Usuario");
        let auth_pass = cx.new(|cx| InputState::new(window, cx).placeholder("Contraseña").masked(true));
        let auth_key = input(window, cx, "Nombre (ej. X-API-Key)");
        let auth_value = input(window, cx, "Valor");
        let resp_body = editor(window, cx, "json");
        let code_view = cx.new(|cx| {
            let mut s = EditorState::new(window, cx).language("bash");
            s.set_readonly(true, cx);
            s
        });
        let ws_msg = editor(window, cx, "json");
        let grpc_msg = editor(window, cx, "json");
        let pre_script = editor(window, cx, "javascript");
        let test_script = editor(window, cx, "javascript");
        let dlg_pre = editor(window, cx, "javascript");
        let dlg_test = editor(window, cx, "javascript");
        let dlg_rounds = input(window, cx, "1");
        let dlg_data = input(window, cx, "Archivo CSV o JSON (opcional)");
        let grpc_protos = cx.new(|cx| {
            TextareaState::new(window, cx).rows(3).placeholder("/ruta/al/servicio.proto (uno por línea)")
        });
        let grpc_imports = cx.new(|cx| {
            TextareaState::new(window, cx).rows(2).placeholder("Carpetas para los import (una por línea, opcional)")
        });
        let dlg_name = input(window, cx, "Nombre");
        let dlg_name2 = input(window, cx, "");
        let dlg_text = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(12)
                .placeholder("Pegá aquí el JSON de una colección o un entorno, o un comando cURL")
        });
        let dlg_kv = cx.new(|cx| KvEditor::new("dlgkv", "Variable", "Valor", window, cx));

        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(&url, window, |this, st, ev: &InputEvent, window, cx| match ev {
            InputEvent::Change => {
                let v = st.read(cx).value().to_string();
                let tab = this.tab_mut();
                tab.req.url = v;
                tab.req.sync_params_from_url();
                tab.dirty = true;
                let p = tab.req.params.clone();
                this.params.update(cx, |e, cx| e.set_rows(&p, window, cx));
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.send(window, cx),
            _ => {}
        }));
        subs.push(cx.subscribe_in(&params, window, |this, st, _: &KvEvent, window, cx| {
            let rows = st.read(cx).rows(cx);
            let tab = this.tab_mut();
            tab.req.params = rows;
            tab.req.sync_url_from_params();
            tab.dirty = true;
            let u = tab.req.url.clone();
            this.url.update(cx, |s, cx| s.set_value(u, window, cx));
            cx.notify();
        }));
        subs.push(cx.subscribe(&headers, |this, st, _: &KvEvent, cx| {
            let rows = st.read(cx).rows(cx);
            let tab = this.tab_mut();
            tab.req.headers = rows;
            tab.dirty = true;
            cx.notify();
        }));
        subs.push(cx.subscribe(&form, |this, st, _: &KvEvent, cx| {
            let rows = st.read(cx).rows(cx);
            let tab = this.tab_mut();
            if tab.req.body.mode == BodyMode::FormData {
                tab.req.body.form_data = rows.into_iter().map(kv_to_field).collect();
            } else {
                tab.req.body.urlencoded = rows;
            }
            tab.dirty = true;
            cx.notify();
        }));
        let text_sub = |cx: &mut Context<Self>,
                        e: &Entity<InputState>,
                        f: fn(&mut Request, String)| {
            cx.subscribe(e, move |this, st, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    let v = st.read(cx).value().to_string();
                    let tab = this.tab_mut();
                    f(&mut tab.req, v);
                    tab.dirty = true;
                    cx.notify();
                }
            })
        };
        subs.push(text_sub(cx, &binary, |r, v| r.body.binary_path = v));
        subs.push(text_sub(cx, &auth_token, |r, v| {
            if let Auth::Bearer { token } = &mut r.auth {
                *token = v;
            }
        }));
        subs.push(text_sub(cx, &auth_user, |r, v| {
            if let Auth::Basic { username, .. } = &mut r.auth {
                *username = v;
            }
        }));
        subs.push(text_sub(cx, &auth_pass, |r, v| {
            if let Auth::Basic { password, .. } = &mut r.auth {
                *password = v;
            }
        }));
        subs.push(text_sub(cx, &auth_key, |r, v| {
            if let Auth::ApiKey { key, .. } = &mut r.auth {
                *key = v;
            }
        }));
        subs.push(text_sub(cx, &auth_value, |r, v| {
            if let Auth::ApiKey { value, .. } = &mut r.auth {
                *value = v;
            }
        }));
        let editor_sub = |cx: &mut Context<Self>,
                          e: &Entity<EditorState>,
                          f: fn(&mut Request, String)| {
            cx.subscribe(e, move |this, st, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    let v = st.read(cx).value().to_string();
                    let tab = this.tab_mut();
                    f(&mut tab.req, v);
                    tab.dirty = true;
                    cx.notify();
                }
            })
        };
        subs.push(editor_sub(cx, &raw, |r, v| r.body.raw = v));
        subs.push(editor_sub(cx, &gql_query, |r, v| r.body.graphql_query = v));
        subs.push(editor_sub(cx, &gql_vars, |r, v| r.body.graphql_variables = v));
        subs.push(editor_sub(cx, &ws_msg, |r, v| r.ws.message = v));
        subs.push(editor_sub(cx, &grpc_msg, |r, v| r.grpc.message = v));
        subs.push(editor_sub(cx, &pre_script, |r, v| r.scripts.pre_request = v));
        subs.push(editor_sub(cx, &test_script, |r, v| r.scripts.tests = v));
        let lines_sub = |cx: &mut Context<Self>,
                         e: &Entity<TextareaState>,
                         f: fn(&mut Request, Vec<String>)| {
            cx.subscribe(e, move |this, st, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    let v = st.read(cx).value().to_string();
                    let lines = v.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
                    let tab = this.tab_mut();
                    f(&mut tab.req, lines);
                    tab.dirty = true;
                    // el esquema cargado ya no corresponde
                    if !tab.req.grpc.use_reflection {
                        tab.schema = SchemaState::Idle;
                    }
                    cx.notify();
                }
            })
        };
        subs.push(lines_sub(cx, &grpc_protos, |r, v| r.grpc.proto_files = v));
        subs.push(lines_sub(cx, &grpc_imports, |r, v| r.grpc.import_paths = v));

        let mut this = Self {
            focus: cx.focus_handle(),
            ws,
            ws_path,
            ws_writable,
            startup_notice,
            rt,
            client,
            tabs: vec![Tab::new(Request::default(), None)],
            active: 0,
            dark: true,
            req_section: 0,
            resp_section: 0,
            side_section: 0,
            collapsed: HashSet::new(),
            url,
            params,
            headers,
            raw,
            form,
            binary,
            gql_query,
            gql_vars,
            auth_token,
            auth_user,
            auth_pass,
            auth_key,
            auth_value,
            resp_body,
            code_view,
            code_lang: codegen::Lang::Curl,
            ws_msg,
            grpc_msg,
            grpc_protos,
            grpc_imports,
            pre_script,
            test_script,
            script_section: 1,
            dlg_name,
            dlg_name2,
            dlg_text,
            dlg_kv,
            dlg_coll: None,
            dlg_env: EnvTarget::New,
            dlg_flag_a: false,
            dlg_flag_b: false,
            dlg_pre,
            dlg_test,
            dlg_rounds,
            dlg_data,
            runner: None,
            _subs: subs,
        };
        this.load_editors(window, cx);
        this
    }

    pub fn tab(&self) -> &Tab {
        &self.tabs[self.active.min(self.tabs.len() - 1)]
    }

    pub fn tab_mut(&mut self) -> &mut Tab {
        let ix = self.active.min(self.tabs.len() - 1);
        &mut self.tabs[ix]
    }

    pub fn persist(&self) {
        if !self.ws_writable {
            return;
        }
        if let Err(e) = store::save(&self.ws_path, &self.ws) {
            eprintln!("no se pudo guardar el espacio de trabajo: {e}");
        }
    }

    /// Copia la petición de la pestaña activa a los editores (sin disparar eventos).
    pub fn load_editors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let req = self.tab().req.clone();
        self.url.update(cx, |s, cx| s.set_value(req.url.clone(), window, cx));
        self.params.update(cx, |e, cx| e.set_rows(&req.params, window, cx));
        self.headers.update(cx, |e, cx| e.set_rows(&req.headers, window, cx));
        self.load_body_editors(window, cx);
        self.load_auth_editors(window, cx);
        self.ws_msg.update(cx, |s, cx| s.set_value(req.ws.message.clone(), window, cx));
        self.grpc_msg.update(cx, |s, cx| s.set_value(req.grpc.message.clone(), window, cx));
        self.grpc_protos.update(cx, |s, cx| s.set_value(req.grpc.proto_files.join("\n"), window, cx));
        self.grpc_imports.update(cx, |s, cx| s.set_value(req.grpc.import_paths.join("\n"), window, cx));
        self.pre_script.update(cx, |s, cx| s.set_value(req.scripts.pre_request.clone(), window, cx));
        self.test_script.update(cx, |s, cx| s.set_value(req.scripts.tests.clone(), window, cx));
        // Mostrar primero el script que tenga algo (las pruebas si están los dos o ninguno).
        self.script_section = if !req.scripts.pre_request.trim().is_empty() && req.scripts.tests.trim().is_empty() { 0 } else { 1 };
        self.show_response(window, cx);
        cx.notify();
    }

    pub fn load_body_editors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let body = self.tab().req.body.clone();
        self.raw.update(cx, |s, cx| s.set_value(body.raw.clone(), window, cx));
        let rows: Vec<KeyValue> = if body.mode == BodyMode::FormData {
            body.form_data.iter().map(field_to_kv).collect()
        } else {
            body.urlencoded.clone()
        };
        self.form.update(cx, |e, cx| e.set_rows(&rows, window, cx));
        self.binary.update(cx, |s, cx| s.set_value(body.binary_path.clone(), window, cx));
        self.gql_query.update(cx, |s, cx| s.set_value(body.graphql_query.clone(), window, cx));
        self.gql_vars.update(cx, |s, cx| s.set_value(body.graphql_variables.clone(), window, cx));
    }

    pub fn load_auth_editors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (t, u, p, k, v) = match self.tab().req.auth.clone() {
            Auth::Bearer { token } => (token, String::new(), String::new(), String::new(), String::new()),
            Auth::Basic { username, password } => (String::new(), username, password, String::new(), String::new()),
            Auth::ApiKey { key, value, .. } => (String::new(), String::new(), String::new(), key, value),
            _ => Default::default(),
        };
        self.auth_token.update(cx, |s, cx| s.set_value(t, window, cx));
        self.auth_user.update(cx, |s, cx| s.set_value(u, window, cx));
        self.auth_pass.update(cx, |s, cx| s.set_value(p, window, cx));
        self.auth_key.update(cx, |s, cx| s.set_value(k, window, cx));
        self.auth_value.update(cx, |s, cx| s.set_value(v, window, cx));
    }

    pub fn show_response(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let max = self.ws.settings.max_display_mb.max(1) * 1024 * 1024;
        if self.tab().req.kind == RequestKind::Grpc {
            let text = self.tab().grpc.as_ref().map(grpc_text).unwrap_or_default();
            self.resp_body.update(cx, |s, cx| s.set_value(text, window, cx));
            return;
        }
        let text = match &self.tab().response {
            Some(RespState::Ok(r)) if !r.is_binary() => {
                let mut t = r.pretty_body();
                if t.len() > max {
                    let mut cut = max;
                    while !t.is_char_boundary(cut) {
                        cut -= 1;
                    }
                    t.truncate(cut);
                    t.push_str("\n\n… (respuesta recortada para mostrarla; guardala en un archivo para verla entera)");
                }
                t
            }
            _ => String::new(),
        };
        self.resp_body.update(cx, |s, cx| s.set_value(text, window, cx));
    }

    // ---------- pestañas ----------

    pub fn select_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix < self.tabs.len() && ix != self.active {
            self.active = ix;
            self.load_editors(window, cx);
        }
    }

    pub fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_request(Request::default(), None, window, cx);
    }

    pub fn open_request(&mut self, req: Request, coll: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        if coll.is_some() {
            if let Some(ix) = self.tabs.iter().position(|t| t.coll == coll && t.req.id == req.id) {
                self.select_tab(ix, window, cx);
                return;
            }
        }
        // Reusar una pestaña vacía y sin cambios
        let reuse = {
            let t = self.tab();
            !t.dirty && t.coll.is_none() && t.req.url.is_empty() && t.response.is_none() && !t.sending && !t.ws_open()
        };
        if reuse {
            let ix = self.active;
            self.tabs[ix] = Tab::new(req, coll);
        } else {
            self.tabs.push(Tab::new(req, coll));
            self.active = self.tabs.len() - 1;
        }
        self.load_editors(window, cx);
    }

    pub fn close_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.tabs.len() {
            return;
        }
        if let Some(job) = self.tabs[ix].job.take() {
            job.abort();
        }
        self.tabs.remove(ix);
        if self.tabs.is_empty() {
            self.tabs.push(Tab::new(Request::default(), None));
        }
        if self.active >= self.tabs.len() || self.active > ix {
            self.active = self.active.saturating_sub(1).min(self.tabs.len() - 1);
        }
        self.load_editors(window, cx);
    }

    // ---------- edición de la petición ----------

    pub fn set_method(&mut self, m: Method, window: &mut Window, cx: &mut Context<Self>) {
        let t = self.tab_mut();
        t.req.method = m;
        t.dirty = true;
        self.set_kind(RequestKind::Http, window, cx);
        cx.notify();
    }

    pub fn set_body_mode(&mut self, mode: BodyMode, window: &mut Window, cx: &mut Context<Self>) {
        let t = self.tab_mut();
        t.req.body.mode = mode;
        t.dirty = true;
        self.load_body_editors(window, cx);
        cx.notify();
    }

    pub fn set_raw_lang(&mut self, lang: RawLang, cx: &mut Context<Self>) {
        let t = self.tab_mut();
        t.req.body.raw_lang = lang;
        t.dirty = true;
        cx.notify();
    }

    pub fn set_auth_kind(&mut self, kind: usize, window: &mut Window, cx: &mut Context<Self>) {
        let v = |e: &Entity<InputState>, cx: &Context<Self>| e.read(cx).value().to_string();
        let auth = match kind {
            0 => Auth::Inherit,
            1 => Auth::None,
            2 => Auth::Bearer { token: v(&self.auth_token, cx) },
            3 => Auth::Basic { username: v(&self.auth_user, cx), password: v(&self.auth_pass, cx) },
            _ => Auth::ApiKey {
                key: v(&self.auth_key, cx),
                value: v(&self.auth_value, cx),
                location: ApiKeyLocation::Header,
            },
        };
        let t = self.tab_mut();
        t.req.auth = auth;
        t.dirty = true;
        self.load_auth_editors(window, cx);
        cx.notify();
    }

    pub fn set_apikey_location(&mut self, loc: ApiKeyLocation, cx: &mut Context<Self>) {
        let t = self.tab_mut();
        if let Auth::ApiKey { location, .. } = &mut t.req.auth {
            *location = loc;
            t.dirty = true;
        }
        cx.notify();
    }

    pub fn effective_auth_for(&self, req: &Request, coll: Option<Uuid>) -> Auth {
        self.effective_auth(req, coll)
    }

    fn effective_auth(&self, req: &Request, coll: Option<Uuid>) -> Auth {
        match &req.auth {
            Auth::Inherit => coll
                .and_then(|c| self.ws.collection(c))
                .map(|c| c.parent_auth(req.id))
                .unwrap_or(Auth::None),
            a => a.clone(),
        }
    }

    pub fn scope(&self, coll: Option<Uuid>) -> VarScope {
        VarScope::for_request(&self.ws, coll)
    }

    // ---------- envío ----------

    pub fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.tab().req.kind {
            RequestKind::WebSocket => {
                if self.tab().ws_open() {
                    self.ws_send_current(window, cx);
                } else {
                    self.ws_connect(window, cx);
                }
                return;
            }
            RequestKind::Sse => {
                if self.tab().ws_open() {
                    self.ws_disconnect(cx);
                } else {
                    self.sse_connect(window, cx);
                }
                return;
            }
            RequestKind::Grpc => {
                self.grpc_invoke(window, cx);
                return;
            }
            RequestKind::Http => {}
        }
        if self.tab().sending {
            return;
        }
        if self.tab().req.url.trim().is_empty() {
            window.push_notification("Escribí una URL antes de enviar.", cx);
            return;
        }
        let (req, coll, uid) = {
            let t = self.tab();
            (t.req.clone(), t.coll, t.uid)
        };
        let auth = self.effective_auth(&req, coll);
        let parents = self.parent_scripts(&req, coll);
        let mut vars = script::VarSnapshot::from_workspace(&self.ws, coll);
        let client = self.client.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let req2 = req.clone();
        let handle = self.rt.spawn(async move {
            let ex = script::execute(&client, &req2, &auth, &parents, &mut vars, 0).await;
            let _ = tx.send(ex);
        });
        let t = self.tab_mut();
        t.job = Some(handle.abort_handle());
        t.sending = true;
        t.response = None;
        t.exchange = None;
        self.show_response(window, cx);
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let res = rx.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let (outcome, ex) = match res {
                    Ok(mut ex) => {
                        let resp = std::mem::replace(&mut ex.response, Err(String::new()));
                        let outcome = match resp {
                            Ok(r) => RespState::Ok(Box::new(r)),
                            Err(e) => {
                                ex.response = Err(e.clone());
                                RespState::Err(e)
                            }
                        };
                        (outcome, Some(Box::new(ex)))
                    }
                    Err(_) => (RespState::Cancelled, None),
                };
                if let Some(ex) = &ex {
                    this.save_script_changes(coll, &ex.changes);
                }
                this.finish(uid, req, outcome, window, cx);
                if let Some(t) = this.tabs.iter_mut().find(|t| t.uid == uid) {
                    t.exchange = ex;
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Scripts de la colección y de las carpetas por encima de la petición,
    /// solo si está guardada en esa colección.
    pub fn parent_scripts(&self, req: &Request, coll: Option<Uuid>) -> Vec<(String, reqster_core::Scripts)> {
        coll.and_then(|c| self.ws.collection(c))
            .map(|c| c.parent_scripts(req.id))
            .unwrap_or_default()
    }

    /// Guarda las variables que cambiaron los scripts (entorno, colección y globales).
    pub fn save_script_changes(&mut self, coll: Option<Uuid>, changes: &[script::VarChange]) {
        if !changes.is_empty() && script::apply_to_workspace(&mut self.ws, coll, changes) > 0 {
            self.persist();
        }
    }

    pub fn set_script_section(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.script_section = ix;
        cx.notify();
    }

    /// Agrega un fragmento de código al final del script que se está viendo.
    pub fn insert_snippet(&mut self, code: &str, window: &mut Window, cx: &mut Context<Self>) {
        let ed = if self.script_section == 0 { self.pre_script.clone() } else { self.test_script.clone() };
        let cur = ed.read(cx).value().to_string();
        let next = if cur.trim().is_empty() {
            code.to_string()
        } else {
            format!("{}\n\n{code}", cur.trim_end())
        };
        ed.update(cx, |s, cx| s.set_value(next.clone(), window, cx));
        let pre = self.script_section == 0;
        let tab = self.tab_mut();
        if pre {
            tab.req.scripts.pre_request = next;
        } else {
            tab.req.scripts.tests = next;
        }
        tab.dirty = true;
        cx.notify();
    }

    /// Guarda los scripts del diálogo en la colección o en una de sus carpetas.
    pub fn save_scripts(&mut self, cid: Uuid, folder: Option<Uuid>, cx: &mut Context<Self>) {
        let pre = self.dlg_pre.read(cx).value().to_string();
        let tests = self.dlg_test.read(cx).value().to_string();
        if let Some(c) = self.ws.collection_mut(cid) {
            let scripts = match folder {
                None => Some(&mut c.scripts),
                Some(fid) => match c.find_mut(fid) {
                    Some(Item::Folder(f)) => Some(&mut f.scripts),
                    _ => None,
                },
            };
            if let Some(sc) = scripts {
                sc.pre_request = pre;
                sc.tests = tests;
                self.persist();
            }
        }
        cx.notify();
    }

    /// Crea una carpeta vacía al final de la colección y devuelve su id.
    pub fn new_folder(&mut self, cid: Uuid, name: String, cx: &mut Context<Self>) -> Option<Uuid> {
        let name = if name.trim().is_empty() { "Nueva carpeta".to_string() } else { name.trim().to_string() };
        let folder = Folder::new(name);
        let id = folder.id;
        let c = self.ws.collection_mut(cid)?;
        c.items.push(Item::Folder(folder));
        self.collapsed.remove(&cid);
        self.persist();
        cx.notify();
        Some(id)
    }

    pub fn rename_folder(&mut self, cid: Uuid, fid: Uuid, name: String, cx: &mut Context<Self>) {
        if name.trim().is_empty() {
            return;
        }
        if let Some(Item::Folder(f)) = self.ws.collection_mut(cid).and_then(|c| c.find_mut(fid)) {
            f.name = name.trim().to_string();
            self.persist();
        }
        cx.notify();
    }

    /// Agrega una petición nueva dentro de una carpeta y la abre.
    pub fn add_request_to_folder(&mut self, cid: Uuid, fid: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let req = Request::default();
        if let Some(Item::Folder(f)) = self.ws.collection_mut(cid).and_then(|c| c.find_mut(fid)) {
            f.items.push(Item::Request(req.clone()));
        } else {
            return;
        }
        self.collapsed.remove(&cid);
        self.collapsed.remove(&fid);
        self.persist();
        self.open_request(req, Some(cid), window, cx);
    }

    /// Borra una carpeta con todo lo que tiene. Las pestañas abiertas de sus
    /// peticiones quedan como peticiones sueltas, sin perder lo escrito.
    pub fn delete_folder(&mut self, cid: Uuid, fid: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.ws.collection_mut(cid) else { return };
        let Some(Item::Folder(f)) = c.remove(fid) else { return };
        let mut ids = Vec::new();
        fn walk(items: &[Item], out: &mut Vec<Uuid>) {
            for it in items {
                match it {
                    Item::Request(r) => out.push(r.id),
                    Item::Folder(f) => walk(&f.items, out),
                }
            }
        }
        walk(&f.items, &mut ids);
        for t in &mut self.tabs {
            if t.coll == Some(cid) && ids.contains(&t.req.id) {
                t.coll = None;
                t.dirty = true;
            }
        }
        self.persist();
        let n = ids.len();
        let msg = match n {
            0 => format!("Carpeta «{}» eliminada.", f.name),
            1 => format!("Carpeta «{}» eliminada, con 1 petición.", f.name),
            _ => format!("Carpeta «{}» eliminada, con {n} peticiones.", f.name),
        };
        window.push_notification(msg, cx);
        cx.notify();
    }

    fn finish(&mut self, uid: Uuid, req: Request, outcome: RespState, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(outcome, RespState::Cancelled) {
            let (status, ms) = match &outcome {
                RespState::Ok(r) => (Some(r.status), r.total_ms as u64),
                _ => (None, 0),
            };
            self.ws.push_history(HistoryEntry {
                id: Uuid::new_v4(),
                at: chrono::Utc::now(),
                request: req,
                status,
                duration_ms: ms,
            });
            self.persist();
        }
        let Some(ix) = self.tabs.iter().position(|t| t.uid == uid) else {
            return;
        };
        let t = &mut self.tabs[ix];
        t.sending = false;
        t.job = None;
        t.response = Some(outcome);
        if ix == self.active {
            self.show_response(window, cx);
        }
        cx.notify();
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(job) = self.tab_mut().job.take() {
            job.abort();
        }
        cx.notify();
    }

    pub fn copy_curl(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (req, coll) = (self.tab().req.clone(), self.tab().coll);
        let auth = self.effective_auth(&req, coll);
        let s = curl::to_curl(&req, &auth, &self.scope(coll));
        cx.write_to_clipboard(ClipboardItem::new_string(s));
        window.push_notification("Comando cURL copiado.", cx);
    }

    /// Código para repetir la petición de la pestaña activa.
    pub fn generated_code(&self, lang: codegen::Lang) -> String {
        let (req, coll) = (self.tab().req.clone(), self.tab().coll);
        let auth = self.effective_auth(&req, coll);
        codegen::generate(lang, &req, &auth, &self.scope(coll))
    }

    pub fn set_code_lang(&mut self, lang: codegen::Lang, window: &mut Window, cx: &mut Context<Self>) {
        self.code_lang = lang;
        let code = self.generated_code(lang);
        self.code_view.update(cx, |s, cx| {
            s.set_highlighter(lang.highlight(), cx);
            s.set_value(code, window, cx);
        });
        cx.notify();
    }

    pub fn copy_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let code = self.generated_code(self.code_lang);
        cx.write_to_clipboard(ClipboardItem::new_string(code));
        window.push_notification(format!("Código en {} copiado.", self.code_lang.label()), cx);
    }

    pub fn copy_response(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(RespState::Ok(r)) = &self.tab().response {
            cx.write_to_clipboard(ClipboardItem::new_string(r.pretty_body()));
            window.push_notification("Respuesta copiada.", cx);
        }
    }

    pub fn save_response_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(RespState::Ok(r)) = &self.tab().response else { return };
        let body = r.body.clone();
        if let Some(path) = rfd::FileDialog::new().set_file_name("respuesta").save_file() {
            match std::fs::write(&path, body) {
                Ok(_) => window.push_notification(format!("Guardada en {}", path.display()), cx),
                Err(e) => window.push_notification(format!("No se pudo guardar: {e}"), cx),
            }
        }
    }

    // ---------- colecciones ----------

    /// Guarda la pestaña activa en su colección. Devuelve false si no tiene.
    pub fn save_in_place(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (req, coll) = (self.tab().req.clone(), self.tab().coll);
        let Some(cid) = coll else { return false };
        let Some(c) = self.ws.collection_mut(cid) else { return false };
        match c.find_mut(req.id) {
            Some(Item::Request(r)) => *r = req,
            _ => c.items.push(Item::Request(req)),
        }
        self.tab_mut().dirty = false;
        self.persist();
        window.push_notification("Petición guardada.", cx);
        cx.notify();
        true
    }

    pub fn save_into(&mut self, cid: Option<Uuid>, name: String, new_coll: String, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let cid = match cid {
            Some(c) => c,
            None => {
                let n = if new_coll.trim().is_empty() { "Mi colección".to_string() } else { new_coll.trim().to_string() };
                let c = Collection::new(n);
                let id = c.id;
                self.ws.collections.push(c);
                id
            }
        };
        let mut req = self.tab().req.clone();
        // Si viene de otra colección o del historial, es una copia nueva.
        if self.tab().coll != Some(cid) {
            req.id = Uuid::new_v4();
        }
        if !name.trim().is_empty() {
            req.name = name.trim().to_string();
        }
        let t = self.tab_mut();
        t.req = req;
        t.coll = Some(cid);
        self.save_in_place(window, cx)
    }

    pub fn new_collection(&mut self, name: String, cx: &mut Context<Self>) {
        let n = if name.trim().is_empty() { "Nueva colección".into() } else { name.trim().to_string() };
        self.ws.collections.push(Collection::new(n));
        self.persist();
        cx.notify();
    }

    pub fn rename_collection(&mut self, cid: Uuid, name: String, cx: &mut Context<Self>) {
        if let Some(c) = self.ws.collection_mut(cid) {
            if !name.trim().is_empty() {
                c.name = name.trim().to_string();
            }
        }
        self.persist();
        cx.notify();
    }

    pub fn delete_collection(&mut self, cid: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.ws.collections.retain(|c| c.id != cid);
        for t in &mut self.tabs {
            if t.coll == Some(cid) {
                t.coll = None;
                t.dirty = true;
            }
        }
        self.persist();
        window.push_notification("Colección eliminada.", cx);
        cx.notify();
    }

    pub fn add_request_to(&mut self, cid: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let req = Request::default();
        if let Some(c) = self.ws.collection_mut(cid) {
            c.items.push(Item::Request(req.clone()));
        }
        self.collapsed.remove(&cid);
        self.persist();
        self.open_request(req, Some(cid), window, cx);
    }

    pub fn delete_item(&mut self, cid: Uuid, id: Uuid, cx: &mut Context<Self>) {
        if let Some(c) = self.ws.collection_mut(cid) {
            c.remove(id);
        }
        for t in &mut self.tabs {
            if t.coll == Some(cid) && t.req.id == id {
                t.coll = None;
            }
        }
        self.persist();
        cx.notify();
    }

    pub fn duplicate_item(&mut self, cid: Uuid, id: Uuid, cx: &mut Context<Self>) {
        if let Some(c) = self.ws.collection_mut(cid) {
            if let Some(Item::Request(r)) = c.find(id).cloned() {
                let mut copy = r.clone();
                copy.id = Uuid::new_v4();
                copy.name = format!("{} (copia)", r.name);
                c.items.push(Item::Request(copy));
            }
        }
        self.persist();
        cx.notify();
    }

    pub fn export_collection(&mut self, cid: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.ws.collection(cid) else { return };
        let json = intercambio::export_collection(c);
        let file = format!("{}.collection.json", c.name);
        if let Some(path) = rfd::FileDialog::new().set_file_name(file).save_file() {
            match std::fs::write(&path, json) {
                Ok(_) => window.push_notification(format!("Exportada a {}", path.display()), cx),
                Err(e) => window.push_notification(format!("No se pudo exportar: {e}"), cx),
            }
        }
    }

    // ---------- importar ----------

    pub fn import_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let t = text.trim();
        if t.is_empty() {
            return Err("No hay nada para importar.".into());
        }
        if t.starts_with("curl") {
            let req = curl::from_curl(t).map_err(|e| e.to_string())?;
            self.open_request(req, None, window, cx);
            window.push_notification("cURL importado en una pestaña nueva.", cx);
            return Ok(());
        }
        match intercambio::import(t).map_err(|e| e.to_string())? {
            intercambio::Imported::Collection(c) => {
                let msg = format!("Colección «{}» importada con {} peticiones.", c.name, c.requests().len());
                self.ws.collections.push(c);
                self.side_section = 0;
                window.push_notification(msg, cx);
            }
            intercambio::Imported::Environment(e) => {
                let msg = format!("Entorno «{}» importado.", e.name);
                self.ws.environments.push(e);
                self.side_section = 1;
                window.push_notification(msg, cx);
            }
        }
        self.persist();
        cx.notify();
        Ok(())
    }

    pub fn pick_import_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = rfd::FileDialog::new().add_filter("JSON", &["json"]).pick_file() else {
            return;
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => self.dlg_text.update(cx, |s, cx| s.set_value(text, window, cx)),
            Err(e) => window.push_notification(format!("No se pudo leer el archivo: {e}"), cx),
        }
    }

    // ---------- entornos ----------

    pub fn env_vars(&self, target: EnvTarget) -> (String, Vec<KeyValue>) {
        match target {
            EnvTarget::New => (String::new(), Vec::new()),
            EnvTarget::Env(id) => self
                .ws
                .environments
                .iter()
                .find(|e| e.id == id)
                .map(|e| (e.name.clone(), e.variables.clone()))
                .unwrap_or_default(),
            EnvTarget::Globals => ("Variables globales".into(), self.ws.globals.clone()),
            EnvTarget::CollectionVars(id) => self
                .ws
                .collection(id)
                .map(|c| (c.name.clone(), c.variables.clone()))
                .unwrap_or_default(),
        }
    }

    pub fn save_env(&mut self, target: EnvTarget, name: String, vars: Vec<KeyValue>, cx: &mut Context<Self>) {
        match target {
            EnvTarget::New => {
                let mut e = Environment::new(if name.trim().is_empty() { "Nuevo entorno".into() } else { name.trim().to_string() });
                e.variables = vars;
                if self.ws.active_environment.is_none() {
                    self.ws.active_environment = Some(e.id);
                }
                self.ws.environments.push(e);
            }
            EnvTarget::Env(id) => {
                if let Some(e) = self.ws.environments.iter_mut().find(|e| e.id == id) {
                    if !name.trim().is_empty() {
                        e.name = name.trim().to_string();
                    }
                    e.variables = vars;
                }
            }
            EnvTarget::Globals => self.ws.globals = vars,
            EnvTarget::CollectionVars(id) => {
                if let Some(c) = self.ws.collection_mut(id) {
                    if !name.trim().is_empty() {
                        c.name = name.trim().to_string();
                    }
                    c.variables = vars;
                }
            }
        }
        self.persist();
        cx.notify();
    }

    pub fn delete_env(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.ws.environments.retain(|e| e.id != id);
        if self.ws.active_environment == Some(id) {
            self.ws.active_environment = None;
        }
        self.persist();
        cx.notify();
    }

    pub fn set_active_env(&mut self, id: Option<Uuid>, cx: &mut Context<Self>) {
        self.ws.active_environment = id;
        self.persist();
        cx.notify();
    }

    // ---------- ajustes ----------

    pub fn apply_settings(&mut self, timeout: String, proxy: String, verify: bool, follow: bool, window: &mut Window, cx: &mut Context<Self>) {
        let mut s = self.ws.settings.clone();
        if let Ok(t) = timeout.trim().parse::<u64>() {
            s.timeout_secs = t.clamp(1, 3600);
        }
        s.proxy = proxy.trim().to_string();
        s.verify_tls = verify;
        s.follow_redirects = follow;
        let _g = self.rt.enter();
        match HttpClient::new(&s) {
            Ok(c) => {
                self.client = Arc::new(c);
                self.ws.settings = s;
                self.persist();
                window.push_notification("Ajustes guardados.", cx);
            }
            Err(e) => window.push_notification(format!("Ajustes inválidos: {e}"), cx),
        }
        cx.notify();
    }

    // ---------- ejecutar colección ----------

    /// Ejecuta la colección `rounds` veces, o una vez por fila de `data`.
    /// Los scripts encadenan variables entre peticiones y vueltas.
    pub fn run_collection(
        &mut self,
        cid: Uuid,
        rounds: usize,
        data: Vec<Vec<(String, String)>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(c) = self.ws.collection(cid) else { return };
        let jobs: Vec<(String, Request, Auth, Vec<(String, reqster_core::Scripts)>)> = c
            .requests()
            .into_iter()
            .map(|(name, r)| (name, r.clone(), c.effective_auth(r.id), c.parent_scripts(r.id)))
            .collect();
        let rounds = if data.is_empty() { rounds.max(1) } else { data.len() };
        self.runner = Some(Runner {
            collection: c.name.clone(),
            total: jobs.len() * rounds,
            rounds,
            rows: Vec::new(),
            done: jobs.is_empty(),
        });
        let mut vars = script::VarSnapshot::from_workspace(&self.ws, Some(cid));
        let client = self.client.clone();
        let settings = self.ws.settings.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<RunRow>();
        self.rt.spawn(async move {
            for i in 0..rounds {
                vars.data = data.get(i).cloned().unwrap_or_default();
                vars.locals.clear();
                for (name, req, auth, parents) in &jobs {
                    let method = req.method;
                    let kind = req.kind;
                    let base = RunRow {
                        name: name.clone(),
                        method,
                        kind,
                        status: None,
                        grpc_code: None,
                        skipped: false,
                        ms: 0.0,
                        error: None,
                        iteration: i,
                        passed: 0,
                        failed: 0,
                        failures: Vec::new(),
                        changes: Vec::new(),
                    };
                    let row = match kind {
                        RequestKind::WebSocket | RequestKind::Sse => RunRow { skipped: true, ..base },
                        RequestKind::Grpc => {
                            let scope = vars.scope();
                            match grpc::invoke(req, Some(auth), &scope, &settings, None).await {
                                Ok(r) => RunRow {
                                    grpc_code: Some(r.status.code),
                                    ms: r.status.ms,
                                    error: (!r.status.ok()).then(|| {
                                        format!("{} {}", r.status.name(), r.status.message).trim().to_string()
                                    }),
                                    ..base
                                },
                                Err(e) => RunRow { error: Some(e.to_string()), ..base },
                            }
                        }
                        RequestKind::Http => {
                            let ex = script::execute(&client, req, auth, parents, &mut vars, i).await;
                            let mut failures: Vec<String> = ex
                                .test_results()
                                .filter(|t| !t.passed)
                                .map(|t| format!("{}: {}", t.name, t.error.as_deref().unwrap_or("")))
                                .collect();
                            failures.extend(ex.script_errors().map(|(src, e)| format!("error en el script de la {src}: {e}")));
                            let mut row = RunRow {
                                passed: ex.passed(),
                                failed: ex.failed(),
                                failures,
                                changes: ex.changes.clone(),
                                skipped: ex.skipped,
                                ..base
                            };
                            match &ex.response {
                                Ok(r) => {
                                    row.status = Some(r.status);
                                    row.ms = r.total_ms;
                                }
                                Err(e) if !ex.skipped => row.error = Some(e.clone()),
                                Err(_) => {}
                            }
                            row
                        }
                    };
                    if tx.send(row).is_err() {
                        return;
                    }
                }
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            while let Some(row) = rx.recv().await {
                let ok = this
                    .update(cx, |this, cx| {
                        this.save_script_changes(Some(cid), &row.changes);
                        if let Some(r) = &mut this.runner {
                            r.rows.push(row);
                        }
                        cx.notify();
                    })
                    .is_ok();
                if !ok {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                if let Some(r) = &mut this.runner {
                    r.done = true;
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn open_history(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(h) = self.ws.history.iter().find(|h| h.id == id) {
            let mut req = h.request.clone();
            req.id = Uuid::new_v4();
            self.open_request(req, None, window, cx);
        }
    }

    pub fn clear_history(&mut self, cx: &mut Context<Self>) {
        self.ws.history.clear();
        self.persist();
        cx.notify();
    }

    pub fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dark = !self.dark;
        crate::palette::set_mode(self.dark, Some(window), cx);
        cx.notify();
    }
}

/// Texto de la respuesta gRPC: un mensaje tal cual, varios como arreglo JSON.
pub fn grpc_text(v: &GrpcView) -> String {
    match v.messages.len() {
        0 => String::new(),
        1 => v.messages[0].clone(),
        _ => {
            let items: Vec<serde_json::Value> = v
                .messages
                .iter()
                .map(|m| serde_json::from_str(m).unwrap_or(serde_json::Value::String(m.clone())))
                .collect();
            serde_json::to_string_pretty(&items).unwrap_or_default()
        }
    }
}

fn kv_to_field(kv: KeyValue) -> FormField {
    if let Some(path) = kv.value.strip_prefix('@') {
        FormField { enabled: kv.enabled, key: kv.key, value: path.to_string(), kind: FormFieldKind::File }
    } else {
        FormField { enabled: kv.enabled, key: kv.key, value: kv.value, kind: FormFieldKind::Text }
    }
}

fn field_to_kv(f: &FormField) -> KeyValue {
    let value = match f.kind {
        FormFieldKind::File => format!("@{}", f.value),
        FormFieldKind::Text => f.value.clone(),
    };
    KeyValue { enabled: f.enabled, key: f.key.clone(), value, description: String::new() }
}
