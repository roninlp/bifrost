//! Modal dialogs: Add subscription, Import links, Settings, Rename and delete confirmations.

use std::path::PathBuf;

use bifrost_core::{
    ACCENT_PRESETS, CONVERT_TARGETS, CoreAvailability, CoreChoice, CoreKind, FONT_FAMILIES,
    HOTKEY_ACTIONS, LANGUAGES, ListOrientation, NoticeKind, Protocol, RowHeight, RoutingPreset,
    RuleType, ThemePref, TlsMode,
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
    Button::new("Cancel")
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
                .wrap(),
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
// Add subscription
// ---------------------------------------------------------------------------

fn add_sub_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let error = state.sub_error.clone();
    let mut body = col()
        .w_full()
        .gap(14.0)
        .child(
            Field::new()
                .label("Name (optional)")
                .control(
                    TextInput::new(&state.sub_name)
                        .width(None)
                        .placeholder("e.g. Tokyo Edge")
                        .label("Subscription name")
                        .on_edit(|s: &mut State| &mut s.sub_name)
                        .on_submit(|s: &mut State, _tx: &mut Tx| {
                            s.submit_add_sub();
                        })
                        .build(k)
                        .key("sub-name"),
                )
                .build(k),
        )
        .child(
            Field::new()
                .label("Subscription URL")
                .error_opt(error.clone())
                .control(
                    TextInput::new(&state.sub_url)
                        .width(None)
                        .placeholder("https://subs.example.net/link/…")
                        .label("Subscription URL")
                        .leading_icon(&ic::GLOBE)
                        .clear_button()
                        .invalid(state.sub_error.is_some())
                        .on_edit(|s: &mut State| &mut s.sub_url)
                        .on_submit(|s: &mut State, _tx: &mut Tx| {
                            s.submit_add_sub();
                        })
                        .build(k)
                        .key("sub-url"),
                )
                .build(k),
        );
    if let Some(err) = &state.sub_error {
        // The kit Field already shows the error under the input; this keeps the message visible
        // even when the field is scrolled or the dialog is narrow.
        if err.is_empty() {
            body = body.child(el().h(0.0));
        }
    }
    body = body.child(
        text("Base64 lists, plain share links and Clash YAML are supported. Connections load automatically.")
            .font(theme::sans(11.5, 440.0))
            .color(k.c.text_muted)
            .w_full()
            .wrap()
            .key("sub-hint"),
    );

    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(el().grow(1.0).min_w(0.0))
        .child(cancel_button(k, "sub-cancel"))
        .child(
            primary_button(k, "Add subscription")
                .key("sub-save")
                .on_press(|s: &mut State| {
                    s.submit_add_sub();
                }),
        );

    Dialog::new("dlg-add-sub", "Add subscription")
        .content_key("dlg-add-sub")
        .open(true)
        .fit()
        .width(500.0)
        .body_padded(true)
        .body_scrollable(true)
        .description("Subscribe to a provider link to keep its servers up to date.")
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| {
            s.sub_error = None;
            s.close_dialog();
        })
        .build(k, layer);
}

// ---------------------------------------------------------------------------
// Import links
// ---------------------------------------------------------------------------

fn import_links_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let text_value = &state.import_text.text;
    let link_count = text_value
        .lines()
        .filter(|line| {
            let l = line.trim();
            !l.is_empty() && !l.starts_with('#') && l.contains("://")
        })
        .count();
    let mut body = col().w_full().gap(12.0)
        .child(
            TextArea::new(&state.import_text)
                .rows(7)
                .auto_grow(5, 11)
                .max_height(250.0)
                .width(None)
                .scroll_bar(true)
                .return_inserts_newline(true)
                .label("Share links")
                .placeholder("vless://…\ntrojan://…\nss://…")
                .on_edit(|s: &mut State| &mut s.import_text)
                .build(k)
                .key("import-text"),
        )
        .child(
            row().w_full().gap(8.0).items_center()
                .child(
                    Button::new("Paste from clipboard")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .leading_with(|c| icon(&ic::COPY, 11.5).color(c))
                        .on_press(|s: &mut State, tx: &mut Tx| s.paste_into_import(tx))
                        .build(k)
                        .key("import-paste"),
                )
                .child(el().grow(1.0).min_w(0.0))
                .child(
                    row().key("import-count").gap(5.0).items_center()
                        .child(widgets::dot(
                            if link_count > 0 { k.c.success.fg } else { k.c.text_faint },
                            5.0,
                        ))
                        .child(
                            text(format!(
                                "{link_count} {} detected",
                                if link_count == 1 { "link" } else { "links" }
                            ))
                            .font(theme::mono(11.0, 450.0))
                            .color(if link_count > 0 {
                                k.c.text_muted
                            } else {
                                k.c.text_faint
                            }),
                        ),
                ),
        )
        .child(
            Field::new()
                .label("Group name")
                .control(
                    TextInput::new(&state.import_group)
                        .width(None)
                        .placeholder("Manual")
                        .label("Group name")
                        .leading_icon(&ic::SERVER)
                        .on_edit(|s: &mut State| &mut s.import_group)
                        .build(k)
                        .key("import-group"),
                )
                .build(k),
        )
        .child(
            text("Each link becomes a connection in this local group. An existing group with the same name is reused.")
                .font(theme::sans(11.5, 440.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
        );

    if let Some(err) = &state.import_error {
        body = body.child(error_line(k, err));
    }

    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(el().grow(1.0).min_w(0.0))
        .child(cancel_button(k, "import-cancel"))
        .child(
            primary_button(k, "Import links")
                .key("import-save")
                .on_press(|s: &mut State| {
                    s.submit_import();
                }),
        );

    Dialog::new("dlg-import-links", "Import links")
        .content_key("dlg-import-links")
        .open(true)
        .fit()
        .width(560.0)
        .body_padded(true)
        .body_scrollable(true)
        .description("Paste share links, one per line. They are added to a local group you can rename later.")
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| {
            s.import_error = None;
            s.close_dialog();
        })
        .build(k, layer);
}

// ---------------------------------------------------------------------------
// Import custom full config
// ---------------------------------------------------------------------------

