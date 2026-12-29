use super::settings::{preferences_body, toggle_row};
use super::*;

/// Save errors remain in view even when a different category is selected.
fn feedback(k: &Kit, error: Option<&str>, status: Option<&str>) -> El {
    let area = el().grow(1.).min_w(0.);
    if let Some(message) = error {
        area.child(error_line(k, message))
    } else if let Some(message) = status {
        area.child(
            text(message.to_owned())
                .font(theme::sans(11.5, 460.))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
        )
    } else {
        area
    }
}

pub(super) fn routing_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let d = &state.routing_draft;
    let labels = ["Rules", "Defaults", "Geo sources", "Import & export"];
    let page = state.preferences_page.min(labels.len() - 1);
    let tabs = SegmentedControl::new(&labels, Some(page))
        .width(None)
        .key("routing-tabs")
        .segment_key(0, "routing-page-0")
        .segment_key(1, "routing-page-1")
        .segment_key(2, "routing-page-2")
        .segment_key(3, "routing-page-3")
        .label("Routing options")
        .on_pick(|s: &mut State, i, _: &mut Tx| s.preferences_page = i)
        .build(k);
    let pane = if page == 0 {
        routing_rules(state, k)
    } else {
        let options = match page {
            1 => routing_defaults(state, k),
            2 => routing_geo(state, k),
            _ => routing_io(state, k),
        };
        col()
            .key(format!("routing-panel-{page}"))
            .w_full()
            .grow(1.)
            .shrink()
            .min_h(0.)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .scroll_edge_fade(8.)
            .child(col().w_full().pr(10.).pb(14.).child(options))
    };
    let body = col()
        .w_full()
        .grow(1.)
        .shrink()
        .min_h(0.)
        .gap(18.)
        .child(tabs)
        .child(pane);

    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(feedback(k, d.error.as_deref(), d.status.as_deref()))
        .child(cancel_button(k, "routing-cancel"))
        .child(
            primary_button(k, t("common.save"))
                .key("routing-save")
                .on_press(|s: &mut State| {
                    s.routing_save();
                }),
        );

    Dialog::new("dlg-routing", "Routing")
        .content_key("dlg-routing")
        .open(true)
        .width(868.0)
        .height(640.0)
        .body_padded(true)
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| s.close_dialog())
        .build(k, layer);
}

