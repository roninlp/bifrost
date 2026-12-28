//! Modal dialogs: Add subscription, Import links, Settings, Rename and delete confirmations.

use std::path::PathBuf;

use bifrost_core::{CoreAvailability, ThemePref};
use rune::{El, Tx, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Dialog, Field, Kit, SegmentedControl, Switch, TextArea,
    TextInput,
};

use crate::icons as ic;
use crate::state::{Dialog as DialogState, State, display_path};
use crate::theme;
use crate::views::widgets;

pub fn dialogs(state: &State, k: &Kit, layer: &mut Vec<El>) {
    match &state.dialog {
        DialogState::None => {}
        DialogState::AddSub => add_sub_dialog(state, k, layer),
        DialogState::ImportLinks => import_links_dialog(state, k, layer),
        DialogState::Settings => settings_dialog(state, k, layer),
        DialogState::RenameSub(id) => rename_dialog(state, id, k, layer),
        DialogState::ConfirmDeleteSub(id) => confirm_delete_sub_dialog(state, id, k, layer),
        DialogState::ConfirmDeleteProfile(id) => confirm_delete_profile_dialog(state, id, k, layer),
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

fn settings_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let cores = &state.snapshot.cores;
    let theme_index = match state.s_theme {
        ThemePref::System => 0usize,
        ThemePref::Light => 1,
        ThemePref::Dark => 2,
    };

    // ---- Appearance ------------------------------------------------------
    let appearance = section(
        k,
        "Appearance",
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
                            text("Theme")
                                .font(theme::sans(12.5, 500.0))
                                .color(k.c.text_base),
                        )
                        .child(
                            text("System follows your desktop appearance.")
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
        "Proxy cores",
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

    // ---- Testing ---------------------------------------------------------
    let testing = section(
        k,
        "Latency testing",
        vec![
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
            row()
                .w_full()
                .gap(12.0)
                .items_start()
                .child(form_field(
                    k,
                    "Timeout (ms)",
                    state.s_errors.timeout.clone(),
                    TextInput::new(&state.s_timeout)
                        .width(Some(128.0))
                        .label("Test timeout in milliseconds")
                        .invalid(state.s_errors.timeout.is_some())
                        .on_edit(|s: &mut State| &mut s.s_timeout)
                        .build(k)
                        .key("set-timeout"),
                ))
                .child(
                    text("Real-delay tests wait up to this long for a response. 500–60000 ms.")
                        .font(theme::sans(11.5, 440.0))
                        .color(k.c.text_muted)
                        .grow(1.0)
                        .min_w(0.0)
                        .pt(22.0)
                        .wrap(),
                ),
        ],
    );

    // ---- Subscriptions ---------------------------------------------------
    let subscriptions = section(
        k,
        "Subscriptions",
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
            text("Sent when fetching subscriptions. Auto-update runs while Bifrost is open; 0 turns it off (0–168 hours).")
                .font(theme::sans(11.5, 440.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
        ],
    );

    // ---- Network ---------------------------------------------------------
    let network = section(
        k,
        "Network",
        vec![
            Switch::new(state.s_bypass_lan)
                .label("Bypass LAN and loopback")
                .description("Send private addresses (192.168.x.x, 10.x.x.x, localhost) directly instead of through the proxy.")
                .on_toggle(|s: &mut State| s.s_bypass_lan = !s.s_bypass_lan)
                .build(k)
                .key("set-bypass-lan"),
            Switch::new(state.s_system_proxy)
                .label("Set system proxy")
                .description("Point the desktop's HTTP and HTTPS proxy at Bifrost while connected. Restored when you disconnect.")
                .on_toggle(|s: &mut State| s.s_system_proxy = !s.s_system_proxy)
                .build(k)
                .key("set-system-proxy"),
        ],
    );

    // ---- Data ------------------------------------------------------------
    let hint_line = match &state.v2rayn_hint {
        Some(path) => format!("Database detected at {}", display_path(path)),
        None => "No v2rayN database detected. Existing data is never modified.".to_owned(),
    };
    let can_import = state.v2rayn_hint.is_some();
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
                .gap(8.0)
                .items_center()
                .child(
                    text("Config folder")
                        .font(theme::sans(11.5, 440.0))
                        .color(k.c.text_muted),
                )
                .child(
                    text(display_path(&state.config_dir))
                        .font(theme::mono(11.0, 450.0))
                        .color(k.c.text_faint)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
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
        .child(testing)
        .child(settings_section_divider(k))
        .child(subscriptions)
        .child(settings_section_divider(k))
        .child(network)
        .child(settings_section_divider(k))
        .child(data);

    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(
            text("Changes apply when you press Save.")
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

    Dialog::new("dlg-settings", "Settings")
        .content_key("dlg-settings")
        .open(true)
        .width(580.0)
        .height(640.0)
        .body_padded(true)
        .body_scrollable(true)
        .description("Appearance, proxy cores, latency tests and subscription behaviour.")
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