fn custom_config_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let core_index = match state.custom_core {
        CoreChoice::Auto => 0usize,
        CoreChoice::SingBox => 1,
        CoreChoice::Xray => 2,
    };
    let mut body = col()
        .w_full()
        .gap(12.0)
        .child(
            Field::new()
                .label("Name (optional)")
                .control(
                    TextInput::new(&state.custom_name)
                        .width(None)
                        .placeholder("e.g. Work iPhone MASQUE")
                        .label("Custom config name")
                        .on_edit(|s: &mut State| &mut s.custom_name)
                        .build(k)
                        .key("custom-name"),
                )
                .build(k),
        )
        .child(
            row()
                .w_full()
                .gap(12.0)
                .items_center()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text("Core")
                                .font(theme::sans(12.5, 500.0))
                                .color(k.c.text_base),
                        )
                        .child(
                            text("Auto detects Xray vs sing-box from the config.")
                                .font(theme::sans(11.5, 440.0))
                                .color(k.c.text_muted),
                        ),
                )
                .child(
                    SegmentedControl::new(&["Auto", "sing-box", "Xray"], Some(core_index))
                        .key("custom-core")
                        .width(Some(210.0))
                        .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                            s.custom_core = match i {
                                1 => CoreChoice::SingBox,
                                2 => CoreChoice::Xray,
                                _ => CoreChoice::Auto,
                            };
                        })
                        .build(k),
                ),
        )
        .child(
            TextArea::new(&state.custom_config)
                .rows(9)
                .auto_grow(5, 13)
                .max_height(260.0)
                .width(None)
                .scroll_bar(true)
                .return_inserts_newline(true)
                .label("Full core config JSON")
                .placeholder("{ \"outbounds\": [ … ] }")
                .on_edit(|s: &mut State| &mut s.custom_config)
                .build(k)
                .key("custom-config"),
        )
        .child(
            text("Stored verbatim as a full Xray or sing-box config. Bifrost adds a local mixed inbound on the configured mixed port when connecting.")
                .font(theme::sans(11.5, 440.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
        );
    if let Some(err) = &state.custom_error {
        body = body.child(error_line(k, err));
    }
    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(el().grow(1.0).min_w(0.0))
        .child(cancel_button(k, "custom-cancel"))
        .child(
            primary_button(k, "Add config")
                .key("custom-save")
                .on_press(|s: &mut State| {
                    s.submit_custom_config();
                }),
        );
    Dialog::new("dlg-import-custom", "Import custom config")
        .content_key("dlg-import-custom")
        .open(true)
        .fit()
        .width(580.0)
        .body_padded(true)
        .body_scrollable(true)
        .description("Store a full Xray or sing-box JSON config as a connection.")
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| {
            s.custom_error = None;
            s.close_dialog();
        })
        .build(k, layer);
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

fn section(k: &Kit, title: &str, children: Vec<El>) -> El {
    col()
        .w_full()
        .gap(10.0)
        .child(
            text(title.to_owned())
                .font(theme::sans(12.5, 600.0))
                .color(k.c.text_base),
        )
        .children(children)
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

fn settings_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let cores = &state.snapshot.cores;
    let theme_index = match state.s_theme {
        ThemePref::System => 0usize,
        ThemePref::Light => 1,
        ThemePref::Dark => 2,
    };

    // ---- Appearance ------------------------------------------------------
    let accent_labels: Vec<&str> = ACCENT_PRESETS.iter().map(|(_, label)| *label).collect();
    let accent_index = ACCENT_PRESETS
        .iter()
        .position(|(id, _)| *id == state.s_ui_accent)
        .unwrap_or(0);
    let language_labels: Vec<&str> = LANGUAGES.iter().map(|(_, label)| *label).collect();
    let language_index = if state.s_ui_language_idx == 1 { 1 } else { 0 };
    let appearance = section(
        k,
        t("settings.appearance"),
        vec![
            row()
                .w_full()
                .gap(12.0)
                .items_center()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text(t("settings.theme").to_owned())
                                .font(theme::sans(12.5, 500.0))
                                .color(k.c.text_base),
                        )
                        .child(
                            text(t("settings.theme_hint").to_owned())
                                .font(theme::sans(11.5, 440.0))
                                .color(k.c.text_muted),
                        ),
                )
                .child(
                    SegmentedControl::new(&["System", "Light", "Dark"], Some(theme_index))
                        .key("set-theme")
                        .width(Some(232.0))
                        .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                            s.s_theme = match i {
                                0 => ThemePref::System,
                                1 => ThemePref::Light,
                                _ => ThemePref::Dark,
                            };
                        })
                        .build(k),
                ),
            col()
                .w_full()
                .gap(5.0)
                .items_start()
                .child(
                    text(t("settings.accent").to_owned())
                        .font(theme::sans(12.5, 500.0))
                        .color(k.c.text_base),
                )
                .child(
                    text(t("settings.accent_hint").to_owned())
                        .font(theme::sans(11.5, 440.0))
                        .color(k.c.text_muted)
                        .wrap(),
                )
                .child(
                    SegmentedControl::new(&accent_labels, Some(accent_index))
                        .key("set-ui-accent")
                        .width(Some(520.0))
                        .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                            if let Some((id, _)) = ACCENT_PRESETS.get(i) {
                                s.s_ui_accent = (*id).to_string();
                            }
                        })
                        .build(k),
                ),
            col()
                .w_full()
                .gap(5.0)
                .items_start()
                .child(
                    text(t("settings.font_family").to_owned())
                        .font(theme::sans(12.5, 500.0))
                        .color(k.c.text_base),
                )
                .child(
                    SegmentedControl::new(FONT_FAMILIES, Some(state.s_ui_font_idx.min(2)))
                        .key("set-ui-font")
                        .width(Some(420.0))
                        .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                            s.s_ui_font_idx = i.min(2);
                        })
                        .build(k),
                ),
            row()
                .w_full()
                .gap(12.0)
                .items_center()
                .child(
                    text(t("settings.font_size").to_owned())
                        .font(theme::sans(12.5, 500.0))
                        .color(k.c.text_base)
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(
                    SegmentedControl::new(&["90%", "100%", "110%", "125%"], Some(state.s_ui_scale_idx.min(3)))
                        .key("set-ui-scale")
                        .width(Some(300.0))
                        .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                            s.s_ui_scale_idx = i.min(3);
                        })
                        .build(k),
                ),
            row()
                .w_full()
                .gap(12.0)
                .items_center()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text(t("settings.language").to_owned())
                                .font(theme::sans(12.5, 500.0))
                                .color(k.c.text_base),
                        )
                        .child(
                            text(t("settings.language_hint").to_owned())
                                .font(theme::sans(11.5, 440.0))
                                .color(k.c.text_muted)
                                .wrap(),
                        ),
                )
                .child(
                    SegmentedControl::new(&language_labels, Some(language_index))
                        .key("set-ui-language")
                        .width(Some(220.0))
                        .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                            s.s_ui_language_idx = i.min(1);
                        })
                        .build(k),
                ),
            Switch::new(state.s_ui_double_click)
                .label(t("settings.double_click"))
                .description(t("settings.double_click_hint"))
                .on_toggle(|s: &mut State| s.s_ui_double_click = !s.s_ui_double_click)
                .build(k)
                .key("set-ui-double-click"),
        ],
    );

    // ---- Cores -----------------------------------------------------------
    let mixed_port_text = match state.s_mixed_port.text.trim() {
        "" => "—".to_owned(),
        v => format!("127.0.0.1:{v}"),
    };
    let api_port_text = match state.s_api_port.text.trim() {
        "" => "—".to_owned(),
        v => format!("API {v}"),
    };
    let mixed_hint = format!("{mixed_port_text} · {api_port_text}");
    let core = section(
        k,
        t("settings.cores"),
        vec![
            col().w_full().gap(6.0).child(core_rows(k, cores)),
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .child(
                    el().grow(1.0).min_w(0.0).child(form_field_wide(
                        k,
                        "sing-box binary",
                        None,
                        TextInput::new(&state.s_sing_box)
                            .width(None)
                            .placeholder("Auto-detect")
                            .label("sing-box binary path")
                            .on_edit(|s: &mut State| &mut s.s_sing_box)
                            .build(k)
                            .key("set-sing-box"),
                    )),
                )
                .child(
                    el().grow(1.0).min_w(0.0).child(form_field_wide(
                        k,
                        "Xray binary",
                        None,
                        TextInput::new(&state.s_xray)
                            .width(None)
                            .placeholder("Auto-detect")
                            .label("Xray binary path")
                            .on_edit(|s: &mut State| &mut s.s_xray)
                            .build(k)
                            .key("set-xray"),
                    )),
                ),
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .child(form_field(
                    k,
                    "Mixed port",
                    state.s_errors.mixed_port.clone(),
                    TextInput::new(&state.s_mixed_port)
                        .width(Some(128.0))
                        .label("Mixed port")
                        .invalid(state.s_errors.mixed_port.is_some())
                        .on_edit(|s: &mut State| &mut s.s_mixed_port)
                        .build(k)
                        .key("set-mixed-port"),
                ))
                .child(form_field(
                    k,
                    "API port",
                    state.s_errors.api_port.clone(),
                    TextInput::new(&state.s_api_port)
                        .width(Some(128.0))
                        .label("Clash API port")
                        .invalid(state.s_errors.api_port.is_some())
                        .on_edit(|s: &mut State| &mut s.s_api_port)
                        .build(k)
                        .key("set-api-port"),
                ))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .pt(22.0)
                        .gap(1.0)
                        .child(
                            text(mixed_hint)
                                .font(theme::mono(11.5, 450.0))
                                .color(k.c.text_muted)
                                .w_full()
                                .truncate(),
                        )
                        .child(
                            text("Local proxy · Clash API")
                                .font(theme::sans(11.0, 440.0))
                                .color(k.c.text_faint)
                                .w_full()
                                .truncate(),
                        ),
                ),
        ],
    );

    // ---- Core mapping ----------------------------------------------------
    const CORE_MAP_TAGS: &[(&str, &str)] = &[
        ("vmess", "VMess"),
        ("vless", "VLESS"),
        ("trojan", "Trojan"),
        ("ss", "Shadowsocks"),
        ("socks", "SOCKS"),
        ("http", "HTTP"),
        ("hy2", "Hysteria2"),
        ("tuic", "TUIC"),
        ("wg", "WireGuard"),
        ("anytls", "AnyTLS"),
        ("naive", "Naive"),
        ("masque", "MASQUE"),
        ("custom", "Custom"),
    ];
    let mut mapping_children = vec![
        text("Choose which bundled core runs each protocol. Auto uses sing-box when possible, otherwise Xray.")
            .font(theme::sans(11.5, 440.0))
            .color(k.c.text_muted)
            .w_full()
            .wrap(),
    ];
    for (tag, label) in CORE_MAP_TAGS {
        let current = state
            .s_core_map
            .get(*tag)
            .copied()
            .unwrap_or(CoreChoice::Auto);
        let idx = match current {
            CoreChoice::Auto => 0usize,
            CoreChoice::SingBox => 1,
            CoreChoice::Xray => 2,
        };
        let tag_static: &'static str = tag;
        mapping_children.push(
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(
                    text((*label).to_owned())
                        .font(theme::sans(12.0, 460.0))
                        .color(k.c.text_base)
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(
                    SegmentedControl::new(&["Auto", "sing-box", "Xray"], Some(idx))
                        .key(format!("set-core-{tag}"))
                        .width(Some(216.0))
                        .on_pick(move |s: &mut State, i: usize, _tx: &mut Tx| {
                            let choice = match i {
                                1 => CoreChoice::SingBox,
                                2 => CoreChoice::Xray,
                                _ => CoreChoice::Auto,
                            };
                            if choice.is_auto() {
                                s.s_core_map.remove(tag_static);
                            } else {
                                s.s_core_map.insert(tag_static.to_string(), choice);
                            }
                        })
                        .build(k),
                ),
        );
    }
    let core_mapping = section(k, t("settings.core_mapping"), mapping_children);

    // ---- Config templates ------------------------------------------------
    let template_error = state.s_errors.template.clone();
    let templates = section(
        k,
        t("settings.templates"),
        vec![
            form_field_wide(
                k,
                "sing-box template JSON",
                if template_error.is_some() {
                    template_error.clone()
                } else {
                    None
                },
                TextArea::new(&state.s_sing_box_template)
                    .rows(3)
                    .auto_grow(2, 6)
                    .max_height(140.0)
                    .width(None)
                    .scroll_bar(true)
                    .return_inserts_newline(true)
                    .label("sing-box template JSON")
                    .placeholder("{ \"log\": { \"level\": \"debug\" } }")
                    .on_edit(|s: &mut State| &mut s.s_sing_box_template)
                    .build(k)
                    .key("set-singbox-template"),
            ),
            form_field_wide(
                k,
                "Xray template JSON",
                None,
                TextArea::new(&state.s_xray_template)
                    .rows(3)
                    .auto_grow(2, 6)
                    .max_height(140.0)
                    .width(None)
                    .scroll_bar(true)
                    .return_inserts_newline(true)
                    .label("Xray template JSON")
                    .placeholder("{ \"routing\": { \"domainStrategy\": \"AsIs\" } }")
                    .on_edit(|s: &mut State| &mut s.s_xray_template)
                    .build(k)
                    .key("set-xray-template"),
            ),
            text("Optional JSON objects deep-merged into generated configs for the matching core.")
                .font(theme::sans(11.5, 440.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
        ],
    );

    // ---- Testing ---------------------------------------------------------
    let preset_idx = state.test_preset_index();
    let testing = section(
        k,
        t("settings.testing"),
        vec![
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text("Quick test preset")
                                .font(theme::sans(12.5, 520.0))
                                .color(k.c.text_base),
                        )
                        .child(
                            text("Fills timeout, page size and worker concurrency values below.")
                                .font(theme::sans(11.0, 440.0))
                                .color(k.c.text_muted)
                                .wrap(),
                        ),
                )
                .child(
                    SegmentedControl::new(&["Fast", "Balanced", "Thorough"], Some(preset_idx))
                        .key("set-test-preset")
                        .width(Some(230.0))
                        .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| s.apply_test_preset(i))
                        .build(k),
                ),
            form_field_wide(
                k,
                "Test URL",
                state.s_errors.test_url.clone(),
                TextInput::new(&state.s_test_url)
                    .width(None)
                    .placeholder("https://www.gstatic.com/generate_204")
                    .label("Test URL")
                    .invalid(state.s_errors.test_url.is_some())
                    .on_edit(|s: &mut State| &mut s.s_test_url)
                    .build(k)
                    .key("set-test-url"),
            ),
            form_field_wide(
                k,
                "Fast real ping URL",
                state.s_errors.speed_ping_url.clone(),
                TextInput::new(&state.s_speed_ping_url)
                    .width(None)
                    .placeholder("Optional — empty uses Test URL")
                    .label("Fast real ping URL")
                    .invalid(state.s_errors.speed_ping_url.is_some())
                    .on_edit(|s: &mut State| &mut s.s_speed_ping_url)
                    .build(k)
                    .key("set-speed-ping-url"),
            ),
            form_field_wide(
                k,
                "Speed test URL",
                state.s_errors.speed_test_url.clone(),
                TextInput::new(&state.s_speed_url)
                    .width(None)
                    .placeholder("https://speed.cloudflare.com/__down?bytes=10485760")
                    .label("Speed test URL")
                    .invalid(state.s_errors.speed_test_url.is_some())
                    .on_edit(|s: &mut State| &mut s.s_speed_url)
                    .build(k)
                    .key("set-speed-test-url"),
            ),
            row()
                .w_full()
                .gap(12.0)
                .items_start()
                .child(form_field(
                    k,
                    "Timeout (ms)",
                    state.s_errors.timeout.clone(),
                    TextInput::new(&state.s_timeout)
                        .width(Some(118.0))
                        .label("Test timeout in milliseconds")
                        .invalid(state.s_errors.timeout.is_some())
                        .on_edit(|s: &mut State| &mut s.s_timeout)
                        .build(k)
                        .key("set-timeout"),
                ))
                .child(form_field(
                    k,
                    "Speed timeout (ms)",
                    state.s_errors.speed_timeout.clone(),
                    TextInput::new(&state.s_speed_timeout)
                        .width(Some(118.0))
                        .label("Speed test timeout in milliseconds")
                        .invalid(state.s_errors.speed_timeout.is_some())
                        .on_edit(|s: &mut State| &mut s.s_speed_timeout)
                        .build(k)
                        .key("set-speed-timeout"),
                ))
                .child(form_field(
                    k,
                    "Page size (KB)",
                    state.s_errors.speed_page_size.clone(),
                    TextInput::new(&state.s_speed_page_size)
                        .width(Some(118.0))
                        .label("Speed test page size in kilobytes")
                        .invalid(state.s_errors.speed_page_size.is_some())
                        .on_edit(|s: &mut State| &mut s.s_speed_page_size)
                        .build(k)
                        .key("set-speed-page-size"),
                )),
            form_field_wide(
                k,
                "UDP test target",
                state.s_errors.udp_target.clone(),
                TextInput::new(&state.s_udp_target)
                    .width(None)
                    .placeholder("ntp:pool.ntp.org or host:port")
                    .label("UDP test target")
                    .invalid(state.s_errors.udp_target.is_some())
                    .on_edit(|s: &mut State| &mut s.s_udp_target)
                    .build(k)
                    .key("set-udp-target"),
            ),
            row()
                .w_full()
                .gap(12.0)
                .items_start()
                .child(form_field(
                    k,
                    "Mixed concurrency",
                    state.s_errors.mixed_concurrency.clone(),
                    TextInput::new(&state.s_mixed_concurrency)
                        .width(Some(118.0))
                        .label("Mixed multi-test concurrency")
                        .invalid(state.s_errors.mixed_concurrency.is_some())
                        .on_edit(|s: &mut State| &mut s.s_mixed_concurrency)
                        .build(k)
                        .key("set-mixed-concurrency"),
                ))
                .child(form_field(
                    k,
                    "Real concurrency",
                    state.s_errors.real_concurrency.clone(),
                    TextInput::new(&state.s_real_concurrency)
                        .width(Some(118.0))
                        .label("Real-delay test concurrency")
                        .invalid(state.s_errors.real_concurrency.is_some())
                        .on_edit(|s: &mut State| &mut s.s_real_concurrency)
                        .build(k)
                        .key("set-real-concurrency"),
                ))
                .child(form_field(
                    k,
                    "TCP concurrency",
                    state.s_errors.tcp_concurrency.clone(),
                    TextInput::new(&state.s_tcp_concurrency)
                        .width(Some(118.0))
                        .label("TCP test concurrency")
                        .invalid(state.s_errors.tcp_concurrency.is_some())
                        .on_edit(|s: &mut State| &mut s.s_tcp_concurrency)
                        .build(k)
                        .key("set-tcp-concurrency"),
                )),
            text("Real-delay tests use the Fast real ping URL when set (otherwise Test URL); speed and UDP tests spawn isolated transient cores per profile so the live connection is never disturbed. Timeouts accept 500–60000 ms, page size 1–65536 KB, concurrency 1–128 workers.")
                .font(theme::sans(11.5, 440.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
        ],
    );

    // ---- Auto test workflow ---------------------------------------------
    let mut group_checks: Vec<El> = Vec::new();
    let remote_groups: Vec<(String, String)> = state
        .snapshot
        .subscriptions
        .iter()
        .filter(|s| s.kind == bifrost_core::SubKind::Remote)
        .map(|s| (s.id.clone(), s.name.clone()))
        .collect();
    if remote_groups.is_empty() {
        group_checks.push(
            text("No remote subscriptions yet.")
                .font(theme::sans(11.5, 440.0))
                .color(k.c.text_faint),
        );
    } else {
        for (gid, gname) in remote_groups {
            let selected = state.s_sub_update_selected_groups.contains(&gid);
            let gid_toggle = gid.clone();
            group_checks.push(
                Checkbox::new(selected)
                    .label(gname)
                    .hide_description()
                    .on_toggle(move |s: &mut State| {
                        if let Some(pos) = s
                            .s_sub_update_selected_groups
                            .iter()
                            .position(|x| x == &gid_toggle)
                        {
                            s.s_sub_update_selected_groups.remove(pos);
                        } else {
                            s.s_sub_update_selected_groups.push(gid_toggle.clone());
                        }
                    })
                    .build(k)
                    .key(format!("set-update-group-{gid}")),
            );
        }
    }
    let workflow = section(
        k,
        t("settings.workflow"),
        vec![
            Switch::new(state.s_sub_update_use_proxy)
                .label("Update subscriptions via local proxy")
                .description("Fetch subscription updates through the running local mixed proxy; fails cleanly when disconnected.")
                .on_toggle(|s: &mut State| {
                    s.s_sub_update_use_proxy = !s.s_sub_update_use_proxy
                })
                .build(k)
                .key("set-update-use-proxy"),
            col().w_full().gap(5.0)
                .child(
                    text("Selected groups (empty = all enabled)")
                        .font(theme::sans(12.0, 520.0))
                        .color(k.c.text_base),
                )
                .child(
                    text("Limits Update all and automatic updates to the checked groups.")
                        .font(theme::sans(11.0, 440.0))
                        .color(k.c.text_muted)
                        .w_full()
                        .wrap(),
                )
                .child(
                    col().w_full().gap(4.0).children(group_checks),
                ),
            Switch::new(state.s_auto_test_after_update)
                .label("Auto-test after subscription update")
                .description("Run a TCP latency test on new connections right after a subscription refreshes.")
                .on_toggle(|s: &mut State| {
                    s.s_auto_test_after_update = !s.s_auto_test_after_update
                })
                .build(k)
                .key("set-auto-test-update"),
            Switch::new(state.s_auto_remove_invalid)
                .label("Auto-remove invalid connections")
                .description("After any latency, speed or UDP test batch, delete connections whose result failed.")
                .on_toggle(|s: &mut State| s.s_auto_remove_invalid = !s.s_auto_remove_invalid)
                .build(k)
                .key("set-auto-remove-invalid"),
            Switch::new(state.s_auto_sort_after_test)
                .label("Auto-sort after test")
                .description("Sort each group by latency result (fastest first) when a test batch finishes.")
                .on_toggle(|s: &mut State| s.s_auto_sort_after_test = !s.s_auto_sort_after_test)
                .build(k)
                .key("set-auto-sort-after-test"),
            Switch::new(state.s_remove_invalid_from_results)
                .label("Remove invalid from results")
                .description("Clear failed entries from latency/speed/UDP result columns after a test batch.")
                .on_toggle(|s: &mut State| {
                    s.s_remove_invalid_from_results = !s.s_remove_invalid_from_results
                })
                .build(k)
                .key("set-remove-invalid-results"),
        ],
    );

    // ---- Subscriptions ---------------------------------------------------
    let subscriptions = section(
        k,
        t("settings.subscriptions"),
        vec![
            row().w_full().gap(12.0).items_start()
                .child(
                    el().grow(1.0).min_w(0.0).child(form_field_wide(
                        k,
                        "User-Agent",
                        None,
                        TextInput::new(&state.s_user_agent)
                            .width(None)
                            .placeholder("v2rayN/7.25.6")
                            .label("Subscription User-Agent")
                            .on_edit(|s: &mut State| &mut s.s_user_agent)
                            .build(k)
                            .key("set-user-agent"),
                    )),
                )
                .child(form_field(
                    k,
                    "Auto-update (hours)",
                    state.s_errors.auto_update.clone(),
                    TextInput::new(&state.s_auto_update)
                        .width(Some(146.0))
                        .label("Automatic update interval in hours")
                        .invalid(state.s_errors.auto_update.is_some())
                        .on_edit(|s: &mut State| &mut s.s_auto_update)
                        .build(k)
                        .key("set-auto-update"),
                )),
            form_field_wide(
                k,
                "Conversion service URL",
                state.s_errors.sub_convert_url.clone(),
                TextInput::new(&state.s_sub_convert_url)
                    .width(None)
                    .placeholder("https://sub.example.net/sub?url={0}")
                    .label("Subscription conversion service URL")
                    .invalid(state.s_errors.sub_convert_url.is_some())
                    .on_edit(|s: &mut State| &mut s.s_sub_convert_url)
                    .build(k)
                    .key("set-sub-convert-url"),
            ),
            text("Sent when fetching subscriptions (unless overridden per group). Auto-update runs while Bifrost is open; 0 turns it off (0–168 hours). The conversion URL supports the {0} placeholder; per-group convert targets append target=.")
                .font(theme::sans(11.5, 440.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
        ],
    );

    // ---- Network ---------------------------------------------------------
    let routing_count = state.snapshot.settings.routing.rules.len();
    let routing_summary = format!(
        "Routing rules · {} rule{} · final {}",
        routing_count,
        if routing_count == 1 { "" } else { "s" },
        state.snapshot.settings.routing.default_outbound
    );
    let network = section(
        k,
        t("settings.network"),
        vec![
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text(routing_summary)
                                .font(theme::sans(12.5, 520.0))
                                .color(k.c.text_base),
                        )
                        .child(
                            text("Rules, final outbound, domain strategies, geo sources and extra inbound ports open in a dedicated window.")
                                .font(theme::sans(11.5, 440.0))
                                .color(k.c.text_muted)
                                .w_full()
                                .wrap(),
                        ),
                )
                .child(
                    Button::new("Open routing…")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.open_routing())
                        .build(k)
                        .key("set-open-routing"),
                ),
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text(if state.snapshot.settings.dns.enabled {
                                "DNS · custom configuration enabled"
                            } else {
                                "DNS · system default"
                            })
                            .font(theme::sans(12.5, 520.0))
                            .color(k.c.text_base),
                        )
                        .child(
                            text("Hosts, Direct/Remote/Bootstrap DNS, FakeIP, query controls, raw Xray/sing-box JSON and shared DNS rules open in a dedicated window.")
                                .font(theme::sans(11.5, 440.0))
                                .color(k.c.text_muted)
                                .w_full()
                                .wrap(),
                        ),
                )
                .child(
                    Button::new("Open DNS…")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.open_dns())
                        .build(k)
                        .key("set-open-dns"),
                ),
            Switch::new(state.s_bypass_lan)
                .label("Bypass LAN and loopback")
                .description("Send private addresses (192.168.x.x, 10.x.x.x, localhost) directly instead of through the proxy.")
                .on_toggle(|s: &mut State| s.s_bypass_lan = !s.s_bypass_lan)
                .build(k)
                .key("set-bypass-lan"),
            Switch::new(state.s_system_proxy)
                .label("Set system proxy")
                .description("Point the desktop's proxy at Bifrost while connected. Detailed modes, PAC, exceptions and TUN/tray settings live in the integration window.")
                .on_toggle(|s: &mut State| s.s_system_proxy = !s.s_system_proxy)
                .build(k)
                .key("set-system-proxy"),
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text(if state.snapshot.settings.tun.enabled {
                                "TUN, system proxy, startup & tray · TUN enabled"
                            } else {
                                "TUN, system proxy, startup & tray"
                            })
                            .font(theme::sans(12.5, 520.0))
                            .color(k.c.text_base),
                        )
                        .child(
                            text("TUN stack/MTU/routes/DNS, proxy modes, PAC and exceptions, backends, autostart, tray and elevated restart open in a dedicated window.")
                                .font(theme::sans(11.5, 440.0))
                                .color(k.c.text_muted)
                                .w_full()
                                .wrap(),
                        ),
                )
                .child(
                    Button::new("Open TUN & system…")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.open_integration())
                        .build(k)
                        .key("set-open-integration"),
                ),
        ],
    );

    // ---- Sniffing & resolution ------------------------------------------
    let tuning = &state.s_tuning;
    let mut sniff_children: Vec<El> = Vec::new();
    if let Some(msg) = &state.s_errors.transport {
        sniff_children.push(error_line(k, msg));
    }
    sniff_children.push(
        row()
            .w_full()
            .gap(12.0)
            .items_start()
            .child(
                el().grow(1.0).min_w(0.0).child(
                    Switch::new(tuning.sniffing_enabled)
                        .label("Sniff traffic")
                        .description("Identify HTTP/TLS/QUIC traffic for domain rules.")
                        .on_toggle(|s: &mut State| {
                            s.s_tuning.sniffing_enabled = !s.s_tuning.sniffing_enabled
                        })
                        .build(k)
                        .key("set-sniff-enabled"),
                ),
            )
            .child(
                el().grow(1.0).min_w(0.0).child(
                    Switch::new(tuning.sniffing_route_only)
                        .label("Route only")
                        .description("Use sniffed domains for routing only (Xray).")
                        .on_toggle(|s: &mut State| {
                            s.s_tuning.sniffing_route_only = !s.s_tuning.sniffing_route_only
                        })
                        .build(k)
                        .key("set-sniff-route-only"),
                ),
            ),
    );
    sniff_children.push(form_field_wide(
        k,
        "Destination override types",
        None,
        TextInput::new(&tuning.sniffing_dest_override)
            .width(None)
            .placeholder("http,tls,quic,fakedns")
            .label("Sniffing destination override types")
            .on_edit(|s: &mut State| &mut s.s_tuning.sniffing_dest_override)
            .build(k)
            .key("set-sniff-dest"),
    ));
    sniff_children.push(
        row()
            .w_full()
            .gap(12.0)
            .items_start()
            .child(
                el().grow(1.0).min_w(0.0).child(
                    Switch::new(tuning.ipv6_enabled)
                        .label("Enable IPv6")
                        .description("Allow IPv6 lookups and destinations; off prefers IPv4.")
                        .on_toggle(|s: &mut State| {
                            s.s_tuning.ipv6_enabled = !s.s_tuning.ipv6_enabled
                        })
                        .build(k)
                        .key("set-ipv6-enabled"),
                ),
            )
            .child(
                el().grow(1.0).min_w(0.0).child(
                    Switch::new(tuning.cache_file_enabled)
                        .label("sing-box cache file")
                        .description("Persist sing-box rule-set and selection cache.")
                        .on_toggle(|s: &mut State| {
                            s.s_tuning.cache_file_enabled = !s.s_tuning.cache_file_enabled
                        })
                        .build(k)
                        .key("set-cache-file"),
                ),
            ),
    );
    sniff_children.push(
        Switch::new(tuning.pre_resolve_domains)
            .label("Pre-resolve server domains")
            .description("Resolve imported server domains to IPs, keeping the domain for SNI and Host.")
            .on_toggle(|s: &mut State| {
                s.s_tuning.pre_resolve_domains = !s.s_tuning.pre_resolve_domains
            })
            .build(k)
            .key("set-pre-resolve"),
    );
    let sniffing_section = section(k, "Sniffing & resolution", sniff_children);

    // ---- Mux & fragmentation --------------------------------------------
    let udp443_index = match state.s_tuning.mux_xray_udp443.as_str() {
        "skip" => 1usize,
        "allow" => 2,
        _ => 0,
    };
    let sbox_proto_index = match state.s_tuning.mux_sbox_protocol.as_str() {
        "h2mux" => 1,
        "yamux" => 2,
        _ => 0,
    };
    let mux_fragment = section(
        k,
        "Mux & TLS fragmentation",
        vec![
            tuning_subhead(k, "MUX"),
            Switch::new(tuning.mux_enabled)
                .label("Enable multiplexing")
                .description("Xray: VLESS/VMess; sing-box: VMess/VLESS/Trojan/Shadowsocks.")
                .on_toggle(|s: &mut State| {
                    s.s_tuning.mux_enabled = !s.s_tuning.mux_enabled
                })
                .build(k)
                .key("set-mux-enabled"),
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "Xray concurrency",
                    None,
                    TextInput::new(&tuning.mux_xray_concurrency)
                        .width(None)
                        .label("Xray mux concurrency")
                        .on_edit(|s: &mut State| &mut s.s_tuning.mux_xray_concurrency)
                        .build(k)
                        .key("set-mux-xray-concurrency"),
                )))
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "Xray XUDP concurrency",
                    None,
                    TextInput::new(&tuning.mux_xray_xudp_concurrency)
                        .width(None)
                        .label("Xray XUDP concurrency")
                        .on_edit(|s: &mut State| &mut s.s_tuning.mux_xray_xudp_concurrency)
                        .build(k)
                        .key("set-mux-xray-xudp"),
                )))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(5.0)
                        .child(
                            text("XUDP UDP/443")
                                .font(theme::sans(12.0, 520.0))
                                .color(k.c.text_base),
                        )
                        .child(
                            SegmentedControl::new(&["Reject", "Skip", "Allow"], Some(udp443_index))
                                .key("set-mux-udp443")
                                .width(Some(168.0))
                                .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                                    s.s_tuning.mux_xray_udp443 = match i {
                                        1 => "skip".to_string(),
                                        2 => "allow".to_string(),
                                        _ => "reject".to_string(),
                                    };
                                })
                                .build(k),
                        ),
                ),
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(5.0)
                        .child(
                            text("sing-box protocol")
                                .font(theme::sans(12.0, 520.0))
                                .color(k.c.text_base),
                        )
                        .child(
                            SegmentedControl::new(&["smux", "h2mux", "yamux"], Some(sbox_proto_index))
                                .key("set-mux-sbox-protocol")
                                .width(Some(196.0))
                                .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                                    s.s_tuning.mux_sbox_protocol = match i {
                                        1 => "h2mux".to_string(),
                                        2 => "yamux".to_string(),
                                        _ => "smux".to_string(),
                                    };
                                })
                                .build(k),
                        ),
                )
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "Max connections",
                    None,
                    TextInput::new(&tuning.mux_sbox_max_connections)
                        .width(None)
                        .label("sing-box max connections")
                        .on_edit(|s: &mut State| &mut s.s_tuning.mux_sbox_max_connections)
                        .build(k)
                        .key("set-mux-sbox-max-connections"),
                )))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .pt(22.0)
                        .child(
                            Switch::new(tuning.mux_sbox_padding)
                                .label("Padding")
                                .on_toggle(|s: &mut State| {
                                    s.s_tuning.mux_sbox_padding = !s.s_tuning.mux_sbox_padding
                                })
                                .build(k)
                                .key("set-mux-sbox-padding"),
                        ),
                ),
            tuning_subhead(k, "TLS FRAGMENTATION"),
            Switch::new(tuning.fragment_enabled)
                .label("Enable TLS fragmentation")
                .description("Xray finalmask fragment; sing-box TLS fragment (boolean).")
                .on_toggle(|s: &mut State| {
                    s.s_tuning.fragment_enabled = !s.s_tuning.fragment_enabled
                })
                .build(k)
                .key("set-fragment-enabled"),
            Switch::new(tuning.fragment_final_split)
                .label("Final-fragment split")
                .description("Also fragment the final leg (Xray extra freedom outbound; sing-box route-options).")
                .on_toggle(|s: &mut State| {
                    s.s_tuning.fragment_final_split = !s.s_tuning.fragment_final_split
                })
                .build(k)
                .key("set-fragment-final-split"),
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "Packets",
                    None,
                    TextInput::new(&tuning.fragment_packets)
                        .width(None)
                        .placeholder("tlshello")
                        .label("Fragment packets")
                        .on_edit(|s: &mut State| &mut s.s_tuning.fragment_packets)
                        .build(k)
                        .key("set-fragment-packets"),
                )))
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "Lengths",
                    None,
                    TextInput::new(&tuning.fragment_lengths)
                        .width(None)
                        .placeholder("50-100")
                        .label("Fragment lengths")
                        .on_edit(|s: &mut State| &mut s.s_tuning.fragment_lengths)
                        .build(k)
                        .key("set-fragment-lengths"),
                )))
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "Delays (ms)",
                    None,
                    TextInput::new(&tuning.fragment_delays)
                        .width(None)
                        .placeholder("10-20")
                        .label("Fragment delays")
                        .on_edit(|s: &mut State| &mut s.s_tuning.fragment_delays)
                        .build(k)
                        .key("set-fragment-delays"),
                )))
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "Max split",
                    None,
                    TextInput::new(&tuning.fragment_max_split)
                        .width(None)
                        .placeholder("0")
                        .label("Fragment max split")
                        .on_edit(|s: &mut State| &mut s.s_tuning.fragment_max_split)
                        .build(k)
                        .key("set-fragment-max-split"),
                ))),
            text("Packets: tlshello or a range like 1-3; lengths/delays: comma-separated ranges; max split: 0 or a range.")
                .font(theme::sans(11.5, 440.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
        ],
    );

    // ---- KCP, gRPC, dialing ---------------------------------------------
    let dialing = section(
        k,
        "Transport & dialing",
        vec![
            tuning_subhead(k, "KCP (Xray)"),
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "MTU",
                    None,
                    TextInput::new(&tuning.kcp_mtu)
                        .width(None)
                        .label("KCP MTU")
                        .on_edit(|s: &mut State| &mut s.s_tuning.kcp_mtu)
                        .build(k)
                        .key("set-kcp-mtu"),
                )))
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "TTI",
                    None,
                    TextInput::new(&tuning.kcp_tti)
                        .width(None)
                        .label("KCP TTI")
                        .on_edit(|s: &mut State| &mut s.s_tuning.kcp_tti)
                        .build(k)
                        .key("set-kcp-tti"),
                )))
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "Uplink capacity",
                    None,
                    TextInput::new(&tuning.kcp_uplink)
                        .width(None)
                        .label("KCP uplink capacity")
                        .on_edit(|s: &mut State| &mut s.s_tuning.kcp_uplink)
                        .build(k)
                        .key("set-kcp-uplink"),
                ))),
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "Downlink capacity",
                    None,
                    TextInput::new(&tuning.kcp_downlink)
                        .width(None)
                        .label("KCP downlink capacity")
                        .on_edit(|s: &mut State| &mut s.s_tuning.kcp_downlink)
                        .build(k)
                        .key("set-kcp-downlink"),
                )))
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "CWND multiplier",
                    None,
                    TextInput::new(&tuning.kcp_cwnd)
                        .width(None)
                        .label("KCP cwnd multiplier")
                        .on_edit(|s: &mut State| &mut s.s_tuning.kcp_cwnd)
                        .build(k)
                        .key("set-kcp-cwnd"),
                )))
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "Max sending window",
                    None,
                    TextInput::new(&tuning.kcp_max_window)
                        .width(None)
                        .label("KCP max sending window")
                        .on_edit(|s: &mut State| &mut s.s_tuning.kcp_max_window)
                        .build(k)
                        .key("set-kcp-max-window"),
                ))),
            tuning_subhead(k, "gRPC"),
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "Idle timeout (s)",
                    None,
                    TextInput::new(&tuning.grpc_idle)
                        .width(None)
                        .label("gRPC idle timeout")
                        .on_edit(|s: &mut State| &mut s.s_tuning.grpc_idle)
                        .build(k)
                        .key("set-grpc-idle"),
                )))
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "Health check (s)",
                    None,
                    TextInput::new(&tuning.grpc_health)
                        .width(None)
                        .label("gRPC health check timeout")
                        .on_edit(|s: &mut State| &mut s.s_tuning.grpc_health)
                        .build(k)
                        .key("set-grpc-health"),
                )))
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "Initial window size",
                    None,
                    TextInput::new(&tuning.grpc_initial_window)
                        .width(None)
                        .label("gRPC initial window size")
                        .on_edit(|s: &mut State| &mut s.s_tuning.grpc_initial_window)
                        .build(k)
                        .key("set-grpc-window"),
                ))),
            Switch::new(tuning.grpc_permit)
                .label("Permit without stream")
                .description("Allow the gRPC client to keep the connection alive without active streams.")
                .on_toggle(|s: &mut State| {
                    s.s_tuning.grpc_permit = !s.s_tuning.grpc_permit
                })
                .build(k)
                .key("set-grpc-permit"),
            tuning_subhead(k, "HAPPY EYEBALLS"),
            Switch::new(tuning.happy_enabled)
                .label("Enable Happy Eyeballs")
                .description("Xray sockopt happyEyeballs (with UseIP); sing-box hybrid network strategy.")
                .on_toggle(|s: &mut State| {
                    s.s_tuning.happy_enabled = !s.s_tuning.happy_enabled
                })
                .build(k)
                .key("set-happy-enabled"),
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "Try delay (ms)",
                    None,
                    TextInput::new(&tuning.happy_try_delay)
                        .width(None)
                        .label("Happy Eyeballs try delay")
                        .on_edit(|s: &mut State| &mut s.s_tuning.happy_try_delay)
                        .build(k)
                        .key("set-happy-delay"),
                )))
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "Interleave",
                    None,
                    TextInput::new(&tuning.happy_interleave)
                        .width(None)
                        .label("Happy Eyeballs interleave")
                        .on_edit(|s: &mut State| &mut s.s_tuning.happy_interleave)
                        .build(k)
                        .key("set-happy-interleave"),
                )))
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "Max concurrent try",
                    None,
                    TextInput::new(&tuning.happy_max_try)
                        .width(None)
                        .label("Happy Eyeballs max concurrent try")
                        .on_edit(|s: &mut State| &mut s.s_tuning.happy_max_try)
                        .build(k)
                        .key("set-happy-max-try"),
                ))),
            Switch::new(tuning.happy_prioritize_ipv6)
                .label("Prioritize IPv6")
                .description("Start with IPv6 candidates first (Xray).")
                .on_toggle(|s: &mut State| {
                    s.s_tuning.happy_prioritize_ipv6 = !s.s_tuning.happy_prioritize_ipv6
                })
                .build(k)
                .key("set-happy-ipv6"),
            tuning_subhead(k, "HYSTERIA2"),
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "Upload (Mbps)",
                    None,
                    TextInput::new(&tuning.hysteria_up)
                        .width(None)
                        .label("Hysteria upload Mbps")
                        .on_edit(|s: &mut State| &mut s.s_tuning.hysteria_up)
                        .build(k)
                        .key("set-hy-up"),
                )))
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "Download (Mbps)",
                    None,
                    TextInput::new(&tuning.hysteria_down)
                        .width(None)
                        .label("Hysteria download Mbps")
                        .on_edit(|s: &mut State| &mut s.s_tuning.hysteria_down)
                        .build(k)
                        .key("set-hy-down"),
                )))
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "Hop interval (s)",
                    None,
                    TextInput::new(&tuning.hysteria_hop)
                        .width(None)
                        .label("Hysteria hop interval seconds")
                        .on_edit(|s: &mut State| &mut s.s_tuning.hysteria_hop)
                        .build(k)
                        .key("set-hy-hop"),
                ))),
            tuning_subhead(k, "LOCAL BINDING"),
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "Send through (IPv4)",
                    None,
                    TextInput::new(&tuning.send_through)
                        .width(None)
                        .placeholder("Leave empty for default")
                        .label("Outbound IPv4 source address")
                        .on_edit(|s: &mut State| &mut s.s_tuning.send_through)
                        .build(k)
                        .key("set-send-through"),
                )))
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "Bind interface",
                    None,
                    TextInput::new(&tuning.bind_interface)
                        .width(None)
                        .placeholder("e.g. eth0 / en0")
                        .label("Outbound bind interface")
                        .on_edit(|s: &mut State| &mut s.s_tuning.bind_interface)
                        .build(k)
                        .key("set-bind-interface"),
                ))),
            tuning_subhead(k, "DEFAULTS"),
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "Default TLS fingerprint",
                    None,
                    TextInput::new(&tuning.default_fingerprint)
                        .width(None)
                        .placeholder("chrome")
                        .label("Default TLS fingerprint")
                        .on_edit(|s: &mut State| &mut s.s_tuning.default_fingerprint)
                        .build(k)
                        .key("set-default-fingerprint"),
                )))
                .child(el().grow(1.0).min_w(0.0).child(form_field(
                    k,
                    "Default User-Agent",
                    None,
                    TextInput::new(&tuning.default_user_agent)
                        .width(None)
                        .placeholder("Mozilla/5.0 …")
                        .label("Default User-Agent")
                        .on_edit(|s: &mut State| &mut s.s_tuning.default_user_agent)
                        .build(k)
                        .key("set-default-user-agent"),
                ))),
            text("Defaults apply when a profile does not override fingerprint / User-Agent (raw HTTP header, WS, gRPC, XHTTP).")
                .font(theme::sans(11.5, 440.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
        ],
    );

    // ---- Data ------------------------------------------------------------
    let hint_line = match &state.v2rayn_hint {
        Some(path) => format!("Database detected at {}", display_path(path)),
        None => "No v2rayN database detected. Existing data is never modified.".to_owned(),
    };
    let can_import = state.v2rayn_hint.is_some();
    let policy_count = state.snapshot.policy_groups.len();
    let policy_summary = if policy_count == 0 {
        "None yet — group servers by region automatically.".to_owned()
    } else {
        let names: Vec<String> = state
            .snapshot
            .policy_groups
            .iter()
            .map(|g| format!("{} ({})", g.name, g.members.len()))
            .collect();
        format!("{policy_count} groups · {}", names.join(", "))
    };
    let data = section(
        k,
        "Data",
        vec![
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text("Region policy groups")
                                .font(theme::sans(12.5, 520.0))
                                .color(k.c.text_base),
                        )
                        .child(
                            text(policy_summary)
                                .font(theme::sans(11.5, 440.0))
                                .color(k.c.text_muted)
                                .w_full()
                                .truncate(),
                        ),
                )
                .child(
                    Button::new("Generate")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .disabled(state.snapshot.profiles.is_empty())
                        .on_press(|s: &mut State| s.generate_region_groups())
                        .build(k)
                        .key("set-generate-regions"),
                ),
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text("Import from v2rayN")
                                .font(theme::sans(12.5, 520.0))
                                .color(k.c.text_base),
                        )
                        .child(
                            text(hint_line)
                                .font(theme::sans(11.5, 440.0))
                                .color(k.c.text_muted)
                                .w_full()
                                .truncate(),
                        ),
                )
                .child(
                    Button::new("Import")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .disabled(!can_import)
                        .on_press(|s: &mut State| s.import_v2rayn())
                        .build(k)
                        .key("set-import-v2rayn"),
                ),
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text("Backup & restore")
                                .font(theme::sans(12.5, 520.0))
                                .color(k.c.text_base),
                        )
                        .child(
                            text("Local backup file or WebDAV remote backup and restore")
                                .font(theme::sans(11.5, 440.0))
                                .color(k.c.text_muted)
                                .w_full()
                                .truncate(),
                        ),
                )
                .child(
                    Button::new("Open…")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.open_backup_dialog())
                        .build(k)
                        .key("set-open-backup"),
                ),
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text("Export connections")
                                .font(theme::sans(12.5, 520.0))
                                .color(k.c.text_base),
                        )
                        .child(
                            text("Share links, Base64 list, v2rayN internal URI or full config")
                                .font(theme::sans(11.5, 440.0))
                                .color(k.c.text_muted)
                                .w_full()
                                .truncate(),
                        ),
                )
                .child(
                    Button::new("Export all…")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .disabled(state.snapshot.profiles.is_empty())
                        .on_press(|s: &mut State| s.open_export_all())
                        .build(k)
                        .key("set-open-export-all"),
                ),
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text("Config folder")
                                .font(theme::sans(12.5, 520.0))
                                .color(k.c.text_base),
                        )
                        .child(
                            text(display_path(&state.config_dir))
                                .font(theme::mono(11.0, 450.0))
                                .color(k.c.text_faint)
                                .w_full()
                                .truncate(),
                        ),
                )
                .child(
                    Button::new("Open folder")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State, tx: &mut Tx| s.open_storage_folder(tx))
                        .build(k)
                        .key("set-open-folder"),
                ),
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text("Reset configuration")
                                .font(theme::sans(12.5, 520.0))
                                .color(k.c.text_base),
                        )
                        .child(
                            text("Remove all subscriptions, connections and settings, and restore defaults")
                                .font(theme::sans(11.5, 440.0))
                                .color(k.c.text_muted)
                                .w_full()
                                .truncate(),
                        ),
                )
                .child(
                    Button::new("Reset…")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.open_confirm_reset())
                        .build(k)
                        .key("set-reset-config"),
                ),
        ],
    );

    let servers_stats = section(
        k,
        t("settings.servers_stats"),
        vec![
            Switch::new(state.s_keep_older)
                .label("Keep older entries when deduplicating")
                .description("On: existing entries win over newer duplicates (default). Off: newer duplicates replace older entries.")
                .on_toggle(|s: &mut State| s.s_keep_older = !s.s_keep_older)
                .build(k)
                .key("set-keep-older"),
            Switch::new(state.s_stats_enabled)
                .label("Enable per-profile traffic statistics")
                .description("Accumulates today and total up/down counters per server from the Clash API.")
                .on_toggle(|s: &mut State| s.s_stats_enabled = !s.s_stats_enabled)
                .build(k)
                .key("set-stats-enabled"),
            form_field_wide(
                k,
                "IP API URL",
                state.s_errors.ip_api_url.clone(),
                TextInput::new(&state.s_ip_api_url)
                    .width(None)
                    .placeholder("https://ipinfo.io/json")
                    .label("IP API URL")
                    .invalid(state.s_errors.ip_api_url.is_some())
                    .on_edit(|s: &mut State| &mut s.s_ip_api_url)
                    .build(k)
                    .key("set-ip-api-url"),
            ),
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    text("Show columns, row height, orientation and drag sorting in the connections list.")
                        .font(theme::sans(11.5, 440.0))
                        .color(k.c.text_muted)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                )
                .child(
                    Button::new("View options…")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.open_view_dialog())
                        .build(k)
                        .key("set-open-view"),
                )
                .child(
                    Button::new("Clear statistics")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.clear_all_statistics())
                        .build(k)
                        .key("set-clear-stats"),
                ),
        ],
    );

    // ---- Logging & live views (3.10) ------------------------------------
    let log_level_index = state.log_level_index();
    let log_section = section(
        k,
        t("settings.logging"),
        vec![
            text(t("settings.logging_desc").to_owned())
                .font(theme::sans(11.5, 440.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
            row()
                .w_full()
                .gap(12.0)
                .items_center()
                .child(
                    text(t("settings.log_level").to_owned())
                        .font(theme::sans(12.5, 500.0))
                        .color(k.c.text_base)
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(
                    SegmentedControl::new(
                        &["Debug", "Info", "Warn", "Error", "None"],
                        Some(log_level_index),
                    )
                    .key("set-log-level")
                    .width(Some(310.0))
                    .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| s.set_log_level_index(i))
                    .build(k),
                ),
            Switch::new(state.s_log_to_file)
                .label(t("settings.log_to_file"))
                .description(t("settings.log_to_file_desc"))
                .on_toggle(|s: &mut State| s.s_log_to_file = !s.s_log_to_file)
                .build(k)
                .key("set-log-to-file"),
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    text(format!("Core log: {}", display_path(&state.config_dir.join("logs/core.log"))))
                        .font(theme::mono(10.5, 450.0))
                        .color(k.c.text_faint)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    Button::new(t("settings.open_logs"))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.open_logs())
                        .build(k)
                        .key("set-open-logs"),
                ),
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .child(form_field(
                    k,
                    t("settings.clash_conn_interval"),
                    None,
                    TextInput::new(&state.s_clash_conn_ms)
                        .width(Some(120.0))
                        .label("Clash connections refresh interval in milliseconds")
                        .on_edit(|s: &mut State| &mut s.s_clash_conn_ms)
                        .build(k)
                        .key("set-clash-conn-ms"),
                ))
                .child(form_field(
                    k,
                    t("settings.clash_proxy_interval"),
                    state.s_errors.clash_intervals.clone(),
                    TextInput::new(&state.s_clash_proxy_ms)
                        .width(Some(120.0))
                        .label("Clash proxy groups refresh interval in milliseconds")
                        .invalid(state.s_errors.clash_intervals.is_some())
                        .on_edit(|s: &mut State| &mut s.s_clash_proxy_ms)
                        .build(k)
                        .key("set-clash-proxy-ms"),
                ))
                .child(
                    el().grow(1.0).min_w(0.0).pt(22.0).child(
                        Button::new(t("settings.open_clash"))
                            .variant(ButtonVariant::Neutral)
                            .control_size(ControlSize::Small)
                            .on_press(|s: &mut State| s.open_clash())
                            .build(k)
                            .key("set-open-clash"),
                    ),
                ),
            form_field_wide(
                k,
                t("settings.mixin"),
                state.s_errors.mixin.clone(),
                TextArea::new(&state.s_clash_mixin)
                    .rows(3)
                    .auto_grow(2, 6)
                    .max_height(140.0)
                    .width(None)
                    .scroll_bar(true)
                    .return_inserts_newline(true)
                    .label("sing-box mixin JSON")
                    .placeholder("{ \"log\": { \"timestamp\": true } }")
                    .on_edit(|s: &mut State| &mut s.s_clash_mixin)
                    .build(k)
                    .key("set-clash-mixin"),
            ),
            text(t("settings.mixin_hint").to_owned())
                .font(theme::sans(11.0, 440.0))
                .color(k.c.text_faint)
                .w_full()
                .wrap(),
        ],
    );
    let updates_shortcuts_section = section(
        k,
        t("settings.updates_section"),
        vec![
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text("App, core & geo updates".to_owned())
                                .font(theme::sans(12.5, 520.0))
                                .color(k.c.text_base),
                        )
                        .child(
                            text("Optional GitHub release checks for Bifrost, sing-box and Xray; downloads and installs always require an explicit action.")
                                .font(theme::sans(11.5, 440.0))
                                .color(k.c.text_muted)
                                .w_full()
                                .wrap(),
                        ),
                )
                .child(
                    Button::new(t("settings.open_updates"))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.open_updates())
                        .build(k)
                        .key("set-open-updates"),
                ),
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text("Keyboard shortcuts".to_owned())
                                .font(theme::sans(12.5, 520.0))
                                .color(k.c.text_base),
                        )
                        .child(
                            text("In-app shortcuts (multi-test, search, connect toggle, logs, live views) and optional OS-global shortcuts.")
                                .font(theme::sans(11.5, 440.0))
                                .color(k.c.text_muted)
                                .w_full()
                                .wrap(),
                        ),
                )
                .child(
                    Button::new(t("settings.open_shortcuts"))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.open_shortcuts())
                        .build(k)
                        .key("set-open-shortcuts"),
                ),
        ],
    );

    let body = col()
        .w_full()
        .gap(18.0)
        .child(appearance)
        .child(settings_section_divider(k))
        .child(core)
        .child(settings_section_divider(k))
        .child(core_mapping)
        .child(settings_section_divider(k))
        .child(templates)
        .child(settings_section_divider(k))
        .child(testing)
        .child(settings_section_divider(k))
        .child(workflow)
        .child(settings_section_divider(k))
        .child(subscriptions)
        .child(settings_section_divider(k))
        .child(network)
        .child(settings_section_divider(k))
        .child(sniffing_section)
        .child(settings_section_divider(k))
        .child(mux_fragment)
        .child(settings_section_divider(k))
        .child(dialing)
        .child(settings_section_divider(k))
        .child(log_section)
        .child(settings_section_divider(k))
        .child(servers_stats)
        .child(settings_section_divider(k))
        .child(updates_shortcuts_section)
        .child(settings_section_divider(k))
        .child(data);

    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(
            text(t("settings.save_footer"))
                .font(theme::sans(11.0, 440.0))
                .color(k.c.text_faint)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(cancel_button(k, "settings-cancel"))
        .child(
            primary_button(k, "Save")
                .key("settings-save")
                .on_press(|s: &mut State| {
                    s.submit_settings();
                }),
        );

    Dialog::new("dlg-settings", t("settings.title"))
        .content_key("dlg-settings")
        .open(true)
        .width(620.0)
        .height(660.0)
        .body_padded(true)
        .body_scrollable(true)
        .description(t("settings.description"))
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| s.close_dialog())
        .build(k, layer);
}