fn routing_rules(state: &State, k: &Kit) -> El {
    let d = &state.routing_draft;
    let mut left = col().w(232.).h_full().gap(10.);
    left = left.child(
        row()
            .w_full()
            .items_center()
            .gap(8.0)
            .child(
                text(format!("Rules ({})", d.rules.len()))
                    .font(theme::sans(13., 560.))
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
            text("Create a rule or choose a preset in Import & export.")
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
            rule.remark.trim().to_owned()
        };
        let summary = rule.summary();
        let row_el = row()
            .key(format!("r-rule-{idx}"))
            .role("button")
            .a11y_selected(selected)
            .focus_ring(1.5, -1.5, k.c.border_focus)
            .label(format!("{title}, {summary}"))
            .help(summary.clone())
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .w_full()
            .gap(6.0)
            .items_center()
            .px(8.0)
            .py(6.0)
            .radius(6.0)
            .fill(if selected {
                k.c.layer_02
            } else {
                rune::Color::TRANSPARENT
            })
            .hover_fill(k.c.hover)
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
    left = left.child(
        col()
            .w_full()
            .grow(1.)
            .min_h(0.)
            .shrink()
            .key("routing-rule-list")
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(list),
    );
    let editing_label = if d.editing_new {
        "New rule".to_string()
    } else if let Some(idx) = d.selected {
        format!("Rule {}", idx + 1)
    } else {
        "Rule editor".to_string()
    };
    let field = |label: &str, control: El| form_field_wide(k, label, None, control);
    let input = |edit: &rune::TextEdit,
                 label: &'static str,
                 key: &'static str,
                 ph: &'static str,
                 map: fn(&mut State) -> &mut rune::TextEdit|
     -> El { input_el(k, edit, label, key, ph, map) };

    let toolbar = row()
        .w_full()
        .gap(6.)
        .items_center()
        .child(
            text(editing_label)
                .font(theme::sans(13., 560.))
                .color(k.c.text_base)
                .grow(1.),
        )
        .child(
            Switch::new(d.enabled)
                .label("Enabled")
                .on_toggle(|s: &mut State| s.routing_draft.enabled = !s.routing_draft.enabled)
                .build(k)
                .key("r-enabled"),
        )
        .child(widgets::vsep(k, 16.))
        .child(
            Button::new("Apply rule")
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut State| s.routing_apply())
                .build(k)
                .key("routing-apply-rule"),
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
        );
    let form = col().w_full().gap(14.).pr(8.).pb(16.).children(vec![
        row()
            .w_full()
            .gap(8.0)
            .items_start()
            .child(el().grow(1.0).min_w(0.0).child(field(
                "Remark",
                input(
                    &d.remark,
                    "Rule remark",
                    "r-remark",
                    "e.g. Direct China sites",
                    |s| &mut s.routing_draft.remark,
                ),
            )))
            .child(el().grow(1.0).min_w(0.).child(field(
                "Outbound target",
                input(
                    &d.outbound,
                    "Outbound tag",
                    "r-outbound",
                    "proxy / direct / block / profile / group",
                    |s| &mut s.routing_draft.outbound,
                ),
            ))),
        row()
            .w_full()
            .gap(8.0)
            .items_center()
            .child(
                col()
                    .grow(1.)
                    .min_w(0.)
                    .gap(5.0)
                    .child(
                        text("Rule type")
                            .font(theme::sans(11.0, 500.0))
                            .color(k.c.text_muted),
                    )
                    .child(
                        SegmentedControl::new(&["Routing", "DNS", "All"], Some(d.rule_type_idx))
                            .key("r-rule-type")
                            .width(None)
                            .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                                s.routing_draft.rule_type_idx = i;
                            })
                            .build(k),
                    ),
            )
            .child(
                col()
                    .grow(1.)
                    .min_w(0.)
                    .gap(5.0)
                    .child(
                        text("Network")
                            .font(theme::sans(11.0, 500.0))
                            .color(k.c.text_muted),
                    )
                    .child(
                        SegmentedControl::new(&["Any", "TCP", "UDP", "Both"], Some(d.network_idx))
                            .key("r-network")
                            .width(None)
                            .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                                s.routing_draft.network_idx = i;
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
                    .grow(1.)
                    .min_w(0.)
                    .gap(10.)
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
                col()
                    .grow(1.)
                    .min_w(0.)
                    .gap(10.)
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
                col()
                    .grow(1.)
                    .min_w(0.)
                    .gap(10.)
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
                        input(&d.geoip, "GeoIP names", "r-geoip", "cn, private", |s| {
                            &mut s.routing_draft.geoip
                        }),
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
                col()
                    .grow(1.)
                    .min_w(0.)
                    .gap(10.)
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
            .child(col().grow(1.).min_w(0.).gap(10.).child(field(
                "Inbound tags",
                input(
                    &d.inbound_tags,
                    "Inbound tags",
                    "r-inbound-tags",
                    "socks, socks2, socks3, tun",
                    |s| &mut s.routing_draft.inbound_tags,
                ),
            )))
            .child(col().grow(1.).min_w(0.).gap(10.).child(field(
                "Process names",
                input(
                    &d.process_name,
                    "Process names",
                    "r-process-name",
                    "curl, firefox (sing-box)",
                    |s| &mut s.routing_draft.process_name,
                ),
            ))),
        text("All filled fields must match. Comma-separated values in a field are alternatives.")
            .font(theme::sans(10.8, 440.0))
            .color(k.c.text_faint)
            .w_full()
            .wrap(),
    ]);
    row()
        .w_full()
        .grow(1.)
        .shrink()
        .min_h(0.)
        .gap(16.)
        .child(left)
        .child(el().w(1.).h_full().fill(k.c.border_weak))
        .child(
            col()
                .h_full()
                .grow(1.)
                .min_w(0.)
                .gap(12.)
                .child(toolbar)
                .child(
                    col()
                        .key(format!("routing-editor-{:?}", d.selected))
                        .scroll(ScrollSpec {
                            stick_bottom: false,
                        })
                        .scroll_edge_fade(8.)
                        .w_full()
                        .grow(1.)
                        .shrink()
                        .min_h(0.)
                        .child(form),
                ),
        )
}

