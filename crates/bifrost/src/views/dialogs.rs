//! Modal dialogs: Add subscription, Import links, Settings, Rename and delete confirmations.

use std::path::PathBuf;

use bifrost_core::{
    ACCENT_PRESETS, CONVERT_TARGETS, CoreAvailability, CoreChoice, CoreKind, FONT_FAMILIES,
    HOTKEY_ACTIONS, LANGUAGES, ListOrientation, Protocol, RoutingPreset, RowHeight, RuleType,
    ThemePref, TlsMode,
};
use rune::{El, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, Checkbox, ControlSize, Dialog, Field, IconButton, IconButtonVariant,
    Kit, SegmentedControl, Switch, TextArea, TextInput,
};

use crate::i18n::t;
use crate::icons as ic;
use crate::server_form::{NETWORKS, PROTOCOLS};
use crate::state::{Dialog as DialogState, State, UpdateCoreState, display_path};
use crate::theme;
use crate::views::widgets;

mod imports;
use imports::{add_sub_dialog, custom_config_dialog, import_links_dialog};
mod settings;
use settings::settings_dialog;
mod network;
use network::{dns_dialog, integration_dialog, routing_dialog};
mod servers;
use servers::{
    edit_sub_dialog, export_dialog, rename_dialog, rename_profile_dialog, server_dialog,
    share_dialog, view_dialog,
};
mod backups;
use backups::{backup_dialog, confirm_reset_dialog, confirm_restore_dialog};
mod live;
use live::{clash_dialog, logs_dialog};
mod shortcuts;
use shortcuts::shortcuts_dialog;
mod updates;
use updates::updates_dialog;

pub fn dialogs(state: &State, k: &Kit, layer: &mut Vec<El>) {
    match &state.dialog {
        DialogState::None => {}
        DialogState::AddSub => add_sub_dialog(state, k, layer),
        DialogState::ImportLinks => import_links_dialog(state, k, layer),
        DialogState::ImportCustom => custom_config_dialog(state, k, layer),
        DialogState::Settings => settings_dialog(state, k, layer),
        DialogState::Routing => routing_dialog(state, k, layer),
        DialogState::Dns => dns_dialog(state, k, layer),
        DialogState::Integration => integration_dialog(state, k, layer),
        DialogState::ServerForm(_) => server_dialog(state, k, layer),
        DialogState::View => view_dialog(state, k, layer),
        DialogState::EditSub(id) => edit_sub_dialog(state, id, k, layer),
        DialogState::RenameSub(id) => rename_dialog(state, id, k, layer),
        DialogState::RenameProfile(id) => rename_profile_dialog(state, id, k, layer),
        DialogState::ConfirmBatchDelete => confirm_shell(
            k,
            layer,
            "Delete connections",
            format!("Delete {} selected connections?", state.batch_ids().len()),
            "This cannot be undone.".into(),
            "Delete",
            "confirm-batch-delete",
            |s| {
                s.close_dialog();
                s.batch_delete();
            },
        ),
        DialogState::ConfirmDeleteSub(id) => confirm_delete_sub_dialog(state, id, k, layer),
        DialogState::ConfirmDeleteProfile(id) => confirm_delete_profile_dialog(state, id, k, layer),
        DialogState::Share => share_dialog(state, k, layer),
        DialogState::Export => export_dialog(state, k, layer),
        DialogState::Backup => backup_dialog(state, k, layer),
        DialogState::ConfirmRestore => confirm_restore_dialog(state, k, layer),
        DialogState::ConfirmReset => confirm_reset_dialog(state, k, layer),
        DialogState::Logs => logs_dialog(state, k, layer),
        DialogState::Clash => clash_dialog(state, k, layer),
        DialogState::Shortcuts => shortcuts_dialog(state, k, layer),
        DialogState::Updates => updates_dialog(state, k, layer),
    }
}

fn primary_button(k: &Kit, label: &str) -> El {
    Button::new(label.to_owned())
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Regular)
        .build(k)
}

fn cancel_button(k: &Kit, key: &'static str) -> El {
    Button::new(t("common.cancel"))
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Regular)
        .on_press(|s: &mut State| s.close_dialog())
        .build(k)
        .key(key)
}

fn error_line(k: &Kit, message: &str) -> El {
    row()
        .w_full()
        .gap(6.0)
        .items_start()
        .child(el().pt(6.0).child(widgets::dot(k.c.danger.fg, 5.0)))
        .child(
            text(message.to_owned())
                .font(theme::sans(11.5, 450.0))
                .color(k.c.danger.fg)
                .grow(1.0)
                .min_w(0.0)
                .wrap()
                .wrap_anywhere()
                .max_lines(3)
                .help(message.to_owned()),
        )
}