fn core_rows(k: &Kit, cores: &CoreAvailability) -> El {
    col()
        .w_full()
        .gap(6.0)
        .child(core_row(
            k,
            "sing-box",
            "Pool engine · all sing-box compatible nodes",
            &cores.sing_box,
        ))
        .child(core_row(
            k,
            "Xray",
            "XHTTP, Hysteria v1 and other Xray-only nodes",
            &cores.xray,
        ))
}

// ---------------------------------------------------------------------------
// Routing rules modal
// ---------------------------------------------------------------------------

fn routing_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let d = &state.routing_draft;
    let directive = |k: &Kit, label: &str, items: Vec<El>| -> El {
        col()
            .w_full()
            .gap(8.0)
            .child(
                text(label.to_owned())
                    .font(theme::sans(12.0, 600.0))
                    .color(k.c.text_muted),
            )
            .children(items)
    };

    // ---- Left: rule list + presets + import/export -----------------------
    let mut left = col().w(286.0).shrink().gap(10.0);
    left = left.child(
        row()
            .w_full()
            .items_center()
            .gap(8.0)
            .child(
                text(format!("RULES ({})", d.rules.len()))
                    .font(theme::caps(10.0))
                    .color(k.c.text_faint)
                    .grow(1.0),
            )
            .child(
                Button::new("+ New")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut State| s.routing_new_rule())
                    .build(k)
                    .key("routing-new"),
            ),
    );

    let mut list = col().w_full().gap(3.0);
    if d.rules.is_empty() {
        list = list.child(
            text("No rules yet. Create one or apply a regional preset.")
                .font(theme::sans(11.5, 440.0))
                .color(k.c.text_faint)
                .w_full()
                .wrap(),
        );
    }
    for (idx, rule) in d.rules.iter().enumerate() {
        let selected = d.selected == Some(idx) && !d.editing_new;
        let enabled = rule.enabled;
        let title = if rule.remark.trim().is_empty() {
            format!("#{} · {}", idx + 1, rule.rule_type.label())
        } else {
            format!("#{} · {}", idx + 1, rule.remark.trim())
        };
        let summary = rule.summary();
        let row_el = row()
            .key(format!("r-rule-{idx}"))
            .role("button")
            .label(format!("{title}, {summary}"))
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .w_full()
            .gap(6.0)
            .items_start()
            .px(8.0)
            .py(6.0)
            .radius(6.0)
            .fill(if selected {
                k.c.layer_02
            } else {
                k.c.bg_base
            })
            .hover_fill(k.c.hover)
            .border(1.0, if selected { k.c.border_active } else { k.c.border_weak })
            .on_press(move |s: &mut State| s.routing_select(idx))
            .child(widgets::dot(
                if enabled { k.c.success.fg } else { k.c.text_faint },
                5.0,
            ))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(1.0)
                    .child(
                        text(title)
                            .font(theme::sans(11.8, if selected { 540.0 } else { 460.0 }))
                            .color(if enabled {
                                k.c.text_base
                            } else {
                                k.c.text_faint
                            })
                            .w_full()
                            .truncate(),
                    )
                    .child(
                        text(summary)
                            .font(theme::mono(10.0, 430.0))
                            .color(k.c.text_muted)
                            .w_full()
                            .truncate(),
                    ),
            )
            .child(
                Button::new(if enabled { "On" } else { "Off" })
                    .variant(ButtonVariant::GhostMuted)
                    .control_size(ControlSize::Mini)
                    .on_press(move |s: &mut State| s.routing_toggle_rule(idx))
                    .build(k)
                    .key(format!("r-toggle-{idx}")),
            );
        list = list.child(row_el);
    }
    left = left.child(list);

    // Presets
    let preset_labels: Vec<&str> = RoutingPreset::ALL.iter().map(|p| p.label()).collect();
    left = left.child(directive(
        k,
        "REGIONAL PRESET",
        vec![
            SegmentedControl::new(&preset_labels, Some(d.preset_idx))
                .key("routing-preset")
                .width(Some(282.0))
                .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                    s.routing_draft.preset_idx = i;
                })
                .build(k),
            row().w_full().gap(6.0).items_center().child(
                Button::new("Apply preset")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut State| s.routing_apply_preset())
                    .build(k)
                    .key("routing-apply-preset"),
            ),
            text("Replaces the rule list with the built-in template; Save to keep it.")
                .font(theme::sans(10.8, 440.0))
                .color(k.c.text_faint)
                .w_full()
                .wrap(),
        ],
    ));

    // Import
    left = left.child(directive(
        k,
        "IMPORT RULES",
        vec![
            TextArea::new(&d.import_text)
                .rows(3)
                .auto_grow(2, 5)
                .max_height(110.0)
                .width(None)
                .scroll_bar(true)
                .return_inserts_newline(true)
                .label("Rules text or JSON")
                .placeholder("outbound=direct | domain_suffix=example.com\n[ … ]")
                .on_edit(|s: &mut State| &mut s.routing_draft.import_text)
                .build(k)
                .key("routing-import-text"),
            row()
                .w_full()
                .gap(5.0)
                .items_center()
                .child(
                    Button::new("Paste")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State, tx: &mut Tx| s.routing_paste_import(tx))
                        .build(k)
                        .key("routing-paste"),
                )
                .child(
                    Button::new("Import")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.routing_import_rules(false))
                        .build(k)
                        .key("routing-import"),
                )
                .child(
                    Button::new("Replace")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.routing_import_rules(true))
                        .build(k)
                        .key("routing-import-replace"),
                ),
            row()
                .w_full()
                .gap(5.0)
                .items_center()
                .child(
                    el().grow(1.0).min_w(0.0).child(
                        TextInput::new(&d.import_path)
                            .width(None)
                            .placeholder("File path")
                            .label("Rules file path")
                            .on_edit(|s: &mut State| &mut s.routing_draft.import_path)
                            .build(k)
                            .key("routing-import-path"),
                    ),
                )
                .child(
                    Button::new("Load")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.routing_load_import_file())
                        .build(k)
                        .key("routing-load-file"),
                ),
            row()
                .w_full()
                .gap(5.0)
                .items_center()
                .child(
                    el().grow(1.0).min_w(0.0).child(
                        TextInput::new(&d.import_url)
                            .width(None)
                            .placeholder("https://rules.example/rules.txt")
                            .label("Rules URL")
                            .on_edit(|s: &mut State| &mut s.routing_draft.import_url)
                            .build(k)
                            .key("routing-import-url"),
                    ),
                )
                .child(
                    Button::new("Fetch")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.routing_import_url())
                        .build(k)
                        .key("routing-load-url"),
                ),
        ],
    ));

    // Export
    left = left.child(directive(
        k,
        "EXPORT RULES",
        vec![
            row()
                .w_full()
                .gap(5.0)
                .items_center()
                .child(
                    Button::new("Text")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.routing_export(false, false))
                        .build(k)
                        .key("routing-export-text"),
                )
                .child(
                    Button::new("JSON")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.routing_export(true, false))
                        .build(k)
                        .key("routing-export-json"),
                )
                .child(
                    Button::new("All JSON")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.routing_export(true, true))
                        .build(k)
                        .key("routing-export-all"),
                )
                .child(
                    Button::new("Copy")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .leading_with(|c| icon(&ic::COPY, 11.0).color(c))
                        .on_press(|s: &mut State, tx: &mut Tx| {
                            s.routing_copy_export(tx, true, false)
                        })
                        .build(k)
                        .key("routing-copy-export"),
                ),
            TextArea::new(&d.export_text)
                .rows(3)
                .auto_grow(2, 6)
                .max_height(130.0)
                .width(None)
                .scroll_bar(true)
                .return_inserts_newline(true)
                .label("Exported rules")
                .placeholder("Select a rule, then press Text or JSON")
                .on_edit(|s: &mut State| &mut s.routing_draft.export_text)
                .build(k)
                .key("routing-export-textarea"),
        ],
    ));

    // ---- Right: selected rule editor + routing options -------------------
    let editing_label = if d.editing_new {
        "NEW RULE".to_string()
    } else if let Some(idx) = d.selected {
        format!("RULE {} EDITOR", idx + 1)
    } else {
        "RULE EDITOR".to_string()
    };
    let mut editor = col().w_full().gap(10.0);
    if let Some(err) = &d.error {
        editor = editor.child(error_line(k, err));
    }
    if let Some(status) = &d.status {
        editor = editor.child(
            text(status.clone())
                .font(theme::sans(11.0, 440.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
        );
    }

    let field = |label: &str, control: El| form_field(k, label, None, control);
    let input = |edit: &rune::TextEdit,
                 label: &'static str,
                 key: &'static str,
                 ph: &'static str,
                 map: fn(&mut State) -> &mut rune::TextEdit|
     -> El {
        input_el(k, edit, label, key, ph, map)
    };

    editor = editor.child(directive(
        k,
        &editing_label,
        vec![
            row()
                .w_full()
                .gap(8.0)
                .items_start()
                .child(
                    el().grow(1.0).min_w(0.0).child(field(
                        "Remark",
                        input(
                            &d.remark,
                            "Rule remark",
                            "r-remark",
                            "e.g. Direct China sites",
                            |s| &mut s.routing_draft.remark,
                        ),
                    )),
                )
                .child(
                    el().w(220.0).shrink().child(field(
                        "Outbound target",
                        input(
                            &d.outbound,
                            "Outbound tag",
                            "r-outbound",
                            "proxy / direct / block / profile / group",
                            |s| &mut s.routing_draft.outbound,
                        ),
                    )),
                ),
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    col().gap(4.0).child(
                        text("Rule type")
                            .font(theme::sans(11.0, 500.0))
                            .color(k.c.text_muted),
                    ).child(
                        SegmentedControl::new(&["Routing", "DNS", "All"], Some(d.rule_type_idx))
                            .key("r-rule-type")
                            .width(Some(230.0))
                            .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                                s.routing_draft.rule_type_idx = i;
                            })
                            .build(k),
                    ),
                )
                .child(
                    col().gap(4.0).child(
                        text("Network")
                            .font(theme::sans(11.0, 500.0))
                            .color(k.c.text_muted),
                    ).child(
                        SegmentedControl::new(
                            &["Any", "TCP", "UDP", "Both"],
                            Some(d.network_idx),
                        )
                        .key("r-network")
                        .width(Some(250.0))
                        .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                            s.routing_draft.network_idx = i;
                        })
                        .build(k),
                    ),
                )
                .child(
                    col().gap(4.0).pt(8.0).child(
                        Switch::new(d.enabled)
                            .label("Enabled")
                            .on_toggle(|s: &mut State| {
                                s.routing_draft.enabled = !s.routing_draft.enabled
                            })
                            .build(k)
                            .key("r-enabled"),
                    ),
                ),
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .child(
                    col().w_full().gap(8.0)
                        .child(field(
                            "Full domains",
                            input(
                                &d.domain_full,
                                "Full domains",
                                "r-domain-full",
                                "a.example.com, b.example",
                                |s| &mut s.routing_draft.domain_full,
                            ),
                        ))
                        .child(field(
                            "Domain suffixes",
                            input(
                                &d.domain_suffix,
                                "Domain suffixes",
                                "r-domain-suffix",
                                "example.com",
                                |s| &mut s.routing_draft.domain_suffix,
                            ),
                        ))
                        .child(field(
                            "Domain keywords",
                            input(
                                &d.domain_keyword,
                                "Domain keywords",
                                "r-domain-keyword",
                                "ads, track",
                                |s| &mut s.routing_draft.domain_keyword,
                            ),
                        )),
                )
                .child(
                    col().w_full().gap(8.0)
                        .child(field(
                            "Domain regex",
                            input(
                                &d.domain_regex,
                                "Domain regex",
                                "r-domain-regex",
                                "^track\\..*$",
                                |s| &mut s.routing_draft.domain_regex,
                            ),
                        ))
                        .child(field(
                            "Geosite",
                            input(
                                &d.geosite,
                                "Geosite names",
                                "r-geosite",
                                "cn, category-ads-all or custom:tag",
                                |s| &mut s.routing_draft.geosite,
                            ),
                        ))
                        .child(field(
                            "Protocols",
                            input(
                                &d.protocol,
                                "Sniffed protocols",
                                "r-protocol",
                                "http, tls, quic",
                                |s| &mut s.routing_draft.protocol,
                            ),
                        )),
                ),
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .child(
                    col().w_full().gap(8.0)
                        .child(field(
                            "IP / CIDR",
                            input(
                                &d.ip_cidr,
                                "IP addresses or CIDRs",
                                "r-ip-cidr",
                                "10.0.0.0/8, 2001:db8::/32",
                                |s| &mut s.routing_draft.ip_cidr,
                            ),
                        ))
                        .child(field(
                            "GeoIP",
                            input(
                                &d.geoip,
                                "GeoIP names",
                                "r-geoip",
                                "cn, private",
                                |s| &mut s.routing_draft.geoip,
                            ),
                        ))
                        .child(field(
                            "Ext: files (Xray)",
                            input(
                                &d.ip_ext,
                                "Xray ext geo files",
                                "r-ip-ext",
                                "/path/geo.dat:tag",
                                |s| &mut s.routing_draft.ip_ext,
                            ),
                        )),
                )
                .child(
                    col().w_full().gap(8.0)
                        .child(field(
                            "Source IP / CIDR",
                            input(
                                &d.source_ip,
                                "Source IP or CIDR",
                                "r-source-ip",
                                "192.168.1.0/24",
                                |s| &mut s.routing_draft.source_ip,
                            ),
                        ))
                        .child(field(
                            "Destination ports",
                            input(
                                &d.ports,
                                "Destination ports",
                                "r-ports",
                                "80, 443, 1000-2000",
                                |s| &mut s.routing_draft.ports,
                            ),
                        ))
                        .child(field(
                            "Source ports",
                            input(
                                &d.source_ports,
                                "Source ports",
                                "r-source-ports",
                                "2000-3000",
                                |s| &mut s.routing_draft.source_ports,
                            ),
                        )),
                ),
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .child(
                    col().w_full().gap(8.0).child(field(
                        "Inbound tags",
                        input(
                            &d.inbound_tags,
                            "Inbound tags",
                            "r-inbound-tags",
                            "socks, socks2, socks3, tun",
                            |s| &mut s.routing_draft.inbound_tags,
                        ),
                    )),
                )
                .child(
                    col().w_full().gap(8.0).child(field(
                        "Process names",
                        input(
                            &d.process_name,
                            "Process names",
                            "r-process-name",
                            "curl, firefox (sing-box)",
                            |s| &mut s.routing_draft.process_name,
                        ),
                    )),
                ),
            row()
                .w_full()
                .gap(6.0)
                .items_center()
                .child(
                    Button::new("Apply rule")
                        .variant(ButtonVariant::Submit)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.routing_apply())
                        .build(k)
                        .key("routing-apply-rule"),
                )
                .child(
                    Button::new("New rule")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.routing_new_rule())
                        .build(k)
                        .key("routing-new-2"),
                )
                .child(
                    Button::new("Up")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.routing_move_selected(true))
                        .build(k)
                        .key("routing-up"),
                )
                .child(
                    Button::new("Down")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.routing_move_selected(false))
                        .build(k)
                        .key("routing-down"),
                )
                .child(
                    Button::new("Delete")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.routing_delete_selected())
                        .build(k)
                        .key("routing-delete"),
                ),
            text("Conditions in one rule are ANDed; values inside a field are ORed. Inbound tags: socks (main), socks2 (second port), socks3 (LAN port), tun when TUN is enabled. Protocol rules match sniffed traffic.")
                .font(theme::sans(10.8, 440.0))
                .color(k.c.text_faint)
                .w_full()
                .wrap(),
        ],
    ));

    let strategy_xray_labels = ["AsIs", "IPIfNonMatch", "IPOnDemand"];
    let strategy_sbox_labels = ["prefer_ipv4", "prefer_ipv6", "ipv4_only", "ipv6_only"];
    let freedom_xray_labels = ["AsIs", "UseIP", "UseIPv4", "UseIPv6"];
    let freedom_sbox_labels = ["Auto", "prefer_ipv4", "prefer_ipv6", "ipv4_only", "ipv6_only"];
    let last_geo = state
        .snapshot
        .settings
        .routing
        .last_geo_update
        .map(|ts| format!("Last updated {}", ts))
        .unwrap_or_else(|| "Never updated".to_string());

    editor = editor.child(directive(
        k,
        "ROUTING OPTIONS",
        vec![
            row()
                .w_full()
                .gap(8.0)
                .items_start()
                .child(
                    el().grow(1.0).min_w(0.0).child(field(
                        "Default / final outbound",
                        input(
                            &d.default_outbound,
                            "Default outbound",
                            "r-default-outbound",
                            "proxy / direct / block / profile / group",
                            |s| &mut s.routing_draft.default_outbound,
                        ),
                    )),
                )
                .child(
                    el().w(112.0).shrink().child(field(
                        "Second port",
                        input(
                            &d.second_port,
                            "Second local mixed port",
                            "r-second-port",
                            "off",
                            |s| &mut s.routing_draft.second_port,
                        ),
                    )),
                )
                .child(
                    el().w(112.0).shrink().child(field(
                        "LAN port",
                        input(
                            &d.lan_port,
                            "LAN mixed port",
                            "r-lan-port",
                            "off",
                            |s| &mut s.routing_draft.lan_port,
                        ),
                    )),
                ),
            col()
                .w_full()
                .gap(4.0)
                .child(
                    text("Xray routing domain strategy")
                        .font(theme::sans(11.0, 500.0))
                        .color(k.c.text_muted),
                )
                .child(
                    SegmentedControl::new(&strategy_xray_labels, Some(d.strategy_xray_idx))
                        .key("r-strategy-xray")
                        .width(Some(300.0))
                        .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                            s.routing_draft.strategy_xray_idx = i;
                        })
                        .build(k),
                ),
            col()
                .w_full()
                .gap(4.0)
                .child(
                    text("sing-box routing / dial strategy")
                        .font(theme::sans(11.0, 500.0))
                        .color(k.c.text_muted),
                )
                .child(
                    SegmentedControl::new(&strategy_sbox_labels, Some(d.strategy_singbox_idx))
                        .key("r-strategy-sbox")
                        .width(Some(372.0))
                        .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                            s.routing_draft.strategy_singbox_idx = i;
                        })
                        .build(k),
                ),
            col()
                .w_full()
                .gap(4.0)
                .child(
                    text("Xray freedom / direct outbound strategy")
                        .font(theme::sans(11.0, 500.0))
                        .color(k.c.text_muted),
                )
                .child(
                    SegmentedControl::new(&freedom_xray_labels, Some(d.freedom_xray_idx))
                        .key("r-freedom-xray")
                        .width(Some(286.0))
                        .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                            s.routing_draft.freedom_xray_idx = i;
                        })
                        .build(k),
                ),
            col()
                .w_full()
                .gap(4.0)
                .child(
                    text("sing-box outbound resolve strategy")
                        .font(theme::sans(11.0, 500.0))
                        .color(k.c.text_muted),
                )
                .child(
                    SegmentedControl::new(&freedom_sbox_labels, Some(d.freedom_singbox_idx))
                        .key("r-freedom-sbox")
                        .width(Some(390.0))
                        .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                            s.routing_draft.freedom_singbox_idx = i;
                        })
                        .build(k),
                ),
        ],
    ));

    editor = editor.child(directive(
        k,
        "GEO SOURCES & CUSTOM RULE SETS",
        vec![
            row()
                .w_full()
                .gap(8.0)
                .items_start()
                .child(
                    el().grow(1.0).min_w(0.0).child(field(
                        "GeoSourceUrl (geoip.dat / geosite.dat base)",
                        input(
                            &d.geo_source,
                            "Geo source URL",
                            "r-geo-source",
                            "https://…/geoip/",
                            |s| &mut s.routing_draft.geo_source,
                        ),
                    )),
                )
                .child(
                    el().w(112.0).shrink().child(field(
                        "Interval (h)",
                        input(
                            &d.geo_interval,
                            "Geo auto-update interval hours",
                            "r-geo-interval",
                            "0 = off",
                            |s| &mut s.routing_draft.geo_interval,
                        ),
                    )),
                ),
            field(
                "SrsSourceUrl (sing-box rule-set base)",
                input(
                    &d.srs_source,
                    "SRS source URL",
                    "r-srs-source",
                    "https://…/rule-set/",
                    |s| &mut s.routing_draft.srs_source,
                ),
            ),
            field(
                "RouteRulesTemplateSourceUrl",
                input(
                    &d.template_source,
                    "Route rules template URL",
                    "r-template-source",
                    "https://…/route-rules-template.json",
                    |s| &mut s.routing_draft.template_source,
                ),
            ),
            row()
                .w_full()
                .gap(8.0)
                .items_start()
                .child(
                    el().grow(1.0).min_w(0.0).child(field(
                        "Custom sing-box rule-set path (LvCustomRulesetPath4Singbox)",
                        input(
                            &d.custom_singbox,
                            "Custom sing-box rule-set path",
                            "r-custom-singbox",
                            "/path/rules.srs or folder",
                            |s| &mut s.routing_draft.custom_singbox,
                        ),
                    )),
                )
                .child(
                    el().grow(1.0).min_w(0.0).child(field(
                        "Custom Xray rule file (.json)",
                        input(
                            &d.custom_xray,
                            "Custom Xray rule file",
                            "r-custom-xray",
                            "/path/rules.json",
                            |s| &mut s.routing_draft.custom_xray,
                        ),
                    )),
                ),
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    text(format!(
                        "{last_geo} · downloads geoip.dat/geosite.dat and referenced .srs into the config folder's geo/ directory"
                    ))
                    .font(theme::sans(10.8, 440.0))
                    .color(k.c.text_faint)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
                )
                .child(
                    Button::new("Update geo sources")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.routing_update_geo())
                        .build(k)
                        .key("routing-update-geo"),
                ),
        ],
    ));

    let body = row()
        .w_full()
        .gap(16.0)
        .items_start()
        .child(left)
        .child(el().w(1.0).h(520.0).fill(k.c.border_weak))
        .child(el().grow(1.0).min_w(0.0).child(editor));

    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(
            text("Rules and routing options apply when you press Save.")
                .font(theme::sans(11.0, 440.0))
                .color(k.c.text_faint)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(cancel_button(k, "routing-cancel"))
        .child(
            primary_button(k, "Save routing")
                .key("routing-save")
                .on_press(|s: &mut State| {
                    s.routing_save();
                }),
        );

    Dialog::new("dlg-routing", "Routing")
        .content_key("dlg-routing")
        .open(true)
        .width(980.0)
        .height(700.0)
        .body_padded(true)
        .body_scrollable(true)
        .description("Rule list, final outbound, per-core domain strategies, geo sources and extra inbound ports.")
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| s.close_dialog())
        .build(k, layer);
}

