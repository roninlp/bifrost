//! Right-hand inspector: quiet field/value details, latency and connection actions.

use bifrost_core::{EngineStatus, Profile, SpeedState, TlsMode, UdpState};
use rune::{El, ScrollSpec, col, el, icon, row, spacer, text};
use rune_kit::{
    Button, ButtonSkin, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Spinner,
};

use crate::icons as ic;
use crate::state::{DelayView, State};
use crate::theme;
use crate::views::widgets;

pub fn inspector(state: &State, k: &Kit, narrow: bool) -> El {
    match state.selected_profile() {
        Some(p) => inspector_selected(state, p, k, narrow),
        None => inspector_empty(k, narrow),
    }
}

fn inspector_width(narrow: bool) -> f32 {
    if narrow { 250.0 } else { 296.0 }
}

fn inspector_empty(k: &Kit, narrow: bool) -> El {
    col()
        .key("inspector")
        .w(inspector_width(narrow))
        .h_full()
        .shrink()
        .fill(k.c.bg_base)
        .items_center()
        .justify_center()
        .px(24.0)
        .child(
            text("Select a connection to inspect it.")
                .font(theme::sans(12.5, 450.0))
                .color(k.c.text_muted)
                .key("insp-empty-title"),
        )
        .child(el().h(4.0).key("insp-empty-gap"))
        .child(
            text("Double-click a row to connect.")
                .font(theme::sans(11.5, 440.0))
                .color(k.c.text_faint)
                .key("insp-empty-hint"),
        )
}