/// Compact labeled field for form rows (the kit `Field` is full-width and only fits columns).
fn form_field(k: &Kit, label: &str, error: Option<String>, control: El) -> El {
    form_field_inner(k, label, error, control, false)
}

fn form_field_wide(k: &Kit, label: &str, error: Option<String>, control: El) -> El {
    form_field_inner(k, label, error, control, true)
}

fn form_field_inner(k: &Kit, label: &str, error: Option<String>, control: El, wide: bool) -> El {
    let mut c = col().gap(5.0).items_start();
    if wide {
        c = c.w_full();
    }
    c = c
        .child(
            text(label.to_owned())
                .font(theme::sans(12.0, 520.0))
                .color(k.c.text_base),
        )
        .child(control);
    if let Some(err) = error {
        c = c.child(
            text(err)
                .font(theme::sans(11.0, 440.0))
                .color(k.c.danger.fg)
                .wrap(),
        );
    }
    c
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

fn section(k: &Kit, title: &str, children: Vec<El>) -> El {
    col()
        .w_full()
        .gap(14.0)
        .child(
            text(title.to_owned())
                .font(theme::sans(14.0, 600.0))
                .color(k.c.text_base),
        )
        .children(children)
}

/// Keep navigation visible while the active pane scrolls. A page-specific
/// scroll key prevents a long page from leaving a short one scrolled past its top.
fn form_pages(state: &State, k: &Kit, key: &'static str, labels: &[&str], content: El) -> El {
    col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(18.0)
        .child(
            SegmentedControl::new(labels, Some(state.form_page))
                .key(key)
                .width(None)
                .aria_disabled(
                    state.dialog == DialogState::Backup
                        && (state.local_backup_busy || state.remote_job.is_some()),
                )
                .on_pick(|s: &mut State, i, _tx: &mut Tx| {
                    if s.dialog == DialogState::Backup && s.form_page != i {
                        s.clear_backup_feedback();
                    }
                    s.form_page = i;
                    s.menu = None;
                })
                .build(k),
        )
        .child(
            col()
                .key(format!("{key}-pane-{}", state.form_page))
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(content),
        )
}

fn detail_line(k: &Kit, label: &str) -> El {
    text(label.to_owned())
        .font(theme::sans(12.0, 440.0))
        .color(k.c.text_muted)
        .w_full()
        .wrap()
        .wrap_anywhere()
}

fn core_row(k: &Kit, name: &str, role: &str, path: &Option<PathBuf>) -> El {
    let (dot, detail, color) = match path {
        Some(p) => (k.c.success.fg, display_path(p), k.c.text_muted),
        None => (
            k.c.danger.fg,
            "Not found — install it or set a custom path below".to_owned(),
            k.c.danger.fg,
        ),
    };
    row()
        .w_full()
        .gap(8.0)
        .items_start()
        .pt(2.0)
        .child(el().h(18.0).items_center().child(widgets::dot(dot, 5.0)))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(
                    row()
                        .gap(7.0)
                        .items_center()
                        .child(
                            text(name.to_owned())
                                .font(theme::sans(12.5, 550.0))
                                .color(k.c.text_base),
                        )
                        .child(
                            text(role.to_owned())
                                .font(theme::sans(11.0, 440.0))
                                .color(k.c.text_faint)
                                .min_w(0.0)
                                .truncate(),
                        ),
                )
                .child(
                    text(detail)
                        .font(theme::mono(11.0, 450.0))
                        .color(color)
                        .w_full()
                        .truncate(),
                ),
        )
}

fn settings_section_divider(k: &Kit) -> El {
    el().w_full().h(1.0).fill(k.c.border_weak)
}

fn tuning_subhead(k: &Kit, label: &str) -> El {
    text(label.to_owned())
        .font(theme::sans(12.0, 600.0))
        .color(k.c.text_muted)
        .w_full()
        .pt(2.0)
}

