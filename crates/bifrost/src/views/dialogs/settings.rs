use super::*;
use rune::{Color, Cursor, Icon};

/// Each page owns a scroll position. The category list and actions stay put.
pub(super) fn preferences_body(
    k: &Kit,
    scope: &'static str,
    pages: &[(&str, &'static Icon)],
    selected: usize,
    content: El,
) -> El {
    let mut rail = col()
        .key(format!("{scope}-categories"))
        .w(182.0)
        .h_full()
        .min_h(0.)
        .gap(4.)
        .pr(12.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    for (index, &(label, glyph)) in pages.iter().enumerate() {
        let active = index == selected;
        rail = rail.child(
            row()
                .key(format!("{scope}-page-{index}"))
                .role("button")
                .label(label.to_owned())
                .a11y_selected(active)
                .focusable(true)
                .focus_ring(1.5, -1.5, k.c.border_focus)
                .cursor(Cursor::Pointer)
                .on_press(move |s: &mut State| s.preferences_page = index)
                .w_full()
                .h(35.)
                .gap(10.)
                .px(10.)
                .items_center()
                .radius(7.)
                .fill(if active {
                    k.c.layer_02
                } else {
                    Color::TRANSPARENT
                })
                .hover_fill(if active { k.c.layer_02 } else { k.c.hover })
                .child(icon(glyph, 15.).color(if active {
                    k.c.icon_accent
                } else {
                    k.c.icon_muted
                }))
                .child(
                    text(label.to_owned())
                        .font(theme::sans(12.5, if active { 560. } else { 460. }))
                        .color(if active {
                            k.c.text_base
                        } else {
                            k.c.text_muted
                        })
                        .min_w(0.)
                        .grow(1.)
                        .truncate(),
                ),
        );
    }
    row()
        .w_full()
        .grow(1.)
        .shrink()
        .min_h(0.)
        .child(rail)
        .child(el().w(1.).h_full().fill(k.c.border_weak))
        .child(
            col()
                .key(format!("{scope}-panel-{selected}"))
                .grow(1.)
                .min_w(0.)
                .h_full()
                .min_h(0.)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .scroll_edge_fade(8.)
                .child(col().w_full().pl(24.).pr(10.).pt(6.).pb(16.).child(content)),
        )
}

/// Keep descriptive copy below the label and align switches along one edge.
pub(super) fn toggle_row(
    k: &Kit,
    checked: bool,
    label: &'static str,
    detail: &'static str,
    toggle: fn(&mut State),
    key: &'static str,
) -> El {
    let mut caption = col()
        .min_w(0.)
        .grow(1.)
        .gap(3.)
        .cursor(Cursor::Pointer)
        .on_press(toggle)
        .a11y_hidden()
        .child(
            text(label)
                .w_full()
                .wrap()
                .font(theme::sans(12.5, 500.))
                .color(k.c.text_base),
        );
    if !detail.is_empty() {
        caption = caption.child(
            text(detail)
                .w_full()
                .wrap()
                .font(theme::sans(11.5, 440.))
                .color(k.c.text_muted),
        );
    }
    row()
        .w_full()
        .min_h(28.)
        .items_center()
        .gap(12.)
        .child(caption)
        .child(
            Switch::new(checked)
                .label(label)
                .hide_label()
                .on_toggle(toggle)
                .build(k)
                .description_static(detail)
                .key(key),
        )
}

fn stacked(k: &Kit, first: El, second: El) -> El {
    col()
        .w_full()
        .gap(20.)
        .child(first)
        .child(settings_section_divider(k))
        .child(second)
}

fn settings_error(state: &State) -> Option<(usize, &str)> {
    let e = &state.s_errors;
    [
        (1, &e.mixed_port),
        (1, &e.api_port),
        (3, &e.template),
        (5, &e.transport),
        (6, &e.auto_update),
        (6, &e.sub_convert_url),
        (7, &e.test_url),
        (7, &e.timeout),
        (7, &e.speed_test_url),
        (7, &e.speed_timeout),
        (7, &e.speed_page_size),
        (7, &e.speed_ping_url),
        (7, &e.udp_target),
        (7, &e.mixed_concurrency),
        (7, &e.real_concurrency),
        (7, &e.tcp_concurrency),
        (8, &e.clash_intervals),
        (8, &e.mixin),
        (9, &e.ip_api_url),
    ]
    .into_iter()
    .find_map(|(page, error)| error.as_deref().map(|message| (page, message)))
}

pub(super) fn settings_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    type Page = (&'static str, &'static Icon, fn(&State, &Kit) -> El);
    let pages: [Page; 11] = [
        (t("settings.appearance"), &ic::SUN, appearance),
        (t("settings.cores"), &ic::SERVER, core),
        (t("settings.core_mapping"), &ic::ROUTE, core_mapping),
        (t("settings.nav_templates"), &ic::EDIT, templates),
        (t("settings.network"), &ic::GLOBE, network),
        (t("settings.nav_transport"), &ic::LINK, transport),
        (
            t("settings.subscriptions"),
            &ic::SUBSCRIPTIONS,
            subscriptions,
        ),
        (t("settings.nav_testing"), &ic::GAUGE, testing),
        (t("settings.nav_logging"), &ic::CLOCK, logging),
        (t("settings.nav_data"), &ic::DATABASE, data),
        (t("settings.nav_tools"), &ic::KEYBOARD, tools),
    ];
    let selected = state.preferences_page.min(pages.len() - 1);
    let categories = pages.map(|(title, icon, _)| (title, icon));
    let body = preferences_body(
        k,
        "settings",
        &categories,
        selected,
        pages[selected].2(state, k),
    );
    let mut footer = row().w_full().items_center().gap(8.);
    let mut message = el().grow(1.).min_w(0.);
    if let Some((page, problem)) = settings_error(state) {
        message = message.child(error_line(k, &format!("{} · {problem}", pages[page].0)));
    }
    footer = footer
        .child(message)
        .child(cancel_button(k, "settings-cancel"))
        .child(
            primary_button(k, t("common.save"))
                .key("settings-save")
                .on_press(|s: &mut State| {
                    if !s.submit_settings()
                        && let Some((page, _)) = settings_error(s)
                    {
                        s.preferences_page = page;
                    }
                }),
        );
    Dialog::new("dlg-settings", t("settings.title"))
        .content_key("dlg-settings")
        .open(true)
        .width(868.)
        .height(640.)
        .body_padded(true)
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| s.close_dialog())
        .build(k, layer);
}

fn appearance(state: &State, k: &Kit) -> El {
    let theme_index = match state.s_theme {
        ThemePref::System => 0usize,
        ThemePref::Light => 1,
        ThemePref::Dark => 2,
    };
    let choice = |label: &'static str, control: El| {
        row()
            .w_full()
            .gap(14.)
            .min_h(38.)
            .items_center()
            .child(
                text(label)
                    .font(theme::sans(12.5, 500.))
                    .color(k.c.text_base)
                    .grow(1.)
                    .min_w(0.)
                    .wrap(),
            )
            .child(control)
    };
    let width = 392.;
    let mut accents = row().key("set-ui-accent").w(width).gap(10.).items_center();
    let mut current = "";
    for &(id, label) in ACCENT_PRESETS {
        let selected = id == state.s_ui_accent;
        if selected {
            current = label;
        }
        let color = theme::kit_for(k.dark, id).c.bg_accent;
        accents = accents.child(
            el().key(format!("set-accent-{id}"))
                .role("button")
                .label(label)
                .help(label)
                .focusable(true)
                .a11y_selected(selected)
                .focus_ring(1.5, 1., k.c.border_focus)
                .size(32., 32.)
                .radius(16.)
                .center()
                .cursor(Cursor::Pointer)
                .hover_fill(k.c.hover)
                .border(1.5, if selected { color } else { Color::TRANSPARENT })
                .child(widgets::dot(color, 22.))
                .on_press(move |s: &mut State| s.s_ui_accent = id.to_owned()),
        );
    }
    accents = accents.child(
        text(current)
            .font(theme::sans(12., 500.))
            .color(k.c.text_muted),
    );
    let language_labels: Vec<_> = LANGUAGES.iter().map(|(_, label)| *label).collect();
    section(
        k,
        t("settings.appearance"),
        vec![
            choice(
                t("settings.theme"),
                SegmentedControl::new(&["System", "Light", "Dark"], Some(theme_index))
                    .key("set-theme")
                    .width(Some(width))
                    .on_pick(|s: &mut State, i: usize, _: &mut Tx| {
                        s.s_theme = match i {
                            0 => ThemePref::System,
                            1 => ThemePref::Light,
                            _ => ThemePref::Dark,
                        }
                    })
                    .build(k),
            ),
            choice(t("settings.accent"), accents),
            settings_section_divider(k),
            choice(
                t("settings.font_family"),
                SegmentedControl::new(FONT_FAMILIES, Some(state.s_ui_font_idx.min(2)))
                    .key("set-ui-font")
                    .width(Some(width))
                    .on_pick(|s: &mut State, i: usize, _: &mut Tx| s.s_ui_font_idx = i.min(2))
                    .build(k),
            ),
            choice(
                t("settings.font_size"),
                SegmentedControl::new(
                    &["90%", "100%", "110%", "125%"],
                    Some(state.s_ui_scale_idx.min(3)),
                )
                .key("set-ui-scale")
                .width(Some(width))
                .on_pick(|s: &mut State, i: usize, _: &mut Tx| s.s_ui_scale_idx = i.min(3))
                .build(k),
            ),
            choice(
                t("settings.language"),
                SegmentedControl::new(&language_labels, Some(state.s_ui_language_idx.min(1)))
                    .key("set-ui-language")
                    .width(Some(width))
                    .on_pick(|s: &mut State, i: usize, _: &mut Tx| s.s_ui_language_idx = i.min(1))
                    .build(k),
            ),
            settings_section_divider(k),
            toggle_row(
                k,
                state.s_ui_double_click,
                t("settings.double_click"),
                t("settings.double_click_hint"),
                |s| s.s_ui_double_click = !s.s_ui_double_click,
                "set-ui-double-click",
            ),
        ],
    )
}

