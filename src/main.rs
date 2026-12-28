mod chat;
mod diff;
mod library;
mod study;
pub mod theme;
#[cfg(test)]
mod ui_tests;
mod workspace;

use gpui::{
    App, Bounds, QuitMode, TitlebarOptions, WindowBackgroundAppearance, WindowBounds,
    WindowDecorations, WindowOptions, prelude::*, px, size,
};
use gpui_component::Root;
use theme::Assets;

const WINDOW_MIN_WIDTH: gpui::Pixels = px(1120.);

fn main() {
    let demo = std::env::args_os().skip(1).any(|arg| arg == "--demo");
    gpui_platform::application()
        .with_assets(Assets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx| launch(demo, cx));
}

fn launch(demo: bool, cx: &mut App) {
    if let Err(error) = Assets::register_fonts(cx) {
        eprintln!("Could not register Shelldon fonts: {error:#}");
        cx.spawn(async |cx| cx.update(|cx| cx.quit())).detach();
        return;
    }
    gpui_component::init(cx);
    theme::install(cx);

    let bounds = Bounds::centered(None, size(px(1440.), px(960.)), cx);
    let opening = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("Shelldon".into()),
                ..Default::default()
            }),
            window_min_size: Some(size(WINDOW_MIN_WIDTH, px(480.))),
            window_decorations: Some(WindowDecorations::Server),
            window_background: WindowBackgroundAppearance::Opaque,
            app_id: Some("shelldon".into()),
            ..Default::default()
        },
        move |window, cx| {
            theme::observe_system_appearance(window, cx);
            let view = cx.new(|cx| library::Library::new(demo, window, cx));
            cx.new(|cx| Root::new(view, window, cx))
        },
    );
    cx.spawn(async move |cx| match opening.await {
        Ok(_) => cx.update(|cx| cx.activate(true)),
        Err(error) => {
            eprintln!("Could not open Shelldon: {error:#}");
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
}
