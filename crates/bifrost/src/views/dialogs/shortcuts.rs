use super::*;
use rune_kit::Keybind;

pub(super) fn shortcuts_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    // The compact toolkit defaults are intended for hints next to menu
    // items. Here the keycaps are the main content, so they get more space.
    let mut keys = k.clone();
    let label = theme::sans(11.5, 510.0);
    keys.metrics.keybind = Some(rune_kit::KeybindMetrics {
        height: label.line_height + 4.0,
        padding_x: 5.0,
        radius: 4.0,
        label,
        text_color: Some(k.c.text_base),
        ..rune_kit::KeybindMetrics::kit(k)
    });
    let toggles = row()
        .w_full()
        .items_center()
        .gap(28.0)
        .child(
            Switch::new(state.shortcuts_in_app)
                .label(t("shortcuts.in_app"))
                .on_toggle(|s: &mut State| s.shortcuts_in_app = !s.shortcuts_in_app)
                .build(k)
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .px(6.0)
                .justify_between()
                .key("shortcuts-in-app"),
        )
        .child(
            Switch::new(state.shortcuts_global)
                .label(t("shortcuts.global"))
                .on_toggle(|s: &mut State| s.shortcuts_global = !s.shortcuts_global)
                .build(k)
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .px(6.0)
                .justify_between()
                .key("shortcuts-global")
                .help(t("shortcuts.global_note")),
        );
    let recording = state.recording_shortcut.is_some();
    let message = state.shortcuts_error.as_deref().unwrap_or_else(|| {
        if recording {
            t("shortcuts.record_hint")
        } else {
            t("shortcuts.binding_hint")
        }
    });
    let body = col()
        .w_full()
        .gap(16.0)
        .child(toggles)
        .child(widgets::hairline(k))
        .child(
            row()
                .w_full()
                .gap(28.0)
                .child(action_group(state, &keys, false))
                .child(action_group(state, &keys, true)),
        )
        .child(
            text(message.to_owned())
                .key("shortcuts-feedback")
                .role(if state.shortcuts_error.is_some() {
                    "alert"
                } else {
                    "status"
                })
                .w_full()
                .wrap()
                .font(theme::sans(12.0, 450.0))
                .color(if state.shortcuts_error.is_some() {
                    k.c.danger.fg
                } else {
                    k.c.text_muted
                }),
        );
    let footer = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .child(
            Button::new(t("shortcuts.reset_defaults"))
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Regular)
                .on_press(|s: &mut State| s.reset_shortcut_drafts())
                .build(k)
                .key("shortcuts-reset"),
        )
        .child(el().grow(1.0))
        .child(cancel_button(k, "shortcuts-cancel"))
        .child(
            primary_button(k, t("common.save"))
                .key("shortcuts-save")
                .on_press(|s: &mut State| {
                    if s.save_shortcuts() {
                        s.close_dialog();
                    }
                }),
        );
    Dialog::new("dlg-shortcuts", t("shortcuts.title"))
        .content_key("dlg-shortcuts")
        .open(true)
        .width(760.0)
        .fit()
        .body_padded(true)
        .body_scrollable(true)
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| s.close_dialog())
        .build(k, layer);
}

fn action_group(state: &State, k: &Kit, global: bool) -> El {
    let title = if global {
        t("shortcuts.connections")
    } else {
        t("shortcuts.navigation")
    };
    let mut group = col().w(0.0).grow(1.0).min_w(0.0).gap(4.0).child(
        text(title)
            .font(theme::sans(13.0, 590.0))
            .color(k.c.text_base)
            .px(6.0)
            .pb(4.0),
    );
    for (idx, action) in HOTKEY_ACTIONS
        .iter()
        .enumerate()
        .filter(|(_, a)| a.global == global)
    {
        let Some((_, draft)) = state.shortcut_drafts.get(idx) else {
            continue;
        };
        let recording = state.recording_shortcut == Some(idx);
        let label = crate::i18n::shortcut_label(action);
        let caps = draft
            .text
            .parse::<rune::Shortcut>()
            .map(|s| s.keycaps())
            .unwrap_or_default();
        let legend = if recording || caps.is_empty() {
            let label = if recording {
                t("shortcuts.record")
            } else {
                t("shortcuts.disabled")
            };
            text(label)
                .font(theme::sans(12.0, 500.0))
                .color(if recording {
                    k.c.text_base
                } else {
                    k.c.text_faint
                })
        } else {
            Keybind::new(&caps)
                .build(k)
                .flex_wrap()
                .justify_end()
                .max_w(222.0)
        };
        let mut line = row()
            .key(format!("shortcut-input-{}", action.id))
            .role("button")
            .label(format!(
                "{}, {}",
                label,
                if recording {
                    t("shortcuts.record")
                } else if draft.text.is_empty() {
                    t("shortcuts.disabled")
                } else {
                    &draft.text
                }
            ))
            .help(if crate::i18n::language() == "zh-CN" {
                label
            } else {
                action.description
            })
            .focusable(true)
            .focus_ring(1.5, 0.0, k.c.border_focus)
            .cursor(rune::Cursor::Pointer)
            .w_full()
            .min_h(34.0)
            .px(6.0)
            .gap(8.0)
            .items_center()
            .radius(6.0)
            .hover_fill(k.c.hover)
            .on_press(move |s: &mut State| s.edit_shortcut(idx))
            .on_key(move |s: &mut State, ev: &rune::KeyEvent, tx: &mut Tx| {
                if ev.mods.is_empty()
                    && (ev.key == rune::Key::Enter
                        || matches!(&ev.key, rune::Key::Text(c) if c == " "))
                {
                    if !tx.key_repeat() {
                        s.edit_shortcut(idx);
                    }
                    return true;
                }
                false
            })
            .on_focus_change(move |s: &mut State, focused, _| {
                if !focused && s.recording_shortcut == Some(idx) {
                    s.edit_shortcut(idx);
                }
            })
            .child(
                text(label)
                    .font(theme::sans(12.5, 450.0))
                    .color(k.c.text_base)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            )
            .child(legend);
        if recording {
            line = line.fill(k.c.layer_02).border(1.0, k.c.border_focus);
        }
        group = group.child(line);
    }
    group
}
