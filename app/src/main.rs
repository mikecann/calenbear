//! Calenbear: every calendar on the Mac in one week view, with an invite
//! sent to two of your addresses shown once.

mod access;
mod calendar_view;
mod demo;
mod settings;
mod source;
mod theme;
mod window_zoom;

use gpui_kit::*;

use crate::calendar_view::{CalendarView, CloseDetails, GoToToday, NextWeek, PreviousWeek};

actions!(calenbear, [Quit]);

fn main() {
    gpui_kit::application().run(|cx| {
        gpui_kit::init(cx);
        cx.bind_keys([
            KeyBinding::new("left", PreviousWeek, None),
            KeyBinding::new("right", NextWeek, None),
            KeyBinding::new("t", GoToToday, None),
            KeyBinding::new("escape", CloseDetails, None),
            KeyBinding::new("cmd-q", Quit, None),
        ]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.set_menus([Menu::new("Calenbear").items([MenuItem::action("Quit Calenbear", Quit)])]);
        let bounds = Bounds::centered(None, size(px(1180.), px(780.)), cx);
        let opened = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Calenbear".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(12.), px(14.))),
                }),
                // The top bars move and zoom the window themselves
                // (calendar_view.rs, move_or_zoom_window), as Threadbear's do.
                app_owns_titlebar_drag: true,
                window_min_size: Some(size(px(760.), px(480.))),
                app_id: Some("calenbear".into()),
                ..Default::default()
            },
            cx,
            |window, cx| cx.new(|cx| CalendarView::new(window, cx)),
        );
        if opened.is_err() {
            cx.quit();
        }
        cx.activate(true);
    });
}
