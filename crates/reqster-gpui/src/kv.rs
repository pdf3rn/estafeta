//! Tabla editable de pares clave/valor (params, headers, formularios, variables).
//!
//! Todas las tablas se pueden pasar a edición en bloque (una línea
//! `clave: valor` por par). Las de variables además tienen buscador, valores
//! secretos que se ocultan, contador y avisos sobre nombres repetidos.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    ActiveTheme as _, IconName, Selectable as _, Sizable as _,
    button::ButtonVariants as _,
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use reqster_core::{KeyValue, bloque};

pub enum KvEvent {
    Changed,
}

struct Row {
    enabled: bool,
    description: String,
    secret: bool,
    key: Entity<InputState>,
    value: Entity<InputState>,
    _subs: [Subscription; 2],
}

pub struct KvEditor {
    id: SharedString,
    key_ph: SharedString,
    value_ph: SharedString,
    rows: Vec<Row>,
    /// Tabla de variables: buscador, secretas, contador y avisos.
    variables: bool,
    /// Las claves vienen de otro lado (la URL): no se editan, no se agregan
    /// ni se quitan filas.
    fixed_keys: bool,
    search: Option<Entity<InputState>>,
    /// Texto de la edición en bloque, cuando está abierta.
    bulk: Option<Entity<TextareaState>>,
    /// Lo que había al abrir la edición en bloque, para no perder si una
    /// variable era secreta o tenía descripción.
    bulk_base: Vec<KeyValue>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<KvEvent> for KvEditor {}

impl KvEditor {
    pub fn new(
        id: &str,
        key_ph: &str,
        value_ph: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            id: SharedString::from(id.to_string()),
            key_ph: SharedString::from(key_ph.to_string()),
            value_ph: SharedString::from(value_ph.to_string()),
            rows: Vec::new(),
            variables: false,
            fixed_keys: false,
            search: None,
            bulk: None,
            bulk_base: Vec::new(),
            _subs: Vec::new(),
        };
        this.push_row(None, window, cx);
        this
    }

    /// Claves fijas: solo se editan los valores.
    pub fn fixed_keys(mut self) -> Self {
        self.fixed_keys = true;
        self.rows.clear();
        self
    }