fn routing_defaults(state: &State, k: &Kit) -> El {
    let d = &state.routing_draft;
    let field = |label: &str, control: El| form_field_wide(k, label, None, control);
    let input = |edit: &rune::TextEdit,
                 label: &'static str,
                 key: &'static str,
                 ph: &'static str,
                 map: fn(&mut State) -> &mut rune::TextEdit|
     -> El { input_el(k, edit, label, key, ph, map) };

    let strategy_xray_labels = ["AsIs", "IPIfNonMatch", "IPOnDemand"];
    let strategy_sbox_labels = ["prefer_ipv4", "prefer_ipv6", "ipv4_only", "ipv6_only"];
    let freedom_xray_labels = ["AsIs", "UseIP", "UseIPv4", "UseIPv6"];
    let freedom_sbox_labels = [
        "Auto",
        "prefer_ipv4",
        "prefer_ipv6",
        "ipv4_only",
        "ipv6_only",
    ];
    section(
        k,
        "Default routes and ports",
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
                        .width(Some(620.0))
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
                        .width(Some(620.0))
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
                        .width(Some(620.0))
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
                        .width(Some(620.0))
                        .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                            s.routing_draft.freedom_singbox_idx = i;
                        })
                        .build(k),
                ),
        ],
    )
}

fn routing_geo(state: &State, k: &Kit) -> El {
    let d = &state.routing_draft;
    let field = |label: &str, control: El| form_field_wide(k, label, None, control);
    let input = |edit: &rune::TextEdit,
                 label: &'static str,
                 key: &'static str,
                 ph: &'static str,
                 map: fn(&mut State) -> &mut rune::TextEdit|
     -> El { input_el(k, edit, label, key, ph, map) };

    let last_geo = state
        .snapshot
        .settings
        .routing
        .last_geo_update
        .map(|ts| format!("Last updated {}", ts))
        .unwrap_or_else(|| "Never updated".to_string());

    section(
        k,
        "Geo sources and rule sets",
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
    )
}