// ---------------------------------------------------------------------------
// DNS settings modal
// ---------------------------------------------------------------------------

fn dns_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let d = &state.dns_draft;
    let directive = |k: &Kit, label: &str, items: Vec<El>| -> El {
        col()
            .w_full()
            .gap(8.0)
            .child(
                text(label.to_owned())
                    .font(theme::sans(12.0, 600.0))
                    .color(k.c.text_muted),
            )
            .children(items)
    };
    let field = |label: &str, control: El| form_field(k, label, None, control);
    let input = |edit: &rune::TextEdit,
                 label: &'static str,
                 key: &'static str,
                 ph: &'static str,
                 map: fn(&mut State) -> &mut rune::TextEdit|
     -> El { input_el(k, edit, label, key, ph, map) };

    // ---- Left: shared DNS rules -----------------------------------------
    let dns_rule_count = d
        .rules
        .iter()
        .filter(|r| matches!(r.rule_type, RuleType::Dns | RuleType::All))
        .count();
    let mut left = col().w(268.0).shrink().gap(10.0);
    left = left.child(
        row()
            .w_full()
            .items_center()
            .gap(6.0)
            .child(
                text(format!("DNS RULES ({dns_rule_count})"))
                    .font(theme::caps(10.0))
                    .color(k.c.text_faint)
                    .grow(1.0),
            )
            .child(
                Button::new("+ New")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut State| s.dns_open_routing(true))
                    .build(k)
                    .key("dns-new-rule"),
            ),
    );
    let mut list = col().w_full().gap(3.0);
    if dns_rule_count == 0 {
        list = list.child(
            text("No DNS rules yet. DNS and All rules share the Routing editor.")
                .font(theme::sans(11.5, 440.0))
                .color(k.c.text_faint)
                .w_full()
                .wrap(),
        );
    }
    for (idx, rule) in d.rules.iter().enumerate() {
        if !matches!(rule.rule_type, RuleType::Dns | RuleType::All) {
            continue;
        }
        let enabled = rule.enabled;
        let title = if rule.remark.trim().is_empty() {
            format!("#{} · {} rule", idx + 1, rule.rule_type.label())
        } else {
            format!("#{} · {}", idx + 1, rule.remark.trim())
        };
        let summary = rule.summary();
        list = list.child(
            row()
                .key(format!("dns-rule-{idx}"))
                .role("button")
                .label(format!("{title}, {summary}"))
                .w_full()
                .gap(6.0)
                .items_start()
                .px(8.0)
                .py(6.0)
                .radius(6.0)
                .fill(k.c.bg_base)
                .border(1.0, k.c.border_weak)
                .child(widgets::dot(
                    if enabled { k.c.success.fg } else { k.c.text_faint },
                    5.0,
                ))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text(title)
                                .font(theme::sans(11.8, if enabled { 520.0 } else { 440.0 }))
                                .color(if enabled {
                                    k.c.text_base
                                } else {
                                    k.c.text_faint
                                })
                                .w_full()
                                .truncate(),
                        )
                        .child(
                            text(summary)
                                .font(theme::mono(10.0, 430.0))
                                .color(k.c.text_muted)
                                .w_full()
                                .truncate(),
                        ),
                )
                .child(
                    Button::new(if enabled { "On" } else { "Off" })
                        .variant(ButtonVariant::GhostMuted)
                        .control_size(ControlSize::Mini)
                        .on_press(move |s: &mut State| s.dns_toggle_rule(idx))
                        .build(k)
                        .key(format!("dns-rule-toggle-{idx}")),
                )
                .child(
                    Button::new("Del")
                        .variant(ButtonVariant::GhostMuted)
                        .control_size(ControlSize::Mini)
                        .on_press(move |s: &mut State| s.dns_delete_rule(idx))
                        .build(k)
                        .key(format!("dns-rule-del-{idx}")),
                ),
        );
    }
    left = left.child(list);
    left = left.child(
        Button::new("Open routing editor…")
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .on_press(|s: &mut State| s.dns_open_routing(false))
            .build(k)
            .key("dns-open-routing"),
    );
    left = left.child(
        text("DNS and All rules are stored in the shared Routing rule list. All rules apply to both routing and DNS; DNS rules apply to DNS resolution only.")
            .font(theme::sans(10.8, 440.0))
            .color(k.c.text_faint)
            .w_full()
            .wrap(),
    );

    // ---- Right: basic / FakeIP / query controls / advanced --------------
    let mut editor = col().w_full().gap(12.0);
    if let Some(err) = &d.error {
        editor = editor.child(error_line(k, err));
    }
    if let Some(status) = &d.status {
        editor = editor.child(
            text(status.clone())
                .font(theme::sans(11.0, 440.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
        );
    }
    editor = editor.child(
        row()
            .w_full()
            .gap(12.0)
            .items_center()
            .child(
                el().grow(1.0).min_w(0.0).child(
                    Switch::new(d.enabled)
                        .label("Custom DNS")
                        .on_toggle(|s: &mut State| s.dns_draft.enabled = !s.dns_draft.enabled)
                        .build(k)
                        .key("dns-enabled"),
                ),
            )
            .child(
                el().grow(1.0).min_w(0.0).child(
                    Switch::new(d.happy_eyeballs)
                        .label("Happy Eyeballs")
                        .on_toggle(|s: &mut State| {
                            s.dns_draft.happy_eyeballs = !s.dns_draft.happy_eyeballs
                        })
                        .build(k)
                        .key("dns-happy-eyeballs"),
                ),
            ),
    );
    editor = editor.child(
        text("Custom DNS emits DNS sections into generated sing-box and Xray configs (off keeps the system default). Happy Eyeballs shares the Settings → Transport & dialing toggle.")
            .font(theme::sans(11.0, 440.0))
            .color(k.c.text_muted)
            .w_full()
            .wrap(),
    );

    editor = editor.child(directive(
        k,
        "BASIC",
        vec![
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .child(
                    el().grow(1.0).min_w(0.0).child(field(
                        "Direct / Domestic DNS",
                        input(
                            &d.direct_dns,
                            "Direct DNS",
                            "dns-direct",
                            "223.5.5.5",
                            |s| &mut s.dns_draft.direct_dns,
                        ),
                    )),
                )
                .child(
                    el().grow(1.0).min_w(0.0).child(field(
                        "Remote DNS",
                        input(
                            &d.remote_dns,
                            "Remote DNS",
                            "dns-remote",
                            "1.1.1.1 or https://…/dns-query",
                            |s| &mut s.dns_draft.remote_dns,
                        ),
                    )),
                )
                .child(
                    el().grow(1.0).min_w(0.0).child(field(
                        "Bootstrap DNS",
                        input(
                            &d.bootstrap_dns,
                            "Bootstrap DNS",
                            "dns-bootstrap",
                            "8.8.8.8",
                            |s| &mut s.dns_draft.bootstrap_dns,
                        ),
                    )),
                ),
            row()
                .w_full()
                .gap(12.0)
                .items_center()
                .child(
                    el().grow(1.0).min_w(0.0).child(
                        Switch::new(d.use_system_hosts)
                            .label("Use system hosts")
                            .on_toggle(|s: &mut State| {
                                s.dns_draft.use_system_hosts = !s.dns_draft.use_system_hosts
                            })
                            .build(k)
                            .key("dns-use-system-hosts"),
                    ),
                )
                .child(
                    el().grow(1.0).min_w(0.0).child(
                        Switch::new(d.add_common_hosts)
                            .label("Add common hosts")
                            .on_toggle(|s: &mut State| {
                                s.dns_draft.add_common_hosts = !s.dns_draft.add_common_hosts
                            })
                            .build(k)
                            .key("dns-add-common-hosts"),
                    ),
                ),
            form_field_wide(
                k,
                "Hosts table (domain ip [ip…] per line)",
                None,
                TextArea::new(&d.hosts)
                    .rows(3)
                    .auto_grow(2, 5)
                    .max_height(110.0)
                    .width(None)
                    .scroll_bar(true)
                    .return_inserts_newline(true)
                    .label("Hosts table")
                    .placeholder("resolver.example 203.0.113.10\ncdn.example 203.0.113.11 2001:db8::11")
                    .on_edit(|s: &mut State| &mut s.dns_draft.hosts)
                    .build(k)
                    .key("dns-hosts"),
            ),
            field(
                "Direct expected IPs (regional validation)",
                input(
                    &d.direct_expected_ips,
                    "Direct expected IPs",
                    "dns-expected-ips",
                    "192.168.0.0/16, geoip:cn",
                    |s| &mut s.dns_draft.direct_expected_ips,
                ),
            ),
        ],
    ));

    editor = editor.child(directive(
        k,
        "FAKEIP",
        vec![
            row()
                .w_full()
                .gap(12.0)
                .items_center()
                .child(
                    el().grow(1.0).min_w(0.0).child(
                        Switch::new(d.fakeip_enabled)
                            .label("Enable FakeIP")
                            .on_toggle(|s: &mut State| {
                                s.dns_draft.fakeip_enabled = !s.dns_draft.fakeip_enabled
                            })
                            .build(k)
                            .key("dns-fakeip"),
                    ),
                )
                .child(
                    el().grow(1.0).min_w(0.0).child(
                        Switch::new(d.fakeip_global)
                            .label("Global FakeIP")
                            .on_toggle(|s: &mut State| {
                                s.dns_draft.fakeip_global = !s.dns_draft.fakeip_global
                            })
                            .build(k)
                            .key("dns-fakeip-global"),
                    ),
                ),
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .child(
                    el().grow(1.0).min_w(0.0).child(field(
                        "IPv4 range",
                        input(
                            &d.fakeip_ipv4_range,
                            "FakeIP IPv4 range",
                            "dns-fakeip-ipv4",
                            "198.18.0.0/15",
                            |s| &mut s.dns_draft.fakeip_ipv4_range,
                        ),
                    )),
                )
                .child(
                    el().grow(1.0).min_w(0.0).child(field(
                        "IPv6 range",
                        input(
                            &d.fakeip_ipv6_range,
                            "FakeIP IPv6 range",
                            "dns-fakeip-ipv6",
                            "fc00::/18",
                            |s| &mut s.dns_draft.fakeip_ipv6_range,
                        ),
                    )),
                )
                .child(
                    el().pt(20.0).shrink().child(
                        Switch::new(d.fakeip_ipv6_enabled)
                            .label("IPv6 fake IP")
                            .on_toggle(|s: &mut State| {
                                s.dns_draft.fakeip_ipv6_enabled =
                                    !s.dns_draft.fakeip_ipv6_enabled
                            })
                            .build(k)
                            .key("dns-fakeip-ipv6"),
                    ),
                ),
            form_field(
                k,
                "FakeIP filter domains",
                None,
                TextInput::new(&d.fakeip_filter)
                    .width(None)
                    .label("FakeIP filter domains")
                    .placeholder("localhost, lan, time.example")
                    .on_edit(|s: &mut State| &mut s.dns_draft.fakeip_filter)
                    .build(k)
                    .key("dns-fakeip-filter"),
            ),
            text("Global FakeIP covers all domains; otherwise only DNS/All proxy rules are faked. IPv6 fake IP is ignored while AAAA is blocked. sing-box applies filtering with an inverted domain rule; Xray uses shared DNS/All rule domains for FakeDNS.")
                .font(theme::sans(10.8, 440.0))
                .color(k.c.text_faint)
                .w_full()
                .wrap(),
        ],
    ));

    editor = editor.child(directive(
        k,
        "QUERY CONTROLS",
        vec![
            row()
                .w_full()
                .gap(12.0)
                .items_center()
                .child(
                    el().grow(1.0).min_w(0.0).child(
                        Switch::new(d.block_aaaa)
                            .label("Block AAAA")
                            .on_toggle(|s: &mut State| {
                                s.dns_draft.block_aaaa = !s.dns_draft.block_aaaa
                            })
                            .build(k)
                            .key("dns-block-aaaa"),
                    ),
                )
                .child(
                    el().grow(1.0).min_w(0.0).child(
                        Switch::new(d.block_binding_query)
                            .label("Block binding query")
                            .on_toggle(|s: &mut State| {
                                s.dns_draft.block_binding_query =
                                    !s.dns_draft.block_binding_query
                            })
                            .build(k)
                            .key("dns-block-binding"),
                    ),
                ),
            row()
                .w_full()
                .gap(12.0)
                .items_center()
                .child(
                    el().grow(1.0).min_w(0.0).child(
                        Switch::new(d.block_svcb_https)
                            .label("Block SVCB / HTTPS")
                            .on_toggle(|s: &mut State| {
                                s.dns_draft.block_svcb_https = !s.dns_draft.block_svcb_https
                            })
                            .build(k)
                            .key("dns-block-svcb"),
                    ),
                )
                .child(
                    el().grow(1.0).min_w(0.0).child(
                        Switch::new(d.serve_stale)
                            .label("Serve stale")
                            .on_toggle(|s: &mut State| {
                                s.dns_draft.serve_stale = !s.dns_draft.serve_stale
                            })
                            .build(k)
                            .key("dns-serve-stale"),
                    ),
                ),
            row()
                .w_full()
                .gap(12.0)
                .items_center()
                .child(
                    el().grow(1.0).min_w(0.0).child(
                        Switch::new(d.parallel_query)
                            .label("Parallel query")
                            .on_toggle(|s: &mut State| {
                                s.dns_draft.parallel_query = !s.dns_draft.parallel_query
                            })
                            .build(k)
                            .key("dns-parallel-query"),
                    ),
                ),
            col()
                .w_full()
                .gap(4.0)
                .child(
                    text("Direct resolution strategy (Strategy4Freedom)")
                        .font(theme::sans(11.0, 500.0))
                        .color(k.c.text_muted),
                )
                .child(
                    SegmentedControl::new(
                        &["AsIs", "UseIP", "UseIPv4", "UseIPv6"],
                        Some(d.strategy_freedom_idx),
                    )
                    .key("dns-strategy-freedom")
                    .width(Some(320.0))
                    .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                        s.dns_draft.strategy_freedom_idx = i;
                    })
                    .build(k),
                ),
            col()
                .w_full()
                .gap(4.0)
                .child(
                    text("Proxy resolution strategy (Strategy4Proxy)")
                        .font(theme::sans(11.0, 500.0))
                        .color(k.c.text_muted),
                )
                .child(
                    SegmentedControl::new(
                        &["AsIs", "UseIP", "UseIPv4", "UseIPv6"],
                        Some(d.strategy_proxy_idx),
                    )
                    .key("dns-strategy-proxy")
                    .width(Some(320.0))
                    .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                        s.dns_draft.strategy_proxy_idx = i;
                    })
                    .build(k),
                ),
            col()
                .w_full()
                .gap(4.0)
                .child(
                    text("Proxy dial strategy (Strategy4ProxyDial)")
                        .font(theme::sans(11.0, 500.0))
                        .color(k.c.text_muted),
                )
                .child(
                    SegmentedControl::new(
                        &["AsIs", "UseIP", "UseIPv4", "UseIPv6"],
                        Some(d.strategy_proxy_dial_idx),
                    )
                    .key("dns-strategy-proxy-dial")
                    .width(Some(320.0))
                    .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                        s.dns_draft.strategy_proxy_dial_idx = i;
                    })
                    .build(k),
                ),
            text("Block AAAA returns no IPv6 addresses and disables IPv6 FakeIP. Binding/SVCB blocks query types 64/65 for sing-box; Xray only issues A/AAAA queries. Serve stale and parallel query are emitted for Xray (sing-box 1.13 has no schema fields; use raw JSON for advanced options).")
                .font(theme::sans(10.8, 440.0))
                .color(k.c.text_faint)
                .w_full()
                .wrap(),
        ],
    ));

    editor = editor.child(directive(
        k,
        "ADVANCED",
        vec![
            form_field_wide(
                k,
                "Raw Xray dns JSON (overrides basic Xray DNS)",
                None,
                TextArea::new(&d.xray_dns_json)
                    .rows(4)
                    .auto_grow(2, 8)
                    .max_height(170.0)
                    .width(None)
                    .scroll_bar(true)
                    .return_inserts_newline(true)
                    .label("Xray DNS JSON")
                    .placeholder("{ \"servers\": [\"1.1.1.1\"] }")
                    .on_edit(|s: &mut State| &mut s.dns_draft.xray_dns_json)
                    .build(k)
                    .key("dns-xray-json"),
            ),
            row()
                .w_full()
                .gap(6.0)
                .items_center()
                .child(
                    Button::new("Import default Xray DNS")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.dns_import_default(true))
                        .build(k)
                        .key("dns-import-xray"),
                ),
            form_field_wide(
                k,
                "Raw sing-box dns JSON (overrides basic sing-box DNS)",
                None,
                TextArea::new(&d.singbox_dns_json)
                    .rows(4)
                    .auto_grow(2, 8)
                    .max_height(170.0)
                    .width(None)
                    .scroll_bar(true)
                    .return_inserts_newline(true)
                    .label("sing-box DNS JSON")
                    .placeholder("{ \"servers\": [{ \"type\": \"udp\", \"tag\": \"remote\", \"server\": \"1.1.1.1\" }] }")
                    .on_edit(|s: &mut State| &mut s.dns_draft.singbox_dns_json)
                    .build(k)
                    .key("dns-singbox-json"),
            ),
            row()
                .w_full()
                .gap(6.0)
                .items_center()
                .child(
                    Button::new("Import default sing-box DNS")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.dns_import_default(false))
                        .build(k)
                        .key("dns-import-singbox"),
                ),
            text("Non-empty raw objects replace the basic DNS section for that core; the object is validated as JSON on save.")
                .font(theme::sans(10.8, 440.0))
                .color(k.c.text_faint)
                .w_full()
                .wrap(),
        ],
    ));

    let body = row()
        .w_full()
        .gap(16.0)
        .items_start()
        .child(left)
        .child(el().w(1.0).h(560.0).fill(k.c.border_weak))
        .child(el().grow(1.0).min_w(0.0).child(editor));

    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(
            text("DNS settings and shared DNS rules apply when you press Save.")
                .font(theme::sans(11.0, 440.0))
                .color(k.c.text_faint)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(cancel_button(k, "dns-cancel"))
        .child(
            primary_button(k, "Save DNS")
                .key("dns-save")
                .on_press(|s: &mut State| {
                    s.dns_save();
                }),
        );

    Dialog::new("dlg-dns", "DNS")
        .content_key("dlg-dns")
        .open(true)
        .width(960.0)
        .height(720.0)
        .body_padded(true)
        .body_scrollable(true)
        .description("Basic hosts and resolvers, FakeIP, query controls, raw per-core DNS JSON and shared DNS rules.")
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| s.close_dialog())
        .build(k, layer);
}

fn input_el(
    k: &Kit,
    edit: &rune::TextEdit,
    label: &'static str,
    key: &'static str,
    placeholder: &'static str,
    map: fn(&mut State) -> &mut rune::TextEdit,
) -> El {
    TextInput::new(edit)
        .width(None)
        .placeholder(placeholder)
        .label(label)
        .on_edit(move |s: &mut State| map(s))
        .build(k)
        .key(key)
}

// ---------------------------------------------------------------------------
// TUN & system integration modal
// ---------------------------------------------------------------------------