    /// Modo variables: buscador, valores secretos, contador y avisos.
    pub fn for_variables(mut self, window: &mut Window, cx: &mut Context<Self>) -> Self {
        self.variables = true;
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Buscar por nombre o valor"));
        self._subs.push(cx.subscribe(&search, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        }));
        self.search = Some(search);
        self
    }

    fn push_row(&mut self, kv: Option<&KeyValue>, window: &mut Window, cx: &mut Context<Self>) {
        let (k, v, enabled, description, secret) = match kv {
            Some(kv) => (kv.key.clone(), kv.value.clone(), kv.enabled, kv.description.clone(), kv.secret),
            None => (String::new(), String::new(), true, String::new(), false),
        };
        let kph = self.key_ph.clone();
        let vph = self.value_ph.clone();
        let key = cx.new(|cx| InputState::new(window, cx).placeholder(kph).default_value(k));
        let value = cx.new(|cx| InputState::new(window, cx).placeholder(vph).default_value(v).masked(secret));
        let s1 = cx.subscribe_in(&key, window, |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::Change) {
                this.edited(window, cx);
            }
        });
        let s2 = cx.subscribe_in(&value, window, |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::Change) {
                this.edited(window, cx);
            }
        });
        self.rows.push(Row {
            enabled,
            description,
            secret,
            key,
            value,
            _subs: [s1, s2],
        });
    }

    fn row_blank(row: &Row, cx: &App) -> bool {
        row.key.read(cx).value().trim().is_empty() && row.value.read(cx).value().is_empty()
    }

    fn edited(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let needs_blank = !self.fixed_keys && self.rows.last().map(|r| !Self::row_blank(r, cx)).unwrap_or(true);
        if needs_blank {
            self.push_row(None, window, cx);
        }
        cx.emit(KvEvent::Changed);
        cx.notify();
    }

    fn fill_rows(&mut self, kvs: &[KeyValue], window: &mut Window, cx: &mut Context<Self>) {
        self.rows.clear();
        for kv in kvs {
            self.push_row(Some(kv), window, cx);
        }
        if !self.fixed_keys {
            self.push_row(None, window, cx);
        }
    }

    /// Reemplaza el contenido sin emitir eventos. Si está abierta la edición
    /// en bloque, se actualiza también ese texto.
    pub fn set_rows(&mut self, kvs: &[KeyValue], window: &mut Window, cx: &mut Context<Self>) {
        self.fill_rows(kvs, window, cx);
        if let Some(bulk) = &self.bulk {
            self.bulk_base = kvs.to_vec();
            let text = bloque::to_text(kvs);
            bulk.update(cx, |s, cx| s.set_value(text, window, cx));
        }
        cx.notify();
    }

    /// Carga una lista nueva y vuelve a la vista de tabla, sin búsqueda.
    pub fn reset(&mut self, kvs: &[KeyValue], window: &mut Window, cx: &mut Context<Self>) {
        self.bulk = None;
        self.bulk_base.clear();
        if let Some(search) = &self.search {
            search.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.fill_rows(kvs, window, cx);
        cx.notify();
    }

    pub fn rows(&self, cx: &App) -> Vec<KeyValue> {
        if let Some(bulk) = &self.bulk {
            return bloque::from_text(&bulk.read(cx).value(), &self.bulk_base);
        }
        self.table_rows(cx)
    }

    fn table_rows(&self, cx: &App) -> Vec<KeyValue> {
        self.rows
            .iter()
            .filter(|r| !Self::row_blank(r, cx))
            .map(|r| KeyValue {
                enabled: r.enabled,
                key: r.key.read(cx).value().to_string(),
                value: r.value.read(cx).value().to_string(),
                description: r.description.clone(),
                secret: r.secret,
            })
            .collect()
    }

    /// Cambia entre la tabla y la edición en bloque.
    pub fn toggle_bulk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.bulk.is_some() {
            let rows = self.rows(cx);
            self.bulk = None;
            self.bulk_base.clear();
            self.fill_rows(&rows, window, cx);
        } else {
            let rows = self.table_rows(cx);
            let text = bloque::to_text(&rows);
            self.bulk_base = rows;
            let n = if self.variables { 12 } else { 7 };
            let bulk = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .rows(n)
                    .placeholder("clave: valor\n// clave: valor desactivado")
                    .default_value(text)
            });
            self._subs.push(cx.subscribe(&bulk, |_, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.emit(KvEvent::Changed);
                    cx.notify();
                }
            }));
            self.bulk = Some(bulk);
        }
        cx.emit(KvEvent::Changed);
        cx.notify();
    }

    fn set_secret(&mut self, ix: usize, secret: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = self.rows.get_mut(ix) {
            r.secret = secret;
            r.value.update(cx, |s, cx| s.set_masked(secret, window, cx));
        }
        cx.emit(KvEvent::Changed);
        cx.notify();
    }

    fn bulk_toggle_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let in_bulk = self.bulk.is_some();
        crate::ui::boton(SharedString::from(format!("{}-bulk", self.id)))
            .label(if in_bulk { "Ver tabla" } else { "Edición en bloque" })
            .xsmall()
            .ghost()
            .tooltip(if in_bulk { "Volver a la tabla" } else { "Editar todo como texto, una línea clave: valor por par" })
            .on_click(cx.listener(|this, _, w, cx| this.toggle_bulk(w, cx)))
    }

    fn summary(&self, cx: &App) -> Option<String> {
        let rows = self.rows(cx);
        let total = rows.len();
        if total == 0 {
            return None;
        }
        let off = rows.iter().filter(|k| !k.enabled).count();
        let secret = rows.iter().filter(|k| k.secret).count();
        let mut parts = vec![if total == 1 { "1 variable".to_string() } else { format!("{total} variables") }];
        if off > 0 {
            parts.push(if off == 1 { "1 desactivada".into() } else { format!("{off} desactivadas") });
        }
        if secret > 0 {
            parts.push(if secret == 1 { "1 secreta".into() } else { format!("{secret} secretas") });
        }
        Some(parts.join(" · "))
    }
}