fn routing_io(state: &State, k: &Kit) -> El {
    let d = &state.routing_draft;
    let preset_labels: Vec<&str> = RoutingPreset::ALL.iter().map(|p| p.label()).collect();
    let preset = section(
        k,
        "Regional preset",
        vec![
            SegmentedControl::new(&preset_labels, Some(d.preset_idx))
                .key("routing-preset")
                .width(Some(470.0))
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
    );
    let import = section(
        k,
        "Import rules",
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
    );
    let export = section(
        k,
        "Export rules",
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
    );
    col()
        .w_full()
        .gap(20.)
        .child(preset)
        .child(settings_section_divider(k))
        .child(import)
        .child(settings_section_divider(k))
        .child(export)
}

pub(super) fn dns_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let d = &state.dns_draft;
    let pages = [
        ("Resolvers", &ic::GLOBE),
        ("DNS rules", &ic::ROUTE),
        ("FakeIP", &ic::SERVER),
        ("Queries", &ic::SEARCH),
        ("Advanced", &ic::EDIT),
    ];
    let selected = state.preferences_page.min(pages.len() - 1);
    let content = match selected {
        1 => dns_rules(state, k),
        2 => dns_fakeip(state, k),
        3 => dns_queries(state, k),
        4 => dns_advanced(state, k),
        _ => dns_resolvers(state, k),
    };
    let body = preferences_body(k, "dns", &pages, selected, content);

    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(feedback(k, d.error.as_deref(), d.status.as_deref()))
        .child(cancel_button(k, "dns-cancel"))
        .child(
            primary_button(k, t("common.save"))
                .key("dns-save")
                .on_press(|s: &mut State| {
                    s.dns_save();
                }),
        );

    Dialog::new("dlg-dns", "DNS")
        .content_key("dlg-dns")
        .open(true)
        .width(868.0)
        .height(640.0)
        .body_padded(true)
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

fn dns_rules(state: &State, k: &Kit) -> El {
    let d = &state.dns_draft;
    let dns_rule_count = d
        .rules
        .iter()
        .filter(|r| matches!(r.rule_type, RuleType::Dns | RuleType::All))
        .count();
    let mut left = col().w_full().gap(12.);
    left = left.child(
        row()
            .w_full()
            .items_center()
            .gap(6.0)
            .child(
                text(format!("DNS rules ({dns_rule_count})"))
                    .font(theme::sans(14., 600.))
                    .color(k.c.text_faint)
                    .grow(1.0),
            )
            .child(
                Button::new("+ New")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut State| {
                        s.preferences_page = 0;
                        s.dns_open_routing(true);
                    })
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
            rule.remark.trim().to_owned()
        };
        let summary = rule.summary();
        list = list.child(
            row()
                .key(format!("dns-rule-{idx}"))
                .role("button")
                .label(format!("{title}, {summary}"))
                .help(summary.clone())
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
                    Button::new("Delete")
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
            .on_press(|s: &mut State| {
                s.preferences_page = 0;
                s.dns_open_routing(false);
            })
            .build(k)
            .key("dns-open-routing"),
    );
    left = left.child(
        text("DNS rules affect name resolution. Rules marked All also apply to routing.")
            .font(theme::sans(10.8, 440.0))
            .color(k.c.text_faint)
            .w_full()
            .wrap(),
    );

    left
}

fn dns_resolvers(state: &State, k: &Kit) -> El {
    let d = &state.dns_draft;
    let field = |label: &str, control: El| form_field_wide(k, label, None, control);
    let input = |edit: &rune::TextEdit,
                 label: &'static str,
                 key: &'static str,
                 ph: &'static str,
                 map: fn(&mut State) -> &mut rune::TextEdit|
     -> El { input_el(k, edit, label, key, ph, map) };

    section(
        k,
        "Resolvers",
        vec![
            row()
                .w_full()
                .gap(12.0)
                .items_center()
                .child(el().grow(1.0).min_w(0.0).child(toggle_row(
                    k,
                    d.enabled,
                    "Custom DNS",
                    "",
                    |s| s.dns_draft.enabled = !s.dns_draft.enabled,
                    "dns-enabled",
                )))
                .child(el().grow(1.0).min_w(0.0).child(toggle_row(
                    k,
                    d.happy_eyeballs,
                    "Happy Eyeballs",
                    "",
                    |s| s.dns_draft.happy_eyeballs = !s.dns_draft.happy_eyeballs,
                    "dns-happy-eyeballs",
                ))),
            text("Turn on custom DNS to override system resolvers for sing-box and Xray.")
                .font(theme::sans(11.0, 440.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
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
                .child(el().grow(1.0).min_w(0.0).child(toggle_row(
                    k,
                    d.use_system_hosts,
                    "Use system hosts",
                    "",
                    |s| s.dns_draft.use_system_hosts = !s.dns_draft.use_system_hosts,
                    "dns-use-system-hosts",
                )))
                .child(el().grow(1.0).min_w(0.0).child(toggle_row(
                    k,
                    d.add_common_hosts,
                    "Add common hosts",
                    "",
                    |s| s.dns_draft.add_common_hosts = !s.dns_draft.add_common_hosts,
                    "dns-add-common-hosts",
                ))),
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
    )
}

fn dns_fakeip(state: &State, k: &Kit) -> El {
    let d = &state.dns_draft;
    let field = |label: &str, control: El| form_field_wide(k, label, None, control);
    let input = |edit: &rune::TextEdit,
                 label: &'static str,
                 key: &'static str,
                 ph: &'static str,
                 map: fn(&mut State) -> &mut rune::TextEdit|
     -> El { input_el(k, edit, label, key, ph, map) };

    section(
        k,
        "FakeIP",
        vec![
            row()
                .w_full()
                .gap(12.0)
                .items_center()
                .child(el().grow(1.0).min_w(0.0).child(toggle_row(
                    k,
                    d.fakeip_enabled,
                    "Enable FakeIP",
                    "",
                    |s| s.dns_draft.fakeip_enabled = !s.dns_draft.fakeip_enabled,
                    "dns-fakeip",
                )))
                .child(el().grow(1.0).min_w(0.0).child(toggle_row(
                    k,
                    d.fakeip_global,
                    "Global FakeIP",
                    "",
                    |s| s.dns_draft.fakeip_global = !s.dns_draft.fakeip_global,
                    "dns-fakeip-global",
                ))),
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .child(el().grow(1.0).min_w(0.0).child(field(
                    "IPv4 range",
                    input(
                        &d.fakeip_ipv4_range,
                        "FakeIP IPv4 range",
                        "dns-fakeip-ipv4",
                        "198.18.0.0/15",
                        |s| &mut s.dns_draft.fakeip_ipv4_range,
                    ),
                )))
                .child(el().grow(1.0).min_w(0.0).child(field(
                    "IPv6 range",
                    input(
                        &d.fakeip_ipv6_range,
                        "FakeIP IPv6 range",
                        "dns-fakeip-ipv6-range",
                        "fc00::/18",
                        |s| &mut s.dns_draft.fakeip_ipv6_range,
                    ),
                )))
                .child(el().pt(20.0).shrink().child(toggle_row(
                    k,
                    d.fakeip_ipv6_enabled,
                    "IPv6 fake IP",
                    "",
                    |s| s.dns_draft.fakeip_ipv6_enabled = !s.dns_draft.fakeip_ipv6_enabled,
                    "dns-fakeip-ipv6",
                ))),
            form_field_wide(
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
            text("Global mode applies to all domains. Blocking AAAA disables IPv6 FakeIP.")
                .font(theme::sans(10.8, 440.0))
                .color(k.c.text_faint)
                .w_full()
                .wrap(),
        ],
    )
}

fn dns_queries(state: &State, k: &Kit) -> El {
    let d = &state.dns_draft;
    section(
        k,
        "DNS queries",
        vec![
            row()
                .w_full()
                .gap(12.0)
                .items_center()
                .child(el().grow(1.0).min_w(0.0).child(toggle_row(
                    k,
                    d.block_aaaa,
                    "Block AAAA",
                    "",
                    |s| s.dns_draft.block_aaaa = !s.dns_draft.block_aaaa,
                    "dns-block-aaaa",
                )))
                .child(el().grow(1.0).min_w(0.0).child(toggle_row(
                    k,
                    d.block_binding_query,
                    "Block binding query",
                    "",
                    |s| s.dns_draft.block_binding_query = !s.dns_draft.block_binding_query,
                    "dns-block-binding",
                ))),
            row()
                .w_full()
                .gap(12.0)
                .items_center()
                .child(el().grow(1.0).min_w(0.0).child(toggle_row(
                    k,
                    d.block_svcb_https,
                    "Block SVCB / HTTPS",
                    "",
                    |s| s.dns_draft.block_svcb_https = !s.dns_draft.block_svcb_https,
                    "dns-block-svcb",
                )))
                .child(el().grow(1.0).min_w(0.0).child(toggle_row(
                    k,
                    d.serve_stale,
                    "Serve stale",
                    "",
                    |s| s.dns_draft.serve_stale = !s.dns_draft.serve_stale,
                    "dns-serve-stale",
                ))),
            row()
                .w_full()
                .gap(12.0)
                .items_center()
                .child(el().grow(1.0).min_w(0.0).child(toggle_row(
                    k,
                    d.parallel_query,
                    "Parallel query",
                    "",
                    |s| s.dns_draft.parallel_query = !s.dns_draft.parallel_query,
                    "dns-parallel-query",
                ))),
            col()
                .w_full()
                .gap(4.0)
                .child(
                    text("Direct resolution strategy")
                        .font(theme::sans(11.0, 500.0))
                        .color(k.c.text_muted),
                )
                .child(
                    SegmentedControl::new(
                        &["AsIs", "UseIP", "UseIPv4", "UseIPv6"],
                        Some(d.strategy_freedom_idx),
                    )
                    .key("dns-strategy-freedom")
                    .width(Some(420.0))
                    .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                        s.dns_draft.strategy_freedom_idx = i;
                    })
                    .build(k),
                ),
            col()
                .w_full()
                .gap(4.0)
                .child(
                    text("Proxy resolution strategy")
                        .font(theme::sans(11.0, 500.0))
                        .color(k.c.text_muted),
                )
                .child(
                    SegmentedControl::new(
                        &["AsIs", "UseIP", "UseIPv4", "UseIPv6"],
                        Some(d.strategy_proxy_idx),
                    )
                    .key("dns-strategy-proxy")
                    .width(Some(420.0))
                    .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                        s.dns_draft.strategy_proxy_idx = i;
                    })
                    .build(k),
                ),
            col()
                .w_full()
                .gap(4.0)
                .child(
                    text("Proxy dial strategy")
                        .font(theme::sans(11.0, 500.0))
                        .color(k.c.text_muted),
                )
                .child(
                    SegmentedControl::new(
                        &["AsIs", "UseIP", "UseIPv4", "UseIPv6"],
                        Some(d.strategy_proxy_dial_idx),
                    )
                    .key("dns-strategy-proxy-dial")
                    .width(Some(420.0))
                    .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                        s.dns_draft.strategy_proxy_dial_idx = i;
                    })
                    .build(k),
                ),
            text("Blocking AAAA disables IPv6. Serve stale and parallel queries apply to Xray.")
                .font(theme::sans(10.8, 440.0))
                .color(k.c.text_faint)
                .w_full()
                .wrap(),
        ],
    )
}

