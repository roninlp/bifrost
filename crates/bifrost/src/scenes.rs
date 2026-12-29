//! Deterministic demo scenes for `--scene <name>` headless renders and scripted checks.
//!
//! Every scene builds its state from `demo` data only and never touches the live backend,
//! config directory, network or core binaries.

use std::collections::HashMap;

use bifrost_core::{
    Busy, DelayState, EngineStatus, NoticeKind, RoutingRule, RuleType, Settings, Snapshot, Traffic,
};
use rune::TextEdit;

use crate::demo;
use crate::state::{GroupFilter, Page, State};

/// A named scene: `(name, function that loads the demo state)`.
pub type Scene = (&'static str, fn(&mut State));

pub const SCENES: &[Scene] = &[
    ("demo", scene_demo),
    ("demo-empty", scene_empty),
    ("demo-subs", scene_subs),
    ("demo-dialog-sub", scene_dialog_sub),
    ("demo-edit-sub", scene_edit_sub),
    ("demo-dialog-import", scene_dialog_import),
    ("demo-server", scene_server),
    ("demo-view", scene_view),
    ("demo-batch", scene_batch),
    ("demo-settings", scene_settings),
    ("demo-routing", scene_routing),
    ("demo-dns", scene_dns),
    ("demo-integration", scene_integration),
    ("demo-rename", scene_rename),
    ("demo-confirm-delete", scene_confirm_delete),
    ("demo-disconnected", scene_disconnected),
    ("demo-testing", scene_testing),
    ("demo-error", scene_error),
    ("demo-failed", scene_failed),
    ("demo-toasts", scene_toasts),
    ("demo-share", scene_share),
    ("demo-export", scene_export),
    ("demo-backup", scene_backup),
    ("demo-confirm-reset", scene_confirm_reset),
    ("demo-logs", scene_logs),
    ("demo-core-log", scene_core_log),
    ("demo-clash", scene_clash),
    ("demo-clash-proxies", scene_clash_proxies),
    ("demo-clash-mixin", scene_clash_mixin),
    ("demo-clash-unavailable", scene_clash_unavailable),
    ("demo-shortcuts", scene_shortcuts),
    ("demo-updates", scene_updates),
    ("demo-core-setup", scene_core_setup),
    ("demo-settings-zh", scene_settings_zh),
];

/// 1. `demo` — Connections / All, connected with an active + selected node, 18 connections.
fn scene_demo(s: &mut State) {
    s.demo = true;
    s.load_demo_data(true);
}

/// 2. `demo-empty` — no subscriptions or connections, disconnected.
fn scene_empty(s: &mut State) {
    s.demo = true;
    s.snapshot = Snapshot {
        subscriptions: Vec::new(),
        profiles: Vec::new(),
        settings: Settings::default(),
        active_id: None,
        selected_id: None,
        engine: EngineStatus::Stopped,
        traffic: Traffic::default(),
        delays: HashMap::new(),
        speeds: HashMap::new(),
        udp_delays: HashMap::new(),
        busy: Busy::default(),
        notices: Vec::new(),
        logs: Vec::new(),
        core_log: String::new(),
        cores: demo::demo_cores(),
        policy_groups: Vec::new(),
        stats: Default::default(),
        profile_speeds: Default::default(),
        ip_info: Default::default(),
        clash_connections: Vec::new(),
        clash_proxies: Vec::new(),
        clash_error: None,
        revision: 1,
    };
    s.reset_ui();
}

/// 3. `demo-subs` — the Subscriptions page with usage bars and the failing subscription.
fn scene_subs(s: &mut State) {
    scene_demo(s);
    s.page = Page::Subscriptions;
}

/// 4. `demo-dialog-sub` — Add subscription dialog with plausible input typed in.
fn scene_dialog_sub(s: &mut State) {
    scene_demo(s);
    s.open_add_sub();
    s.sub_name = TextEdit::new("Studio Network");
    s.sub_url =
        TextEdit::new("https://subs.studio-network.example/api/v1/subscribe?token=demo-4f8a2c");
    s.sub_url.focused = false;
    s.sub_name.focused = false;
}

/// 4b. `demo-edit-sub` — Per-subscription settings editor with synthetic values.
fn scene_edit_sub(s: &mut State) {
    scene_demo(s);
    if let Some((id, url)) = s
        .snapshot
        .subscriptions
        .iter()
        .find(|s| s.kind == bifrost_core::SubKind::Remote)
        .map(|s| (s.id.clone(), s.url.clone()))
    {
        s.snapshot.settings.sub_convert_url =
            "https://sub.example.net/sub?url={0}".to_string();
        s.open_edit_sub(&id);
        s.sub_edit.urls = TextEdit::new(format!(
            "{url}\nhttps://mirror.tokyo-edge.example/api/v1/subscribe?token=demo-mirror"
        ));
        s.sub_edit.user_agent = TextEdit::new("BifrostDemo/1.0");
        s.sub_edit.filter = TextEdit::new("Tokyo|Osaka");
        s.sub_edit.memo = TextEdit::new("Primary provider · monthly renewal");
        s.sub_edit.headers_json = TextEdit::new(r#"{"X-Token":"demo-token"}"#);
        s.sub_edit.name.focused = false;
        s.sub_edit.urls.focused = false;
        s.sub_edit.user_agent.focused = false;
        s.sub_edit.filter.focused = false;
        s.sub_edit.memo.focused = false;
        s.sub_edit.headers_json.focused = false;
    }
}

/// 5. `demo-dialog-import` — Import links dialog with three sample lines and group "Manual".
fn scene_dialog_import(s: &mut State) {
    scene_demo(s);
    s.open_import_links();
    s.import_text = TextEdit::new(IMPORT_SAMPLE);
    s.import_group = TextEdit::new("Manual");
}

/// 14a. `demo-logs` — log viewer with the application log and a regex filter.
fn scene_logs(s: &mut State) {
    scene_demo(s);
    s.open_logs();
    s.log_filter = TextEdit::new("Tokyo|warning|error");
    s.log_filter.focused = false;
}

/// 14b. `demo-core-log` — log viewer showing the core log tail.
fn scene_core_log(s: &mut State) {
    scene_demo(s);
    s.open_logs();
    s.log_source_core = true;
}

/// 14c. `demo-clash` — live active connections table from the Clash API demo data.
fn scene_clash(s: &mut State) {
    scene_demo(s);
    s.open_clash();
}

/// 14d. `demo-clash-proxies` — proxy groups/selector switcher tab.
fn scene_clash_proxies(s: &mut State) {
    scene_demo(s);
    s.open_clash();
    s.clash_tab = 1;
}

/// 14e. `demo-clash-mixin` — sing-box mixin override JSON editor.
fn scene_clash_mixin(s: &mut State) {
    scene_demo(s);
    s.open_clash();
    s.clash_tab = 2;
    s.clash_mixin = TextEdit::new(
        "{\n  \"log\": { \"timestamp\": true },\n  \"experimental\": { \"clash_api\": { \"external_controller\": \"127.0.0.1:20809\" } }\n}",
    );
    s.clash_mixin.focused = false;
}

/// 14f. `demo-clash-unavailable` — disconnected Clash view with clear unavailable state.
fn scene_clash_unavailable(s: &mut State) {
    scene_disconnected(s);
    s.open_clash();
}

/// 14g. `demo-shortcuts` — keyboard shortcut list/editor.
fn scene_shortcuts(s: &mut State) {
    scene_demo(s);
    s.open_shortcuts();
}

/// 14h. `demo-updates` — updates & cores dialog with synthetic demo statuses.
fn scene_updates(s: &mut State) {
    scene_demo(s);
    s.open_updates();
}

fn scene_core_setup(s: &mut State) {
    scene_disconnected(s);
    s.snapshot.cores.sing_box = None;
    s.open_core_setup(bifrost_core::CoreKind::SingBox);
    s.updates_core.insert("sing-box".into(), Default::default());
    s.updates_status = None;
}

/// 14i. `demo-settings-zh` — Settings in Simplified Chinese with Teal accent and larger type.
fn scene_settings_zh(s: &mut State) {
    scene_demo(s);
    let settings = &mut s.snapshot.settings;
    settings.ui.language = "zh-CN".into();
    settings.ui.accent = "teal".into();
    settings.ui.font_scale_percent = 110;
    s.open_settings();
}

pub const IMPORT_SAMPLE: &str = "vless://00000000-0000-4000-8000-00000000f001@203.0.113.51:443?encryption=none&flow=xtls-rprx-vision&security=reality&sni=www.example.net&fp=chrome&pbk=AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA&sid=6a1f0c2d&type=tcp#Osaka%20%C2%B7%20Edge%2001\ntrojan://demo-password@198.51.100.77:443?security=tls&sni=de.example.org#Frankfurt%20%C2%B7%20Edge%2002\nss://YWVzLTI1Ni1nY206ZGVtby1wYXNz@192.0.2.55:8388#Zurich%20%C2%B7%20Edge%2003";

/// 5b. `demo-server` — Manual Add server dialog with a synthetic VLESS/WS profile.
fn scene_server(s: &mut State) {
    scene_demo(s);
    s.open_add_server();
    s.server_draft.remarks = TextEdit::new("Self-hosted · Edge 09");
    s.server_draft.address = TextEdit::new("203.0.113.77");
    s.server_draft.port = TextEdit::new("443");
    s.server_draft.uuid = TextEdit::new("00000000-0000-4000-8000-00000000b001");
    s.server_draft.network_idx = 1; // WS
    s.server_draft.tls_idx = 1; // TLS
    s.server_draft.sni = TextEdit::new("edge.example.net");
    s.server_draft.path = TextEdit::new("/ws");
    s.server_draft.fingerprint = TextEdit::new("chrome");
}

/// 5c. `demo-view` — List view & columns dialog with stats/IP columns visible.
fn scene_view(s: &mut State) {
    scene_demo(s);
    let mut view = s.snapshot.settings.view.clone();
    view.show_port = true;
    view.show_network = true;
    view.show_security = true;
    view.show_subscription = true;
    view.show_today = true;
    view.show_total = true;
    view.show_speed = true;
    view.show_ip = true;
    view.row_height = bifrost_core::RowHeight::Comfortable;
    view.auto_fit_columns = true;
    view.drag_sort = true;
    s.snapshot.settings.view = view;
    s.open_view_dialog();
}

/// 5d. `demo-batch` — Multi-select mode with a few connections selected and regex filter.
fn scene_batch(s: &mut State) {
    scene_demo(s);
    s.regex_input = TextEdit::new("Tokyo|Osaka|Frankfurt");
    s.apply_regex_filter();
    s.batch_mode = true;
    let ids: Vec<String> = s
        .visible_profiles()
        .into_iter()
        .take(3)
        .map(|p| p.id.clone())
        .collect();
    for id in ids {
        s.multi_selected.insert(id);
    }
}

/// 6. `demo-settings` — Settings dialog open.
fn scene_settings(s: &mut State) {
    scene_demo(s);
    s.open_settings();
}

/// 6e. `demo-share` — QR share modal for the selected demo connection.
fn scene_share(s: &mut State) {
    scene_demo(s);
    if let Some(id) = s.snapshot.profiles.first().map(|p| p.id.clone()) {
        s.open_share_profile(&id);
    }
}

/// 6f. `demo-export` — Export dialog with Base64 link list preview for the demo group.
fn scene_export(s: &mut State) {
    scene_demo(s);
    if let Some(id) = s.snapshot.subscriptions.first().map(|s| s.id.clone()) {
        s.open_export_group(&id);
        s.set_export_format(1);
    }
}

/// 6g. `demo-backup` — Backup & restore dialog with synthetic local + WebDAV values.
fn scene_backup(s: &mut State) {
    scene_demo(s);
    s.open_backup_dialog();
    s.webdav_url = TextEdit::new("https://dav.example.net/remote/demo");
    s.webdav_user = TextEdit::new("demo");
    s.webdav_pass = TextEdit::new("demo-password");
    s.webdav_dir = TextEdit::new("bifrost_backup");
    s.webdav_status = Some("Connection OK (demo)".into());
    s.backup_status = Some("Demo backup ready · 18 profiles · 5 subscriptions".into());
}

/// 6h. `demo-confirm-reset` — Reset configuration confirmation.
fn scene_confirm_reset(s: &mut State) {
    scene_demo(s);
    s.open_confirm_reset();
}

/// 6b. `demo-routing` — Routing rules modal with the China preset loaded.
fn scene_routing(s: &mut State) {
    scene_demo(s);
    s.open_routing();
}

/// 6c. `demo-dns` — DNS settings modal with custom DNS, FakeIP and DNS rules.
fn scene_dns(s: &mut State) {
    scene_demo(s);
    s.snapshot.settings.dns.enabled = true;
    s.snapshot.settings.dns.add_common_hosts = true;
    s.snapshot.settings.dns.hosts =
        "resolver.example 203.0.113.10\ncdn.example 203.0.113.11 2001:db8::11".into();
    s.snapshot.settings.dns.fakeip_enabled = true;
    s.snapshot.settings.dns.fakeip_ipv6_enabled = true;
    s.snapshot.settings.dns.block_binding_query = true;
    s.snapshot.settings.dns.direct_expected_ips = "geoip:cn".into();
    if !s
        .snapshot
        .settings
        .routing
        .rules
        .iter()
        .any(|r| matches!(r.rule_type, RuleType::Dns | RuleType::All))
    {
        let mut rule = RoutingRule::new("Direct China DNS", "direct");
        rule.rule_type = RuleType::Dns;
        rule.domain_suffix = vec!["example.cn".into()];
        rule.geosite = vec!["cn".into()];
        s.snapshot.settings.routing.rules.push(rule);
    }
    s.open_dns();
}

/// 6d. `demo-integration` — TUN & system integration modal with sample values.
fn scene_integration(s: &mut State) {
    scene_demo(s);
    let st = &mut s.snapshot.settings;
    st.tun.enabled = true;
    st.tun.stack = "mixed".into();
    st.tun.mtu = 9000;
    st.tun.route_exclude_addresses = "192.168.0.0/16, 10.0.0.0/8".into();
    st.tun.icmp_policy = "direct".into();
    st.tun.dns_mode = "hijack".into();
    st.system_proxy = true;
    st.system_proxy_settings.proxy_type = "pac".into();
    st.system_proxy_settings.pac_url = "https://pac.example.test/proxy.pac".into();
    st.system_proxy_settings.exceptions = "*.example.test, intranet.local".into();
    st.system_proxy_settings.mode = "set".into();
    st.tray.enabled = true;
    st.tray.hide_on_close = true;
    st.start_on_boot = true;
    s.open_integration();
}

/// 7. `demo-rename` — Rename dialog for the first group.
fn scene_rename(s: &mut State) {
    scene_demo(s);
    if let Some(sub) = s.snapshot.subscriptions.first() {
        let id = sub.id.clone();
        s.open_rename(&id);
    }
}

/// 8. `demo-confirm-delete` — Confirm removing the first subscription and its connections.
fn scene_confirm_delete(s: &mut State) {
    scene_demo(s);
    if let Some(sub) = s.snapshot.subscriptions.first() {
        let id = sub.id.clone();
        s.open_confirm_delete_sub(&id);
    }
}

/// 9. `demo-disconnected` — All connections, disconnected, one row selected in the inspector.
fn scene_disconnected(s: &mut State) {
    s.demo = true;
    s.load_demo_data(false);
}

/// 10. `demo-testing` — latency, speed and UDP tests running across several rows.
fn scene_testing(s: &mut State) {
    scene_demo(s);
    let mut view = s.snapshot.settings.view.clone();
    view.show_speed = true;
    s.snapshot.settings.view = view;
    let busy_ids: Vec<String> = s
        .snapshot
        .profiles
        .iter()
        .enumerate()
        .filter(|(i, _)| matches!(*i, 1 | 4 | 6 | 10 | 13))
        .map(|(_, p)| p.id.clone())
        .collect();
    for id in &busy_ids {
        s.snapshot.delays.insert(id.clone(), DelayState::Testing);
    }
    if let Some(id) = s.snapshot.profiles.get(3).map(|p| p.id.clone()) {
        s.snapshot.speeds.insert(id, bifrost_core::SpeedState::Testing);
    }
    if let Some(id) = s.snapshot.profiles.get(7).map(|p| p.id.clone()) {
        s.snapshot
            .udp_delays
            .insert(id, bifrost_core::UdpState::Testing);
    }
    s.snapshot.busy.real_testing = true;
    s.snapshot.busy.speed_testing = true;
    s.snapshot.busy.udp_testing = true;
    if let Some(id) = busy_ids.first() {
        s.snapshot.selected_id = Some(id.clone());
    } else {
        s.snapshot.selected_id = None;
    }
}

/// 11. `demo-error` — Seoul Backup selected: last_error set and no connections.
fn scene_error(s: &mut State) {
    s.demo = true;
    s.load_demo_data(false);
    if let Some(sub) = s
        .snapshot
        .subscriptions
        .iter()
        .find(|sub| sub.last_error.is_some())
    {
        let id = sub.id.clone();
        s.group = GroupFilter::Sub(id);
    }
    s.snapshot.selected_id = None;
}

/// 12. `demo-failed` — engine Failed with a port-in-use message and Retry in the status strip.
fn scene_failed(s: &mut State) {
    scene_demo(s);
    s.snapshot.engine = EngineStatus::Failed {
        message: "mixed port 127.0.0.1:20808 is already in use by another process".into(),
    };
    s.snapshot.traffic = Traffic::default();
    s.snapshot.active_id = s.snapshot.profiles.first().map(|p| p.id.clone());
}

/// 13. `demo-toasts` — the three toast kinds stacked in the bottom-right corner.
fn scene_toasts(s: &mut State) {
    scene_demo(s);
    s.push_local_toast(
        NoticeKind::Success,
        "Connected to Tokyo · NTT Edge 01 via sing-box",
    );
    s.push_local_toast(
        NoticeKind::Warning,
        "Pacific Relay is almost out of traffic — 92% of the quota is used",
    );
    s.push_local_toast(
        NoticeKind::Error,
        "Couldn't update “Seoul Backup”: HTTP 403 Forbidden",
    );
}