fn integration_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let d = &state.integration_draft;
    let directive = |k: &Kit, label: &str, items: Vec<El>| -> El {
        col()
            .w_full()
            .gap(8.0)
            .child(
                text(label.to_owned())
                    .font(theme::sans(12.0, 600.0))
                    .color(k.c.text_muted),
            )
            .children(items)
    };
    let field = |label: &str, control: El| form_field(k, label, None, control);
    let input = |edit: &rune::TextEdit,
                 label: &'static str,
                 key: &'static str,
                 ph: &'static str,
                 map: fn(&mut State) -> &mut rune::TextEdit|
     -> El { input_el(k, edit, label, key, ph, map) };

    let integration_idx = if d.tun_integration == "xray_route_only" { 1 } else { 0 };
    let stack_idx = match d.tun_stack.as_str() {
        "gvisor" => 0usize,
        "system" => 1,
        _ => 2,
    };
    let icmp_idx = match d.tun_icmp_policy.as_str() {
        "direct" => 1usize,
        "proxy" => 2,
        "block" => 3,
        _ => 0,
    };
    let dns_mode_idx = match d.tun_dns_mode.as_str() {
        "gateway" => 1usize,
        "off" => 2,
        _ => 0,
    };
    let sp_mode_idx = match d.sysproxy_mode.as_str() {
        "clear" => 1usize,
        "leave" => 2,
        _ => 0,
    };
    let sp_type_idx = if d.sysproxy_type == "pac" { 1 } else { 0 };
    let sp_proto_idx = match d.sysproxy_protocol.as_str() {
        "http" => 1usize,
        "socks" => 2,
        _ => 0,
    };
    let sp_backend_idx = match d.sysproxy_backend.as_str() {
        "gnome" => 1usize,
        "kde" => 2,
        "macos" => 3,
        "windows" => 4,
        "none" => 5,
        _ => 0,
    };

    // ---- Left column: TUN mode -------------------------------------------
    let mut tun_items: Vec<El> = vec![
        Switch::new(d.tun_enabled)
            .label("Enable TUN mode")
            .description("Capture system traffic in a TUN device. Creating the interface needs administrator/root rights when connecting.")
            .on_toggle(|s: &mut State| {
                s.integration_draft.tun_enabled = !s.integration_draft.tun_enabled
            })
            .build(k)
            .key("int-tun-enabled"),
        col()
            .w_full()
            .gap(5.0)
            .child(
                text("Integration")
                    .font(theme::sans(12.0, 520.0))
                    .color(k.c.text_base),
            )
            .child(
                SegmentedControl::new(&["sing-box TUN", "Xray route-only"], Some(integration_idx))
                    .key("int-tun-integration")
                    .width(Some(300.0))
                    .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                        s.integration_draft.tun_integration = if i == 1 {
                            "xray_route_only".to_string()
                        } else {
                            "singbox".to_string()
                        };
                    })
                    .build(k),
            )
            .child(
                text("sing-box TUN emits a native tun inbound (sing-box profiles). Xray has no native TUN inbound: Xray route-only (legacy protect) starts a companion sing-box TUN front-end forwarding into the local mixed/Xray inbound.")
                    .font(theme::sans(11.0, 440.0))
                    .color(k.c.text_muted)
                    .w_full()
                    .wrap(),
            ),
        row()
            .w_full()
            .gap(10.0)
            .items_start()
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(5.0)
                    .child(
                        text("Stack")
                            .font(theme::sans(12.0, 520.0))
                            .color(k.c.text_base),
                    )
                    .child(
                        SegmentedControl::new(&["gVisor", "System", "Mixed"], Some(stack_idx))
                            .key("int-tun-stack")
                            .width(Some(230.0))
                            .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                                s.integration_draft.tun_stack = match i {
                                    0 => "gvisor".to_string(),
                                    1 => "system".to_string(),
                                    _ => "mixed".to_string(),
                                };
                            })
                            .build(k),
                    ),
            ),
        row()
            .w_full()
            .gap(10.0)
            .items_start()
            .child(el().w(120.0).shrink().child(field(
                "MTU",
                input(
                    &d.tun_mtu,
                    "TUN MTU",
                    "int-tun-mtu",
                    "9000",
                    |s| &mut s.integration_draft.tun_mtu,
                ),
            )))
            .child(el().grow(1.0).min_w(0.0).child(field(
                "Interface name",
                input(
                    &d.tun_interface,
                    "TUN interface name",
                    "int-tun-interface",
                    "bifrost0",
                    |s| &mut s.integration_draft.tun_interface,
                ),
            ))),
        row()
            .w_full()
            .gap(10.0)
            .items_start()
            .child(el().grow(1.0).min_w(0.0).child(field(
                "IPv4 address",
                input(
                    &d.tun_ipv4,
                    "TUN IPv4 address",
                    "int-tun-ipv4",
                    "172.19.0.1/30",
                    |s| &mut s.integration_draft.tun_ipv4,
                ),
            )))
            .child(el().grow(1.0).min_w(0.0).child(field(
                "IPv6 address",
                input(
                    &d.tun_ipv6,
                    "TUN IPv6 address",
                    "int-tun-ipv6",
                    "fdfe:dcba:9876::1/126",
                    |s| &mut s.integration_draft.tun_ipv6,
                ),
            ))),
        Switch::new(d.tun_auto_route)
            .label("Auto route")
            .description("Install TUN routes automatically.")
            .on_toggle(|s: &mut State| {
                s.integration_draft.tun_auto_route =
                    !s.integration_draft.tun_auto_route
            })
            .build(k)
            .key("int-tun-auto-route"),
        Switch::new(d.tun_strict_route)
            .label("Strict route")
            .description("Prevent leaks outside the TUN.")
            .on_toggle(|s: &mut State| {
                s.integration_draft.tun_strict_route =
                    !s.integration_draft.tun_strict_route
            })
            .build(k)
            .key("int-tun-strict-route"),
        Switch::new(d.tun_auto_redirect)
            .label("Auto redirect (Linux nftables)")
            .description("sing-box auto_redirect; needs auto route.")
            .on_toggle(|s: &mut State| {
                s.integration_draft.tun_auto_redirect = !s.integration_draft.tun_auto_redirect
            })
            .build(k)
            .key("int-tun-auto-redirect"),
        row()
            .w_full()
            .gap(10.0)
            .items_start()
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(5.0)
                    .child(
                        text("ICMP policy")
                            .font(theme::sans(12.0, 520.0))
                            .color(k.c.text_base),
                    )
                    .child(
                        SegmentedControl::new(
                            &["Auto", "Direct", "Proxy", "Block"],
                            Some(icmp_idx),
                        )
                        .key("int-tun-icmp")
                        .width(Some(252.0))
                        .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                            s.integration_draft.tun_icmp_policy = match i {
                                1 => "direct".to_string(),
                                2 => "proxy".to_string(),
                                3 => "block".to_string(),
                                _ => "auto".to_string(),
                            };
                        })
                        .build(k),
                    ),
            ),
        row()
            .w_full()
            .gap(10.0)
            .items_start()
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(5.0)
                    .child(
                        text("TUN DNS mode")
                            .font(theme::sans(12.0, 520.0))
                            .color(k.c.text_base),
                    )
                    .child(
                        SegmentedControl::new(&["Hijack", "Gateway", "Off"], Some(dns_mode_idx))
                            .key("int-tun-dns-mode")
                            .width(Some(252.0))
                            .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                                s.integration_draft.tun_dns_mode = match i {
                                    1 => "gateway".to_string(),
                                    2 => "off".to_string(),
                                    _ => "hijack".to_string(),
                                };
                            })
                            .build(k),
                    ),
            ),
        Switch::new(d.tun_auto_system_dns)
            .label("Auto system DNS to gateway")
            .description("Point system DNS at the TUN gateway in gateway mode and add a hijack-dns rule.")
            .on_toggle(|s: &mut State| {
                s.integration_draft.tun_auto_system_dns =
                    !s.integration_draft.tun_auto_system_dns
            })
            .build(k)
            .key("int-tun-auto-dns"),
        Switch::new(d.tun_platform_http_proxy)
            .label("Platform HTTP proxy bridge")
            .description("Emit sing-box platform.http_proxy to the local mixed port.")
            .on_toggle(|s: &mut State| {
                s.integration_draft.tun_platform_http_proxy =
                    !s.integration_draft.tun_platform_http_proxy
            })
            .build(k)
            .key("int-tun-platform-proxy"),
        field(
            "Route addresses (CIDR, comma separated; empty = default)",
            input(
                &d.tun_route_addresses,
                "TUN route addresses",
                "int-tun-route-addresses",
                "0.0.0.0/0, ::/0",
                |s| &mut s.integration_draft.tun_route_addresses,
            ),
        ),
        field(
            "Route exclude addresses (CIDR, comma separated)",
            input(
                &d.tun_route_exclude,
                "TUN route exclude addresses",
                "int-tun-route-exclude",
                "192.168.0.0/16, 10.0.0.0/8",
                |s| &mut s.integration_draft.tun_route_exclude,
            ),
        ),
    ];
    if let Some(err) = &d.error {
        tun_items.insert(0, error_line(k, err));
    }
    let mut tun_col = col().w(420.0).shrink().gap(12.0);
    if let Some(status) = &d.status {
        tun_col = tun_col.child(
            text(status.clone())
                .font(theme::sans(11.0, 440.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
        );
    }
    tun_col = tun_col.child(directive(k, "TUN MODE", tun_items));

    // ---- Right column: system proxy + startup/tray + privileges ----------
    let sysproxy = directive(
        k,
        "SYSTEM PROXY",
        vec![
            Switch::new(d.sysproxy_enabled)
                .label("System proxy automation")
                .description("Master switch for setting/clearing the OS proxy when connecting.")
                .on_toggle(|s: &mut State| {
                    s.integration_draft.sysproxy_enabled =
                        !s.integration_draft.sysproxy_enabled
                })
                .build(k)
                .key("int-sysproxy-enabled"),
            col()
                .w_full()
                .gap(5.0)
                .child(
                    text("Mode")
                        .font(theme::sans(12.0, 520.0))
                        .color(k.c.text_base),
                )
                .child(
                    SegmentedControl::new(&["Set", "Clear", "Leave"], Some(sp_mode_idx))
                        .key("int-sysproxy-mode")
                        .width(Some(300.0))
                        .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                            s.integration_draft.sysproxy_mode = match i {
                                1 => "clear".to_string(),
                                2 => "leave".to_string(),
                                _ => "set".to_string(),
                            };
                        })
                        .build(k),
                )
                .child(
                    text("Set applies the proxy while connected and clears it on disconnect; Clear clears it; Leave unchanged never touches the OS proxy.")
                        .font(theme::sans(11.0, 440.0))
                        .color(k.c.text_muted)
                        .w_full()
                        .wrap(),
                ),
            col()
                .w_full()
                .gap(5.0)
                .child(
                    text("Proxy type")
                        .font(theme::sans(12.0, 520.0))
                        .color(k.c.text_base),
                )
                .child(
                    SegmentedControl::new(&["Manual", "PAC"], Some(sp_type_idx))
                        .key("int-sysproxy-type")
                        .width(Some(200.0))
                        .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                            s.integration_draft.sysproxy_type = if i == 1 {
                                "pac".to_string()
                            } else {
                                "manual".to_string()
                            };
                        })
                        .build(k),
                ),
            field(
                "PAC URL or custom PAC file path",
                input(
                    &d.sysproxy_pac,
                    "PAC URL or path",
                    "int-sysproxy-pac",
                    "https://…/proxy.pac or /path/proxy.pac",
                    |s| &mut s.integration_draft.sysproxy_pac,
                ),
            ),
            field(
                "Exceptions (comma separated)",
                input(
                    &d.sysproxy_exceptions,
                    "Proxy exceptions",
                    "int-sysproxy-exceptions",
                    "*.example.test, intranet.local",
                    |s| &mut s.integration_draft.sysproxy_exceptions,
                ),
            ),
            field(
                "Custom system proxy script path",
                input(
                    &d.sysproxy_script,
                    "Custom proxy script path",
                    "int-sysproxy-script",
                    "Optional script called with: set 127.0.0.1 <port> | clear",
                    |s| &mut s.integration_draft.sysproxy_script,
                ),
            ),
            Switch::new(d.sysproxy_not_proxy_local)
                .label("Not proxy local addresses")
                .description("Add localhost, loopback and private ranges to the bypass list.")
                .on_toggle(|s: &mut State| {
                    s.integration_draft.sysproxy_not_proxy_local =
                        !s.integration_draft.sysproxy_not_proxy_local
                })
                .build(k)
                .key("int-sysproxy-local"),
            col()
                .w_full()
                .gap(5.0)
                .child(
                    text("Advanced protocol")
                        .font(theme::sans(12.0, 520.0))
                        .color(k.c.text_base),
                )
                .child(
                    SegmentedControl::new(&["Auto", "HTTP", "SOCKS"], Some(sp_proto_idx))
                        .key("int-sysproxy-protocol")
                        .width(Some(230.0))
                        .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                            s.integration_draft.sysproxy_protocol = match i {
                                1 => "http".to_string(),
                                2 => "socks".to_string(),
                                _ => "auto".to_string(),
                            };
                        })
                        .build(k),
                ),
            col()
                .w_full()
                .gap(5.0)
                .child(
                    text("Backend")
                        .font(theme::sans(12.0, 520.0))
                        .color(k.c.text_base),
                )
                .child(
                    SegmentedControl::new(
                        &["Auto", "GNOME", "KDE", "Mac", "Win", "Off"],
                        Some(sp_backend_idx),
                    )
                    .key("int-sysproxy-backend")
                    .width(Some(450.0))
                    .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                        s.integration_draft.sysproxy_backend = match i {
                            1 => "gnome".to_string(),
                            2 => "kde".to_string(),
                            3 => "macos".to_string(),
                            4 => "windows".to_string(),
                            5 => "none".to_string(),
                            _ => "auto".to_string(),
                        };
                    })
                    .build(k),
                ),
            text("GNOME uses gsettings, KDE kwriteconfig5/6 (kioslaverc), macOS networksetup and Windows the WinINET registry. Auto picks the desktop on Linux.")
                .font(theme::sans(11.0, 440.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
        ],
    );

    let startup = directive(
        k,
        "STARTUP, TRAY & PRIVILEGES",
        vec![
            Switch::new(d.start_on_boot)
                .label("Start on boot")
                .description("Linux ~/.config/autostart, macOS LaunchAgent or Windows HKCU Run entry.")
                .on_toggle(|s: &mut State| {
                    s.integration_draft.start_on_boot = !s.integration_draft.start_on_boot
                })
                .build(k)
                .key("int-start-on-boot"),
            Switch::new(d.tray_enabled)
                .label("System tray icon")
                .description("Show Bifrost in the tray with show, connect, server switcher, mode and quit items.")
                .on_toggle(|s: &mut State| {
                    s.integration_draft.tray_enabled = !s.integration_draft.tray_enabled
                })
                .build(k)
                .key("int-tray-enabled"),
            Switch::new(d.tray_hide_on_close)
                .label("Hide to tray on close")
                .description("The window close button hides Bifrost to the tray instead of quitting.")
                .on_toggle(|s: &mut State| {
                    s.integration_draft.tray_hide_on_close =
                        !s.integration_draft.tray_hide_on_close
                })
                .build(k)
                .key("int-tray-hide-close"),
            Switch::new(d.tray_auto_hide)
                .label("Auto-hide on startup")
                .description("Start hidden in the tray.")
                .on_toggle(|s: &mut State| {
                    s.integration_draft.tray_auto_hide = !s.integration_draft.tray_auto_hide
                })
                .build(k)
                .key("int-tray-auto-hide"),
            Switch::new(d.tray_show_in_dock)
                .label("Show in macOS Dock")
                .description("Off uses menu-bar accessory mode on macOS.")
                .on_toggle(|s: &mut State| {
                    s.integration_draft.tray_show_in_dock =
                        !s.integration_draft.tray_show_in_dock
                })
                .build(k)
                .key("int-tray-dock"),
            Switch::new(d.tray_single_instance)
                .label("Single instance")
                .description("A second launch focuses the running window instead of starting another process.")
                .on_toggle(|s: &mut State| {
                    s.integration_draft.tray_single_instance =
                        !s.integration_draft.tray_single_instance
                })
                .build(k)
                .key("int-tray-single"),
            text("Restart with elevation (UAC on Windows, pkexec on Linux, osascript on macOS) relaunches Bifrost with administrator rights.")
                .font(theme::sans(11.0, 440.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    Button::new("Restart elevated…")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State, tx: &mut Tx| s.integration_restart_elevated(tx))
                        .build(k)
                        .key("int-restart-elevated"),
                )
                .child(
                    Button::new("Enable UWP loopback")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.integration_uwp_loopback())
                        .build(k)
                        .key("int-uwp-loopback"),
                ),
            text("UWP loopback exemption uses CheckNetIsolation.exe on Windows and needs administrator rights.")
                .font(theme::sans(11.0, 440.0))
                .color(k.c.text_faint)
                .w_full()
                .wrap(),
        ],
    );

    let mut right = col().w(470.0).shrink().gap(16.0);
    right = right.child(sysproxy);
    right = right.child(settings_section_divider(k));
    right = right.child(startup);

    let body = row()
        .w_full()
        .gap(16.0)
        .items_start()
        .child(tun_col)
        .child(el().w(1.0).h(620.0).fill(k.c.border_weak))
        .child(right);

    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(
            text("TUN, system proxy, tray and autostart changes apply on Save; TUN changes restart a running engine.")
                .font(theme::sans(11.0, 440.0))
                .color(k.c.text_faint)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(cancel_button(k, "integration-cancel"))
        .child(
            primary_button(k, "Save integration")
                .key("integration-save")
                .on_press(|s: &mut State| {
                    s.integration_save();
                }),
        );

    Dialog::new("dlg-integration", "TUN & system")
        .content_key("dlg-integration")
        .open(true)
        .width(980.0)
        .height(740.0)
        .body_padded(true)
        .body_scrollable(true)
        .description("TUN stack/MTU/routes/DNS, system proxy modes/PAC/backends, startup, tray and elevation.")
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| s.close_dialog())
        .build(k, layer);
}

// ---------------------------------------------------------------------------
// Manual Add / Edit server
// ---------------------------------------------------------------------------

fn choice_button(
    k: &Kit,
    label: &str,
    key: impl Into<String>,
    selected: bool,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    Button::new(label.to_owned())
        .variant(if selected {
            ButtonVariant::Submit
        } else {
            ButtonVariant::Neutral
        })
        .control_size(ControlSize::Small)
        .on_press(on_press)
        .build(k)
        .key(key.into())
}

fn server_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let draft = &state.server_draft;
    let proto = draft.protocol();
    let editing = draft.editing_id.is_some();
    let is_custom = proto == Protocol::Custom;

    macro_rules! field {
        ($field:ident, $label:expr, $key:expr, $ph:expr) => {
            el().grow(1.0).min_w(0.0).child(form_field_wide(
                k,
                $label,
                None,
                TextInput::new(&state.server_draft.$field)
                    .width(None)
                    .placeholder($ph)
                    .label($label)
                    .on_edit(|s: &mut State| &mut s.server_draft.$field)
                    .build(k)
                    .key($key),
            ))
        };
    }
    macro_rules! row_of {
        ($($child:expr),+ $(,)?) => {
            row().w_full().gap(10.0).items_start().children(vec![$($child),+])
        };
    }

    // Protocol chooser (every supported protocol).
    let mut proto_children: Vec<El> = Vec::new();
    for (idx, (p, label)) in PROTOCOLS.iter().enumerate() {
        let selected = state.server_draft.protocol_idx == idx;
        proto_children.push(choice_button(
            k,
            label,
            format!("srv-proto-{}", p.tag()),
            selected,
            move |s: &mut State| s.server_draft.select_protocol(idx),
        ));
    }
    let protocol_section = section(
        k,
        "Protocol",
        vec![
            row().w_full().gap(5.0).flex_wrap().children(proto_children),
            text("Fields below adapt to the selected protocol. Encryption/transport combinations are validated on save.")
                .font(theme::sans(11.0, 440.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
        ],
    );

    let mut common_children: Vec<El> = vec![row_of!(
        field!(remarks, "Remarks", "srv-remarks", "e.g. Tokyo · Edge 01"),
    )];
    if !is_custom {
        common_children.push(row_of!(
            field!(address, "Address", "srv-address", "server.example.net"),
            el().w(110.0).shrink().child(form_field_wide(
                k,
                "Port",
                None,
                TextInput::new(&state.server_draft.port)
                    .width(None)
                    .placeholder("443")
                    .label("Port")
                    .on_edit(|s: &mut State| &mut s.server_draft.port)
                    .build(k)
                    .key("srv-port"),
            )),
        ));
    } else {
        common_children.push(
            text("Custom profiles derive their endpoint from the JSON config below.")
                .font(theme::sans(11.5, 440.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
        );
    }

    // Group chooser.
    let mut group_children: Vec<El> = vec![choice_button(
        k,
        "Ungrouped",
        "srv-group-none",
        state.server_draft.sub_id.is_none(),
        |s: &mut State| s.server_draft.sub_id = None,
    )];
    for (i, sub) in state.snapshot.subscriptions.iter().enumerate() {
        let sub_id = sub.id.clone();
        let selected = state.server_draft.sub_id.as_deref() == Some(sub.id.as_str());
        group_children.push(choice_button(
            k,
            &sub.name,
            format!("srv-group-{i}"),
            selected,
            move |s: &mut State| s.server_draft.sub_id = Some(sub_id.clone()),
        ));
    }
    common_children.push(
        col()
            .w_full()
            .gap(5.0)
            .child(
                text("Group")
                    .font(theme::sans(12.0, 520.0))
                    .color(k.c.text_base),
            )
            .child(row().w_full().gap(5.0).flex_wrap().children(group_children)),
    );

    let core_idx = state.server_draft.core_idx;
    common_children.push(
        row()
            .w_full()
            .gap(10.0)
            .items_center()
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(1.0)
                    .child(
                        text("Core")
                            .font(theme::sans(12.0, 520.0))
                            .color(k.c.text_base),
                    )
                    .child(
                        text("Auto prefers sing-box and falls back to Xray when required.")
                            .font(theme::sans(11.0, 440.0))
                            .color(k.c.text_muted),
                    ),
            )
            .child(
                SegmentedControl::new(&["Auto", "sing-box", "Xray"], Some(core_idx))
                    .key("srv-core")
                    .width(Some(260.0))
                    .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                        s.server_draft.core_idx = i;
                    })
                    .build(k),
            ),
    );

    // Protocol-specific fields.
    let mut proto_fields: Vec<El> = Vec::new();
    macro_rules! proto_row {
        ($($child:expr),+ $(,)?) => {
            proto_fields.push(
                row()
                    .w_full()
                    .gap(10.0)
                    .items_start()
                    .children(vec![$($child),+]),
            );
        };
    }
    match proto {
        Protocol::Vless => {
            proto_row!(field!(uuid, "UUID", "srv-uuid", "00000000-0000-4000-8000-000000000000"));
            proto_row!(
                field!(flow, "Flow", "srv-flow", "xtls-rprx-vision (optional)"),
                field!(encryption, "Encryption", "srv-encryption", "none / mlkem768x25519plus…"),
            );
        }
        Protocol::Vmess => {
            proto_row!(
                field!(uuid, "UUID", "srv-uuid", "00000000-0000-4000-8000-000000000000"),
                el().w(100.0).shrink().child(form_field_wide(
                    k,
                    "Alter ID",
                    None,
                    TextInput::new(&state.server_draft.alter_id)
                        .width(None)
                        .placeholder("0")
                        .label("Alter ID")
                        .on_edit(|s: &mut State| &mut s.server_draft.alter_id)
                        .build(k)
                        .key("srv-alter-id"),
                )),
                field!(encryption, "Security", "srv-encryption", "auto"),
            );
        }
        Protocol::Trojan | Protocol::AnyTls => {
            proto_row!(field!(password, "Password", "srv-password", "password"));
        }
        Protocol::Shadowsocks => {
            proto_row!(
                field!(method, "Method", "srv-method", "aes-256-gcm / chacha20-ietf-poly1305"),
                field!(password, "Password", "srv-password", "password"),
            );
            proto_row!(
                field!(plugin, "Plugin", "srv-plugin", "obfs-local / v2ray-plugin (optional)"),
                field!(plugin_opts, "Plugin options", "srv-plugin-opts", "obfs=http;obfs-host=…"),
            );
        }
        Protocol::Socks | Protocol::Http => {
            proto_row!(
                field!(username, "Username", "srv-username", "optional"),
                field!(password, "Password", "srv-password", "optional"),
            );
        }
        Protocol::Hysteria2 => {
            proto_row!(field!(password, "Password", "srv-password", "auth password"));
            proto_row!(
                field!(obfs, "Obfuscation", "srv-obfs", "salamander (optional)"),
                field!(obfs_password, "Obfs password", "srv-obfs-password", "optional"),
            );
            proto_row!(
                field!(ports, "Port hopping", "srv-ports", "e.g. 20000-30000 (optional)"),
                field!(up_mbps, "Up Mbps", "srv-up-mbps", "100"),
                field!(down_mbps, "Down Mbps", "srv-down-mbps", "100"),
            );
        }
        Protocol::Tuic => {
            proto_row!(
                field!(uuid, "UUID", "srv-uuid", "00000000-0000-4000-8000-000000000000"),
                field!(password, "Password", "srv-password", "password"),
            );
            proto_row!(
                field!(congestion_control, "Congestion control", "srv-congestion", "bbr (optional)"),
                field!(udp_relay_mode, "UDP relay mode", "srv-udp-relay", "native / quic (optional)"),
            );
        }
        Protocol::WireGuard => {
            proto_row!(field!(private_key, "Private key", "srv-private-key", "base64 private key"));
            proto_row!(
                field!(peer_public_key, "Peer public key", "srv-peer-public-key", "base64 public key"),
                field!(preshared_key, "Preshared key", "srv-preshared-key", "optional"),
            );
            proto_row!(
                field!(local_address, "Interface address", "srv-local-address", "172.16.0.2/32, fd00::2/128"),
                field!(reserved, "Reserved", "srv-reserved", "1,2,3 (optional)"),
            );
            proto_row!(
                field!(mtu, "MTU", "srv-mtu", "1420 (optional)"),
                field!(dns, "DNS", "srv-dns", "1.1.1.1, 8.8.8.8 (optional)"),
            );
        }
        Protocol::Naive => {
            proto_row!(
                field!(username, "Username", "srv-username", "user"),
                field!(password, "Password", "srv-password", "password"),
            );
            let tcp_idx = NETWORKS
                .iter()
                .position(|(n, _)| *n == "tcp")
                .unwrap_or(0);
            let quic_idx = NETWORKS
                .iter()
                .position(|(n, _)| *n == "quic")
                .unwrap_or(0);
            proto_row!(col()
                .gap(5.0)
                .child(
                    text("Transport")
                        .font(theme::sans(12.0, 520.0))
                        .color(k.c.text_base),
                )
                .child(
                    row()
                        .gap(5.0)
                        .child(choice_button(
                            k,
                            "HTTPS (TCP)",
                            "srv-naive-tcp",
                            state.server_draft.network_idx == tcp_idx,
                            move |s: &mut State| s.server_draft.network_idx = tcp_idx,
                        ))
                        .child(choice_button(
                            k,
                            "QUIC",
                            "srv-naive-quic",
                            state.server_draft.network_idx == quic_idx,
                            move |s: &mut State| s.server_draft.network_idx = quic_idx,
                        )),
                ));
        }
        Protocol::Masque => {
            proto_row!(
                field!(username, "Username", "srv-username", "optional"),
                field!(password, "Password / token", "srv-password", "optional"),
            );
            proto_fields.push(
                text("MASQUE is stored and listed for sharing; connect it via a Custom full config or a compatible third-party core.")
                    .font(theme::sans(11.0, 440.0))
                    .color(k.c.text_muted)
                    .w_full()
                    .wrap(),
            );
        }
        Protocol::Custom => {
            proto_fields.push(form_field_wide(
                k,
                "Full core config JSON",
                None,
                TextArea::new(&state.server_draft.raw_config)
                    .rows(9)
                    .auto_grow(5, 13)
                    .max_height(260.0)
                    .width(None)
                    .scroll_bar(true)
                    .return_inserts_newline(true)
                    .label("Full core config JSON")
                    .placeholder("{ \"outbounds\": [ … ] }")
                    .on_edit(|s: &mut State| &mut s.server_draft.raw_config)
                    .build(k)
                    .key("srv-raw-config"),
            ));
        }
        _ => {}
    }

    // Transport section for stream protocols.
    let mut transport_children: Vec<El> = Vec::new();
    let stream_proto = matches!(proto, Protocol::Vless | Protocol::Vmess | Protocol::Trojan);
    if stream_proto {
        let mut net_buttons: Vec<El> = Vec::new();
        for (idx, (tag, label)) in NETWORKS.iter().enumerate() {
            if *tag == "udp" {
                continue;
            }
            net_buttons.push(choice_button(
                k,
                label,
                format!("srv-net-{tag}"),
                state.server_draft.network_idx == idx,
                move |s: &mut State| s.server_draft.network_idx = idx,
            ));
        }
        transport_children.push(row().w_full().gap(5.0).flex_wrap().children(net_buttons));
        let net = state.server_draft.network();
        match net {
            "ws" | "http" | "httpupgrade" | "xhttp" => {
                transport_children.push(row_of!(
                    field!(host, "Host", "srv-host", "cdn.example.net (optional)"),
                    field!(path, "Path", "srv-path", "/ws"),
                ));
                if net == "xhttp" {
                    transport_children.push(row_of!(
                        field!(mode, "XHTTP mode", "srv-mode", "auto"),
                        field!(xhttp_extra, "XHTTP extra JSON", "srv-xhttp-extra", "{} (optional)"),
                    ));
                }
            }
            "grpc" => {
                transport_children.push(row_of!(
                    field!(service_name, "Service name", "srv-service-name", "grpc-service"),
                    field!(mode, "Mode", "srv-mode", "gun / multi (optional)"),
                ));
            }
            "tcp" => {
                transport_children.push(row_of!(
                    field!(header_type, "Header type", "srv-header-type", "none / http (optional)"),
                ));
            }
            _ => {}
        }
    }

    // Security / TLS section.
    let mut tls_children: Vec<El> = Vec::new();
    let show_tls_picker = matches!(
        proto,
        Protocol::Vless | Protocol::Vmess | Protocol::Trojan | Protocol::Http
    );
    let tls_proto = matches!(
        proto,
        Protocol::Vless
            | Protocol::Vmess
            | Protocol::Trojan
            | Protocol::Http
            | Protocol::Hysteria2
            | Protocol::Tuic
            | Protocol::AnyTls
            | Protocol::Naive
            | Protocol::Masque
    );
    if show_tls_picker {
        let tls_idx = state.server_draft.tls_idx;
        tls_children.push(
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(
                    text("TLS security")
                        .font(theme::sans(12.0, 520.0))
                        .color(k.c.text_base),
                )
                .child(
                    SegmentedControl::new(&["None", "TLS", "Reality"], Some(tls_idx.min(2)))
                        .key("srv-tls")
                        .width(Some(220.0))
                        .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                            s.server_draft.tls_idx = i;
                        })
                        .build(k),
                ),
        );
    }
    let show_tls_fields = if show_tls_picker {
        state.server_draft.tls() != TlsMode::None
    } else {
        tls_proto
    };
    if show_tls_fields {
        tls_children.push(row_of!(
            field!(sni, "SNI", "srv-sni", "server.example.net (optional)"),
            field!(alpn, "ALPN", "srv-alpn", "h2, http/1.1 (optional)"),
        ));
        tls_children.push(row_of!(
            field!(fingerprint, "Fingerprint", "srv-fingerprint", "chrome (optional)"),
        ));
        tls_children.push(
            Switch::new(state.server_draft.allow_insecure)
                .label("Allow insecure certificates")
                .description("Skips TLS certificate verification (flagged as insecure).")
                .on_toggle(|s: &mut State| {
                    s.server_draft.allow_insecure = !s.server_draft.allow_insecure
                })
                .build(k)
                .key("srv-allow-insecure"),
        );
        if show_tls_picker && state.server_draft.tls() == TlsMode::Reality {
            tls_children.push(row_of!(
                field!(public_key, "Reality public key", "srv-public-key", "unpadded URL-safe base64"),
                field!(short_id, "Short ID", "srv-short-id", "hex (optional)"),
            ));
            tls_children.push(row_of!(
                field!(spider_x, "SpiderX", "srv-spider-x", "/ (optional)"),
                field!(mldsa65_verify, "ML-DSA-65 verify", "srv-mldsa65", "optional"),
            ));
            tls_children.push(row_of!(
                field!(ech_config_list, "ECH config list", "srv-ech", "optional"),
            ));
        }
    }

    // Advanced identity fields.
    let advanced_children = vec![row_of!(
        field!(user_agent, "User-Agent override", "srv-user-agent", "default when empty"),
        field!(region, "Region", "srv-region", "detected from remarks when empty"),
    )];

    let mut body = col()
        .w_full()
        .gap(16.0)
        .child(protocol_section)
        .child(section(k, "Server", common_children));
    if !proto_fields.is_empty() {
        let title = if proto == Protocol::Custom {
            "Configuration"
        } else {
            "Credentials & protocol options"
        };
        body = body.child(section(k, title, proto_fields));
    }
    if !transport_children.is_empty() {
        body = body.child(section(k, "Transport", transport_children));
    }
    if !tls_children.is_empty() {
        body = body.child(section(k, "Security", tls_children));
    }
    body = body.child(section(k, "Advanced", advanced_children));
    if let Some(err) = &state.server_draft.error {
        body = body.child(error_line(k, err));
    }

    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(el().grow(1.0).min_w(0.0))
        .child(cancel_button(k, "srv-cancel"))
        .child(
            primary_button(k, if editing { "Save changes" } else { "Add server" })
                .key("srv-save")
                .on_press(|s: &mut State| {
                    s.submit_server();
                }),
        );

    Dialog::new("dlg-server", if editing { "Edit server" } else { "Add server" })
        .content_key("dlg-server")
        .open(true)
        .width(680.0)
        .height(720.0)
        .body_padded(true)
        .body_scrollable(true)
        .description("Configure a connection manually. All supported protocols share this form.")
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| {
            s.server_draft.error = None;
            s.close_dialog();
        })
        .build(k, layer);
}

