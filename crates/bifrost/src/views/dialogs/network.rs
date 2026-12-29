use super::*;

// ---------------------------------------------------------------------------
// Routing rules modal
// ---------------------------------------------------------------------------

pub(super) fn routing_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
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

pub(super) fn dns_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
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

pub(super) fn integration_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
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

    let integration_idx = match d.tun_integration.as_str() {"linux_helper"=>2,"xray_route_only"=>1,_=>0};
    let modes:&[&str]=if cfg!(target_os="linux"){&["Native","Route only","TUN helper"]}else{&["sing-box TUN","Xray route-only"]};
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
                SegmentedControl::new(modes, Some(integration_idx))
                    .key("int-tun-integration")
                    .width(Some(300.0))
                    .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| {
                        s.integration_draft.tun_integration = if i==2 { "linux_helper".into() } else if i == 1 {
                            "xray_route_only".to_string()
                        } else {
                            "singbox".to_string()
                        };
                    })
                    .build(k),
            )
            .child(
                text(if cfg!(target_os="linux") {"TUN helper uses polkit and system sing-box. Install /usr/libexec/bifrost-tun and /usr/bin/sing-box first. Native and route-only modes need a core with network privileges."} else {"Native TUN uses sing-box. Route-only forwards through a companion sing-box to either core."})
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
