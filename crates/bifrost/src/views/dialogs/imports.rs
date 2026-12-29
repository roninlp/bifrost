use super::*;

// ---------------------------------------------------------------------------
// Add subscription
// ---------------------------------------------------------------------------

pub(super) fn add_sub_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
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

pub(super) fn import_links_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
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

pub(super) fn custom_config_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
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
