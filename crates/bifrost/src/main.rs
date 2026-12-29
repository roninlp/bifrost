//! Bifrost — a native v2ray/Xray proxy client built with Rune.
//!
//! The UI is a thin view over `bifrost_core::Backend`: background work mutates a snapshot on
//! core threads and pings a waker; `poll` copies the snapshot only when the backend revision
//! changes. `--scene demo*` runs entirely from built-in synthetic data.

mod demo;
mod i18n;
mod icons;
mod scenes;
mod server_form;
mod state;
mod theme;
mod views;

use rune::{App, AppSpec, CloseResponse, Key, KeyEvent, Tx};

use crate::state::{Dialog, State};

fn main() {
    rune::set_app_id("dev.bifrost.app");
    let headless = rune::is_headless();
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    let mut _appimage_session = None;
    let mut update_warning = None::<String>;
    if !headless && !state::demo_scene_requested() {
        let dir = bifrost_core::default_config_dir();
        if let Err(e) = bifrost_core::store::unlock(&dir) {
            eprintln!("Cannot unlock Bifrost data: {e}");
            #[cfg(target_os = "linux")]
            let _ = std::process::Command::new("/usr/bin/notify-send")
                .args(["Bifrost could not unlock your data", &e])
                .status();
            std::process::exit(1);
        }
        let settings = bifrost_core::load_state(&dir).settings;
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        if let Some(image) = bifrost_core::appimage::AppImage::running() {
            match image.activate_pending(&settings.updates) {
                Ok(true) => return,
                Ok(false) => {}
                Err(error) => update_warning = Some(error),
            }
            // A second launch must not replace the image while the first window
            // still owns the single-instance endpoint.
            if let Ok(file) = std::fs::File::open(image.path())
                && file.try_lock_shared().is_ok()
            {
                _appimage_session = Some(file);
            }
        }
        let tray = settings.tray;
        if tray.single_instance && !rune::single_instance("dev.bifrost.app") {
            return;
        }
    }

    let app = App::new(AppSpec {
        setup: Some(setup),
        poll: Some(poll),
        min_size: Some((980.0, 640.0)),
        on_key: Some(on_key),
        scenes: scenes::SCENES,
        fonts: rune_theme_opencode::FONTS,
        families: rune_theme_opencode::FAMILIES,
        ..AppSpec::new(
            "Bifrost",
            state::initial_window_size(),
            State::new,
            views::view,
        )
    })
    .on_key_capture(|state: &mut State, event, tx| {
        state.capture_shortcut(event, tx.physical_key(), tx.key_repeat())
    })
    .on_quit(|state: &mut State, _tx: &mut Tx| state.shutdown())
    .on_close_request(|state: &mut State, _tx: &mut Tx| {
        if state.hide_to_tray() {
            CloseResponse::Defer
        } else {
            CloseResponse::Close
        }
    })
    .on_reopen(|state: &mut State, _has_visible: bool, _tx: &mut Tx| {
        state.show_window();
        true
    });
    let handle = app.handle();
    let attach = handle.clone();
    handle.update(move |state: &mut State, _tx: &mut Tx| {
        state.attach_handle(attach.clone());
    });
    app.on_ready(move |_| {
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        bifrost_core::appimage::acknowledge_launch();
        let warning = update_warning.clone();
        handle.update(move |state, _| {
            if let Some(message) = &warning {
                state.push_local_toast(bifrost_core::NoticeKind::Warning, message.clone());
            }
            state.schedule_appimage_update();
        });
    })
    .run();
}

fn setup(state: &mut State, wake: rune::Waker) {
    state.setup(wake);
}

fn poll(state: &mut State, clock: f64, tx: &mut Tx) -> bool {
    let mut changed = state.poll(clock);
    changed |= state.sync_desktop(tx);
    if let Some(delay) = state.tick_delay() {
        // Fast ticks while something is starting, busy or showing local toasts; a relaxed tick
        // while connected or while backend notices are visible; no wake at all when idle.
        tx.wake_after(delay);
    }
    changed
}

fn on_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if event.key == Key::Escape && event.mods.is_empty() {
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
        if !state.regex_input.text.is_empty() || state.has_regex_filter() {
            state.clear_regex_filter();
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
    if event.key == Key::Enter && matches!(state.dialog, Dialog::RenameProfile(_)) {
        state.submit_rename_profile();
        return true;
    }
    if event.key == Key::Enter && state.dialog == Dialog::ConfirmRestore {
        state.confirm_restore();
        return true;
    }
    if event.key == Key::Enter && state.dialog == Dialog::ConfirmReset {
        state.confirm_reset();
        return true;
    }
    // In-app shortcuts (Ctrl/Cmd+E multi-test analogue, search, connect toggle,
    // cycle server, system proxy/TUN, routing/DNS/logs/live views, help).
    if state.handle_in_app_hotkey(event, tx) {
        return true;
    }
    false
}