fn dns_advanced(state: &State, k: &Kit) -> El {
    let d = &state.dns_draft;
    section(
        k,
        "Core overrides",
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
            text("Each JSON object overrides the resolver settings for that core.")
                .font(theme::sans(10.8, 440.0))
                .color(k.c.text_faint)
                .w_full()
                .wrap(),
        ],
    )
}

pub(super) fn integration_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let d = &state.integration_draft;
    let pages = [
        ("TUN interface", &ic::POWER),
        ("Routes & DNS", &ic::ROUTE),
        ("System proxy", &ic::GLOBE),
        ("Proxy backend", &ic::SETTINGS),
        ("Startup & tray", &ic::SUN),
    ];
    let selected = state.preferences_page.min(pages.len() - 1);
    let content = match selected {
        1 => tun_routing(state, k),
        2 => system_proxy(state, k),
        3 => proxy_backend(state, k),
        4 => startup(state, k),
        _ => tun_interface(state, k),
    };
    let body = preferences_body(k, "integration", &pages, selected, content);

    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(feedback(
            k,
            d.error.as_deref(),
            d.status
                .as_deref()
                .or((selected <= 1).then_some("Changes to TUN restart the running core.")),
        ))
        .child(cancel_button(k, "integration-cancel"))
        .child(
            primary_button(k, t("common.save"))
                .key("integration-save")
                .on_press(|s: &mut State| {
                    s.integration_save();
                }),
        );

    Dialog::new("dlg-integration", "TUN & system")
        .content_key("dlg-integration")
        .open(true)
        .width(868.0)
        .height(640.0)
        .body_padded(true)
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| s.close_dialog())
        .build(k, layer);
}