// ---------------------------------------------------------------------------
// Confirm delete
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn confirm_shell(
    k: &Kit,
    layer: &mut Vec<El>,
    title: &str,
    question: String,
    caption: String,
    confirm_label: &str,
    confirm_key: &'static str,
    on_confirm: fn(&mut State),
) {
    let body = col()
        .w_full()
        .gap(6.0)
        .child(
            text(question)
                .font(theme::sans(13.5, 560.0))
                .color(k.c.text_base)
                .w_full()
                .wrap(),
        )
        .child(
            text(caption)
                .font(theme::sans(12.0, 440.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
        );

    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(el().grow(1.0).min_w(0.0))
        .child(cancel_button(k, "confirm-cancel"))
        .child(
            primary_button(k, confirm_label)
                .on_press(move |s: &mut State| on_confirm(s))
                .key(confirm_key),
        );

    Dialog::alert("dlg-confirm-delete", title)
        .content_key("dlg-confirm-delete")
        .open(true)
        .fit()
        .width(430.0)
        .body_padded(true)
        .click_outside(false)
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| s.close_dialog())
        .build(k, layer);
}

fn confirm_delete_sub_dialog(state: &State, id: &str, k: &Kit, layer: &mut Vec<El>) {
    let Some(sub) = state.snapshot.subscriptions.iter().find(|s| s.id == id) else {
        return;
    };
    let n = state.count_for_sub(id);
    let question = if n == 1 {
        format!("Remove “{}” and its connection?", sub.name)
    } else {
        format!("Remove “{}” and its {n} connections?", sub.name)
    };
    let caption = if sub.kind == bifrost_core::SubKind::Local {
        "This deletes the local group and its saved connections from Bifrost.".to_owned()
    } else {
        "This deletes the subscription and its saved connections from Bifrost. Nothing changes on the provider's side.".to_owned()
    };
    confirm_shell(
        k,
        layer,
        "Remove subscription?",
        question,
        caption,
        "Delete subscription",
        "confirm-delete",
        |s| s.confirm_delete(),
    );
}

fn confirm_delete_profile_dialog(state: &State, id: &str, k: &Kit, layer: &mut Vec<El>) {
    let Some(p) = state.snapshot.profile(id) else {
        return;
    };
    let question = format!("Remove “{}”?", p.display_name());
    let caption = if state.is_active(id) {
        "This connection is active right now — removing it also disconnects the proxy. If its subscription updates again, it may come back.".to_owned()
    } else {
        "The connection is deleted from Bifrost. If its subscription updates again, it may come back.".to_owned()
    };
    confirm_shell(
        k,
        layer,
        "Remove connection?",
        question,
        caption,
        "Delete connection",
        "confirm-delete",
        |s| s.confirm_delete(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::UpdatesPage;
    use rune::{Cx, Env, Runtime};

    fn view(s: &State, _: &mut Cx<State>) -> El {
        let k = theme::kit_for(true, "");
        let mut layer = vec![];
        dialogs(s, &k, &mut layer);
        rune_kit::root(col().w_full().h_full(), layer)
    }

    fn settle(rt: &mut Runtime<State>) {
        rt.frame(0.);
        rt.settle_all();
        rt.frame(1. / 60.);
    }

    fn demo(open: impl FnOnce(&mut State)) -> Runtime<State> {
        let mut s = State::new();
        s.demo = true;
        s.load_demo_data(true);
        open(&mut s);
        let mut rt = Runtime::new(s, view, (980., 640.), Env::new(true, 1.));
        settle(&mut rt);
        rt
    }

    #[test]
    fn shortcut_rows_stay_inside_dialog_above_save_at_minimum_size() {
        let mut rt = demo(State::open_shortcuts);
        for recording in [false, true] {
            if recording {
                rt.click(&format!("shortcut-input-{}", HOTKEY_ACTIONS[0].id));
                settle(&mut rt);
                assert_eq!(rt.state.recording_shortcut, Some(0));
            }
            let [left, top, width, height] = rt.presented("dlg-shortcuts").unwrap().0;
            let [_, save_y, _, save_height] = rt.presented("shortcuts-save").unwrap().0;
            assert!(top >= 0. && top + height <= 640. && save_y + save_height <= top + height);
            for action in HOTKEY_ACTIONS {
                let key = format!("shortcut-input-{}", action.id);
                let [x, y, w, h] = rt.presented(&key).unwrap().0;
                assert!(
                    x >= left && x + w <= left + width && y >= top && y + h < save_y,
                    "{key}"
                );
            }
        }
    }

    #[test]
    fn locate_opens_core_paths_in_settings() {
        let mut rt = demo(|s| {
            s.open_updates();
            s.show_updates_page(UpdatesPage::Core(CoreKind::SingBox));
        });
        rt.click("updates-locate");
        settle(&mut rt);
        assert!(rt.presented("set-sing-box").is_some());
        assert!(rt.presented("set-xray").is_some());
    }

    #[test]
    fn protocol_picker_changes_server_fields_and_closes() {
        let mut rt = demo(State::open_add_server);
        rt.click("srv-protocol-trigger");
        settle(&mut rt);
        assert!(rt.presented("srv-protocol-option-trojan").is_some());
        rt.click("srv-protocol-option-trojan");
        settle(&mut rt);
        assert_eq!(rt.state.server_draft.protocol(), Protocol::Trojan);
        assert!(rt.state.menu.is_none());
        assert!(rt.presented("srv-password").is_some());
        assert!(rt.presented("srv-uuid").is_none());
    }
}
