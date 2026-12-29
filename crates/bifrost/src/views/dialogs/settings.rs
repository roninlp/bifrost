use super::*;

pub(super) fn settings_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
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