fn tun_interface(state: &State, k: &Kit) -> El {
    let d = &state.integration_draft;
    let field = |label: &str, control: El| form_field_wide(k, label, None, control);
    let input = |edit: &rune::TextEdit,
                 label: &'static str,
                 key: &'static str,
                 ph: &'static str,
                 map: fn(&mut State) -> &mut rune::TextEdit|
     -> El { input_el(k, edit, label, key, ph, map) };

    let integration_idx = match d.tun_integration.as_str() {"linux_helper"=>2,"xray_route_only"=>1,_=>0};
    let modes:&[&str]=if cfg!(target_os="linux"){&["Native","Route only","TUN helper"]}else{&["sing-box TUN","Xray route-only"]};
    let stack_idx = match d.tun_stack.as_str() {
        "gvisor" => 0usize,
        "system" => 1,
        _ => 2,
    };
    section(
        k,
        "TUN interface",
        vec![
            toggle_row(
                k,
                d.tun_enabled,
                "Enable TUN mode",
                "Route system traffic through a virtual network interface.",
                |s| s.integration_draft.tun_enabled = !s.integration_draft.tun_enabled,
                "int-tun-enabled",
            ),
            col()
                .w_full()
                .gap(5.0)
                .child(
                    text("Integration")
                        .font(theme::sans(12.0, 520.0))
                        .color(k.c.text_base),
                )
                .child(
                    SegmentedControl::new(modes, Some(integration_idx))
                        .key("int-tun-integration")
                        .width(Some(360.0))
                        .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                            s.integration_draft.tun_integration = if i == 2 {
                                "linux_helper".into()
                            } else if i == 1 {
                                "xray_route_only".to_string()
                            } else {
                                "singbox".to_string()
                            };
                        })
                        .build(k),
                )
                .child(
                    text(match integration_idx {
                        2 => "Requires polkit, /usr/libexec/bifrost-tun and /usr/bin/sing-box.",
                        1 => "A separate sing-box process routes traffic through either core.",
                        _ => "Native TUN uses sing-box with permission to configure the network.",
                    })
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
                            .width(Some(360.0))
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
                    input(&d.tun_mtu, "TUN MTU", "int-tun-mtu", "9000", |s| {
                        &mut s.integration_draft.tun_mtu
                    }),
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
        ],
    )
}