fn core(state: &State, k: &Kit) -> El {
    let cores = &state.snapshot.cores;
    let mixed_port_text = match state.s_mixed_port.text.trim() {
        "" => "—".to_owned(),
        v => format!("127.0.0.1:{v}"),
    };
    let api_port_text = match state.s_api_port.text.trim() {
        "" => "—".to_owned(),
        v => format!("API {v}"),
    };
    let mixed_hint = format!("{mixed_port_text} · {api_port_text}");
    section(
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
    )
}

fn core_mapping(state: &State, k: &Kit) -> El {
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
        text("Auto prefers sing-box when supported and falls back to Xray.")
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
                        .width(Some(320.0))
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
    section(k, t("settings.core_mapping"), mapping_children)
}

fn templates(state: &State, k: &Kit) -> El {
    let template_error = state.s_errors.template.clone();
    section(
        k,
        t("settings.templates"),
        vec![
            form_field_wide(
                k,
                "sing-box template JSON",
                template_error.clone().filter(|e| !e.starts_with("Xray")),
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
                template_error.filter(|e| e.starts_with("Xray")),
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
    )
}

fn testing(state: &State, k: &Kit) -> El {
    let preset_idx = state.test_preset_index();
    section(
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
                            text("Sets timeouts, file size and concurrency.")
                                .font(theme::sans(11.0, 440.0))
                                .color(k.c.text_muted)
                                .wrap(),
                        ),
                )
                .child(
                    SegmentedControl::new(&["Fast", "Balanced", "Thorough"], Some(preset_idx))
                        .key("set-test-preset")
                        .width(Some(352.0))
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
                .child(el().grow(1.).min_w(0.).child(form_field_wide(
                    k,
                    "Timeout (ms)",
                    state.s_errors.timeout.clone(),
                    TextInput::new(&state.s_timeout)
                        .width(None)
                        .label("Test timeout in milliseconds")
                        .invalid(state.s_errors.timeout.is_some())
                        .on_edit(|s: &mut State| &mut s.s_timeout)
                        .build(k)
                        .key("set-timeout"),
                )))
                .child(el().grow(1.).min_w(0.).child(form_field_wide(
                    k,
                    "Speed timeout (ms)",
                    state.s_errors.speed_timeout.clone(),
                    TextInput::new(&state.s_speed_timeout)
                        .width(None)
                        .label("Speed test timeout in milliseconds")
                        .invalid(state.s_errors.speed_timeout.is_some())
                        .on_edit(|s: &mut State| &mut s.s_speed_timeout)
                        .build(k)
                        .key("set-speed-timeout"),
                )))
                .child(el().grow(1.).min_w(0.).child(form_field_wide(
                    k,
                    "Page size (KB)",
                    state.s_errors.speed_page_size.clone(),
                    TextInput::new(&state.s_speed_page_size)
                        .width(None)
                        .label("Speed test page size in kilobytes")
                        .invalid(state.s_errors.speed_page_size.is_some())
                        .on_edit(|s: &mut State| &mut s.s_speed_page_size)
                        .build(k)
                        .key("set-speed-page-size"),
                ))),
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
                .child(el().grow(1.).min_w(0.).child(form_field_wide(
                    k,
                    "Mixed concurrency",
                    state.s_errors.mixed_concurrency.clone(),
                    TextInput::new(&state.s_mixed_concurrency)
                        .width(None)
                        .label("Mixed multi-test concurrency")
                        .invalid(state.s_errors.mixed_concurrency.is_some())
                        .on_edit(|s: &mut State| &mut s.s_mixed_concurrency)
                        .build(k)
                        .key("set-mixed-concurrency"),
                )))
                .child(el().grow(1.).min_w(0.).child(form_field_wide(
                    k,
                    "Real concurrency",
                    state.s_errors.real_concurrency.clone(),
                    TextInput::new(&state.s_real_concurrency)
                        .width(None)
                        .label("Real-delay test concurrency")
                        .invalid(state.s_errors.real_concurrency.is_some())
                        .on_edit(|s: &mut State| &mut s.s_real_concurrency)
                        .build(k)
                        .key("set-real-concurrency"),
                )))
                .child(el().grow(1.).min_w(0.).child(form_field_wide(
                    k,
                    "TCP concurrency",
                    state.s_errors.tcp_concurrency.clone(),
                    TextInput::new(&state.s_tcp_concurrency)
                        .width(None)
                        .label("TCP test concurrency")
                        .invalid(state.s_errors.tcp_concurrency.is_some())
                        .on_edit(|s: &mut State| &mut s.s_tcp_concurrency)
                        .build(k)
                        .key("set-tcp-concurrency"),
                ))),
            text("Real-delay tests use the Fast real ping URL when set (otherwise Test URL); speed and UDP tests spawn isolated transient cores per profile so the live connection is never disturbed. Timeouts accept 500–60000 ms, page size 1–65536 KB, concurrency 1–128 workers.")
                .font(theme::sans(11.5, 440.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
        ],
    )
}

fn subscriptions(state: &State, k: &Kit) -> El {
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
            toggle_row(
                k,
                state.s_sub_update_use_proxy,
                "Update subscriptions via local proxy",
                "Fetch subscription updates through the running local mixed proxy; fails cleanly when disconnected.",
                |s| s.s_sub_update_use_proxy = !s.s_sub_update_use_proxy,
                "set-update-use-proxy",
            ),
            col()
                .w_full()
                .gap(5.0)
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
                .child(col().w_full().gap(4.0).children(group_checks)),
            toggle_row(
                k,
                state.s_auto_test_after_update,
                "Auto-test after subscription update",
                "Run a TCP latency test on new connections right after a subscription refreshes.",
                |s| s.s_auto_test_after_update = !s.s_auto_test_after_update,
                "set-auto-test-update",
            ),
            toggle_row(
                k,
                state.s_auto_remove_invalid,
                "Auto-remove invalid connections",
                "After any latency, speed or UDP test batch, delete connections whose result failed.",
                |s| s.s_auto_remove_invalid = !s.s_auto_remove_invalid,
                "set-auto-remove-invalid",
            ),
            toggle_row(
                k,
                state.s_auto_sort_after_test,
                "Auto-sort after test",
                "Sort each group by latency result (fastest first) when a test batch finishes.",
                |s| s.s_auto_sort_after_test = !s.s_auto_sort_after_test,
                "set-auto-sort-after-test",
            ),
            toggle_row(
                k,
                state.s_remove_invalid_from_results,
                "Remove invalid from results",
                "Clear failed entries from latency/speed/UDP result columns after a test batch.",
                |s| s.s_remove_invalid_from_results = !s.s_remove_invalid_from_results,
                "set-remove-invalid-results",
            ),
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
            text("Use 0 to disable automatic updates or choose 1–168 hours. Use {0} for the subscription URL.")
                .font(theme::sans(11.5, 440.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
        ],
    );

    stacked(k, subscriptions, workflow)
}

fn network(state: &State, k: &Kit) -> El {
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
                            text("Choose which traffic uses the proxy.")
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
                            text("Configure resolvers, hosts and FakeIP.")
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
            toggle_row(
                k,
                state.s_bypass_lan,
                "Bypass LAN and loopback",
                "Connect directly to local addresses.",
                |s| s.s_bypass_lan = !s.s_bypass_lan,
                "set-bypass-lan",
            ),
            toggle_row(
                k,
                state.s_system_proxy,
                "Set system proxy",
                "Use Bifrost for desktop applications while connected.",
                |s| s.s_system_proxy = !s.s_system_proxy,
                "set-system-proxy",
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
                            text(if state.snapshot.settings.tun.enabled {
                                "TUN, system proxy, startup & tray · TUN enabled"
                            } else {
                                "TUN, system proxy, startup & tray"
                            })
                            .font(theme::sans(12.5, 520.0))
                            .color(k.c.text_base),
                        )
                        .child(
                            text("Manage the virtual interface and desktop integration.")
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
    let sniff_children = vec![
        row()
            .w_full()
            .gap(12.0)
            .items_start()
            .child(el().grow(1.0).min_w(0.0).child(toggle_row(
                k,
                tuning.sniffing_enabled,
                "Sniff traffic",
                "Identify HTTP/TLS/QUIC traffic for domain rules.",
                |s| s.s_tuning.sniffing_enabled = !s.s_tuning.sniffing_enabled,
                "set-sniff-enabled",
            )))
            .child(el().grow(1.0).min_w(0.0).child(toggle_row(
                k,
                tuning.sniffing_route_only,
                "Route only",
                "Use sniffed domains for routing only (Xray).",
                |s| s.s_tuning.sniffing_route_only = !s.s_tuning.sniffing_route_only,
                "set-sniff-route-only",
            ))),
        form_field_wide(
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
        ),
        row()
            .w_full()
            .gap(12.0)
            .items_start()
            .child(el().grow(1.0).min_w(0.0).child(toggle_row(
                k,
                tuning.ipv6_enabled,
                "Enable IPv6",
                "Allow IPv6 lookups and destinations; off prefers IPv4.",
                |s| s.s_tuning.ipv6_enabled = !s.s_tuning.ipv6_enabled,
                "set-ipv6-enabled",
            )))
            .child(el().grow(1.0).min_w(0.0).child(toggle_row(
                k,
                tuning.cache_file_enabled,
                "sing-box cache file",
                "Persist sing-box rule-set and selection cache.",
                |s| s.s_tuning.cache_file_enabled = !s.s_tuning.cache_file_enabled,
                "set-cache-file",
            ))),
        toggle_row(
            k,
            tuning.pre_resolve_domains,
            "Pre-resolve server domains",
            "Resolve imported server domains to IPs, keeping the domain for SNI and Host.",
            |s| s.s_tuning.pre_resolve_domains = !s.s_tuning.pre_resolve_domains,
            "set-pre-resolve",
        ),
    ];
    let sniffing_section = section(k, "Sniffing & resolution", sniff_children);

    stacked(k, network, sniffing_section)
}

fn transport(state: &State, k: &Kit) -> El {
    let tuning = &state.s_tuning;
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
    // Keep disabled features quiet, but always expose invalid fields after Save.
    let show_errors = state.s_errors.transport.is_some();
    let mut features = vec![toggle_row(
        k,
        tuning.mux_enabled,
        "Enable multiplexing",
        "Share a connection across multiple streams.",
        |s| s.s_tuning.mux_enabled = !s.s_tuning.mux_enabled,
        "set-mux-enabled",
    )];
    if tuning.mux_enabled || show_errors {
        features.extend([
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .child(
                    el().grow(1.0).min_w(0.0).child(form_field_wide(
                        k,
                        "Xray concurrency",
                        None,
                        TextInput::new(&tuning.mux_xray_concurrency)
                            .width(None)
                            .label("Xray mux concurrency")
                            .on_edit(|s: &mut State| &mut s.s_tuning.mux_xray_concurrency)
                            .build(k)
                            .key("set-mux-xray-concurrency"),
                    )),
                )
                .child(
                    el().grow(1.0).min_w(0.0).child(form_field_wide(
                        k,
                        "XUDP concurrency",
                        None,
                        TextInput::new(&tuning.mux_xray_xudp_concurrency)
                            .width(None)
                            .label("Xray XUDP concurrency")
                            .on_edit(|s: &mut State| &mut s.s_tuning.mux_xray_xudp_concurrency)
                            .build(k)
                            .key("set-mux-xray-xudp"),
                    )),
                )
                .child(
                    col()
                        .w(248.0)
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
                                .width(Some(248.0))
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
                        .w(248.0)
                        .min_w(0.0)
                        .gap(5.0)
                        .child(
                            text("sing-box protocol")
                                .font(theme::sans(12.0, 520.0))
                                .color(k.c.text_base),
                        )
                        .child(
                            SegmentedControl::new(
                                &["smux", "h2mux", "yamux"],
                                Some(sbox_proto_index),
                            )
                            .key("set-mux-sbox-protocol")
                            .width(Some(248.0))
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
                .child(
                    el().grow(1.0).min_w(0.0).child(form_field_wide(
                        k,
                        "Max connections",
                        None,
                        TextInput::new(&tuning.mux_sbox_max_connections)
                            .width(None)
                            .label("sing-box max connections")
                            .on_edit(|s: &mut State| &mut s.s_tuning.mux_sbox_max_connections)
                            .build(k)
                            .key("set-mux-sbox-max-connections"),
                    )),
                )
                .child(col().grow(1.0).min_w(0.0).pt(22.0).child(toggle_row(
                    k,
                    tuning.mux_sbox_padding,
                    "Padding",
                    "",
                    |s| s.s_tuning.mux_sbox_padding = !s.s_tuning.mux_sbox_padding,
                    "set-mux-sbox-padding",
                ))),
        ]);
    }
    features.push(toggle_row(
        k,
        tuning.fragment_enabled,
        "Enable TLS fragmentation",
        "Split TLS handshakes into smaller packets.",
        |s| s.s_tuning.fragment_enabled = !s.s_tuning.fragment_enabled,
        "set-fragment-enabled",
    ));
    if tuning.fragment_enabled || show_errors {
        features.extend([
            toggle_row(
                k, tuning.fragment_final_split, "Final-fragment split",
                "Also fragment the final leg (Xray extra freedom outbound; sing-box route-options).",
                |s| {
                    s.s_tuning.fragment_final_split = !s.s_tuning.fragment_final_split
                },
                "set-fragment-final-split",
            ),
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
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
                .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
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
                .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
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
                .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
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
        ]);
    }
    let mux_fragment = section(k, "Multiplexing and TLS", features);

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
                .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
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
                .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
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
                .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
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
                .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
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
                .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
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
                .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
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
                .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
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
                .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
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
                .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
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
            toggle_row(
                k, tuning.grpc_permit, "Permit without stream",
                "Allow the gRPC client to keep the connection alive without active streams.",
                |s| {
                    s.s_tuning.grpc_permit = !s.s_tuning.grpc_permit
                },
                "set-grpc-permit",
            ),
            tuning_subhead(k, "HAPPY EYEBALLS"),
            toggle_row(
                k, tuning.happy_enabled, "Enable Happy Eyeballs",
                "Xray sockopt happyEyeballs (with UseIP); sing-box hybrid network strategy.",
                |s| {
                    s.s_tuning.happy_enabled = !s.s_tuning.happy_enabled
                },
                "set-happy-enabled",
            ),
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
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
                .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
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
                .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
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
            toggle_row(
                k, tuning.happy_prioritize_ipv6, "Prioritize IPv6",
                "Start with IPv6 candidates first (Xray).",
                |s| {
                    s.s_tuning.happy_prioritize_ipv6 = !s.s_tuning.happy_prioritize_ipv6
                },
                "set-happy-ipv6",
            ),
            tuning_subhead(k, "HYSTERIA2"),
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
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
                .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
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
                .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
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
                .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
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
                .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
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
                .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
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
                .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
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

    stacked(k, mux_fragment, dialing)
}

fn data(state: &State, k: &Kit) -> El {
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
            toggle_row(
                k, state.s_keep_older, "Keep older entries when deduplicating",
                "Turn off to prefer the newest entry.",
                |s| s.s_keep_older = !s.s_keep_older,
                "set-keep-older",
            ),
            toggle_row(
                k, state.s_stats_enabled, "Enable per-profile traffic statistics",
                "Track daily and total traffic per server.",
                |s| s.s_stats_enabled = !s.s_stats_enabled,
                "set-stats-enabled",
            ),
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

    stacked(k, servers_stats, data)
}

fn logging(state: &State, k: &Kit) -> El {
    let log_level_index = state.log_level_index();
    section(
        k,
        t("settings.logging"),
        vec![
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
                    .width(Some(384.0))
                    .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| s.set_log_level_index(i))
                    .build(k),
                ),
            toggle_row(
                k,
                state.s_log_to_file,
                t("settings.log_to_file"),
                t("settings.log_to_file_desc"),
                |s| s.s_log_to_file = !s.s_log_to_file,
                "set-log-to-file",
            ),
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    text(format!(
                        "Core log: {}",
                        display_path(&state.config_dir.join("logs/core.log"))
                    ))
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
    )
}

fn tools(_state: &State, k: &Kit) -> El {
    section(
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
                            text("App and proxy cores".to_owned())
                                .font(theme::sans(12.5, 520.0))
                                .color(k.c.text_base),
                        )
                        .child(
                            text("Manage installed versions and automatic updates.")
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
                            text("Set in-app and system-wide key bindings.")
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
    )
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

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Cx, Env, Runtime};

    fn view(s: &State, _: &mut Cx<State>) -> El {
        let k = theme::kit_for(true, "");
        let mut layer = vec![];
        settings_dialog(s, &k, &mut layer);
        rune_kit::root(col().w_full().h_full(), layer)
    }

    fn settle(rt: &mut Runtime<State>) {
        rt.frame(0.);
        rt.settle_all();
        rt.frame(1. / 60.);
    }

    #[test]
    fn settings_pages_preserve_drafts_and_return_to_invalid_input() {
        let mut s = State::new();
        s.demo = true;
        s.load_demo_data(true);
        s.open_settings();
        let mut rt = Runtime::new(s, view, (980., 640.), Env::new(true, 1.));
        settle(&mut rt);
        let save = rt.presented("settings-save").unwrap().0;
        rt.click("settings-page-1");
        settle(&mut rt);
        assert!(rt.presented("set-mixed-port").is_some());
        rt.update(|s, _| s.s_mixed_port = rune::TextEdit::new("0"));
        rt.click("settings-page-5");
        settle(&mut rt);
        assert_eq!(rt.presented("settings-save").unwrap().0, save);
        assert!(rt.presented("set-mixed-port").is_none());
        rt.click("settings-save");
        settle(&mut rt);
        assert!(rt.presented("set-mixed-port").is_some());
        assert!(rt.state.s_errors.mixed_port.is_some());
    }
}