// ---------------------------------------------------------------------------
// List view options
// ---------------------------------------------------------------------------

fn view_switch(
    k: &Kit,
    label: &str,
    description: &str,
    value: bool,
    key: &'static str,
    on_toggle: impl Fn(&mut State) + 'static,
) -> El {
    Switch::new(value)
        .label(label.to_owned())
        .description(description.to_owned())
        .on_toggle(on_toggle)
        .build(k)
        .key(key)
}

fn view_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let view = state.snapshot.settings.view.clone();
    let columns: &[(&str, &str, bool)] = &[
        ("protocol", "Protocol / Type", view.show_protocol),
        ("remarks", "Remarks", view.show_remarks),
        ("address", "Address", view.show_address),
        ("port", "Port", view.show_port),
        ("network", "Network", view.show_network),
        ("security", "Security", view.show_security),
        ("subscription", "Subscription", view.show_subscription),
        ("delay", "Delay", view.show_delay),
        ("speed", "Speed", view.show_speed),
        ("ip", "IP info", view.show_ip),
        ("today", "Today up/down", view.show_today),
        ("total", "Total up/down", view.show_total),
    ];
    let mut column_rows: Vec<El> = Vec::new();
    for (name, label, value) in columns {
        let name: &'static str = name;
        let value = *value;
        column_rows.push(
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(
                    text((*label).to_owned())
                        .font(theme::sans(12.0, 480.0))
                        .color(k.c.text_base)
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(
                    Switch::new(value)
                        .label((*label).to_owned())
                        .hide_label()
                        .on_toggle(move |s: &mut State| s.set_view_flag(name, !value))
                        .build(k)
                        .key(match name {
                            "protocol" => "view-col-protocol",
                            "remarks" => "view-col-remarks",
                            "address" => "view-col-address",
                            "port" => "view-col-port",
                            "network" => "view-col-network",
                            "security" => "view-col-security",
                            "subscription" => "view-col-subscription",
                            "delay" => "view-col-delay",
                            "speed" => "view-col-speed",
                            "ip" => "view-col-ip",
                            "today" => "view-col-today",
                            _ => "view-col-total",
                        }),
                ),
        );
    }

    let hide_ip = view.hide_ip_column;
    let auto_fit = view.auto_fit_columns;
    let drag_sort = view.drag_sort;
    let double_click = view.double_click_activate;
    let stats_on = state.snapshot.settings.stats_enabled;
    let appearance = section(
        k,
        "Layout & behaviour",
        vec![
            view_switch(
                k,
                "Hide IP info column",
                "Keep the IP column preference but hide it from the list.",
                hide_ip,
                "view-hide-ip",
                move |s: &mut State| s.set_view_flag("hide_ip", !hide_ip),
            ),
            view_switch(
                k,
                "Auto-fit column widths",
                "Size columns from their content instead of fixed widths.",
                auto_fit,
                "view-auto-fit",
                move |s: &mut State| s.set_view_flag("auto_fit", !auto_fit),
            ),
            view_switch(
                k,
                "Enable drag-and-drop sorting",
                "Drag a connection row onto another to reorder it.",
                drag_sort,
                "view-drag-sort",
                move |s: &mut State| s.set_view_flag("drag_sort", !drag_sort),
            ),
            view_switch(
                k,
                "Double-click to connect",
                "Double-clicking a connection row activates it; single-click still inspects.",
                double_click,
                "view-double-click",
                move |s: &mut State| s.set_view_flag("double_click", !double_click),
            ),
            view_switch(
                k,
                "Enable per-profile traffic statistics",
                "Shows Today / Total columns and inspector traffic counters.",
                stats_on,
                "view-stats-enabled",
                move |s: &mut State| s.set_view_flag("stats", !stats_on),
            ),
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(
                    text("Frozen columns")
                        .font(theme::sans(12.0, 500.0))
                        .color(k.c.text_base)
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(
                    SegmentedControl::new(&["0", "1", "2", "3", "4"], Some(view.frozen_columns.min(4) as usize))
                        .key("view-frozen")
                        .width(Some(210.0))
                        .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| s.set_view_frozen(i as u8))
                        .build(k),
                ),
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(
                    text("List orientation")
                        .font(theme::sans(12.0, 500.0))
                        .color(k.c.text_base)
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(
                    SegmentedControl::new(
                        &["Vertical list", "Horizontal grid"],
                        Some(if view.orientation == ListOrientation::Horizontal { 1 } else { 0 }),
                    )
                    .key("view-orientation")
                    .width(Some(240.0))
                    .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| s.set_view_orientation(i == 0))
                    .build(k),
                ),
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(
                    text("Row height")
                        .font(theme::sans(12.0, 500.0))
                        .color(k.c.text_base)
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(
                    SegmentedControl::new(
                        &["Compact", "Standard", "Comfortable"],
                        Some(match view.row_height {
                            RowHeight::Compact => 0,
                            RowHeight::Standard => 1,
                            RowHeight::Comfortable => 2,
                        }),
                    )
                    .key("view-row-height")
                    .width(Some(260.0))
                    .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| s.set_view_row_height(i))
                    .build(k),
                ),
        ],
    );

    let window_line = match (view.window_width, view.window_height) {
        (Some(w), Some(h)) => format!("Saved window size: {w} × {h}"),
        _ => "Window size: default 1220 × 800".to_owned(),
    };
    let window_section = section(
        k,
        "Window",
        vec![row()
            .w_full()
            .gap(8.0)
            .items_center()
            .child(
                text(window_line)
                    .font(theme::mono(11.5, 450.0))
                    .color(k.c.text_muted)
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(
                Button::new("Reset")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut State| s.reset_window_size())
                    .build(k)
                    .key("view-reset-window"),
            )],
    );

    let body = col()
        .w_full()
        .gap(16.0)
        .child(
            section(k, "Columns", column_rows)
                .child(
                    text("Toggle which columns appear in the connection list.")
                        .font(theme::sans(11.0, 440.0))
                        .color(k.c.text_muted)
                        .w_full()
                        .wrap(),
                ),
        )
        .child(appearance)
        .child(window_section)
        .child(
            text("Custom expression columns are not yet available; built-in columns cover v2rayN's standard list.")
                .font(theme::sans(11.0, 440.0))
                .color(k.c.text_faint)
                .w_full()
                .wrap(),
        );

    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(
            text("Changes apply immediately and are saved.")
                .font(theme::sans(11.0, 440.0))
                .color(k.c.text_faint)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            Button::new("Done")
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Regular)
                .on_press(|s: &mut State| s.close_dialog())
                .build(k)
                .key("view-close"),
        );

    Dialog::new("dlg-view", "List view & columns")
        .content_key("dlg-view")
        .open(true)
        .width(620.0)
        .height(700.0)
        .body_padded(true)
        .body_scrollable(true)
        .description("Choose visible columns, list layout, row height and drag sorting.")
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| s.close_dialog())
        .build(k, layer);
}

// ---------------------------------------------------------------------------
// Rename connection remarks
// ---------------------------------------------------------------------------

fn rename_profile_dialog(state: &State, _id: &str, k: &Kit, layer: &mut Vec<El>) {
    let body = col().w_full().gap(12.0).child(
        Field::new()
            .label("Remarks")
            .error_opt(state.rename_error.clone())
            .control(
                TextInput::new(&state.rename_name)
                    .width(None)
                    .placeholder("e.g. Tokyo · Edge 01")
                    .label("Connection remarks")
                    .invalid(state.rename_error.is_some())
                    .on_edit(|s: &mut State| &mut s.rename_name)
                    .on_submit(|s: &mut State, _tx: &mut Tx| s.submit_rename_profile())
                    .build(k)
                    .key("rename-profile-input"),
            )
            .build(k),
    );

    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(el().grow(1.0).min_w(0.0))
        .child(cancel_button(k, "rename-profile-cancel"))
        .child(
            primary_button(k, "Save")
                .key("rename-profile-save")
                .on_press(|s: &mut State| s.submit_rename_profile()),
        );

    Dialog::new("dlg-rename-profile", "Edit remarks")
        .content_key("dlg-rename-profile")
        .open(true)
        .fit()
        .width(420.0)
        .body_padded(true)
        .description("Change the display name of this connection.")
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| {
            s.rename_error = None;
            s.close_dialog();
        })
        .build(k, layer);
}

// ---------------------------------------------------------------------------
// Edit subscription / group
// ---------------------------------------------------------------------------

fn edit_sub_dialog(state: &State, id: &str, k: &Kit, layer: &mut Vec<El>) {
    let Some(sub) = state.snapshot.subscriptions.iter().find(|s| s.id == id) else {
        return;
    };
    let local = sub.kind == bifrost_core::SubKind::Local;
    let d = &state.sub_edit;
    let target_labels: Vec<&str> = CONVERT_TARGETS
        .iter()
        .map(|t| match *t {
            "" => "Off",
            "v2ray" => "v2ray",
            "clash" => "clash",
            "mixed" => "mixed",
            "ss" => "ss",
            other => other,
        })
        .collect();
    let mut body = col().w_full().gap(12.0);
    if let Some(err) = &d.error {
        body = body.child(error_line(k, err));
    }
    body = body.child(
        Field::new()
            .label("Remarks / name")
            .control(
                TextInput::new(&d.name)
                    .width(None)
                    .placeholder("Subscription name")
                    .label("Subscription name")
                    .on_edit(|s: &mut State| &mut s.sub_edit.name)
                    .build(k)
                    .key("sub-edit-name"),
            )
            .build(k),
    );
    if !local {
        body = body.child(
            Field::new()
                .label("Subscription URL(s)")
                .control(
                    TextArea::new(&d.urls)
                        .rows(3)
                        .auto_grow(2, 5)
                        .max_height(120.0)
                        .width(None)
                        .scroll_bar(true)
                        .return_inserts_newline(true)
                        .label("Subscription URLs")
                        .placeholder("https://subs.example.net/link/…\nhttps://mirror.example.net/link/…")
                        .on_edit(|s: &mut State| &mut s.sub_edit.urls)
                        .build(k)
                        .key("sub-edit-urls"),
                )
                .build(k)
                .child(
                    text("Separate multiple URLs with commas or new lines; their profiles are merged.")
                        .font(theme::sans(11.0, 440.0))
                        .color(k.c.text_muted)
                        .w_full()
                        .wrap(),
                ),
        );
    }
    body = body
        .child(form_field(
            k,
            "Sort order",
            None,
            TextInput::new(&d.sort)
                .width(Some(118.0))
                .label("Sort order")
                .on_edit(|s: &mut State| &mut s.sub_edit.sort)
                .build(k)
                .key("sub-edit-sort"),
        ))
        .child(
            Switch::new(d.enabled)
                .label("Enabled for updates")
                .description("Include in auto-update, Update all and selected-group workflows.")
                .on_toggle(|s: &mut State| s.sub_edit.enabled = !s.sub_edit.enabled)
                .build(k)
                .key("sub-edit-enabled"),
        );
    if !local {
        body = body
            .child(
                row().w_full().gap(10.0).items_start()
                    .child(
                        el().grow(1.0).min_w(0.0).child(form_field(
                            k,
                            "User-Agent override",
                            None,
                            TextInput::new(&d.user_agent)
                                .width(None)
                                .placeholder("Use Settings default")
                                .label("Per-subscription User-Agent")
                                .on_edit(|s: &mut State| &mut s.sub_edit.user_agent)
                                .build(k)
                                .key("sub-edit-ua"),
                        )),
                    )
                    .child(
                        el().grow(1.0).min_w(0.0).child(form_field(
                            k,
                            "Remarks regex filter",
                            None,
                            TextInput::new(&d.filter)
                                .width(None)
                                .placeholder("Only import matching names, e.g. Tokyo|Osaka")
                                .label("Remarks regex filter")
                                .on_edit(|s: &mut State| &mut s.sub_edit.filter)
                                .build(k)
                                .key("sub-edit-filter"),
                        )),
                    ),
            )
            .child(form_field_wide(
                k,
                "Convert target",
                None,
                col().w_full().gap(4.0)
                    .child(
                        SegmentedControl::new(&target_labels, Some(d.convert_target_idx))
                            .key("sub-edit-convert")
                            .width(Some(520.0))
                            .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                                s.sub_edit.convert_target_idx = i;
                            })
                            .build(k),
                    )
                    .child(
                        text("Uses the conversion service URL from Settings when not Off. Extra headers are sent to the conversion service too.")
                            .font(theme::sans(11.0, 440.0))
                            .color(k.c.text_muted)
                            .w_full()
                            .wrap(),
                    ),
            ))
            .child(form_field_wide(
                k,
                "Extra HTTP headers (JSON)",
                None,
                TextArea::new(&d.headers_json)
                    .rows(2)
                    .auto_grow(2, 4)
                    .max_height(100.0)
                    .width(None)
                    .scroll_bar(true)
                    .return_inserts_newline(true)
                    .label("Extra HTTP headers JSON")
                    .placeholder("{\"X-Token\":\"…\"}")
                    .on_edit(|s: &mut State| &mut s.sub_edit.headers_json)
                    .build(k)
                    .key("sub-edit-headers"),
            ))
            .child(form_field(
                k,
                "Pre-resolve server domains",
                None,
                SegmentedControl::new(&["Global", "On", "Off"], Some(d.pre_resolve_mode))
                    .key("sub-edit-preresolve")
                    .width(Some(240.0))
                    .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                        s.sub_edit.pre_resolve_mode = i;
                    })
                    .build(k),
            ));
    }
    body = body
        .child(
            Field::new()
                .label("Memo")
                .control(
                    TextInput::new(&d.memo)
                        .width(None)
                        .placeholder("Optional note about this subscription")
                        .label("Memo")
                        .on_edit(|s: &mut State| &mut s.sub_edit.memo)
                        .build(k)
                        .key("sub-edit-memo"),
                )
                .build(k),
        )
        .child(
            col().w_full().gap(6.0)
                .child(
                    text("GROUP ACTIONS")
                        .font(theme::caps(10.0))
                        .color(k.c.text_faint),
                )
                .child(
                    row().w_full().gap(6.0).items_center().flex_wrap()
                        .child(
                            Button::new("Copy links")
                                .variant(ButtonVariant::Neutral)
                                .control_size(ControlSize::Small)
                                .leading_with(|c| icon(&ic::COPY, 11.0).color(c))
                                .on_press({
                                    let gid = id.to_owned();
                                    move |s: &mut State, tx: &mut Tx| s.copy_group_links(&gid, false, tx)
                                })
                                .build(k)
                                .key("sub-edit-copy-links"),
                        )
                        .child(
                            Button::new("Copy Base64")
                                .variant(ButtonVariant::Neutral)
                                .control_size(ControlSize::Small)
                                .on_press({
                                    let gid = id.to_owned();
                                    move |s: &mut State, tx: &mut Tx| s.copy_group_links(&gid, true, tx)
                                })
                                .build(k)
                                .key("sub-edit-copy-b64"),
                        )
                        .child(
                            Button::new("Export…")
                                .variant(ButtonVariant::Neutral)
                                .control_size(ControlSize::Small)
                                .leading_with(|c| icon(&ic::DOWNLOAD, 11.0).color(c))
                                .help("Export this group's links, Base64, v2rayN URIs or full config")
                                .on_press({
                                    let gid = id.to_owned();
                                    move |s: &mut State| s.open_export_group(&gid)
                                })
                                .build(k)
                                .key("sub-edit-export"),
                        )
                        .child(if !local {
                            Button::new("Share QR")
                                .variant(ButtonVariant::Neutral)
                                .control_size(ControlSize::Small)
                                .leading_with(|c| icon(&ic::QR, 11.0).color(c))
                                .on_press({
                                    let gid = id.to_owned();
                                    move |s: &mut State| s.open_share_subscription(&gid)
                                })
                                .build(k)
                                .key("sub-edit-share-qr")
                        } else {
                            el()
                        })
                        .child(if local { el() } else {
                            Button::new("Update now")
                                .variant(ButtonVariant::Neutral)
                                .control_size(ControlSize::Small)
                                .on_press({
                                    let gid = id.to_owned();
                                    move |s: &mut State| s.refresh_subscription(&gid)
                                })
                                .build(k)
                                .key("sub-edit-update")
                        })
                        .child(if local { el() } else {
                            Button::new("Update via proxy")
                                .variant(ButtonVariant::Neutral)
                                .control_size(ControlSize::Small)
                                .on_press({
                                    let gid = id.to_owned();
                                    move |s: &mut State| s.refresh_subscription_via_proxy(&gid)
                                })
                                .build(k)
                                .key("sub-edit-update-proxy")
                        }),
                ),
        );

    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(el().grow(1.0).min_w(0.0))
        .child(cancel_button(k, "sub-edit-cancel"))
        .child(
            primary_button(k, "Save")
                .key("sub-edit-save")
                .on_press(|s: &mut State| {
                    s.submit_edit_sub();
                }),
        );

    Dialog::new("dlg-edit-sub", "Edit subscription")
        .content_key("dlg-edit-sub")
        .open(true)
        .fit()
        .width(620.0)
        .body_padded(true)
        .body_scrollable(true)
        .description("Per-subscription fetch, filter, conversion and update settings.")
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| {
            s.sub_edit.error = None;
            s.close_dialog();
        })
        .build(k, layer);
}

// ---------------------------------------------------------------------------
// Rename
// ---------------------------------------------------------------------------

fn rename_dialog(state: &State, id: &str, k: &Kit, layer: &mut Vec<El>) {
    let _ = id;
    let body = col().w_full().gap(12.0).child(
        Field::new()
            .label("Group name")
            .error_opt(state.rename_error.clone())
            .control(
                TextInput::new(&state.rename_name)
                    .width(None)
                    .placeholder("Group name")
                    .label("Group name")
                    .invalid(state.rename_error.is_some())
                    .on_edit(|s: &mut State| &mut s.rename_name)
                    .on_submit(|s: &mut State, _tx: &mut Tx| s.submit_rename())
                    .build(k)
                    .key("rename-input"),
            )
            .build(k),
    );

    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(el().grow(1.0).min_w(0.0))
        .child(cancel_button(k, "rename-cancel"))
        .child(
            primary_button(k, "Save")
                .key("rename-save")
                .on_press(|s: &mut State| s.submit_rename()),
        );

    Dialog::new("dlg-rename", "Rename group")
        .content_key("dlg-rename")
        .open(true)
        .fit()
        .width(420.0)
        .body_padded(true)
        .description("Choose a new name for this subscription or local group.")
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| {
            s.rename_error = None;
            s.close_dialog();
        })
        .build(k, layer);
}

// ---------------------------------------------------------------------------
// Share (QR code)
// ---------------------------------------------------------------------------

