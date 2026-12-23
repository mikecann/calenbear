//! Calenbear: every calendar on the Mac, with an invite sent to two of your
//! addresses shown once, in panels you arrange: Week, Month, Upcoming and
//! Details.

mod access;
mod demo;
mod edit_form;
mod editing;
mod google_check;
mod grab;
mod guests_view;
mod month_load;
mod motion;
mod moving;
mod notes_check;
mod notes_view;
mod panels;
mod settings;
mod shell;
mod shown_edits;
mod sign_in;
mod source;
mod store;
mod theme;
mod ui;

use std::rc::Rc;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;

use crate::panels::PanelKind;
use crate::shell::{ClearPick, GoToToday, NextPeriod, PreviousPeriod, Shell, UndoChange};

actions!(
    calenbear,
    [Quit, NewWeek, NewMonth, NewUpcoming, ResetLayout]
);

/// Keys that are letters or move a text cursor work everywhere but in a
/// text field.
const NOT_TYPING: Option<&str> = Some("!Input");

fn main() {
    if let Some(out) = std::env::var_os("CALENBEAR_NOTES_CHECK") {
        notes_check::run(std::path::Path::new(&out));
        return;
    }
    if let Some(out) = std::env::var_os("CALENBEAR_GOOGLE_SIGN_IN") {
        google_check::sign_in(std::path::Path::new(&out));
        return;
    }
    if let Some(out) = std::env::var_os("CALENBEAR_GOOGLE_ANSWER_TEST") {
        google_check::answer_test(std::path::Path::new(&out));
        return;
    }
    if let Some(out) = std::env::var_os("CALENBEAR_GOOGLE_EDIT_TEST") {
        google_check::edit_test(std::path::Path::new(&out));
        return;
    }
    if let Some(out) = std::env::var_os("CALENBEAR_GOOGLE_MOVE_TEST") {
        google_check::move_test(std::path::Path::new(&out));
        return;
    }
    if let Some(out) = std::env::var_os("CALENBEAR_GOOGLE_CHECK") {
        google_check::check(std::path::Path::new(&out));
        return;
    }
    gpui_kit::application()
        // The dock's icons (close, the panels' own).
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            use_calenbear_colours(cx);
            cx.bind_keys([
                KeyBinding::new("left", PreviousPeriod, NOT_TYPING),
                KeyBinding::new("right", NextPeriod, NOT_TYPING),
                KeyBinding::new("t", GoToToday, NOT_TYPING),
                KeyBinding::new("escape", ClearPick, None),
                KeyBinding::new("cmd-z", UndoChange, NOT_TYPING),
                KeyBinding::new("cmd-q", Quit, None),
            ]);
            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.set_menus([
                Menu::new("Calenbear").items([MenuItem::action("Quit Calenbear", Quit)]),
                Menu::new("View").items([
                    MenuItem::action("New Week", NewWeek),
                    MenuItem::action("New Month", NewMonth),
                    MenuItem::action("New Upcoming", NewUpcoming),
                    MenuItem::separator(),
                    MenuItem::action("Reset Layout", ResetLayout),
                ]),
            ]);
            let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
            let opened = gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Calenbear".into()),
                        appears_transparent: true,
                        traffic_light_position: Some(point(px(12.), px(14.))),
                    }),
                    // The sidebar's top and the dock's bars move and zoom the
                    // window themselves, and a panel's bar must get its press
                    // before AppKit takes it as a title bar drag.
                    app_owns_titlebar_drag: true,
                    window_min_size: Some(size(px(760.), px(480.))),
                    app_id: Some("calenbear".into()),
                    ..Default::default()
                },
                cx,
                |window, cx| cx.new(|cx| Shell::new(window, cx)),
            );
            let Ok((_, shell)) = opened else {
                cx.quit();
                return;
            };
            // The View menu works on the one window, wherever the focus is.
            let shell = shell.downgrade();
            let add = |kind: PanelKind, shell: &WeakEntity<Shell>, cx: &mut App| {
                let _ = shell.update(cx, |shell, cx| shell.add_panel(kind, cx));
            };
            let s = shell.clone();
            cx.on_action(move |_: &NewWeek, cx| add(PanelKind::Week, &s, cx));
            let s = shell.clone();
            cx.on_action(move |_: &NewMonth, cx| add(PanelKind::Month, &s, cx));
            let s = shell.clone();
            cx.on_action(move |_: &NewUpcoming, cx| add(PanelKind::Upcoming, &s, cx));
            cx.on_action(move |_: &ResetLayout, cx| {
                let _ = shell.update(cx, |shell, cx| shell.reset_layout(cx));
            });
            cx.activate(true);
        });
}

/// Dark, in Calenbear's own colours, which the dock's bars and tabs read
/// from the kit's theme.
fn use_calenbear_colours(cx: &mut App) {
    let hex = |colour: u32| SharedString::from(format!("#{colour:06x}"));
    let theme = Theme::global_mut(cx);
    let mut dark = (*theme.dark_theme).clone();
    dark.colors.background = Some(hex(theme::WINDOW));
    dark.colors.sidebar = Some(hex(theme::SIDEBAR));
    dark.colors.foreground = Some(hex(theme::TEXT));
    dark.colors.muted_foreground = Some(hex(theme::MUTED));
    dark.colors.border = Some(hex(theme::LINE));
    dark.colors.popover = Some(hex(0x24262B));
    dark.colors.primary = Some(hex(theme::ACCENT));
    theme.dark_theme = Rc::new(dark);
    Theme::change(ThemeMode::Dark, None, cx);
}
