use super::*;

// ---------------------------------------------------------------------------
// 3.10 Log viewer
// ---------------------------------------------------------------------------

pub(super) fn logs_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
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

pub(super) fn clash_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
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

pub(super) fn shortcuts_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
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
