use super::*;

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

pub(super) fn server_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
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

pub(super) fn view_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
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

pub(super) fn rename_profile_dialog(state: &State, _id: &str, k: &Kit, layer: &mut Vec<El>) {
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

pub(super) fn edit_sub_dialog(state: &State, id: &str, k: &Kit, layer: &mut Vec<El>) {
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

pub(super) fn rename_dialog(state: &State, id: &str, k: &Kit, layer: &mut Vec<El>) {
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

pub(super) fn share_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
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

pub(super) fn export_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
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
