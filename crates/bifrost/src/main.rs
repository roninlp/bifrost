//! Bifrost — a native v2ray/Xray proxy client built with Rune.
//!
//! The UI is a thin view over `bifrost_core::Backend`: background work mutates a snapshot on
//! core threads and pings a waker; `poll` copies the snapshot only when the backend revision
//! changes. `--scene demo*` runs entirely from built-in synthetic data.

mod demo;
mod icons;
mod scenes;
mod state;
mod theme;
mod views;

use rune::{App, AppSpec, Key, KeyEvent, Tx};

use crate::state::{Dialog, Page, State};

fn main() {
    rune::set_app_id("dev.bifrost.app");
    let headless = rune::is_headless();
    if !headless && !rune::single_instance("dev.bifrost.app") {
        return;
    }

    let app = App::new(AppSpec {
        setup: Some(setup),
        poll: Some(poll),
        min_size: Some((980.0, 640.0)),
        on_key: Some(on_key),
        scenes: scenes::SCENES,
        fonts: rune_theme_opencode::FONTS,
        families: rune_theme_opencode::FAMILIES,
        ..AppSpec::new("Bifrost", (1220.0, 800.0), State::new, views::view)
    })
    .on_close(|state: &mut State, _tx: &mut Tx| state.shutdown());
    app.run();
}

fn setup(state: &mut State, wake: rune::Waker) {
    state.setup(wake);
}

fn poll(state: &mut State, clock: f64, tx: &mut Tx) -> bool {
    let changed = state.poll(clock);
    if let Some(delay) = state.tick_delay() {
        // Fast ticks while something is starting, busy or showing local toasts; a relaxed tick
        // while connected or while backend notices are visible; no wake at all when idle.
        tx.wake_after(delay);
    }
    changed
}

fn is_shortcut(event: &KeyEvent, c: char) -> bool {
    if event.is_command(c) {
        return true;
    }
    let primary = if cfg!(target_os = "macos") {
        event.mods.cmd
    } else {
        event.mods.ctrl
    };
    if !primary || event.mods.alt {
        return false;
    }
    let lower = c.to_ascii_lowercase().to_string();
    match &event.key {
        Key::Text(t) => t.eq_ignore_ascii_case(&lower),
        Key::Command(k) => *k == c.to_ascii_lowercase(),
        _ => false,
    }
}

fn on_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if event.key == Key::Escape {
        if state.menu.is_some() {
            state.menu = None;
            return true;
        }
        if state.dialog != Dialog::None {
            state.close_dialog();
            return true;
        }
        if !state.search.text.is_empty() {
            state.search.clear();
            return true;
        }
        return false;
    }
    if event.key == Key::Enter
        && matches!(
            state.dialog,
            Dialog::ConfirmDeleteSub(_) | Dialog::ConfirmDeleteProfile(_)
        )
    {
        state.confirm_delete();
        return true;
    }
    if is_shortcut(event, 'f') && state.dialog == Dialog::None && state.page == Page::Connections {
        tx.focus("search", true);
        return true;
    }
    false
}
