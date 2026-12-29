//! Root view composition.

pub mod connections;
pub mod dialogs;
pub mod inspector;
pub mod sidebar;
pub mod subscriptions;
pub mod toasts;
pub mod widgets;

use rune::{Cx, El, col, el, row};
use rune_kit::root;

use crate::i18n;
use crate::state::{Page, State};
use crate::theme;

pub fn view(state: &State, cx: &mut Cx<State>) -> El {
    state.observe_window(cx.window_size());
    let dark = state.theme_dark(cx.system_dark());
    let narrow = cx.window_width() < 1100.0;
    let ui = &state.snapshot.settings.ui;
    i18n::set_language(&ui.language);
    theme::set_typography(ui.font_scale_percent, &ui.font_family);
    let k_owned = theme::kit_for(dark, &ui.accent);
    let k = &k_owned;
    let mut overlays: Vec<El> = Vec::new();

    let main: El = match state.page {
        Page::Connections => {
            let list = connections::connections_pane(state, k, &mut overlays, narrow);
            let inspector = inspector::inspector(state, k, narrow, &mut overlays);
            row()
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .fill(k.c.bg_base)
                .child(list)
                .child(el().w(1.0).h_full().fill(k.c.border_weak))
                .child(inspector)
        }
        Page::Subscriptions => subscriptions::subscriptions_pane(state, k, narrow, &mut overlays),
    };

    let body = col().w_full().h_full().fill(k.c.bg_base).child(
        row()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(sidebar::sidebar(state, k, narrow))
            .child(el().w(1.0).h_full().fill(k.c.border_weak))
            .child(main),
    );

    if let Some(toasts) = toasts::toasts_overlay(state, k) {
        overlays.push(toasts);
    }
    dialogs::dialogs(state, k, &mut overlays);

    root(body, overlays)
}