fn inspector_selected(state: &State, p: &Profile, k: &Kit, narrow: bool) -> El {
    let mut body = col().key("insp-body").w_full().gap(14.0);

    // ---- Heading ---------------------------------------------------------
    let sub_name = state.sub_name(p.sub_id.as_deref());
    body = body.child(
        col()
            .key("insp-heading")
            .w_full()
            .gap(5.0)
            .child(
                text("INSPECTOR")
                    .font(theme::caps(10.0))
                    .color(k.c.text_faint),
            )
            .child(
                row()
                    .gap(6.0)
                    .items_center()
                    .child(
                        text(theme::protocol_tag(p.protocol))
                            .font(theme::mono(9.5, 550.0))
                            .color(k.c.text_muted),
                    )
                    .child(widgets::dot(k.c.text_faint, 2.5))
                    .child(
                        text(sub_name.clone())
                            .font(theme::sans(11.5, 440.0))
                            .color(k.c.text_muted)
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    ),
            )
            .child(
                text(p.display_name().to_owned())
                    .font(theme::sans(15.0, 610.0))
                    .color(k.c.text_base)
                    .w_full()
                    .wrap()
                    .max_lines(2),
            )
            .child(
                row()
                    .gap(6.0)
                    .items_center()
                    .pt(1.0)
                    .child(
                        text(network_long(p))
                            .font(theme::sans(11.5, 450.0))
                            .color(k.c.text_muted),
                    )
                    .child(widgets::dot(k.c.text_faint, 2.5))
                    .child(
                        text(security_long(p.tls))
                            .font(theme::sans(11.5, 440.0))
                            .color(k.c.text_muted),
                    ),
            ),
    );

    // ---- Primary action --------------------------------------------------
    body = body.child(insp_connect_button(state, p, k));

    // ---- Endpoint --------------------------------------------------------
    let addr = p.address.clone();
    body = body.child(
        col()
            .key("insp-endpoint")
            .w_full()
            .gap(6.0)
            .child(
                text("ENDPOINT")
                    .font(theme::caps(10.0))
                    .color(k.c.text_faint),
            )
            .child(
                row()
                    .w_full()
                    .h(30.0)
                    .pl(8.0)
                    .pr(2.0)
                    .gap(4.0)
                    .items_center()
                    .radius(6.0)
                    .fill(k.c.layer_01)
                    .border(1.0, k.c.border_weak)
                    .child(
                        text(p.endpoint())
                            .font(theme::mono(11.5, 450.0))
                            .color(k.c.text_base)
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate()
                            .help_when_truncated(p.endpoint()),
                    )
                    .child(
                        IconButton::new(&ic::COPY)
                            .variant(IconButtonVariant::GhostMuted)
                            .control_size(ControlSize::Mini)
                            .label("Copy server address")
                            .help("Copy address")
                            .on_press(move |s: &mut State, tx: &mut rune::Tx| {
                                s.copy_address(&addr, tx);
                            })
                            .build(k)
                            .key("insp-copy-address"),
                    ),
            ),
    );

    // ---- Latency ---------------------------------------------------------
    body = body.child(latency_section(state, p, k));

    // ---- Speed / UDP measurements ---------------------------------------
    body = body.child(measurement_section(state, p, k));

    // ---- Per-profile traffic statistics ----------------------------------
    if state.snapshot.settings.stats_enabled {
        body = body.child(traffic_section(state, p, k));
    }

    // ---- Connection IP info (explicit lookup) ----------------------------
    body = body.child(ip_section(state, p, k));

    // ---- Details ---------------------------------------------------------
    let mut details: Vec<(String, String, bool)> = Vec::new();
    if let Ok(core) = bifrost_core::resolve_profile_core(p, &state.snapshot.settings) {
        details.push(("Core".into(), core.label().into(), false));
    }
    details.push(("Transport".into(), network_long(p), false));
    details.push(("Security".into(), security_long(p.tls), false));
    if let Some(sni) = non_empty(&p.sni) {
        details.push(("SNI".into(), sni, true));
    }
    if let Some(host) = non_empty(&p.host) {
        details.push(("Host".into(), host, true));
    }
    if let Some(path) = non_empty(&p.path) {
        details.push(("Path".into(), path, true));
    }
    if let Some(svc) = non_empty(&p.service_name) {
        details.push(("Service".into(), svc, true));
    }
    if let Some(flow) = non_empty(&p.flow) {
        details.push(("Flow".into(), flow, true));
    }
    if let Some(mode) = non_empty(&p.mode) {
        details.push(("Mode".into(), mode, true));
    }
    if let Some(fp) = non_empty(&p.fingerprint) {
        details.push(("Fingerprint".into(), fp, false));
    }
    if !p.alpn.is_empty() {
        details.push(("ALPN".into(), p.alpn.join(", "), false));
    }
    if let Some(method) = non_empty(&p.method) {
        details.push(("Method".into(), method, true));
    }
    if let Some(obfs) = non_empty(&p.obfs) {
        details.push(("Obfuscation".into(), obfs, false));
    }
    if let Some(cc) = non_empty(&p.congestion_control).or_else(|| non_empty(&p.udp_relay_mode)) {
        details.push(("Congestion".into(), cc, false));
    }
    if let Some(mtu) = p.mtu {
        details.push(("MTU".into(), mtu.to_string(), false));
    }
    if !p.local_address.is_empty() {
        details.push(("Local IP".into(), p.local_address.join(", "), true));
    }
    if !p.dns.is_empty() {
        details.push(("DNS".into(), p.dns.join(", "), true));
    }
    if let Some(ua) = non_empty(&p.user_agent) {
        details.push(("User-Agent".into(), ua, true));
    }
    {
        let settings = &state.snapshot.settings;
        let mux = p
            .transport
            .as_ref()
            .and_then(|t| t.mux.as_ref())
            .unwrap_or(&settings.mux);
        if mux.enabled {
            details.push((
                "Mux".into(),
                format!(
                    "Xray {} / XUDP {} ({}), sing-box {} / {} conns",
                    mux.xray_concurrency,
                    mux.xray_xudp_concurrency,
                    mux.xray_xudp_proxy_udp443,
                    mux.singbox_protocol,
                    mux.singbox_max_connections
                ),
                false,
            ));
        }
        let frag = p
            .transport
            .as_ref()
            .and_then(|t| t.fragment.as_ref())
            .unwrap_or(&settings.fragment);
        if frag.enabled || frag.final_split {
            details.push((
                "Fragment".into(),
                format!(
                    "{} · {}, {}{}",
                    if frag.enabled { "TLS" } else { "final only" },
                    frag.packets,
                    frag.lengths,
                    if frag.final_split { " · final split" } else { "" }
                ),
                false,
            ));
        }
        if let Some(transport) = &p.transport {
            let mut tags: Vec<&str> = Vec::new();
            if transport.mux.is_some() {
                tags.push("mux");
            }
            if transport.fragment.is_some() {
                tags.push("fragment");
            }
            if transport.kcp.is_some() {
                tags.push("kcp");
            }
            if transport.grpc.is_some() {
                tags.push("grpc");
            }
            if transport.happy_eyeballs.is_some() {
                tags.push("happy eyeballs");
            }
            if !tags.is_empty() {
                details.push(("Overrides".into(), tags.join(", "), false));
            }
        }
    }
    if let Some(chain) = non_empty(&p.detour)
        .or_else(|| non_empty(&p.previous_proxy))
        .or_else(|| non_empty(&p.next_proxy))
    {
        details.push(("Chain".into(), format!("via {chain}"), true));
    }
    if let Some(region) = bifrost_core::detect_region(p) {
        details.push(("Region".into(), region, false));
    }
    details.push(("Subscription".into(), sub_name, false));

    let mut list = col()
        .key("insp-details")
        .w_full()
        .child(widgets::hairline(k).key("insp-details-rule"));
    for (label, value, mono) in details {
        let value_style = if mono {
            theme::mono(11.5, 450.0)
        } else {
            theme::sans(11.5, 450.0)
        };
        let row_key = format!(
            "insp-detail-{}",
            label.to_ascii_lowercase().replace(' ', "-")
        );
        list = list.child(
            row()
                .key(row_key)
                .w_full()
                .py(7.0)
                .gap(8.0)
                .items_start()
                .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
                .child(
                    text(label)
                        .font(theme::sans(11.5, 440.0))
                        .color(k.c.text_muted)
                        .w(76.0)
                        .shrink(),
                )
                .child(
                    text(value)
                        .font(value_style)
                        .color(k.c.text_base)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap()
                        .wrap_anywhere(),
                ),
        );
    }
    body = body.child(
        col()
            .key("insp-details-section")
            .w_full()
            .gap(6.0)
            .child(
                text("DETAILS")
                    .font(theme::caps(10.0))
                    .color(k.c.text_faint),
            )
            .child(list),
    );

    // ---- Copy link / config / delete ------------------------------------
    let copy_id = p.id.clone();
    let config_id = p.id.clone();
    let delete_id = p.id.clone();
    let edit_id = p.id.clone();
    let clone_id = p.id.clone();
    let rename_id = p.id.clone();
    body = body.child(
        col()
            .key("insp-actions")
            .w_full()
            .gap(6.0)
            .child(
                row()
                    .w_full()
                    .gap(5.0)
                    .items_center()
                    .child(
                        Button::new("Edit")
                            .variant(ButtonVariant::Neutral)
                            .control_size(ControlSize::Small)
                            .leading_with(|c| icon(&ic::EDIT, 11.5).color(c))
                            .on_press(move |s: &mut State| s.open_edit_server(&edit_id))
                            .build(k)
                            .key("insp-edit"),
                    )
                    .child(
                        Button::new("Clone")
                            .variant(ButtonVariant::Neutral)
                            .control_size(ControlSize::Small)
                            .on_press(move |s: &mut State| {
                                s.clone_profile(&clone_id);
                            })
                            .build(k)
                            .key("insp-clone"),
                    )
                    .child(
                        Button::new("Rename")
                            .variant(ButtonVariant::Neutral)
                            .control_size(ControlSize::Small)
                            .on_press(move |s: &mut State| s.open_rename_profile(&rename_id))
                            .build(k)
                            .key("insp-rename"),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .items_center()
                    .child(
                        Button::new("Copy link")
                            .variant(ButtonVariant::GhostMuted)
                            .control_size(ControlSize::Regular)
                            .leading_with(|c| icon(&ic::COPY, 12.5).color(c))
                            .on_press(move |s: &mut State, tx: &mut rune::Tx| {
                                s.copy_link(&copy_id, tx)
                            })
                            .build(k)
                            .key("insp-copy-link"),
                    )
                    .child(
                        Button::new("Copy config")
                            .variant(ButtonVariant::GhostMuted)
                            .control_size(ControlSize::Regular)
                            .leading_with(|c| icon(&ic::COPY, 12.5).color(c))
                            .help("Copy the full client config JSON")
                            .on_press(move |s: &mut State, tx: &mut rune::Tx| {
                                s.copy_full_config(&config_id, tx)
                            })
                            .build(k)
                            .key("insp-copy-config"),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .items_center()
                    .child(
                        Button::new("Share QR")
                            .variant(ButtonVariant::GhostMuted)
                            .control_size(ControlSize::Regular)
                            .leading_with(|c| icon(&ic::QR, 12.0).color(c))
                            .help("Show a QR code for this connection's share link")
                            .on_press({
                                let sid = p.id.clone();
                                move |s: &mut State| s.open_share_profile(&sid)
                            })
                            .build(k)
                            .key("insp-share"),
                    )
                    .child(
                        Button::new("Export…")
                            .variant(ButtonVariant::GhostMuted)
                            .control_size(ControlSize::Regular)
                            .leading_with(|c| icon(&ic::DOWNLOAD, 12.0).color(c))
                            .help("Export share link, Base64, v2rayN URI or full config")
                            .on_press({
                                let eid = p.id.clone();
                                move |s: &mut State| s.open_export_profile(&eid)
                            })
                            .build(k)
                            .key("insp-export"),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .items_center()
                    .child(spacer())
                    .child(
                        Button::new("Delete")
                            .variant(ButtonVariant::GhostMuted)
                            .control_size(ControlSize::Regular)
                            .skin(
                                ButtonSkin::for_variant(k, ButtonVariant::GhostMuted)
                                    .ink(k.c.danger.fg)
                                    .icon(k.c.danger.fg),
                            )
                            .leading_with(|c| icon(&ic::TRASH, 12.5).color(c))
                            .on_press(move |s: &mut State| {
                                s.open_confirm_delete_profile(&delete_id)
                            })
                            .build(k)
                            .key("insp-delete"),
                    ),
            ),
    );

    col()
        .key("inspector")
        .w(inspector_width(narrow))
        .h_full()
        .shrink()
        .fill(k.c.bg_base)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_edge_fade(12.0)
        .child(
            col()
                .key("insp-scroll-content")
                .w_full()
                .px(18.0)
                .pt(16.0)
                .pb(18.0)
                .child(body),
        )
}

fn traffic_section(state: &State, p: &Profile, k: &Kit) -> El {
    let day = bifrost_core::now_unix() / 86_400;
    let stat = state.profile_stats(&p.id);
    let (today_up, today_down, total_up, total_down) = stat
        .map(|s| {
            let (tu, td) = s.today_on(day);
            (tu, td, s.up, s.down)
        })
        .unwrap_or((0, 0, 0, 0));
    let stat_row = |label: &'static str, value: String, key: &'static str| {
        row()
            .w_full()
            .py(4.0)
            .gap(8.0)
            .items_center()
            .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
            .child(
                text(label)
                    .font(theme::sans(11.5, 440.0))
                    .color(k.c.text_muted)
                    .w(76.0)
                    .shrink(),
            )
            .child(
                text(value)
                    .font(theme::mono(11.0, 450.0))
                    .color(k.c.text_base)
                    .grow(1.0)
                    .min_w(0.0)
                    .key(key),
            )
    };
    col()
        .key("insp-traffic-section")
        .w_full()
        .gap(6.0)
        .child(
            text("TRAFFIC")
                .font(theme::caps(10.0))
                .color(k.c.text_faint),
        )
        .child(
            col()
                .w_full()
                .child(widgets::hairline(k))
                .child(stat_row(
                    "Today",
                    format!(
                        "↓ {} · ↑ {}",
                        theme::fmt_bytes(today_down),
                        theme::fmt_bytes(today_up)
                    ),
                    "insp-stat-today",
                ))
                .child(stat_row(
                    "Total",
                    format!(
                        "↓ {} · ↑ {}",
                        theme::fmt_bytes(total_down),
                        theme::fmt_bytes(total_up)
                    ),
                    "insp-stat-total",
                )),
        )
}

fn ip_section(state: &State, p: &Profile, k: &Kit) -> El {
    let busy = state.ip_lookup_busy(&p.id);
    let info = state.ip_info_for(&p.id);
    let id = p.id.clone();
    let value = info
        .map(|i| i.summary())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Not looked up".to_owned());
    let mut control: El = if busy {
        row()
            .gap(5.0)
            .items_center()
            .child(Spinner::new().size(11.0).color(k.c.text_muted).build(k))
            .child(
                text("Looking up…")
                    .font(theme::sans(11.5, 440.0))
                    .color(k.c.text_muted),
            )
    } else {
        Button::new("Look up IP")
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .leading_with(|c| icon(&ic::GLOBE, 11.5).color(c))
            .help("Query the configured IP API URL through the active connection")
            .on_press(move |s: &mut State| s.lookup_ip_info_for(&id))
            .build(k)
            .key("insp-ip-lookup")
    };
    if busy {
        control = control.key("insp-ip-busy");
    }
    col()
        .key("insp-ip-section")
        .w_full()
        .gap(6.0)
        .child(
            text("CONNECTION INFO")
                .font(theme::caps(10.0))
                .color(k.c.text_faint),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    text(value)
                        .font(theme::sans(11.5, 450.0))
                        .color(if info.is_some() {
                            k.c.text_base
                        } else {
                            k.c.text_faint
                        })
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap()
                        .key("insp-ip-info"),
                )
                .child(control),
        )
}

fn measurement_section(state: &State, p: &Profile, k: &Kit) -> El {
    let busy = &state.snapshot.busy;
    let speed_testing = matches!(state.speed_of(&p.id), Some(SpeedState::Testing));
    let udp_testing = matches!(state.udp_of(&p.id), Some(UdpState::Testing));

    let speed_value: El = match state.speed_of(&p.id) {
        Some(SpeedState::Testing) => row()
            .gap(5.0)
            .items_center()
            .child(Spinner::new().size(10.0).color(k.c.text_muted).build(k))
            .child(
                text("Testing…")
                    .font(theme::sans(11.5, 450.0))
                    .color(k.c.text_muted),
            ),
        Some(SpeedState::Ok {
            bytes_per_sec,
            bytes,
            elapsed_ms,
        }) => text(format!("↓ {}", theme::fmt_rate(*bytes_per_sec)))
            .font(theme::mono(12.0, 550.0))
            .color(k.c.text_base)
            .help(format!(
                "{} in {} ms",
                theme::fmt_bytes(*bytes),
                elapsed_ms
            ))
            .key("insp-speed-value"),
        Some(SpeedState::Failed { message }) => {
            let label = if message.contains("timeout") {
                "Timeout"
            } else {
                "Failed"
            };
            text(label.to_owned())
                .font(theme::sans(11.5, 550.0))
                .color(k.c.danger.fg)
                .help(message.clone())
                .key("insp-speed-value")
        }
        None => text("—")
            .font(theme::mono(12.0, 450.0))
            .color(k.c.text_faint)
            .key("insp-speed-value"),
    };

    let udp_value: El = match state.udp_of(&p.id) {
        Some(UdpState::Testing) => row()
            .gap(5.0)
            .items_center()
            .child(Spinner::new().size(10.0).color(k.c.text_muted).build(k))
            .child(
                text("Testing…")
                    .font(theme::sans(11.5, 450.0))
                    .color(k.c.text_muted),
            ),
        Some(UdpState::Ok { ms }) => text(format!("{ms} ms"))
            .font(theme::mono(12.0, 550.0))
            .color(k.c.text_base)
            .key("insp-udp-value"),
        Some(UdpState::Failed { message }) => {
            let label = if message.contains("timeout") {
                "Timeout"
            } else {
                "Failed"
            };
            text(label.to_owned())
                .font(theme::sans(11.5, 550.0))
                .color(k.c.danger.fg)
                .help(message.clone())
                .key("insp-udp-value")
        }
        None => text("—")
            .font(theme::mono(12.0, 450.0))
            .color(k.c.text_faint)
            .key("insp-udp-value"),
    };

    let id_speed = p.id.clone();
    let id_udp = p.id.clone();
    let speed_btn = Button::new("Speed")
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .help("Download the speed test URL through this server")
        .disabled(busy.speed_testing && speed_testing)
        .on_press(move |s: &mut State| s.test_speed_one(&id_speed))
        .build(k)
        .key("insp-test-speed");
    let udp_btn = Button::new("UDP")
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .help("Send a UDP probe to the configured target through this server")
        .disabled(busy.udp_testing && udp_testing)
        .on_press(move |s: &mut State| s.test_udp_one(&id_udp))
        .build(k)
        .key("insp-test-udp");

    let measure_row = |label: &'static str, value: El, button: El| {
        row()
            .w_full()
            .gap(6.0)
            .items_center()
            .child(
                text(label)
                    .font(theme::caps(9.0))
                    .color(k.c.text_faint)
                    .w(46.0)
                    .shrink(),
            )
            .child(el().grow(1.0).min_w(0.0).child(value))
            .child(button)
    };

    col()
        .key("insp-measure-section")
        .w_full()
        .gap(6.0)
        .child(
            text("MEASUREMENTS")
                .font(theme::caps(10.0))
                .color(k.c.text_faint),
        )
        .child(measure_row("SPEED", speed_value, speed_btn))
        .child(measure_row("UDP", udp_value, udp_btn))
}

fn non_empty(v: &Option<String>) -> Option<String> {
    v.as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn network_long(p: &Profile) -> String {
    match p.network.trim().to_ascii_lowercase().as_str() {
        "" | "tcp" | "raw" => "TCP".into(),
        "ws" => "WebSocket".into(),
        "grpc" => "gRPC".into(),
        "http" | "h2" => "HTTP/2".into(),
        "httpupgrade" => "HTTPUpgrade".into(),
        "xhttp" => "XHTTP".into(),
        "kcp" => "mKCP".into(),
        "quic" => "QUIC".into(),
        "udp" => "UDP".into(),
        other => other.to_ascii_uppercase(),
    }
}

fn security_long(tls: TlsMode) -> String {
    match tls {
        TlsMode::None => "None".into(),
        TlsMode::Tls => "TLS".into(),
        TlsMode::Reality => "Reality".into(),
    }
}

fn insp_connect_button(state: &State, p: &Profile, k: &Kit) -> El {
    let active = state.snapshot.active_id.as_deref() == Some(p.id.as_str());
    let button: El = match &state.snapshot.engine {
        EngineStatus::Starting { .. } if active => Button::new("Starting…")
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Large)
            .disabled(true)
            .leading(Spinner::new().size(12.0).color(k.c.text_muted).build(k))
            .build(k)
            .key("insp-connect"),
        EngineStatus::Running { .. } if active => Button::new("Disconnect")
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Large)
            .leading_with(|c| icon(&ic::POWER, 12.5).color(c))
            .on_press(|s: &mut State| s.toggle_selected_connection())
            .build(k)
            .key("insp-connect"),
        EngineStatus::Failed { .. } if active => Button::new("Reconnect")
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Large)
            .leading_with(|c| icon(&ic::REFRESH, 12.5).color(c))
            .on_press(|s: &mut State| s.toggle_selected_connection())
            .build(k)
            .key("insp-connect"),
        _ => Button::new("Connect")
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Large)
            .leading_with(|c| icon(&ic::BOLT, 12.0).color(c))
            .on_press(|s: &mut State| s.toggle_selected_connection())
            .build(k)
            .key("insp-connect"),
    };
    row().key("insp-connect-row").w_full().child(button)
}