fn tun_routing(state: &State, k: &Kit) -> El {
    let d = &state.integration_draft;
    let field = |label: &str, control: El| form_field_wide(k, label, None, control);
    let input = |edit: &rune::TextEdit,
                 label: &'static str,
                 key: &'static str,
                 ph: &'static str,
                 map: fn(&mut State) -> &mut rune::TextEdit|
     -> El { input_el(k, edit, label, key, ph, map) };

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
    section(
        k,
        "Routes and DNS",
        vec![
            toggle_row(
                k,
                d.tun_auto_route,
                "Auto route",
                "Install TUN routes automatically.",
                |s| s.integration_draft.tun_auto_route = !s.integration_draft.tun_auto_route,
                "int-tun-auto-route",
            ),
            toggle_row(
                k,
                d.tun_strict_route,
                "Strict route",
                "Prevent leaks outside the TUN.",
                |s| s.integration_draft.tun_strict_route = !s.integration_draft.tun_strict_route,
                "int-tun-strict-route",
            ),
            #[cfg(target_os = "linux")]
            toggle_row(
                k,
                d.tun_auto_redirect,
                "Auto redirect (Linux nftables)",
                "sing-box auto_redirect; needs auto route.",
                |s| s.integration_draft.tun_auto_redirect = !s.integration_draft.tun_auto_redirect,
                "int-tun-auto-redirect",
            ),
            row().w_full().gap(10.0).items_start().child(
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
                        .width(Some(340.0))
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
                            .width(Some(340.0))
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
            toggle_row(
                k,
                d.tun_auto_system_dns,
                "Set system DNS automatically",
                "Use the TUN gateway when gateway mode is active.",
                |s| {
                    s.integration_draft.tun_auto_system_dns =
                        !s.integration_draft.tun_auto_system_dns
                },
                "int-tun-auto-dns",
            ),
            toggle_row(
                k,
                d.tun_platform_http_proxy,
                "Platform HTTP proxy bridge",
                "Forward platform HTTP traffic to the local mixed port.",
                |s| {
                    s.integration_draft.tun_platform_http_proxy =
                        !s.integration_draft.tun_platform_http_proxy
                },
                "int-tun-platform-proxy",
            ),
            field(
                "Included routes (CIDR)",
                input(
                    &d.tun_route_addresses,
                    "TUN route addresses",
                    "int-tun-route-addresses",
                    "0.0.0.0/0, ::/0",
                    |s| &mut s.integration_draft.tun_route_addresses,
                ),
            ),
            field(
                "Excluded routes (CIDR)",
                input(
                    &d.tun_route_exclude,
                    "TUN route exclude addresses",
                    "int-tun-route-exclude",
                    "192.168.0.0/16, 10.0.0.0/8",
                    |s| &mut s.integration_draft.tun_route_exclude,
                ),
            ),
        ],
    )
}

fn system_proxy(state: &State, k: &Kit) -> El {
    let d = &state.integration_draft;
    let field = |label: &str, control: El| form_field_wide(k, label, None, control);
    let input = |edit: &rune::TextEdit,
                 label: &'static str,
                 key: &'static str,
                 ph: &'static str,
                 map: fn(&mut State) -> &mut rune::TextEdit|
     -> El { input_el(k, edit, label, key, ph, map) };

    let sp_mode_idx = match d.sysproxy_mode.as_str() {
        "clear" => 1usize,
        "leave" => 2,
        _ => 0,
    };
    let sp_type_idx = if d.sysproxy_type == "pac" { 1 } else { 0 };
    let mut controls = vec![
            toggle_row(
                k, d.sysproxy_enabled, "System proxy automation",
                "Manage the desktop proxy while connected.",
                |s| {
                    s.integration_draft.sysproxy_enabled =
                        !s.integration_draft.sysproxy_enabled
                },
                "int-sysproxy-enabled",
            ),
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
                        .width(Some(360.0))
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
                    text("Set uses Bifrost while connected. Clear removes the proxy. Leave keeps your settings.")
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
                        .width(Some(360.0))
                        .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                            s.integration_draft.sysproxy_type = if i == 1 {
                                "pac".to_string()
                            } else {
                                "manual".to_string()
                            };
                        })
                        .build(k),
                ),
    ];
    if sp_type_idx == 1 {
        controls.push(field(
            "PAC URL or custom PAC file path",
            input(
                &d.sysproxy_pac,
                "PAC URL or path",
                "int-sysproxy-pac",
                "https://…/proxy.pac or /path/proxy.pac",
                |s| &mut s.integration_draft.sysproxy_pac,
            ),
        ));
    }
    controls.extend([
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
        toggle_row(
            k,
            d.sysproxy_not_proxy_local,
            "Bypass local addresses",
            "Add localhost, loopback and private ranges to the bypass list.",
            |s| {
                s.integration_draft.sysproxy_not_proxy_local =
                    !s.integration_draft.sysproxy_not_proxy_local
            },
            "int-sysproxy-local",
        ),
    ]);
    section(k, "System proxy", controls)
}

