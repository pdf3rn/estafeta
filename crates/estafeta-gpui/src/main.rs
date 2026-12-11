//! Estafeta: cliente de APIs de escritorio hecho con GPUI (aceleración por GPU).

mod app;
mod kv;
mod palette;
mod realtime;
mod ui;
mod ui_rt;

use app::{CloseTab, Estafeta, NewTab, SaveRequest, SendRequest};
use gpui_kit::*;

// Íconos de Lucide que no vienen en el juego básico de gpui-kit.
gpui_kit::assets::icon_assets!(ExtraIcons, [SendHorizontal, Import, FolderPlus, Earth, FlaskConical, Variable, CodeXml]);

/// Íconos básicos más los que agrega Estafeta.
struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<std::borrow::Cow<'static, [u8]>>> {
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

fn main() {
    gpui_kit::application()
        .with_assets(AppAssets)
        .run(|cx| {
            gpui_kit::init(cx);
            palette::load_fonts(cx);
            palette::set_mode(true, None, cx);
            cx.bind_keys([
                KeyBinding::new("ctrl-enter", SendRequest, None),
                KeyBinding::new("cmd-enter", SendRequest, None),
                KeyBinding::new("ctrl-s", SaveRequest, None),
                KeyBinding::new("cmd-s", SaveRequest, None),
                KeyBinding::new("ctrl-t", NewTab, None),
                KeyBinding::new("cmd-t", NewTab, None),
                KeyBinding::new("ctrl-w", CloseTab, None),
                KeyBinding::new("cmd-w", CloseTab, None),
            ]);
            let bounds = Bounds::centered(None, size(px(1280.), px(820.)), cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Estafeta".into()),
                        ..Default::default()
                    }),
                    app_id: Some("dev.estafeta.Estafeta".into()),
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    let view = cx.new(|cx| Estafeta::new(window, cx));
                    view.read(cx).focus.clone().focus(window, cx);
                    view
                },
            )
            .detach_and_log_err(cx);
        });
}