fn share_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let mut body = col().w_full().gap(12.0).child(
        col().w_full().gap(2.0)
            .child(
                text(state.share_title.clone())
                    .font(theme::sans(13.5, 600.0))
                    .color(k.c.text_base)
                    .w_full()
                    .wrap()
                    .key("share-title"),
            )
            .child(
                text(state.share_subtitle.clone())
                    .font(theme::sans(11.5, 440.0))
                    .color(k.c.text_muted)
                    .w_full()
                    .wrap(),
            ),
    );
    if let Some(err) = &state.share_error {
        body = body.child(error_line(k, err));
    } else if state.share_qr.is_none() {
        body = body.child(error_line(k, "QR code could not be generated"));
    } else {
        body = body.child(
            col()
                .key("share-qr-card")
                .w_full()
                .items_center()
                .py(6.0)
                .child(
                    row().key("share-qr-wrap").justify_center().child(
                        el()
                            .key("share-qr")
                            .size(224.0, 224.0)
                            .radius(10.0)
                            .fill(rune::Color::WHITE)
                            .px(10.0)
                            .py(10.0)
                            .pixels_fit(
                                state.share_qr.as_ref().unwrap(),
                                rune::SurfaceFit::Fit,
                            )
                            .image_filter(rune::ImageFilter::Nearest),
                    ),
                )
                .child(
                    text("Scan with a phone camera or another Bifrost device")
                        .font(theme::sans(11.0, 440.0))
                        .color(k.c.text_faint),
                ),
        );
        body = body.child(
            col()
                .w_full()
                .gap(4.0)
                .px(10.0)
                .py(8.0)
                .radius(6.0)
                .fill(k.c.layer_01)
                .border(1.0, k.c.border_weak)
                .child(
                    text("LINK")
                        .font(theme::caps(9.5))
                        .color(k.c.text_faint),
                )
                .child(
                    text(state.share_link.clone())
                        .font(theme::mono(11.0, 450.0))
                        .color(k.c.text_base)
                        .w_full()
                        .wrap_anywhere()
                        .max_lines(5)
                        .help(state.share_link.clone())
                        .key("share-link-text"),
                ),
        );
    }

    let mut actions = row().w_full().gap(6.0).items_center().flex_wrap();
    if state.share_error.is_none() {
        actions = actions
            .child(
                Button::new("Copy link")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .leading_with(|c| icon(&ic::COPY, 11.5).color(c))
                    .on_press(|s: &mut State, tx: &mut Tx| s.copy_share_link(tx, false))
                    .build(k)
                    .key("share-copy-link"),
            )
            .child(
                Button::new("Copy Base64")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut State, tx: &mut Tx| s.copy_share_link(tx, true))
                    .build(k)
                    .key("share-copy-b64"),
            );
        if let Some(pid) = state.share_profile_id.clone() {
            actions = actions.child(
                Button::new("Export…")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .leading_with(|c| icon(&ic::DOWNLOAD, 11.5).color(c))
                    .on_press(move |s: &mut State| s.open_export_profile(&pid))
                    .build(k)
                    .key("share-export"),
            );
        }
    }
    body = body.child(actions);

    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(el().grow(1.0).min_w(0.0))
        .child(
            primary_button(k, "Close")
                .key("share-close")
                .on_press(|s: &mut State| s.close_dialog()),
        );

    Dialog::new("dlg-share", "Share")
        .content_key("dlg-share")
        .open(true)
        .fit()
        .width(460.0)
        .body_padded(true)
        .body_scrollable(true)
        .description("Share a connection or subscription via QR code or link.")
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| s.close_dialog())
        .build(k, layer);
}

// ---------------------------------------------------------------------------
// Export
// ---------------------------------------------------------------------------

fn export_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let d = &state.export_draft;
    let format_labels = ["Share links", "Base64", "v2rayN URI", "Full config"];
    let count = d.ids.len();
    let mut body = col().w_full().gap(12.0).child(
        col().w_full().gap(2.0)
            .child(
                text(d.title.clone())
                    .font(theme::sans(13.5, 600.0))
                    .color(k.c.text_base)
                    .w_full()
                    .truncate(),
            )
            .child(
                text(format!(
                    "{count} {} · {}",
                    if count == 1 { "connection" } else { "connections" },
                    match d.format_idx {
                        0 => "plain share links, one per line",
                        1 => "Base64-encoded share link list",
                        2 => "v2rayN internal URI (best-effort v2rayn:// format)",
                        _ => "full client JSON config",
                    }
                ))
                .font(theme::sans(11.5, 440.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
            ),
    );
    body = body.child(
        col().w_full().gap(4.0).child(
            text("FORMAT")
                .font(theme::caps(10.0))
                .color(k.c.text_faint),
        ).child(
            SegmentedControl::new(&format_labels, Some(d.format_idx))
                .key("export-format")
                .width(Some(520.0))
                .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| s.set_export_format(i))
                .build(k),
        ),
    );
    if d.format_idx == 3 && d.single_profile.is_none() {
        body = body.child(
            text("Full client config export needs exactly one connection — select a single row and open Export again.")
                .font(theme::sans(11.5, 450.0))
                .color(k.c.warning.fg)
                .w_full()
                .wrap(),
        );
    }
    let preview_text = if d.preview.is_empty() {
        "No output yet".to_string()
    } else {
        d.preview.clone()
    };
    body = body.child(
        col()
            .w_full()
            .gap(4.0)
            .child(
                text("PREVIEW")
                    .font(theme::caps(10.0))
                    .color(k.c.text_faint),
            )
            .child(
                col()
                    .key("export-preview")
                    .w_full()
                    .max_h(180.0)
                    .radius(6.0)
                    .fill(k.c.layer_01)
                    .border(1.0, k.c.border_weak)
                    .scroll(ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(
                        col().w_full().px(8.0).py(8.0).child(
                            text(preview_text)
                                .font(theme::mono(10.5, 450.0))
                                .color(if d.preview.is_empty() {
                                    k.c.text_faint
                                } else {
                                    k.c.text_base
                                })
                                .w_full()
                                .wrap_anywhere(),
                        ),
                    ),
            ),
    );
    body = body.child(
        row().w_full().gap(8.0).items_end()
            .child(
                el().grow(1.0).min_w(0.0).child(form_field_wide(
                    k,
                    "Export file path",
                    None,
                    TextInput::new(&state.export_draft.path)
                        .width(None)
                        .placeholder("Leave empty to copy to clipboard only")
                        .label("Export file path")
                        .on_edit(|s: &mut State| &mut s.export_draft.path)
                        .build(k)
                        .key("export-path"),
                )),
            )
            .child(
                Button::new("Choose…")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut State, tx: &mut Tx| s.pick_export_file(tx))
                    .build(k)
                    .key("export-choose-file"),
            )
            .child(
                Button::new("Export to file")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut State| s.export_to_file())
                    .build(k)
                    .key("export-file"),
            ),
    );
    if let Some(err) = &d.error {
        body = body.child(error_line(k, err));
    }
    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(
            text("Files are written with private permissions; secrets are never logged.")
                .font(theme::sans(11.0, 440.0))
                .color(k.c.text_faint)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(cancel_button(k, "export-cancel"))
        .child(
            Button::new("Copy to clipboard")
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Regular)
                .leading_with(|c| icon(&ic::COPY, 11.5).color(c))
                .on_press(|s: &mut State, tx: &mut Tx| s.copy_export_text(tx))
                .build(k)
                .key("export-copy"),
        );

    Dialog::new("dlg-export", "Export")
        .content_key("dlg-export")
        .open(true)
        .fit()
        .width(620.0)
        .body_padded(true)
        .body_scrollable(true)
        .description("Export share links, Base64 list, v2rayN internal URI or a full client config.")
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| s.close_dialog())
        .build(k, layer);
}

// ---------------------------------------------------------------------------
// Backup & restore (local + WebDAV)
// ---------------------------------------------------------------------------

fn backup_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let mode_labels = ["Merge (keep current)", "Replace"];
    let busy = state.remote_job.is_some();
    let mut body = col().w_full().gap(14.0);

    // ---- Local backup & restore -----------------------------------------
    let mut local = vec![
        text("LOCAL BACKUP FILE")
            .font(theme::caps(10.0))
            .color(k.c.text_faint),
        text("A backup contains profiles, subscriptions, policy groups and settings (including credentials) as a private JSON file.")
            .font(theme::sans(11.5, 440.0))
            .color(k.c.text_muted)
            .w_full()
            .wrap(),
        form_field_wide(
            k,
            "Backup file path",
            None,
            TextInput::new(&state.backup_path)
                .width(None)
                .placeholder("Path to a .json backup file")
                .label("Backup file path")
                .on_edit(|s: &mut State| &mut s.backup_path)
                .build(k)
                .key("backup-path"),
        ),
        row()
            .w_full()
            .gap(6.0)
            .items_center()
            .flex_wrap()
            .child(
                Button::new("Choose save file…")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut State, tx: &mut Tx| s.pick_backup_save_file(tx))
                    .build(k)
                    .key("backup-choose-save"),
            )
            .child(
                Button::new("Save backup")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .leading_with(|c| icon(&ic::DOWNLOAD, 11.5).color(c))
                    .on_press(|s: &mut State| s.local_backup_to_path(None))
                    .build(k)
                    .key("backup-save-local"),
            )
            .child(
                Button::new("Choose restore file…")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut State, tx: &mut Tx| s.pick_restore_file(tx))
                    .build(k)
                    .key("backup-choose-restore"),
            )
            .child(
                Button::new("Review restore")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut State| {
                        s.load_restore_from_path();
                    })
                    .build(k)
                    .key("backup-review-restore"),
            ),
        form_field(
            k,
            "Restore mode",
            None,
            col()
                .gap(4.0)
                .child(
                    SegmentedControl::new(&mode_labels, Some(state.backup_mode_idx))
                        .key("backup-mode")
                        .width(Some(440.0))
                        .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| s.set_backup_mode(i))
                        .build(k),
                )
                .child(
                    text("Merge adds missing profiles, subscriptions and policy groups while keeping current settings. Replace overwrites everything from the backup after confirmation.")
                        .font(theme::sans(11.0, 440.0))
                        .color(k.c.text_muted)
                        .w_full()
                        .wrap(),
                ),
        ),
    ];
    if let Some(err) = &state.backup_error {
        local.push(error_line(k, err));
    }
    if let Some(status) = &state.backup_status {
        local.push(
            text(status.clone())
                .font(theme::sans(11.5, 450.0))
                .color(k.c.success.fg)
                .w_full()
                .wrap()
                .key("backup-status"),
        );
    }
    body = body.child(section(k, "Local backup & restore", local));
    body = body.child(settings_section_divider(k));

    // ---- WebDAV ----------------------------------------------------------
    let mut webdav_children = vec![
        text("REMOTE BACKUP · WEBDAV")
            .font(theme::caps(10.0))
            .color(k.c.text_faint),
        text("Uploads/downloads a single backup JSON file to your WebDAV server. Credentials stay in local state and are sent only as HTTP Basic auth.")
            .font(theme::sans(11.5, 440.0))
            .color(k.c.text_muted)
            .w_full()
            .wrap(),
        form_field_wide(
            k,
            "WebDAV URL",
            None,
            TextInput::new(&state.webdav_url)
                .width(None)
                .placeholder("https://dav.example.net/remote.php/dav/files/user")
                .label("WebDAV URL")
                .leading_icon(&ic::GLOBE)
                .on_edit(|s: &mut State| &mut s.webdav_url)
                .build(k)
                .key("webdav-url"),
        ),
        row().w_full().gap(10.0).items_start()
            .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
                k,
                "Username",
                None,
                TextInput::new(&state.webdav_user)
                    .width(None)
                    .placeholder("Optional (anonymous)")
                    .label("WebDAV username")
                    .on_edit(|s: &mut State| &mut s.webdav_user)
                    .build(k)
                    .key("webdav-user"),
            )))
            .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
                k,
                "Password",
                None,
                TextInput::new(&state.webdav_pass)
                    .width(None)
                    .secure()
                    .placeholder("Never shown in logs")
                    .label("WebDAV password")
                    .on_edit(|s: &mut State| &mut s.webdav_pass)
                    .build(k)
                    .key("webdav-pass"),
            ))),
        form_field(
            k,
            "Directory",
            state.webdav_error.clone(),
            TextInput::new(&state.webdav_dir)
                .width(Some(280.0))
                .placeholder("bifrost_backup")
                .label("WebDAV directory")
                .invalid(state.webdav_error.is_some())
                .on_edit(|s: &mut State| &mut s.webdav_dir)
                .build(k)
                .key("webdav-dir"),
        ),
        row().w_full().gap(6.0).items_center().flex_wrap()
            .child(
                Button::new("Save WebDAV")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .disabled(busy)
                    .on_press(|s: &mut State| {
                        s.save_webdav_settings();
                    })
                    .build(k)
                    .key("webdav-save"),
            )
            .child(
                Button::new("Check connection")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .disabled(busy)
                    .on_press(|s: &mut State| s.webdav_check())
                    .build(k)
                    .key("webdav-check"),
            )
            .child(
                Button::new("Upload backup")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .leading_with(|c| icon(&ic::ARROW_UP, 11.5).color(c))
                    .disabled(busy)
                    .help(format!("PUT {}", bifrost_core::WEBDAV_FILE_NAME))
                    .on_press(|s: &mut State| s.webdav_upload_backup())
                    .build(k)
                    .key("webdav-upload"),
            )
            .child(
                Button::new("Download & restore")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .leading_with(|c| icon(&ic::ARROW_DOWN, 11.5).color(c))
                    .disabled(busy)
                    .help("Download the remote backup, validate it and ask before restoring")
                    .on_press(|s: &mut State| s.webdav_download_restore())
                    .build(k)
                    .key("webdav-download"),
            ),
    ];
    if busy {
        webdav_children.push(
            text("Working…")
                .font(theme::sans(11.5, 450.0))
                .color(k.c.text_muted)
                .key("webdav-busy"),
        );
    }
    if let Some(err) = &state.webdav_error {
        webdav_children.push(error_line(k, err));
    }
    if let Some(status) = &state.webdav_status {
        webdav_children.push(
            text(status.clone())
                .font(theme::sans(11.5, 450.0))
                .color(k.c.success.fg)
                .w_full()
                .wrap()
                .key("webdav-status"),
        );
    }
    body = body.child(section(k, "WebDAV remote backup", webdav_children));

    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(
            text("Restore always validates the file and asks for confirmation first.")
                .font(theme::sans(11.0, 440.0))
                .color(k.c.text_faint)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            primary_button(k, "Close")
                .key("backup-close")
                .on_press(|s: &mut State| s.close_dialog()),
        );

    Dialog::new("dlg-backup", "Backup & restore")
        .content_key("dlg-backup")
        .open(true)
        .fit()
        .width(620.0)
        .body_padded(true)
        .body_scrollable(true)
        .description("Local backup files and WebDAV remote backup/restore.")
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| s.close_dialog())
        .build(k, layer);
}

fn confirm_restore_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let Some(pending) = &state.restore_pending else {
        return;
    };
    let replace = pending.mode == bifrost_core::RestoreMode::Replace;
    let question = if replace {
        "Replace the entire local configuration with this backup?"
    } else {
        "Merge this backup into the current configuration?"
    };
    let caption = if replace {
        format!(
            "Source: {}. The backup contains {} and replaces profiles, subscriptions, policy groups and settings. The running proxy stops first.",
            pending.source,
            pending.summary.describe()
        )
    } else {
        format!(
            "Source: {}. The backup contains {}. Missing entries are added; existing profiles, subscriptions, groups and settings are kept.",
            pending.source,
            pending.summary.describe()
        )
    };
    let mut body = col().w_full().gap(8.0)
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
        )
        .child(
            text(format!("Mode: {}", pending.mode.label()))
                .font(theme::mono(11.0, 500.0))
                .color(k.c.text_muted),
        );
    if let Some(err) = &state.restore_error {
        body = body.child(error_line(k, err));
    }
    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(el().grow(1.0).min_w(0.0))
        .child(
            Button::new("Cancel")
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Regular)
                .on_press(|s: &mut State| s.cancel_restore())
                .build(k)
                .key("confirm-restore-cancel"),
        )
        .child(
            Button::new(if replace { "Replace configuration" } else { "Merge backup" })
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Regular)
                .on_press(|s: &mut State| s.confirm_restore())
                .build(k)
                .key("confirm-restore"),
        );

    Dialog::alert("dlg-confirm-restore", "Confirm restore")
        .content_key("dlg-confirm-restore")
        .open(true)
        .fit()
        .width(470.0)
        .body_padded(true)
        .click_outside(false)
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| s.cancel_restore())
        .build(k, layer);
}

fn confirm_reset_dialog(_state: &State, k: &Kit, layer: &mut Vec<El>) {
    confirm_shell(
        k,
        layer,
        "Reset configuration?",
        "Remove every subscription, connection, policy group and setting?".to_string(),
        "This resets Bifrost to a fresh configuration and stops the running proxy. Local backup files and logs are kept; export a backup first if you may want the data back.".to_string(),
        "Reset configuration",
        "confirm-reset",
        |s| s.confirm_reset(),
    );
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

// ---------------------------------------------------------------------------
// 3.10 Log viewer
// ---------------------------------------------------------------------------

fn logs_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let (lines, regex_warn) = state.filtered_log_lines();
    let count = lines.len();
    let source_label = if state.log_source_core {
        display_path(&state.config_dir.join("logs/core.log"))
    } else {
        "app log".to_string()
    };
    let mut body = col().w_full().gap(10.0);
    body = body.child(
        row()
            .w_full()
            .gap(8.0)
            .items_center()
            .child(
                el().grow(1.0).min_w(0.0).child(
                    TextInput::new(&state.log_filter)
                        .width(None)
                        .leading_icon(&ic::SEARCH)
                        .placeholder(t("logs.filter_placeholder"))
                        .label("Log filter")
                        .on_edit(|s: &mut State| &mut s.log_filter)
                        .build(k)
                        .key("log-filter"),
                ),
            )
            .child(
                SegmentedControl::new(&[t("logs.app_source"), t("logs.core_source")], Some(if state.log_source_core { 1 } else { 0 }))
                    .key("log-source")
                    .width(Some(200.0))
                    .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                        s.log_source_core = i == 1;
                    })
                    .build(k),
            ),
    );
    body = body.child(
        row()
            .w_full()
            .gap(10.0)
            .items_center()
            .flex_wrap()
            .child(
                Switch::new(state.log_auto_refresh)
                    .label(t("logs.auto_refresh"))
                    .hide_label()
                    .on_toggle(|s: &mut State| s.log_auto_refresh = !s.log_auto_refresh)
                    .build(k)
                    .key("log-auto-refresh"),
            )
            .child(
                text(t("logs.auto_refresh").to_owned())
                    .font(theme::sans(11.5, 460.0))
                    .color(k.c.text_muted),
            )
            .child(
                Switch::new(state.log_paused)
                    .label(t("logs.pause"))
                    .hide_label()
                    .on_toggle(|s: &mut State| s.log_paused = !s.log_paused)
                    .build(k)
                    .key("log-pause"),
            )
            .child(
                text(t("logs.pause").to_owned())
                    .font(theme::sans(11.5, 460.0))
                    .color(k.c.text_muted),
            )
            .child(
                Button::new(t("common.refresh"))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut State| s.refresh_logs_now())
                    .build(k)
                    .key("log-refresh"),
            )
            .child(
                Button::new(t("logs.clear"))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut State| s.clear_logs_action())
                    .build(k)
                    .key("log-clear"),
            )
            .child(
                text(format!("{count} lines · {source_label}"))
                    .font(theme::mono(10.5, 450.0))
                    .color(k.c.text_faint)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate()
                    .key("log-count"),
            ),
    );
    if let Some(warn) = regex_warn {
        body = body.child(
            text(warn)
                .font(theme::sans(11.0, 460.0))
                .color(k.c.warning.fg)
                .w_full()
                .wrap()
                .key("log-regex-warning"),
        );
    }
    let mut list = col().w_full().gap(2.0);
    if lines.is_empty() {
        list = list.child(
            text(t("logs.empty").to_owned())
                .font(theme::sans(12.0, 450.0))
                .color(k.c.text_faint)
                .key("log-empty"),
        );
    } else {
        for (i, line) in lines.iter().enumerate() {
            list = list.child(
                text(line.clone())
                    .font(theme::mono(11.0, 450.0))
                    .color(k.c.text_muted)
                    .w_full()
                    .wrap()
                    .key(format!("log-line-{i}")),
            );
        }
    }
    body = body.child(
        el()
            .w_full()
            .h(380.0)
            .min_h(0.0)
            .fill(k.c.layer_01)
            .border(1.0, k.c.border_weak)
            .radius(6.0)
            .padding(10.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .child(list)
            .key("log-scroll"),
    );

    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(
            text(if state.log_paused {
                "Auto-refresh paused"
            } else if state.log_auto_refresh {
                "Refreshes the core log tail about once a second while open."
            } else {
                "Auto-refresh off — use Refresh to re-read the core log."
            })
            .font(theme::sans(11.0, 440.0))
            .color(k.c.text_faint)
            .grow(1.0)
            .min_w(0.0)
            .truncate(),
        )
        .child(
            primary_button(k, t("common.close"))
                .key("logs-close")
                .on_press(|s: &mut State| s.close_dialog()),
        );

    Dialog::new("dlg-logs", t("logs.title"))
        .content_key("dlg-logs")
        .open(true)
        .width(780.0)
        .height(580.0)
        .body_padded(true)
        .body_scrollable(false)
        .description(t("logs.description"))
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| s.close_dialog())
        .build(k, layer);
}

// ---------------------------------------------------------------------------
// 3.10 Clash live connections / proxy groups / mixin
// ---------------------------------------------------------------------------

fn clash_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let snap = &state.snapshot;
    let unavailable: Option<&'static str> = match &snap.engine {
        bifrost_core::EngineStatus::Running { core: CoreKind::SingBox, .. }
        | bifrost_core::EngineStatus::Starting { core: CoreKind::SingBox, .. } => None,
        bifrost_core::EngineStatus::Running { core: CoreKind::Xray, .. }
        | bifrost_core::EngineStatus::Starting { core: CoreKind::Xray, .. } => {
            Some(t("clash.unavailable_xray"))
        }
        _ => Some(t("clash.unavailable_stopped")),
    };
    let busy = state.updates_job.is_some();
    let _ = busy;
    let mut body = col().w_full().gap(12.0);
    body = body.child(
        row()
            .w_full()
            .gap(8.0)
            .items_center()
            .flex_wrap()
            .child(
                SegmentedControl::new(
                    &[
                        t("clash.tab_connections"),
                        t("clash.tab_proxies"),
                        t("clash.tab_mixin"),
                    ],
                    Some(state.clash_tab.min(2)),
                )
                .key("clash-tabs")
                .width(Some(310.0))
                .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                    s.clash_tab = i;
                })
                .build(k),
            )
            .child(
                Switch::new(state.clash_paused)
                    .label(t("clash.pause"))
                    .hide_label()
                    .on_toggle(|s: &mut State| s.clash_paused = !s.clash_paused)
                    .build(k)
                    .key("clash-pause"),
            )
            .child(
                text(t("clash.pause").to_owned())
                    .font(theme::sans(11.5, 460.0))
                    .color(k.c.text_muted),
            )
            .child(
                Button::new(t("clash.refresh_now"))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut State| s.refresh_clash_now())
                    .build(k)
                    .key("clash-refresh"),
            ),
    );

    if let Some(msg) = unavailable {
        body = body.child(
            col()
                .w_full()
                .gap(4.0)
                .padding(14.0)
                .fill(k.c.layer_01)
                .border(1.0, k.c.border_weak)
                .radius(8.0)
                .child(
                    text(msg.to_owned())
                        .font(theme::sans(12.5, 520.0))
                        .color(k.c.text_base)
                        .w_full()
                        .wrap()
                        .key("clash-unavailable"),
                )
                .child(
                    text("The sing-box pool exposes /connections and /proxies through its local Clash API.")
                        .font(theme::sans(11.5, 440.0))
                        .color(k.c.text_muted)
                        .w_full()
                        .wrap(),
                ),
        );
        if let Some(err) = &snap.clash_error {
            body = body.child(error_line(k, err));
        }
    } else {
        let extra = match state.clash_tab {
            0 => clash_connections_tab(state, k),
            1 => clash_proxies_tab(state, k),
            _ => clash_mixin_tab(state, k),
        };
        for e in extra {
            body = body.child(e);
        }
    }
    if !matches!(state.clash_tab, 2) || unavailable.is_some() {
        body = body.child(
            text(t("clash.ipv6_note").to_owned())
                .font(theme::sans(11.0, 440.0))
                .color(k.c.text_faint)
                .w_full()
                .wrap(),
        );
    }

    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(
            text(format!(
                "Auto-refresh: connections {} ms · proxies {} ms",
                snap.settings.clash.connections_interval_ms,
                snap.settings.clash.proxies_interval_ms
            ))
            .font(theme::mono(11.0, 450.0))
            .color(k.c.text_faint)
            .grow(1.0)
            .min_w(0.0)
            .truncate(),
        )
        .child(
            primary_button(k, t("common.close"))
                .key("clash-close")
                .on_press(|s: &mut State| s.close_dialog()),
        );

    Dialog::new("dlg-clash", t("clash.title"))
        .content_key("dlg-clash")
        .open(true)
        .width(880.0)
        .height(640.0)
        .body_padded(true)
        .body_scrollable(false)
        .description(t("clash.description"))
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| s.close_dialog())
        .build(k, layer);
}