fn latency_section(state: &State, p: &Profile, k: &Kit) -> El {
    let busy = &state.snapshot.busy;
    let testing = matches!(state.delay_of(&p.id), Some(DelayView::Testing));

    let mut info = row().gap(6.0).items_center().min_w(0.0);
    match state.delay_of(&p.id) {
        Some(DelayView::Testing) => {
            info = info
                .child(
                    Spinner::new()
                        .size(11.0)
                        .color(k.c.text_muted)
                        .build(k)
                        .key("lat-spin"),
                )
                .child(
                    text("Testing…")
                        .font(theme::sans(12.5, 500.0))
                        .color(k.c.text_muted)
                        .key("lat-value"),
                );
        }
        Some(DelayView::Ok { ms, real }) => {
            let color = theme::latency_color(ms, k);
            info = info
                .child(widgets::dot(color, 6.0).key("lat-dot"))
                .child(
                    text(format!("{ms} ms"))
                        .font(theme::mono(13.0, 550.0))
                        .color(k.c.text_base)
                        .key("lat-value"),
                )
                .child(
                    text(if real { "real" } else { "TCP" })
                        .font(theme::sans(11.0, 440.0))
                        .color(k.c.text_faint)
                        .key("lat-kind"),
                );
        }
        Some(DelayView::Failed { message, real }) => {
            info = info
                .child(widgets::dot(k.c.danger.fg, 6.0).key("lat-dot"))
                .child(
                    text("Timeout")
                        .font(theme::sans(12.5, 550.0))
                        .color(k.c.danger.fg)
                        .key("lat-value"),
                )
                .child(
                    text(if real { "real" } else { "TCP" })
                        .font(theme::sans(11.0, 440.0))
                        .color(k.c.text_faint)
                        .key("lat-kind"),
                );
            if let Some(msg) = message
                .trim()
                .strip_suffix("timeout")
                .map(str::trim)
                .filter(|m| !m.is_empty())
            {
                info = info.child(
                    text(msg.to_owned())
                        .font(theme::sans(11.0, 440.0))
                        .color(k.c.text_faint)
                        .truncate()
                        .key("lat-msg"),
                );
            }
        }
        None => {
            info = info
                .child(
                    text("—")
                        .font(theme::mono(13.0, 450.0))
                        .color(k.c.text_muted)
                        .key("lat-dash"),
                )
                .child(
                    text("Not tested")
                        .font(theme::sans(11.5, 440.0))
                        .color(k.c.text_faint)
                        .key("lat-kind"),
                );
        }
    }

    let id_tcp = p.id.clone();
    let id_real = p.id.clone();
    let tcp_btn = Button::new("TCP")
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .help("TCP handshake latency test")
        .disabled(busy.tcp_testing && testing)
        .on_press(move |s: &mut State| s.test_one(&id_tcp, false))
        .build(k)
        .key("insp-test-tcp");
    let real_btn = Button::new("Real")
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .help("Fetch the test URL through this server")
        .disabled(busy.real_testing && testing)
        .on_press(move |s: &mut State| s.test_one(&id_real, true))
        .build(k)
        .key("insp-test-real");

    col()
        .key("insp-latency-section")
        .w_full()
        .gap(6.0)
        .child(
            text("LATENCY")
                .font(theme::caps(10.0))
                .color(k.c.text_faint),
        )
        .child(
            row()
                .key("insp-latency")
                .w_full()
                .gap(6.0)
                .items_center()
                .child(el().grow(1.0).min_w(0.0).child(info))
                .child(tcp_btn)
                .child(real_btn),
        )
}
