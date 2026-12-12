//! Tabla editable de pares clave/valor (params, headers, formularios, variables).

use reqster_core::KeyValue;
use gpui_kit::component::{
    ActiveTheme as _, IconName, Sizable as _,
    button::ButtonVariants as _,
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub enum KvEvent {
    Changed,
}

struct Row {
    enabled: bool,
    description: String,
    key: Entity<InputState>,
    value: Entity<InputState>,
    _subs: [Subscription; 2],
}

pub struct KvEditor {
    id: SharedString,
    key_ph: SharedString,
    value_ph: SharedString,
    rows: Vec<Row>,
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
        };
        this.push_row(None, window, cx);
        this
    }

    fn push_row(&mut self, kv: Option<&KeyValue>, window: &mut Window, cx: &mut Context<Self>) {
        let (k, v, enabled, description) = match kv {
            Some(kv) => (kv.key.clone(), kv.value.clone(), kv.enabled, kv.description.clone()),
            None => (String::new(), String::new(), true, String::new()),
        };
        let kph = self.key_ph.clone();
        let vph = self.value_ph.clone();
        let key = cx.new(|cx| InputState::new(window, cx).placeholder(kph).default_value(k));
        let value = cx.new(|cx| InputState::new(window, cx).placeholder(vph).default_value(v));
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
            key,
            value,
            _subs: [s1, s2],
        });
    }

    fn row_blank(row: &Row, cx: &App) -> bool {
        row.key.read(cx).value().trim().is_empty() && row.value.read(cx).value().is_empty()
    }

    fn edited(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let needs_blank = self.rows.last().map(|r| !Self::row_blank(r, cx)).unwrap_or(true);
        if needs_blank {
            self.push_row(None, window, cx);
        }
        cx.emit(KvEvent::Changed);
        cx.notify();
    }

    /// Reemplaza el contenido sin emitir eventos.
    pub fn set_rows(&mut self, kvs: &[KeyValue], window: &mut Window, cx: &mut Context<Self>) {
        self.rows.clear();
        for kv in kvs {
            self.push_row(Some(kv), window, cx);
        }
        self.push_row(None, window, cx);
        cx.notify();
    }

    pub fn rows(&self, cx: &App) -> Vec<KeyValue> {
        self.rows
            .iter()
            .filter(|r| !Self::row_blank(r, cx))
            .map(|r| KeyValue {
                enabled: r.enabled,
                key: r.key.read(cx).value().to_string(),
                value: r.value.read(cx).value().to_string(),
                description: r.description.clone(),
            })
            .collect()
    }
}

impl Render for KvEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let last = self.rows.len().saturating_sub(1);
        let muted = cx.theme().muted_foreground;
        v_flex()
            .gap_1()
            .w_full()
            .child(
                h_flex()
                    .gap_2()
                    .px_1()
                    .text_xs()
                    .text_color(muted)
                    .child(div().w(px(20.)))
                    .child(div().flex_1().child(self.key_ph.clone()))
                    .child(div().flex_1().child(self.value_ph.clone()))
                    .child(div().w(px(24.))),
            )
            .children(self.rows.iter().enumerate().map(|(ix, row)| {
                let id = self.id.clone();
                h_flex()
                    .gap_2()
                    .w_full()
                    .child(
                        Checkbox::new(SharedString::from(format!("{id}-on-{ix}")))
                            .cursor_pointer()
                            .checked(row.enabled)
                            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                if let Some(r) = this.rows.get_mut(ix) {
                                    r.enabled = *checked;
                                }
                                cx.emit(KvEvent::Changed);
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1().child(Input::new(&row.key).small()))
                    .child(div().flex_1().child(Input::new(&row.value).small()))
                    .child(
                        div().w(px(24.)).when(ix != last, |d| {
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
                        }),
                    )
            }))
    }
}