fn clash_connections_tab(state: &State, k: &Kit) -> Vec<El> {
    let snap = &state.snapshot;
    let mut out = Vec::new();
    let current_interval = snap.settings.clash.connections_interval_ms;
    let interval_idx = [500u32, 1000, 2000, 5000]
        .iter()
        .position(|ms| *ms >= current_interval)
        .unwrap_or(3);
    let sort_row = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .flex_wrap()
        .child(
            text(t("clash.sort").to_owned())
                .font(theme::sans(11.5, 480.0))
                .color(k.c.text_muted),
        )
        .child(
            SegmentedControl::new(
                &[
                    t("clash.sort_host"),
                    t("clash.sort_rule"),
                    t("clash.sort_traffic"),
                    t("clash.sort_chains"),
                    t("clash.sort_age"),
                ],
                Some(state.clash_sort_index()),
            )
            .key("clash-sort")
            .width(Some(330.0))
            .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| s.set_clash_sort(i))
            .build(k),
        )
        .child(
            text("Refresh".to_owned())
                .font(theme::sans(11.5, 480.0))
                .color(k.c.text_muted),
        )
        .child(
            SegmentedControl::new(&["0.5s", "1s", "2s", "5s"], Some(interval_idx))
                .key("clash-conn-interval")
                .width(Some(190.0))
                .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                    let ms = [500u32, 1000, 2000, 5000][i.min(3)];
                    s.set_clash_connections_interval(ms);
                })
                .build(k),
        )
        .child(
            Button::new(t("clash.close_all"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .disabled(snap.clash_connections.is_empty())
                .on_press(|s: &mut State| s.close_all_clash_connections_action())
                .build(k)
                .key("clash-close-all"),
        )
        .child(
            el().grow(1.0).min_w(140.0).child(
                TextInput::new(&state.clash_filter)
                    .width(None)
                    .leading_icon(&ic::SEARCH)
                    .placeholder("Filter host / rule / chains")
                    .label("Filter connections")
                    .on_edit(|s: &mut State| &mut s.clash_filter)
                    .build(k)
                    .key("clash-filter"),
            ),
        );
    out.push(sort_row);
    if let Some(err) = &snap.clash_error {
        out.push(error_line(k, err));
    }

    let filter = state.clash_filter.text.trim().to_lowercase();
    let mut records: Vec<&bifrost_core::ConnectionRecord> = snap
        .clash_connections
        .iter()
        .filter(|c| {
            if filter.is_empty() {
                return true;
            }
            c.host.to_lowercase().contains(&filter)
                || c.destination_ip.to_lowercase().contains(&filter)
                || c.rule.to_lowercase().contains(&filter)
                || c.rule_payload.to_lowercase().contains(&filter)
                || c.chains.join(" ").to_lowercase().contains(&filter)
        })
        .collect();
    match snap.settings.clash.sort.as_str() {
        "rule" => records.sort_by(|a, b| {
            a.rule
                .cmp(&b.rule)
                .then(a.rule_payload.cmp(&b.rule_payload))
        }),
        "traffic" => records.sort_by(|a, b| (b.upload + b.download).cmp(&(a.upload + a.download))),
        "chains" => records.sort_by(|a, b| a.chains.cmp(&b.chains)),
        "age" => records.sort_by(|a, b| a.start.cmp(&b.start)),
        _ => records.sort_by(|a, b| {
            let ah = if a.host.is_empty() {
                &a.destination_ip
            } else {
                &a.host
            };
            let bh = if b.host.is_empty() {
                &b.destination_ip
            } else {
                &b.host
            };
            ah.cmp(bh)
        }),
    }

    // Thin header row.
    let header = row()
        .w_full()
        .gap(8.0)
        .px(8.0)
        .pb(3.0)
        .child(
            text(t("clash.host").to_owned())
                .font(theme::caps(10.0))
                .color(k.c.text_faint)
                .grow(1.0)
                .min_w(0.0),
        )
        .child(
            text(t("clash.rule").to_owned())
                .font(theme::caps(10.0))
                .color(k.c.text_faint)
                .w(160.0),
        )
        .child(
            text(t("clash.chains").to_owned())
                .font(theme::caps(10.0))
                .color(k.c.text_faint)
                .w(150.0),
        )
        .child(
            text(t("clash.traffic").to_owned())
                .font(theme::caps(10.0))
                .color(k.c.text_faint)
                .w(150.0),
        )
        .child(el().w(24.0));
    let mut rows = col().w_full().gap(2.0);
    if records.is_empty() {
        rows = rows.child(
            text(t("clash.empty_connections").to_owned())
                .font(theme::sans(12.0, 450.0))
                .color(k.c.text_faint)
                .padding(10.0)
                .key("clash-empty-conns"),
        );
    }
    for rec in records {
        let host_title = if rec.host.trim().is_empty() {
            rec.destination_ip.clone()
        } else {
            rec.host.clone()
        };
        let dest = if rec.host.trim().is_empty() {
            format!("{}:{}", rec.destination_ip, rec.destination_port)
        } else {
            format!(
                "{}:{} · {}",
                rec.destination_ip,
                rec.destination_port,
                if rec.network.is_empty() {
                    "tcp"
                } else {
                    &rec.network
                }
            )
        };
        let chains = rec
            .chains
            .iter()
            .map(|c| {
                state
                    .snapshot
                    .profile(c)
                    .map(|p| p.display_name().to_string())
                    .unwrap_or_else(|| c.clone())
            })
            .collect::<Vec<_>>()
            .join(" → ");
        let rule = if rec.rule_payload.is_empty() {
            rec.rule.clone()
        } else {
            format!("{} · {}", rec.rule, rec.rule_payload)
        };
        let id = rec.id.clone();
        let row_el = row()
            .w_full()
            .key(format!("clash-conn-{}", rec.id))
            .role("listitem")
            .label(format!("{host_title} — {rule}"))
            .gap(8.0)
            .px(8.0)
            .py(6.0)
            .items_center()
            .radius(6.0)
            .fill(k.c.layer_01)
            .border(1.0, k.c.border_weak)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(1.0)
                    .child(
                        text(host_title)
                            .font(theme::sans(12.0, 520.0))
                            .color(k.c.text_base)
                            .truncate(),
                    )
                    .child(
                        text(dest)
                            .font(theme::mono(10.5, 450.0))
                            .color(k.c.text_faint)
                            .truncate(),
                    ),
            )
            .child(
                text(rule)
                    .font(theme::sans(11.5, 450.0))
                    .color(k.c.text_muted)
                    .w(160.0)
                    .truncate(),
            )
            .child(
                text(chains)
                    .font(theme::sans(11.0, 450.0))
                    .color(k.c.text_muted)
                    .w(150.0)
                    .truncate(),
            )
            .child(
                col()
                    .w(150.0)
                    .gap(1.0)
                    .child(
                        text(format!("↑ {}", theme::fmt_bytes(rec.upload)))
                            .font(theme::mono(10.5, 450.0))
                            .color(k.c.text_muted),
                    )
                    .child(
                        text(format!("↓ {}", theme::fmt_bytes(rec.download)))
                            .font(theme::mono(10.5, 450.0))
                            .color(k.c.text_faint),
                    ),
            )
            .child(
                IconButton::new(&ic::CLOSE)
                    .variant(IconButtonVariant::GhostMuted)
                    .control_size(ControlSize::Mini)
                    .label(t("clash.close"))
                    .help("Close this connection (DELETE /connections/:id)")
                    .on_press(move |s: &mut State| s.close_clash_connection_action(&id))
                    .build(k)
                    .key(format!("clash-close-{}", rec.id)),
            );
        rows = rows.child(row_el);
    }
    let table = el()
        .w_full()
        .h(390.0)
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(col().w_full().pr(4.0).child(header).child(rows));
    out.push(table);
    out
}

fn clash_proxies_tab(state: &State, k: &Kit) -> Vec<El> {
    let snap = &state.snapshot;
    let mut out = Vec::new();
    let current_interval = snap.settings.clash.proxies_interval_ms;
    let interval_idx = [1000u32, 3000, 5000, 10000]
        .iter()
        .position(|ms| *ms >= current_interval)
        .unwrap_or(3);
    let controls = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .child(
            text("Refresh".to_owned())
                .font(theme::sans(11.5, 480.0))
                .color(k.c.text_muted),
        )
        .child(
            SegmentedControl::new(&["1s", "3s", "5s", "10s"], Some(interval_idx))
                .key("clash-proxy-interval")
                .width(Some(220.0))
                .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                    let ms = [1000u32, 3000, 5000, 10000][i.min(3)];
                    s.set_clash_proxies_interval(ms);
                })
                .build(k),
        )
        .child(
            text("Click a member to switch the selector/group via PUT /proxies/:group.")
                .font(theme::sans(11.0, 440.0))
                .color(k.c.text_faint)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        );
    out.push(controls);
    if let Some(err) = &snap.clash_error {
        out.push(error_line(k, err));
    }
    let mut groups = col().w_full().gap(10.0);
    if snap.clash_proxies.is_empty() {
        groups = groups.child(
            text(t("clash.empty_proxies").to_owned())
                .font(theme::sans(12.0, 450.0))
                .color(k.c.text_faint)
                .padding(10.0)
                .key("clash-empty-proxies"),
        );
    }
    for group in &snap.clash_proxies {
        let now_name = snap
            .profile(&group.now)
            .map(|p| p.display_name().to_string())
            .unwrap_or_else(|| group.now.clone());
        let mut gcol = col()
            .w_full()
            .gap(3.0)
            .padding(8.0)
            .radius(8.0)
            .fill(k.c.layer_01)
            .border(1.0, k.c.border_weak)
            .key(format!("clash-group-{}", group.name))
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .items_center()
                    .child(
                        text(group.name.clone())
                            .font(theme::sans(12.5, 560.0))
                            .color(k.c.text_base)
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    )
                    .child(
                        text(format!("{} · now {}", group.kind, now_name))
                            .font(theme::mono(10.5, 450.0))
                            .color(k.c.text_faint),
                    ),
            );
        for member in &group.members {
            let display = snap
                .profile(&member.name)
                .map(|p| p.display_name().to_string())
                .unwrap_or_else(|| member.name.clone());
            let group_name = group.name.clone();
            let member_name = member.name.clone();
            let current = member.name == group.now;
            let mut mrow = row()
                .w_full()
                .key(format!("clash-member-{}-{}", group.name, member.name))
                .role("button")
                .label(format!("Switch {} to {display}", group.name))
                .focusable(true)
                .cursor(rune::Cursor::Pointer)
                .gap(8.0)
                .px(8.0)
                .py(5.0)
                .items_center()
                .radius(5.0)
                .fill(if current {
                    k.c.layer_02
                } else {
                    rune::Color::TRANSPARENT
                })
                .hover_fill(k.c.hover)
                .on_press(move |s: &mut State| {
                    s.switch_clash_member(&group_name, &member_name);
                })
                .child(widgets::dot(
                    if current {
                        theme::brand(k.dark)
                    } else {
                        k.c.text_faint
                    },
                    5.0,
                ))
                .child(
                    text(display)
                        .font(theme::sans(12.0, if current { 520.0 } else { 440.0 }))
                        .color(if current {
                            k.c.text_base
                        } else {
                            k.c.text_muted
                        })
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    text(if member.kind.is_empty() {
                        "—".into()
                    } else {
                        member.kind.to_uppercase()
                    })
                    .font(theme::mono(10.0, 450.0))
                    .color(k.c.text_faint),
                );
            let delay = match (member.alive, member.delay_ms) {
                (Some(false), _) => "dead".to_string(),
                (_, Some(ms)) => format!("{ms} ms"),
                _ => "—".to_string(),
            };
            mrow = mrow.child(
                text(delay)
                    .font(theme::mono(10.5, 450.0))
                    .color(k.c.text_faint)
                    .w(56.0),
            );
            gcol = gcol.child(mrow);
        }
        groups = groups.child(gcol);
    }
    let scroll = el()
        .w_full()
        .h(400.0)
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(groups);
    out.push(scroll);
    out
}

fn clash_mixin_tab(state: &State, k: &Kit) -> Vec<El> {
    let col_children = vec![
        form_field_wide(
            k,
            t("clash.global_override"),
            state.clash_error.clone(),
            TextArea::new(&state.clash_mixin)
                .rows(12)
                .auto_grow(8, 18)
                .max_height(320.0)
                .width(None)
                .scroll_bar(true)
                .return_inserts_newline(true)
                .label(t("clash.global_override"))
                .placeholder("{ \"experimental\": { \"clash_api\": {} } }")
                .on_edit(|s: &mut State| &mut s.clash_mixin)
                .build(k)
                .key("clash-mixin"),
        ),
        text("Deep-merged into generated sing-box pool/single configs after the configured template. Saving changes the config and restarts a running sing-box engine only after you press Save override.")
            .font(theme::sans(11.5, 440.0))
            .color(k.c.text_muted)
            .w_full()
            .wrap(),
    ];
    let row_btn = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .child(
            Button::new(t("clash.save_mixin"))
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut State| {
                    s.save_clash_mixin();
                })
                .build(k)
                .key("clash-save-mixin"),
        )
        .child(
            text(format!(
                "Current template: {}",
                if state.snapshot.settings.sing_box_template.is_some() {
                    "custom JSON set"
                } else {
                    "none"
                }
            ))
            .font(theme::mono(10.5, 450.0))
            .color(k.c.text_faint)
            .grow(1.0)
            .min_w(0.0)
            .truncate(),
        );
    vec![col()
        .w_full()
        .gap(10.0)
        .child(col().w_full().gap(10.0).children(col_children))
        .child(row_btn)]
}

// ---------------------------------------------------------------------------
// 3.10 Keyboard shortcuts
// ---------------------------------------------------------------------------

fn shortcuts_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let mut body = col().w_full().gap(12.0);
    body = body.child(
        col()
            .w_full()
            .gap(8.0)
            .child(
                Switch::new(state.shortcuts_in_app)
                    .label(t("shortcuts.in_app"))
                    .description("Handled by the main window; ignored while a dialog is open.")
                    .on_toggle(|s: &mut State| s.shortcuts_in_app = !s.shortcuts_in_app)
                    .build(k)
                    .key("shortcuts-in-app"),
            )
            .child(
                Switch::new(state.shortcuts_global)
                    .label(t("shortcuts.global"))
                    .description("Show window, connect, cycle server, multi-test, system proxy, TUN.")
                    .on_toggle(|s: &mut State| s.shortcuts_global = !s.shortcuts_global)
                    .build(k)
                    .key("shortcuts-global"),
            ),
    );
    body = body.child(
        text(t("shortcuts.global_note").to_owned())
            .font(theme::sans(11.0, 440.0))
            .color(k.c.text_faint)
            .w_full()
            .wrap(),
    );
    if let Some(err) = &state.shortcuts_error {
        body = body.child(error_line(k, err));
    }
    body = body.child(
        text(t("shortcuts.binding_hint").to_owned())
            .font(theme::sans(11.0, 440.0))
            .color(k.c.text_muted)
            .w_full()
            .wrap(),
    );
    let mut rows = col().w_full().gap(4.0);
    for (idx, action) in HOTKEY_ACTIONS.iter().enumerate() {
        let idx_edit = idx;
        let mut r = row()
            .w_full()
            .gap(10.0)
            .py(4.0)
            .items_center()
            .key(format!("shortcut-row-{}", action.id))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(1.0)
                    .child(
                        row()
                            .gap(6.0)
                            .items_center()
                            .child(
                                text(action.label.to_owned())
                                    .font(theme::sans(12.0, 520.0))
                                    .color(k.c.text_base),
                            )
                            .child(if action.global {
                                text("GLOBAL")
                                    .font(theme::caps(8.5))
                                    .color(k.c.text_faint)
                            } else {
                                el()
                            }),
                    )
                    .child(
                        text(action.description.to_owned())
                            .font(theme::sans(11.0, 440.0))
                            .color(k.c.text_muted)
                            .w_full()
                            .truncate(),
                    ),
            );
        if let Some((_, edit)) = state.shortcut_drafts.get(idx) {
            r = r.child(
                TextInput::new(edit)
                    .width(Some(190.0))
                    .label(format!("{} shortcut", action.label))
                    .placeholder("Disabled")
                    .on_edit(move |s: &mut State| &mut s.shortcut_drafts[idx_edit].1)
                    .build(k)
                    .key(format!("shortcut-input-{}", action.id)),
            );
        }
        rows = rows.child(r);
    }
    body = body.child(
        el()
            .w_full()
            .h(360.0)
            .min_h(0.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .child(rows),
    );

    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(
            Button::new(t("shortcuts.reset_defaults"))
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut State| s.reset_shortcut_drafts())
                .build(k)
                .key("shortcuts-reset"),
        )
        .child(el().grow(1.0))
        .child(
            cancel_button(k, "shortcuts-cancel"),
        )
        .child(
            primary_button(k, t("shortcuts.save"))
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
        .width(700.0)
        .height(620.0)
        .body_padded(true)
        .body_scrollable(false)
        .description(t("shortcuts.description"))
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| s.close_dialog())
        .build(k, layer);
}

// ---------------------------------------------------------------------------
// 3.10 Updates & cores
// ---------------------------------------------------------------------------

fn updates_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let busy = state.updates_job.is_some();
    let mut body = col().w_full().gap(14.0);
    if busy {
        body = body.child(
            text(t("common.loading").to_owned())
                .font(theme::sans(11.5, 480.0))
                .color(k.c.text_muted)
                .key("updates-busy"),
        );
    }
    if let Some(err) = &state.updates_error {
        body = body.child(error_line(k, err));
    }
    if let Some(status) = &state.updates_status {
        body = body.child(
            text(status.clone())
                .font(theme::sans(11.5, 460.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap()
                .key("updates-status"),
        );
    }

    // ---- Feeds + Bifrost ------------------------------------------------
    let mut app_children = vec![
        form_field_wide(
            k,
            t("updates.feed_url"),
            None,
            TextInput::new(&state.updates_app_url)
                .width(None)
                .placeholder(bifrost_core::DEFAULT_APP_UPDATE_URL)
                .label("Bifrost release feed URL")
                .leading_icon(&ic::GLOBE)
                .on_edit(|s: &mut State| &mut s.updates_app_url)
                .build(k)
                .key("updates-app-url"),
        ),
        col().w_full().gap(8.0)
            .child(
                Switch::new(state.updates_prerelease)
                    .label(t("updates.prerelease"))
                    .description("Uses the releases list endpoint so pre-release versions are considered.")
                    .on_toggle(|s: &mut State| s.updates_prerelease = !s.updates_prerelease)
                    .build(k)
                    .key("updates-prerelease"),
            )
            .child(
                Switch::new(state.updates_use_proxy)
                    .label(t("updates.use_proxy"))
                    .description("Through 127.0.0.1:<mixed port> while connected.")
                    .on_toggle(|s: &mut State| s.updates_use_proxy = !s.updates_use_proxy)
                    .build(k)
                    .key("updates-use-proxy"),
            ),
        row().w_full().gap(8.0).items_center().flex_wrap()
            .child(
                Button::new(t("updates.check_app"))
                    .variant(ButtonVariant::Submit)
                    .control_size(ControlSize::Small)
                    .disabled(busy)
                    .on_press(|s: &mut State| s.check_app_update_now())
                    .build(k)
                    .key("updates-check-app"),
            )
            .child(
                Button::new(t("common.save"))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut State| {
                        if s.save_updates_settings() {
                            s.push_local_toast(NoticeKind::Info, "Update feeds saved");
                        }
                    })
                    .build(k)
                    .key("updates-save-feeds"),
            )
            .child(
                text(format!(
                    "{}: {}",
                    t("updates.current_version"),
                    bifrost_core::app_version()
                ))
                .font(theme::mono(11.0, 450.0))
                .color(k.c.text_faint),
            ),
    ];
    if let Some(status) = &state.updates_app_status {
        app_children.push(
            text(status.clone())
                .font(theme::sans(12.0, 500.0))
                .color(k.c.text_base)
                .w_full()
                .wrap()
                .key("updates-app-status"),
        );
    }
    if let Some(info) = &state.updates_app_info {
        if info.newer {
            app_children.push(
                text(format!(
                    "{}: {} → {}",
                    t("updates.update_available"),
                    info.current_version,
                    info.latest_version
                ))
                .font(theme::sans(12.0, 520.0))
                .color(k.c.success.fg)
                .w_full()
                .wrap(),
            );
            if !info.url.is_empty() {
                app_children.push(
                    text(info.url.clone())
                        .font(theme::mono(10.5, 450.0))
                        .color(k.c.text_muted)
                        .w_full()
                        .wrap()
                        .key("updates-app-url-result"),
                );
            }
            if !info.notes.is_empty() {
                app_children.push(
                    text(info.notes.clone())
                        .font(theme::sans(11.0, 440.0))
                        .color(k.c.text_muted)
                        .w_full()
                        .wrap(),
                );
            }
        }
    }
    body = body.child(section(k, t("updates.app_section"), app_children));
    body = body.child(settings_section_divider(k));

    // ---- Cores ----------------------------------------------------------
    let mut core_children = vec![text(
        "Downloads land in <config>/updates and are verified against the release sha256 digest when present. Installing is an explicit action and backs up the previous binary to <target>.bak.",
    )
    .font(theme::sans(11.0, 440.0))
    .color(k.c.text_faint)
    .w_full()
    .wrap()];
    for (kind, url_field, url_key) in [
        (CoreKind::SingBox, &state.updates_sing_url, "updates-sing-url"),
        (CoreKind::Xray, &state.updates_xray_url, "updates-xray-url"),
    ] {
        let key = match kind {
            CoreKind::SingBox => "sing-box",
            CoreKind::Xray => "xray",
        };
        let entry: UpdateCoreState = state.updates_core.get(key).cloned().unwrap_or_default();
        let target = state.chest_core_target_path(kind);
        let target_label = display_path(&target);
        let mut c = col()
            .w_full()
            .gap(5.0)
            .padding(10.0)
            .radius(8.0)
            .fill(k.c.layer_01)
            .border(1.0, k.c.border_weak)
            .key(format!("updates-core-{key}"))
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .items_center()
                    .child(
                        text(kind.label().to_owned())
                            .font(theme::sans(13.0, 580.0))
                            .color(k.c.text_base),
                    )
                    .child(
                        text(match (&entry.current_version, &entry.latest_version) {
                            (Some(cur), Some(latest)) => format!("{cur} → {latest}"),
                            (Some(cur), None) => format!("current {cur}"),
                            (None, Some(latest)) => format!("latest {latest}"),
                            (None, None) => t("updates.not_detected").to_string(),
                        })
                        .font(theme::mono(11.0, 450.0))
                        .color(k.c.text_muted),
                    )
                    .child(el().grow(1.0))
                    .child(
                        Button::new(t("updates.check_core"))
                            .variant(ButtonVariant::Neutral)
                            .control_size(ControlSize::Small)
                            .disabled(busy)
                            .on_press(move |s: &mut State| s.check_core_update_now(kind))
                            .build(k)
                            .key(format!("updates-check-{key}")),
                    )
                    .child(
                        Button::new(t("updates.download"))
                            .variant(ButtonVariant::Neutral)
                            .control_size(ControlSize::Small)
                            .disabled(busy || entry.asset.is_none())
                            .help(
                                entry
                                    .asset
                                    .as_ref()
                                    .map(|a| a.name.clone())
                                    .unwrap_or_else(|| "Check for an update first".into()),
                            )
                            .on_press(move |s: &mut State| s.download_core_update_now(kind))
                            .build(k)
                            .key(format!("updates-download-{key}")),
                    )
                    .child(
                        Button::new(t("updates.install"))
                            .variant(ButtonVariant::Neutral)
                            .control_size(ControlSize::Small)
                            .disabled(busy || entry.downloaded.is_none())
                            .help(format!("Install explicitly to {target_label}"))
                            .on_press(move |s: &mut State| s.install_core_update_now(kind))
                            .build(k)
                            .key(format!("updates-install-{key}")),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .items_center()
                    .child(
                        text(format!(
                            "{}: {}",
                            t("updates.current_version"),
                            entry
                                .path
                                .as_ref()
                                .map(|p| display_path(p))
                                .unwrap_or_else(|| "auto-detect".to_string())
                        ))
                        .font(theme::mono(10.5, 450.0))
                        .color(k.c.text_faint)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                    )
                    .child(
                        text(format!("{}: {target_label}", t("updates.target")))
                            .font(theme::mono(10.5, 450.0))
                            .color(k.c.text_faint)
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    ),
            );
        if let Some(asset) = &entry.asset {
            let digest = asset
                .digest
                .as_deref()
                .map(|d| format!(" · {d}"))
                .unwrap_or_default();
            c = c.child(
                text(format!(
                    "{}: {} ({:.1} MB){digest}",
                    t("updates.download"),
                    asset.name,
                    asset.size as f64 / 1_048_576.0
                ))
                .font(theme::mono(10.5, 450.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
            );
        }
        if let Some(dl) = &entry.downloaded {
            c = c.child(
                text(format!(
                    "{}: {} · sha256 {}",
                    t("updates.downloaded"),
                    display_path(&dl.path),
                    &dl.sha256[..dl.sha256.len().min(16)]
                ))
                .font(theme::mono(10.5, 450.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
            );
        }
        if let Some(status) = &entry.status {
            c = c.child(
                text(status.clone())
                    .font(theme::sans(11.5, 460.0))
                    .color(k.c.text_muted)
                    .w_full()
                    .wrap(),
            );
        }
        if !entry.notes.is_empty() {
            c = c.child(
                text(entry.notes.clone())
                    .font(theme::sans(10.5, 440.0))
                    .color(k.c.text_faint)
                    .w_full()
                    .wrap(),
            );
        }
        c = c.child(form_field_wide(
            k,
            t("updates.feed_url"),
            None,
            TextInput::new(url_field)
                .width(None)
                .placeholder(match kind {
                    CoreKind::SingBox => bifrost_core::DEFAULT_SING_BOX_UPDATE_URL,
                    CoreKind::Xray => bifrost_core::DEFAULT_XRAY_UPDATE_URL,
                })
                .label(format!("{} release feed URL", kind.label()))
                .leading_icon(&ic::GLOBE)
                .on_edit(move |s: &mut State| match kind {
                    CoreKind::SingBox => &mut s.updates_sing_url,
                    CoreKind::Xray => &mut s.updates_xray_url,
                })
                .build(k)
                .key(url_key),
        ));
        core_children.push(c);
    }
    body = body.child(section(k, t("updates.core_section"), core_children));
    body = body.child(settings_section_divider(k));

    // ---- Geo sources (reuse 3.3 update) ---------------------------------
    let routing = &state.snapshot.settings.routing;
    let last_geo = routing
        .last_geo_update
        .map(|ts| format!("{} ({})", theme::fmt_relative(ts, bifrost_core::now_unix()), ts))
        .unwrap_or_else(|| t("updates.never").to_string());
    body = body.child(section(
        k,
        t("updates.geo_section"),
        vec![
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text(format!("{}: {last_geo}", t("updates.geo_last")))
                                .font(theme::sans(12.0, 500.0))
                                .color(k.c.text_base)
                                .w_full()
                                .truncate(),
                        )
                        .child(
                            text(format!(
                                "Auto-update every {} h · geoip.dat / geosite.dat and referenced .srs rule sets",
                                routing.geo_update_interval_hours
                            ))
                            .font(theme::sans(11.0, 440.0))
                            .color(k.c.text_muted)
                            .w_full()
                            .truncate(),
                        ),
                )
                .child(
                    Button::new(t("updates.geo_now"))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.update_geo_now())
                        .build(k)
                        .key("updates-geo-now"),
                ),
        ],
    ));

    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(
            text(t("updates.offline_hint").to_owned())
                .font(theme::sans(11.0, 440.0))
                .color(k.c.text_faint)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            primary_button(k, t("common.close"))
                .key("updates-close")
                .on_press(|s: &mut State| s.close_dialog()),
        );

    Dialog::new("dlg-updates", t("updates.title"))
        .content_key("dlg-updates")
        .open(true)
        .width(720.0)
        .height(680.0)
        .body_padded(true)
        .body_scrollable(true)
        .description(t("updates.description"))
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| s.close_dialog())
        .build(k, layer);
}