fn proxy_backend(state: &State, k: &Kit) -> El {
    let d = &state.integration_draft;
    let field = |label: &str, control: El| form_field_wide(k, label, None, control);
    let input = |edit: &rune::TextEdit,
                 label: &'static str,
                 key: &'static str,
                 ph: &'static str,
                 map: fn(&mut State) -> &mut rune::TextEdit|
     -> El { input_el(k, edit, label, key, ph, map) };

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
    section(
        k,
        "Proxy backend",
        vec![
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
                        .width(Some(360.0))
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
                    .width(Some(560.0))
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
        ],
    )
}

fn startup(state: &State, k: &Kit) -> El {
    let d = &state.integration_draft;
    section(k, "Startup and tray", vec![
            toggle_row(
                k, d.start_on_boot, "Start on boot",
                "Launch Bifrost when you sign in.",
                |s| {
                    s.integration_draft.start_on_boot = !s.integration_draft.start_on_boot
                },
                "int-start-on-boot",
            ),
            toggle_row(
                k, d.tray_enabled, "System tray icon",
                "Control Bifrost from the system tray.",
                |s| {
                    s.integration_draft.tray_enabled = !s.integration_draft.tray_enabled
                },
                "int-tray-enabled",
            ),
            toggle_row(
                k, d.tray_hide_on_close, "Hide to tray on close",
                "Keep the connection active when you close the window.",
                |s| {
                    s.integration_draft.tray_hide_on_close =
                        !s.integration_draft.tray_hide_on_close
                },
                "int-tray-hide-close",
            ),
            toggle_row(
                k, d.tray_auto_hide, "Auto-hide on startup",
                "",
                |s| {
                    s.integration_draft.tray_auto_hide = !s.integration_draft.tray_auto_hide
                },
                "int-tray-auto-hide",
            ),
            #[cfg(target_os = "macos")]
            toggle_row(
                k, d.tray_show_in_dock, "Show in macOS Dock",
                "Off uses menu-bar accessory mode on macOS.",
                |s| {
                    s.integration_draft.tray_show_in_dock =
                        !s.integration_draft.tray_show_in_dock
                },
                "int-tray-dock",
            ),
            toggle_row(
                k, d.tray_single_instance, "Single instance",
                "A second launch brings the open window to the front.",
                |s| {
                    s.integration_draft.tray_single_instance =
                        !s.integration_draft.tray_single_instance
                },
                "int-tray-single",
            ),
            #[cfg(not(target_os="linux"))]
            text("Restart with elevation relaunches Bifrost with administrator rights.")
                .font(theme::sans(11.0, 440.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
            #[cfg(not(target_os="linux"))]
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
            #[cfg(windows)]
            text("UWP loopback exemption uses CheckNetIsolation.exe on Windows and needs administrator rights.")
                .font(theme::sans(11.0, 440.0))
                .color(k.c.text_faint)
                .w_full()
                .wrap(),
    ])
}