impl Render for KvEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fixed = self.fixed_keys;
        let last = if fixed { usize::MAX } else { self.rows.len().saturating_sub(1) };
        let muted = cx.theme().muted_foreground;
        let variables = self.variables;
        let id = self.id.clone();

        let mut root = v_flex().gap_1().w_full();

        if variables {
            let mut bar = h_flex().gap_3().pb_1();
            if let (Some(search), None) = (&self.search, &self.bulk) {
                bar = bar.child(div().w(px(260.)).child(Input::new(search).small().cleanable(true)));
            }
            if let Some(summary) = self.summary(cx) {
                bar = bar.child(div().text_xs().text_color(muted).child(summary));
            }
            root = root.child(bar.child(div().flex_1()).child(self.bulk_toggle_button(cx)));
        }

        if let Some(bulk) = &self.bulk {
            if !variables {
                root = root.child(h_flex().child(div().flex_1()).child(self.bulk_toggle_button(cx)));
            }
            root = root
                .child(Textarea::new(bulk).h(px(if variables { 300. } else { 170. })))
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child("Una por línea, como clave: valor. Empezá la línea con // para desactivarla."),
                );
        } else {
            let query = self
                .search
                .as_ref()
                .map(|s| s.read(cx).value().trim().to_lowercase())
                .unwrap_or_default();
            let mut value_head = h_flex().flex_1().child(div().flex_1().child(self.value_ph.clone()));
            if !variables && !fixed {
                value_head = value_head.child(self.bulk_toggle_button(cx));
            }
            let header = h_flex()
                .gap_2()
                .px_1()
                .text_xs()
                .text_color(muted)
                .child(div().w(px(20.)))
                .child(div().flex_1().child(self.key_ph.clone()))
                .child(value_head)
                .when(variables, |d| d.child(div().w(px(24.))))
                .child(div().w(px(24.)));
            root = root.child(header);

            let mut shown = 0;
            let mut row_els = Vec::new();
            for (ix, row) in self.rows.iter().enumerate() {
                if !query.is_empty() && ix != last {
                    let key = row.key.read(cx).value().to_lowercase();
                    let value = if row.secret { String::new() } else { row.value.read(cx).value().to_lowercase() };
                    if !key.contains(&query) && !value.contains(&query) {
                        continue;
                    }
                }
                if ix != last {
                    shown += 1;
                }
                let id = id.clone();
                let secret = row.secret;
                let enabled = row.enabled;
                row_els.push(
                    h_flex()
                        .gap_2()
                        .w_full()
                        .when(fixed, |d| d.child(div().w(px(20.))))
                        .when(!fixed, |d| {
                            d.child(
                                Checkbox::new(SharedString::from(format!("{id}-on-{ix}")))
                                    .cursor_pointer()
                                    .checked(enabled)
                                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                        if let Some(r) = this.rows.get_mut(ix) {
                                            r.enabled = *checked;
                                        }
                                        cx.emit(KvEvent::Changed);
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(div().flex_1().child(Input::new(&row.key).small().disabled(fixed)))
                        .child(div().flex_1().child(Input::new(&row.value).small().when(secret, |i| i.mask_toggle())))
                        .when(variables, |d| {
                            d.child(div().w(px(24.)).when(ix != last, |d| {
                                d.child(
                                    crate::ui::boton(SharedString::from(format!("{id}-sec-{ix}")))
                                        .icon(if secret { Lucide::Lock } else { Lucide::LockOpen })
                                        .ghost()
                                        .xsmall()
                                        .selected(secret)
                                        .tooltip(if secret {
                                            "Secreta: el valor se oculta. Tocá para volverla normal"
                                        } else {
                                            "Marcar como secreta para ocultar el valor"
                                        })
                                        .on_click(cx.listener(move |this, _, w, cx| this.set_secret(ix, !secret, w, cx))),
                                )
                            }))
                        })
                        .child(div().w(px(24.)).when(ix != last && !fixed, |d| {
                            d.child(
                                crate::ui::boton(SharedString::from(format!("{id}-del-{ix}")))
                                    .icon(IconName::Close)
                                    .ghost()
                                    .xsmall()
                                    .tooltip("Quitar")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if ix < this.rows.len() {
                                            this.rows.remove(ix);
                                        }
                                        cx.emit(KvEvent::Changed);
                                        cx.notify();
                                    })),
                            )
                        })),
                );
            }
            root = root.children(row_els);
            if !query.is_empty() && shown == 0 {
                root = root.child(
                    div()
                        .px_1()
                        .py_2()
                        .text_sm()
                        .text_color(muted)
                        .child(format!("Ninguna variable coincide con «{query}».")),
                );
            }
        }

        if variables {
            let warnings = bloque::variable_warnings(&self.rows(cx));
            if !warnings.is_empty() {
                let color = cx.theme().warning;
                root = root.child(
                    v_flex()
                        .gap_0p5()
                        .pt_1()
                        .text_xs()
                        .text_color(color)
                        .children(warnings.into_iter().map(|w| div().child(w))),
                );
            }
        }
        root
    }
}
