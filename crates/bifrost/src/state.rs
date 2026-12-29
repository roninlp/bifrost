//! Application state and the single dispatch point for UI actions.
//!
//! In live mode every mutation goes through `bifrost_core::Backend` (background work, snapshot
//! polling). In `--scene demo*` mode the same actions mutate a local synthetic snapshot so
//! headless screenshots and scripts exercise the full UI without touching disk or network.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use bifrost_core::{
    AppUpdateInfo, Backend, Busy, CONVERT_TARGETS, CoreChoice, CoreKind, CoreUpdateInfo, DelayState,
    DnsSettings, DownloadedCore, EngineStatus, FragmentSettings, GrpcSettings,
    HappyEyeballsSettings, HotkeyAction, HOTKEY_ACTIONS, HotkeyInput, HotkeySettings,
    HysteriaSettings, IpInfo, KcpSettings, ListOrientation, MuxSettings, NoticeKind,
    PolicyGroupKind, Profile, ProfileStats, Protocol, ReleaseAsset, ReorderAction, RowHeight,
    RoutingPreset, RoutingRule, RoutingSettings, RuleType, Settings, SniffingSettings, Snapshot,
    SpeedState, SubKind, Subscription, SubscriptionEdit, SubscriptionRefreshOptions,
    SystemProxySettings, ThemePref, Traffic, TraySettings, TunSettings, UdpState, UpdateSettings,
    ViewSettings, Wake, WebDavSettings, action_by_id, canonical_dns_strategy,
    compile_literal_filter, compile_remarks_filter, default_singbox_dns_json,
    default_xray_dns_json, dedupe_profiles, display_binding, effective_binding,
    export_profile_links_text, export_rules_json, export_rules_text, filter_log_lines, fnv1a64,
    conflicting_actions, match_action, normalize_binding,
    move_profile_before as move_profile_before_vec, normalize_convert_target, now_unix,
    parse_extra_headers_json, parse_links, parse_rules_text, parse_subscription_url_list,
    parse_udp_target, preset_rules, profile_is_insecure, reorder_profiles, resolve_profile_core,
    sanitize_dns, sanitize_hotkeys, sanitize_routing, sanitize_rule, sanitize_rules,
    sort_profiles_by_delay as sort_profiles_by_delay_vec,
    sort_profiles_by_delay_in_groups, unique_rule_id, validate_convert_service_url,
    validate_expected_ips, validate_fakeip_ranges, validate_hosts_table, validate_tun,
};
use rune::{TextEdit, Tx};

use crate::demo::{self, DemoDelay};
use crate::server_form::ServerDraft;
use crate::theme;

/// Local toasts use ids far above any backend notice id so the two spaces never collide.
pub const LOCAL_ID_BASE: u64 = 1 << 62;
/// Seconds a toast stays on screen before auto-dismissing.
pub const TOAST_TTL: f64 = 5.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Connections,
    Subscriptions,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroupFilter {
    All,
    Sub(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dialog {
    None,
    AddSub,
    ImportLinks,
    ImportCustom,
    Settings,
    Routing,
    Dns,
    Integration,
    ServerForm(Option<String>),
    View,
    EditSub(String),
    RenameSub(String),
    RenameProfile(String),
    ConfirmDeleteSub(String),
    ConfirmDeleteProfile(String),
    Share,
    Export,
    Backup,
    ConfirmRestore,
    ConfirmReset,
    Logs,
    Clash,
    Shortcuts,
    Updates,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKind {
    Test,
    Add,
    BatchMove,
}

/// View of a latency entry, decoupled from the core enum so views stay simple.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DelayView<'a> {
    Testing,
    Ok { ms: u32, real: bool },
    Failed { message: &'a str, real: bool },
}

/// One entry in the connection list: either a group header (All view, no search) or a node row.
pub enum ListEntry<'a> {
    Header {
        title: &'a str,
        count: usize,
        sub_id: Option<&'a str>,
        error: bool,
        refreshing: bool,
        collapsed: bool,
    },
    Row(&'a Profile),
}

#[derive(Clone, Debug)]
pub struct LocalToast {
    pub id: u64,
    pub kind: NoticeKind,
    pub text: String,
    pub born: f64,
}

#[derive(Clone, Debug)]
pub struct ToastItem {
    pub id: u64,
    pub kind: NoticeKind,
    pub text: String,
}

#[derive(Default)]
pub struct SettingsErrors {
    pub mixed_port: Option<String>,
    pub api_port: Option<String>,
    pub test_url: Option<String>,
    pub timeout: Option<String>,
    pub speed_test_url: Option<String>,
    pub speed_timeout: Option<String>,
    pub speed_page_size: Option<String>,
    pub speed_ping_url: Option<String>,
    pub udp_target: Option<String>,
    pub mixed_concurrency: Option<String>,
    pub real_concurrency: Option<String>,
    pub tcp_concurrency: Option<String>,
    pub auto_update: Option<String>,
    pub sub_convert_url: Option<String>,
    pub template: Option<String>,
    pub transport: Option<String>,
    pub ip_api_url: Option<String>,
    pub clash_intervals: Option<String>,
    pub mixin: Option<String>,
}

/// Draft values for the per-subscription Edit dialog.
pub struct SubEditDraft {
    pub name: TextEdit,
    pub urls: TextEdit,
    pub enabled: bool,
    pub sort: TextEdit,
    pub user_agent: TextEdit,
    pub filter: TextEdit,
    pub convert_target_idx: usize,
    pub memo: TextEdit,
    pub headers_json: TextEdit,
    /// 0 = use global pre-resolve setting, 1 = force on, 2 = force off.
    pub pre_resolve_mode: usize,
    pub error: Option<String>,
}

impl Default for SubEditDraft {
    fn default() -> Self {
        Self {
            name: TextEdit::new(""),
            urls: TextEdit::new(""),
            enabled: true,
            sort: TextEdit::new("0"),
            user_agent: TextEdit::new(""),
            filter: TextEdit::new(""),
            convert_target_idx: 0,
            memo: TextEdit::new(""),
            headers_json: TextEdit::new(""),
            pre_resolve_mode: 0,
            error: None,
        }
    }
}

impl SubEditDraft {
    pub fn from_subscription(sub: &Subscription) -> Self {
        let target = normalize_convert_target(&sub.convert_target).unwrap_or_default();
        let convert_target_idx = CONVERT_TARGETS
            .iter()
            .position(|t| *t == target)
            .unwrap_or(0);
        let pre_resolve_mode = match sub.pre_resolve_domains {
            None => 0,
            Some(true) => 1,
            Some(false) => 2,
        };
        Self {
            name: TextEdit::new(sub.name.clone()),
            urls: TextEdit::new(sub.urls_text()),
            enabled: sub.enabled,
            sort: TextEdit::new(sub.sort.to_string()),
            user_agent: TextEdit::new(sub.user_agent.clone()),
            filter: TextEdit::new(sub.filter.clone()),
            convert_target_idx,
            memo: TextEdit::new(sub.memo.clone()),
            headers_json: TextEdit::new(sub.headers_json.clone()),
            pre_resolve_mode,
            error: None,
        }
    }
}

/// Draft values for connection / transport tuning fields in the Settings dialog.
pub struct TuningDraft {
    pub mux_enabled: bool,
    pub mux_xray_concurrency: TextEdit,
    pub mux_xray_xudp_concurrency: TextEdit,
    pub mux_xray_udp443: String,
    pub mux_sbox_protocol: String,
    pub mux_sbox_max_connections: TextEdit,
    pub mux_sbox_padding: bool,
    pub fragment_enabled: bool,
    pub fragment_final_split: bool,
    pub fragment_packets: TextEdit,
    pub fragment_lengths: TextEdit,
    pub fragment_delays: TextEdit,
    pub fragment_max_split: TextEdit,
    pub kcp_mtu: TextEdit,
    pub kcp_tti: TextEdit,
    pub kcp_uplink: TextEdit,
    pub kcp_downlink: TextEdit,
    pub kcp_cwnd: TextEdit,
    pub kcp_max_window: TextEdit,
    pub grpc_idle: TextEdit,
    pub grpc_health: TextEdit,
    pub grpc_permit: bool,
    pub grpc_initial_window: TextEdit,
    pub happy_enabled: bool,
    pub happy_try_delay: TextEdit,
    pub happy_prioritize_ipv6: bool,
    pub happy_interleave: TextEdit,
    pub happy_max_try: TextEdit,
    pub hysteria_up: TextEdit,
    pub hysteria_down: TextEdit,
    pub hysteria_hop: TextEdit,
    pub send_through: TextEdit,
    pub bind_interface: TextEdit,
    pub default_fingerprint: TextEdit,
    pub default_user_agent: TextEdit,
    pub sniffing_enabled: bool,
    pub sniffing_route_only: bool,
    pub sniffing_dest_override: TextEdit,
    pub pre_resolve_domains: bool,
    pub cache_file_enabled: bool,
    pub ipv6_enabled: bool,
}

impl TuningDraft {
    pub fn new() -> Self {
        Self::from_settings(&Settings::default())
    }

    pub fn from_settings(s: &Settings) -> Self {
        Self {
            mux_enabled: s.mux.enabled,
            mux_xray_concurrency: TextEdit::new(s.mux.xray_concurrency.to_string()),
            mux_xray_xudp_concurrency: TextEdit::new(s.mux.xray_xudp_concurrency.to_string()),
            mux_xray_udp443: s.mux.xray_xudp_proxy_udp443.clone(),
            mux_sbox_protocol: s.mux.singbox_protocol.clone(),
            mux_sbox_max_connections: TextEdit::new(s.mux.singbox_max_connections.to_string()),
            mux_sbox_padding: s.mux.singbox_padding,
            fragment_enabled: s.fragment.enabled,
            fragment_final_split: s.fragment.final_split,
            fragment_packets: TextEdit::new(s.fragment.packets.clone()),
            fragment_lengths: TextEdit::new(s.fragment.lengths.clone()),
            fragment_delays: TextEdit::new(s.fragment.delays.clone()),
            fragment_max_split: TextEdit::new(s.fragment.max_split.clone()),
            kcp_mtu: TextEdit::new(s.kcp.mtu.to_string()),
            kcp_tti: TextEdit::new(s.kcp.tti.to_string()),
            kcp_uplink: TextEdit::new(s.kcp.uplink_capacity.to_string()),
            kcp_downlink: TextEdit::new(s.kcp.downlink_capacity.to_string()),
            kcp_cwnd: TextEdit::new(s.kcp.cwnd_multiplier.to_string()),
            kcp_max_window: TextEdit::new(s.kcp.max_sending_window.to_string()),
            grpc_idle: TextEdit::new(s.grpc.idle_timeout.to_string()),
            grpc_health: TextEdit::new(s.grpc.health_check_timeout.to_string()),
            grpc_permit: s.grpc.permit_without_stream,
            grpc_initial_window: TextEdit::new(s.grpc.initial_windows_size.to_string()),
            happy_enabled: s.happy_eyeballs.enabled,
            happy_try_delay: TextEdit::new(s.happy_eyeballs.try_delay_ms.to_string()),
            happy_prioritize_ipv6: s.happy_eyeballs.prioritize_ipv6,
            happy_interleave: TextEdit::new(s.happy_eyeballs.interleave.to_string()),
            happy_max_try: TextEdit::new(s.happy_eyeballs.max_concurrent_try.to_string()),
            hysteria_up: TextEdit::new(s.hysteria.up_mbps.to_string()),
            hysteria_down: TextEdit::new(s.hysteria.down_mbps.to_string()),
            hysteria_hop: TextEdit::new(s.hysteria.hop_interval_secs.to_string()),
            send_through: TextEdit::new(s.send_through.clone()),
            bind_interface: TextEdit::new(s.bind_interface.clone()),
            default_fingerprint: TextEdit::new(s.default_fingerprint.clone()),
            default_user_agent: TextEdit::new(s.default_user_agent.clone()),
            sniffing_enabled: s.sniffing.enabled,
            sniffing_route_only: s.sniffing.route_only,
            sniffing_dest_override: TextEdit::new(s.sniffing.dest_override.join(",")),
            pre_resolve_domains: s.pre_resolve_domains,
            cache_file_enabled: s.cache_file_enabled,
            ipv6_enabled: s.ipv6_enabled,
        }
    }
}

fn split_list_text(text: &str) -> Vec<String> {
    text.split(|c: char| c == ',' || c == '\n' || c == '\r')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn split_regex_text(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    for ch in text.chars() {
        match ch {
            '{' => {
                depth += 1;
                cur.push(ch);
            }
            '}' => {
                depth = (depth - 1).max(0);
                cur.push(ch);
            }
            ',' | '\n' | '\r' if depth == 0 => {
                let t = cur.trim();
                if !t.is_empty() {
                    out.push(t.to_string());
                }
                cur.clear();
            }
            _ => cur.push(ch),
        }
    }
    let t = cur.trim();
    if !t.is_empty() {
        out.push(t.to_string());
    }
    out
}

/// Draft values for the Routing modal: rule list plus the selected rule editor
/// and top-level routing/geo/port settings.
pub struct RoutingDraft {
    pub rules: Vec<RoutingRule>,
    pub selected: Option<usize>,
    pub editing_new: bool,
    pub rule_type_idx: usize,
    pub remark: TextEdit,
    pub domain_full: TextEdit,
    pub domain_suffix: TextEdit,
    pub domain_keyword: TextEdit,
    pub domain_regex: TextEdit,
    pub geosite: TextEdit,
    pub ip_cidr: TextEdit,
    pub geoip: TextEdit,
    pub ip_ext: TextEdit,
    pub ports: TextEdit,
    pub source_ports: TextEdit,
    pub network_idx: usize,
    pub protocol: TextEdit,
    pub inbound_tags: TextEdit,
    pub process_name: TextEdit,
    pub source_ip: TextEdit,
    pub outbound: TextEdit,
    pub enabled: bool,
    // Top-level settings
    pub default_outbound: TextEdit,
    pub preset_idx: usize,
    pub strategy_xray_idx: usize,
    pub strategy_singbox_idx: usize,
    pub freedom_xray_idx: usize,
    pub freedom_singbox_idx: usize,
    pub geo_source: TextEdit,
    pub srs_source: TextEdit,
    pub template_source: TextEdit,
    pub geo_interval: TextEdit,
    pub custom_singbox: TextEdit,
    pub custom_xray: TextEdit,
    pub second_port: TextEdit,
    pub lan_port: TextEdit,
    pub import_text: TextEdit,
    pub export_text: TextEdit,
    pub import_url: TextEdit,
    pub import_path: TextEdit,
    pub status: Option<String>,
    pub error: Option<String>,
    pub url_pending: bool,
    pub url_base: Vec<RoutingRule>,
}

impl RoutingDraft {
    pub fn new() -> Self {
        Self::from_settings(&Settings::default())
    }

    pub fn from_settings(s: &Settings) -> Self {
        let r = &s.routing;
        let preset = RoutingPreset::from_tag(&r.preset);
        let preset_idx = RoutingPreset::ALL
            .iter()
            .position(|p| *p == preset)
            .unwrap_or(0);
        let strategy_xray_idx = match r.routing_domain_strategy_xray.as_str() {
            "IPIfNonMatch" => 1,
            "IPOnDemand" => 2,
            _ => 0,
        };
        let strategy_singbox_idx = match r.routing_domain_strategy_singbox.as_str() {
            "prefer_ipv6" => 1,
            "ipv4_only" => 2,
            "ipv6_only" => 3,
            _ => 0,
        };
        let freedom_xray_idx = match r.freedom_domain_strategy_xray.as_str() {
            "UseIP" => 1,
            "UseIPv4" => 2,
            "UseIPv6" => 3,
            _ => 0,
        };
        let freedom_singbox_idx = match r.freedom_domain_strategy_singbox.as_str() {
            "prefer_ipv4" => 1,
            "prefer_ipv6" => 2,
            "ipv4_only" => 3,
            "ipv6_only" => 4,
            _ => 0,
        };
        let mut draft = Self {
            rules: r.rules.clone(),
            selected: None,
            editing_new: false,
            rule_type_idx: 0,
            remark: TextEdit::new(""),
            domain_full: TextEdit::new(""),
            domain_suffix: TextEdit::new(""),
            domain_keyword: TextEdit::new(""),
            domain_regex: TextEdit::new(""),
            geosite: TextEdit::new(""),
            ip_cidr: TextEdit::new(""),
            geoip: TextEdit::new(""),
            ip_ext: TextEdit::new(""),
            ports: TextEdit::new(""),
            source_ports: TextEdit::new(""),
            network_idx: 0,
            protocol: TextEdit::new(""),
            inbound_tags: TextEdit::new(""),
            process_name: TextEdit::new(""),
            source_ip: TextEdit::new(""),
            outbound: TextEdit::new("proxy"),
            enabled: true,
            default_outbound: TextEdit::new(r.default_outbound.clone()),
            preset_idx,
            strategy_xray_idx,
            strategy_singbox_idx,
            freedom_xray_idx,
            freedom_singbox_idx,
            geo_source: TextEdit::new(r.geo_source_url.clone()),
            srs_source: TextEdit::new(r.srs_source_url.clone()),
            template_source: TextEdit::new(r.route_rules_template_source_url.clone()),
            geo_interval: TextEdit::new(r.geo_update_interval_hours.to_string()),
            custom_singbox: TextEdit::new(r.custom_ruleset_path_singbox.clone()),
            custom_xray: TextEdit::new(r.custom_ruleset_path_xray.clone()),
            second_port: TextEdit::new(if r.second_port == 0 {
                String::new()
            } else {
                r.second_port.to_string()
            }),
            lan_port: TextEdit::new(if r.lan_port == 0 {
                String::new()
            } else {
                r.lan_port.to_string()
            }),
            import_text: TextEdit::new(""),
            export_text: TextEdit::new(""),
            import_url: TextEdit::new(""),
            import_path: TextEdit::new(""),
            status: None,
            error: None,
            url_pending: false,
            url_base: Vec::new(),
        };
        if !draft.rules.is_empty() {
            draft.selected = Some(0);
            let rule = draft.rules[0].clone();
            draft.load_rule(&rule);
        } else {
            draft.clear_rule_fields();
        }
        draft
    }

    pub fn clear_rule_fields(&mut self) {
        self.rule_type_idx = 0;
        self.remark = TextEdit::new("");
        self.domain_full = TextEdit::new("");
        self.domain_suffix = TextEdit::new("");
        self.domain_keyword = TextEdit::new("");
        self.domain_regex = TextEdit::new("");
        self.geosite = TextEdit::new("");
        self.ip_cidr = TextEdit::new("");
        self.geoip = TextEdit::new("");
        self.ip_ext = TextEdit::new("");
        self.ports = TextEdit::new("");
        self.source_ports = TextEdit::new("");
        self.network_idx = 0;
        self.protocol = TextEdit::new("");
        self.inbound_tags = TextEdit::new("");
        self.process_name = TextEdit::new("");
        self.source_ip = TextEdit::new("");
        self.outbound = TextEdit::new("proxy");
        self.enabled = true;
    }

    pub fn load_rule(&mut self, rule: &RoutingRule) {
        self.rule_type_idx = match rule.rule_type {
            RuleType::Routing => 0,
            RuleType::Dns => 1,
            RuleType::All => 2,
        };
        self.remark = TextEdit::new(rule.remark.clone());
        self.domain_full = TextEdit::new(rule.domain_full.join(", "));
        self.domain_suffix = TextEdit::new(rule.domain_suffix.join(", "));
        self.domain_keyword = TextEdit::new(rule.domain_keyword.join(", "));
        self.domain_regex = TextEdit::new(rule.domain_regex.join(", "));
        self.geosite = TextEdit::new(rule.geosite.join(", "));
        self.ip_cidr = TextEdit::new(rule.ip_cidr.join(", "));
        self.geoip = TextEdit::new(rule.geoip.join(", "));
        self.ip_ext = TextEdit::new(rule.ip_ext.join(", "));
        self.ports = TextEdit::new(rule.ports.join(", "));
        self.source_ports = TextEdit::new(rule.source_ports.join(", "));
        self.network_idx = match rule.network.as_str() {
            "tcp" => 1,
            "udp" => 2,
            "tcp,udp" => 3,
            _ => 0,
        };
        self.protocol = TextEdit::new(rule.protocol.join(", "));
        self.inbound_tags = TextEdit::new(rule.inbound_tags.join(", "));
        self.process_name = TextEdit::new(rule.process_name.join(", "));
        self.source_ip = TextEdit::new(rule.source_ip.join(", "));
        self.outbound = TextEdit::new(if rule.outbound.trim().is_empty() {
            "proxy".to_string()
        } else {
            rule.outbound.clone()
        });
        self.enabled = rule.enabled;
    }

    pub fn build_rule(&self) -> RoutingRule {
        let mut rule = RoutingRule {
            id: String::new(),
            enabled: self.enabled,
            remark: self.remark.text.trim().to_string(),
            rule_type: match self.rule_type_idx {
                1 => RuleType::Dns,
                2 => RuleType::All,
                _ => RuleType::Routing,
            },
            domain_full: split_list_text(&self.domain_full.text),
            domain_suffix: split_list_text(&self.domain_suffix.text),
            domain_keyword: split_list_text(&self.domain_keyword.text),
            domain_regex: split_regex_text(&self.domain_regex.text),
            geosite: split_list_text(&self.geosite.text),
            ip_cidr: split_list_text(&self.ip_cidr.text),
            geoip: split_list_text(&self.geoip.text),
            ip_ext: split_list_text(&self.ip_ext.text),
            ports: split_list_text(&self.ports.text),
            source_ports: split_list_text(&self.source_ports.text),
            network: match self.network_idx {
                1 => "tcp".to_string(),
                2 => "udp".to_string(),
                3 => "tcp,udp".to_string(),
                _ => String::new(),
            },
            protocol: split_list_text(&self.protocol.text),
            inbound_tags: split_list_text(&self.inbound_tags.text),
            process_name: split_list_text(&self.process_name.text),
            source_ip: split_list_text(&self.source_ip.text),
            outbound: {
                let o = self.outbound.text.trim();
                if o.is_empty() {
                    "proxy".to_string()
                } else {
                    o.to_string()
                }
            },
        };
        sanitize_rule(&mut rule);
        rule
    }
}

pub const DNS_STRATEGIES: [&str; 4] = ["AsIs", "UseIP", "UseIPv4", "UseIPv6"];

fn dns_strategy_index(value: &str) -> usize {
    match canonical_dns_strategy(value).as_str() {
        "UseIP" => 1,
        "UseIPv4" => 2,
        "UseIPv6" => 3,
        _ => 0,
    }
}

/// Draft values for the DNS modal: basic + FakeIP + query controls, the shared
/// DNS rule list (RoutingRule entries with type DNS/All), and raw per-core JSON.
pub struct DnsDraft {
    pub enabled: bool,
    pub use_system_hosts: bool,
    pub add_common_hosts: bool,
    pub hosts: TextEdit,
    pub direct_dns: TextEdit,
    pub remote_dns: TextEdit,
    pub bootstrap_dns: TextEdit,
    pub direct_expected_ips: TextEdit,
    pub fakeip_enabled: bool,
    pub fakeip_global: bool,
    pub fakeip_ipv4_range: TextEdit,
    pub fakeip_ipv6_enabled: bool,
    pub fakeip_ipv6_range: TextEdit,
    pub fakeip_filter: TextEdit,
    pub block_aaaa: bool,
    pub block_binding_query: bool,
    pub block_svcb_https: bool,
    pub serve_stale: bool,
    pub parallel_query: bool,
    pub strategy_freedom_idx: usize,
    pub strategy_proxy_idx: usize,
    pub strategy_proxy_dial_idx: usize,
    /// Shared with Settings::happy_eyeballs (not duplicated in DnsSettings).
    pub happy_eyeballs: bool,
    /// Full routing rule list; DNS/All rule types are shown in the DNS modal.
    pub rules: Vec<RoutingRule>,
    pub xray_dns_json: TextEdit,
    pub singbox_dns_json: TextEdit,
    pub status: Option<String>,
    pub error: Option<String>,
}

impl DnsDraft {
    pub fn new() -> Self {
        Self::from_settings(&Settings::default())
    }

    pub fn from_settings(s: &Settings) -> Self {
        let d = &s.dns;
        Self {
            enabled: d.enabled,
            use_system_hosts: d.use_system_hosts,
            add_common_hosts: d.add_common_hosts,
            hosts: TextEdit::new(d.hosts.clone()),
            direct_dns: TextEdit::new(d.direct_dns.clone()),
            remote_dns: TextEdit::new(d.remote_dns.clone()),
            bootstrap_dns: TextEdit::new(d.bootstrap_dns.clone()),
            direct_expected_ips: TextEdit::new(d.direct_expected_ips.clone()),
            fakeip_enabled: d.fakeip_enabled,
            fakeip_global: d.fakeip_global,
            fakeip_ipv4_range: TextEdit::new(d.fakeip_ipv4_range.clone()),
            fakeip_ipv6_enabled: d.fakeip_ipv6_enabled,
            fakeip_ipv6_range: TextEdit::new(d.fakeip_ipv6_range.clone()),
            fakeip_filter: TextEdit::new(d.fakeip_filter.clone()),
            block_aaaa: d.block_aaaa,
            block_binding_query: d.block_binding_query,
            block_svcb_https: d.block_svcb_https,
            serve_stale: d.serve_stale,
            parallel_query: d.parallel_query,
            strategy_freedom_idx: dns_strategy_index(&d.strategy_freedom),
            strategy_proxy_idx: dns_strategy_index(&d.strategy_proxy),
            strategy_proxy_dial_idx: dns_strategy_index(&d.strategy_proxy_dial),
            happy_eyeballs: s.happy_eyeballs.enabled,
            rules: s.routing.rules.clone(),
            xray_dns_json: TextEdit::new(d.xray_dns_json.clone()),
            singbox_dns_json: TextEdit::new(d.singbox_dns_json.clone()),
            status: None,
            error: None,
        }
    }
}

/// Draft values for the TUN & system integration modal.
pub struct IntegrationDraft {
    // TUN
    pub tun_enabled: bool,
    pub tun_integration: String,
    pub tun_stack: String,
    pub tun_mtu: TextEdit,
    pub tun_interface: TextEdit,
    pub tun_auto_route: bool,
    pub tun_strict_route: bool,
    pub tun_auto_redirect: bool,
    pub tun_ipv4: TextEdit,
    pub tun_ipv6: TextEdit,
    pub tun_icmp_policy: String,
    pub tun_auto_system_dns: bool,
    pub tun_dns_mode: String,
    pub tun_route_addresses: TextEdit,
    pub tun_route_exclude: TextEdit,
    pub tun_platform_http_proxy: bool,
    // System proxy
    pub sysproxy_enabled: bool,
    pub sysproxy_mode: String,
    pub sysproxy_type: String,
    pub sysproxy_pac: TextEdit,
    pub sysproxy_script: TextEdit,
    pub sysproxy_exceptions: TextEdit,
    pub sysproxy_not_proxy_local: bool,
    pub sysproxy_protocol: String,
    pub sysproxy_backend: String,
    // Startup & tray
    pub start_on_boot: bool,
    pub tray_enabled: bool,
    pub tray_hide_on_close: bool,
    pub tray_auto_hide: bool,
    pub tray_show_in_dock: bool,
    pub tray_single_instance: bool,
    pub error: Option<String>,
    pub status: Option<String>,
}

impl IntegrationDraft {
    pub fn new() -> Self {
        Self::from_settings(&Settings::default())
    }

    pub fn from_settings(s: &Settings) -> Self {
        let t = &s.tun;
        let sp = &s.system_proxy_settings;
        let tr = &s.tray;
        Self {
            tun_enabled: t.enabled,
            tun_integration: bifrost_core::canonical_integration(&t.integration),
            tun_stack: bifrost_core::canonical_stack(&t.stack),
            tun_mtu: TextEdit::new(t.mtu.to_string()),
            tun_interface: TextEdit::new(t.interface_name.clone()),
            tun_auto_route: t.auto_route,
            tun_strict_route: t.strict_route,
            tun_auto_redirect: t.auto_redirect,
            tun_ipv4: TextEdit::new(t.ipv4_address.clone()),
            tun_ipv6: TextEdit::new(t.ipv6_address.clone()),
            tun_icmp_policy: bifrost_core::canonical_icmp_policy(&t.icmp_policy),
            tun_auto_system_dns: t.auto_system_dns,
            tun_dns_mode: bifrost_core::canonical_dns_mode(&t.dns_mode),
            tun_route_addresses: TextEdit::new(t.route_addresses.clone()),
            tun_route_exclude: TextEdit::new(t.route_exclude_addresses.clone()),
            tun_platform_http_proxy: t.platform_http_proxy,
            sysproxy_enabled: s.system_proxy,
            sysproxy_mode: bifrost_core::system_proxy::canonical_mode(&sp.mode),
            sysproxy_type: bifrost_core::system_proxy::canonical_proxy_type(&sp.proxy_type),
            sysproxy_pac: TextEdit::new(sp.pac_url.clone()),
            sysproxy_script: TextEdit::new(sp.custom_script_path.clone()),
            sysproxy_exceptions: TextEdit::new(sp.exceptions.clone()),
            sysproxy_not_proxy_local: sp.not_proxy_local,
            sysproxy_protocol: bifrost_core::system_proxy::canonical_protocol(&sp.protocol),
            sysproxy_backend: bifrost_core::system_proxy::canonical_backend(&sp.backend),
            start_on_boot: s.start_on_boot,
            tray_enabled: tr.enabled,
            tray_hide_on_close: tr.hide_on_close,
            tray_auto_hide: tr.auto_hide_on_startup,
            tray_show_in_dock: tr.show_in_dock,
            tray_single_instance: tr.single_instance,
            error: None,
            status: None,
        }
    }

    /// Validate the draft and build `(system_proxy_enabled, TunSettings,
    /// SystemProxySettings, TraySettings, start_on_boot)`.
    pub fn build(
        &self,
    ) -> Result<(bool, TunSettings, SystemProxySettings, TraySettings, bool), String> {
        let mtu = self
            .tun_mtu
            .text
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|v| (1280..=65_535).contains(v))
            .ok_or("TUN MTU must be between 1280 and 65535.")?;
        let tun = TunSettings {
            enabled: self.tun_enabled,
            integration: bifrost_core::canonical_integration(&self.tun_integration),
            stack: bifrost_core::canonical_stack(&self.tun_stack),
            mtu,
            interface_name: self.tun_interface.text.trim().to_string(),
            auto_route: self.tun_auto_route,
            strict_route: self.tun_strict_route,
            auto_redirect: self.tun_auto_redirect,
            ipv4_address: self.tun_ipv4.text.trim().to_string(),
            ipv6_address: self.tun_ipv6.text.trim().to_string(),
            icmp_policy: bifrost_core::canonical_icmp_policy(&self.tun_icmp_policy),
            auto_system_dns: self.tun_auto_system_dns,
            dns_mode: bifrost_core::canonical_dns_mode(&self.tun_dns_mode),
            route_addresses: self.tun_route_addresses.text.trim().to_string(),
            route_exclude_addresses: self.tun_route_exclude.text.trim().to_string(),
            platform_http_proxy: self.tun_platform_http_proxy,
        };
        validate_tun(&tun)?;

        let mut sp = SystemProxySettings {
            mode: bifrost_core::system_proxy::canonical_mode(&self.sysproxy_mode),
            proxy_type: bifrost_core::system_proxy::canonical_proxy_type(&self.sysproxy_type),
            pac_url: self.sysproxy_pac.text.trim().to_string(),
            custom_script_path: self.sysproxy_script.text.trim().to_string(),
            exceptions: self.sysproxy_exceptions.text.trim().to_string(),
            not_proxy_local: self.sysproxy_not_proxy_local,
            protocol: bifrost_core::system_proxy::canonical_protocol(&self.sysproxy_protocol),
            backend: bifrost_core::system_proxy::canonical_backend(&self.sysproxy_backend),
        };
        if self.sysproxy_enabled
            && sp.mode != "leave"
            && sp.proxy_type == "pac"
            && sp.pac_url.is_empty()
        {
            return Err("PAC mode needs a PAC URL or local PAC file path.".into());
        }
        bifrost_core::system_proxy::sanitize_settings(&mut sp);

        let tray = TraySettings {
            enabled: self.tray_enabled,
            hide_on_close: self.tray_hide_on_close,
            auto_hide_on_startup: self.tray_auto_hide,
            show_in_dock: self.tray_show_in_dock,
            single_instance: self.tray_single_instance,
        };
        Ok((self.sysproxy_enabled, tun, sp, tray, self.start_on_boot))
    }
}

struct ParsedTuning {
    mux: MuxSettings,
    fragment: FragmentSettings,
    kcp: KcpSettings,
    grpc: GrpcSettings,
    happy_eyeballs: HappyEyeballsSettings,
    hysteria: HysteriaSettings,
    sniffing: SniffingSettings,
    default_fingerprint: String,
    default_user_agent: String,
    send_through: String,
    bind_interface: String,
    pre_resolve_domains: bool,
    cache_file_enabled: bool,
    ipv6_enabled: bool,
}

fn parse_u32_in(text: &str, min: u32, max: u32) -> Option<u32> {
    text.trim().parse::<u32>().ok().filter(|v| *v >= min && *v <= max)
}

fn valid_packet_or_range(text: &str, allow_zero: bool) -> bool {
    let t = text.trim().to_ascii_lowercase();
    if t == "tlshello" {
        return true;
    }
    let (a, b) = match t.split_once('-') {
        Some((a, b)) => (a.trim(), Some(b.trim())),
        None => (t.as_str(), None),
    };
    let Ok(lo) = a.parse::<u32>() else {
        return false;
    };
    if !allow_zero && lo == 0 {
        return false;
    }
    match b {
        Some(b) => {
            let Ok(hi) = b.parse::<u32>() else {
                return false;
            };
            hi >= lo
        }
        None => true,
    }
}

fn valid_range_list(text: &str, allow_zero: bool) -> bool {
    let parts: Vec<&str> = text
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    !parts.is_empty()
        && parts
            .into_iter()
            .all(|part| valid_packet_or_range(part, allow_zero))
}

fn parse_tuning(d: &TuningDraft) -> Result<ParsedTuning, String> {
    let xray_concurrency = parse_u32_in(&d.mux_xray_concurrency.text, 1, 1024)
        .ok_or("Mux concurrency: 1–1024.")? as u16;
    let xudp = d
        .mux_xray_xudp_concurrency
        .text
        .trim()
        .parse::<i32>()
        .ok()
        .filter(|v| (-1..=1024).contains(v))
        .ok_or("Mux XUDP concurrency: -1–1024.")?;
    let udp443 = match d.mux_xray_udp443.as_str() {
        "allow" | "skip" => d.mux_xray_udp443.clone(),
        _ => "reject".to_string(),
    };
    let sbox_protocol = match d.mux_sbox_protocol.as_str() {
        "h2mux" | "yamux" | "smux" => d.mux_sbox_protocol.clone(),
        _ => "smux".to_string(),
    };
    let sbox_max_connections = parse_u32_in(&d.mux_sbox_max_connections.text, 1, 1024)
        .ok_or("sing-box max connections: 1–1024.")?;

    let packets = d.fragment_packets.text.trim().to_ascii_lowercase();
    if !valid_packet_or_range(&packets, false) {
        return Err("Fragment packets must be tlshello or a range like 1-3.".into());
    }
    let lengths = d.fragment_lengths.text.trim().to_string();
    if !valid_range_list(&lengths, false) {
        return Err("Fragment lengths: comma-separated ranges like 50-100.".into());
    }
    let delays = d.fragment_delays.text.trim().to_string();
    if !valid_range_list(&delays, true) {
        return Err("Fragment delays: comma-separated ranges like 10-20.".into());
    }
    let max_split = d.fragment_max_split.text.trim().to_string();
    if !valid_packet_or_range(&max_split, true) {
        return Err("Max split: 0 or a range like 5-10.".into());
    }

    let mtu = parse_u32_in(&d.kcp_mtu.text, 21, 65_535).ok_or("KCP MTU: 21–65535.")?;
    let tti = parse_u32_in(&d.kcp_tti.text, 10, 1000).ok_or("KCP TTI: 10–1000.")?;
    let uplink = parse_u32_in(&d.kcp_uplink.text, 0, 100_000)
        .ok_or("KCP uplink capacity: 0–100000.")?;
    let downlink = parse_u32_in(&d.kcp_downlink.text, 0, 100_000)
        .ok_or("KCP downlink capacity: 0–100000.")?;
    let cwnd = parse_u32_in(&d.kcp_cwnd.text, 1, 1000).ok_or("KCP cwnd multiplier: 1–1000.")?;
    let max_window = parse_u32_in(&d.kcp_max_window.text, 0, 1_000_000_000)
        .ok_or("KCP max sending window: 0–1000000000.")?;

    let grpc_idle = parse_u32_in(&d.grpc_idle.text, 1, 86_400)
        .ok_or("gRPC idle timeout: 1–86400 s.")?;
    let grpc_health = parse_u32_in(&d.grpc_health.text, 1, 86_400)
        .ok_or("gRPC health check timeout: 1–86400 s.")?;
    let grpc_window = parse_u32_in(&d.grpc_initial_window.text, 0, 16_777_216)
        .ok_or("gRPC initial window size: 0–16777216.")?;

    let happy_delay = parse_u32_in(&d.happy_try_delay.text, 1, 10_000)
        .ok_or("Happy Eyeballs delay: 1–10000 ms.")?;
    let happy_interleave = parse_u32_in(&d.happy_interleave.text, 1, 64)
        .ok_or("Happy Eyeballs interleave: 1–64.")?;
    let happy_max = parse_u32_in(&d.happy_max_try.text, 1, 64)
        .ok_or("Happy Eyeballs max concurrent try: 1–64.")?;

    let hy_up = parse_u32_in(&d.hysteria_up.text, 0, 100_000)
        .ok_or("Hysteria upload: 0–100000 Mbps.")?;
    let hy_down = parse_u32_in(&d.hysteria_down.text, 0, 100_000)
        .ok_or("Hysteria download: 0–100000 Mbps.")?;
    let hy_hop = parse_u32_in(&d.hysteria_hop.text, 5, 3600)
        .ok_or("Hysteria hop interval: 5–3600 s.")?;

    let send_through = d.send_through.text.trim().to_string();
    if !send_through.is_empty() && send_through.parse::<std::net::Ipv4Addr>().is_err() {
        return Err("Send through must be a valid IPv4 address or empty.".into());
    }
    let bind_interface = d.bind_interface.text.trim().to_string();
    if bind_interface.chars().any(char::is_whitespace) {
        return Err("Bind interface must not contain whitespace.".into());
    }

    let default_fingerprint = d.default_fingerprint.text.trim().to_string();
    let default_user_agent = d.default_user_agent.text.trim().to_string();

    let mut dest_override = Vec::new();
    for item in d.sniffing_dest_override.text.split(',') {
        let v = item.trim().to_ascii_lowercase();
        if v.is_empty() {
            continue;
        }
        if !matches!(v.as_str(), "http" | "tls" | "quic" | "fakedns") {
            return Err("Dest override types: http, tls, quic, fakedns.".into());
        }
        if !dest_override.contains(&v) {
            dest_override.push(v);
        }
    }

    Ok(ParsedTuning {
        mux: MuxSettings {
            enabled: d.mux_enabled,
            xray_concurrency,
            xray_xudp_concurrency: xudp,
            xray_xudp_proxy_udp443: udp443,
            singbox_protocol: sbox_protocol,
            singbox_max_connections: sbox_max_connections,
            singbox_padding: d.mux_sbox_padding,
        },
        fragment: FragmentSettings {
            enabled: d.fragment_enabled,
            packets,
            lengths,
            delays,
            max_split,
            final_split: d.fragment_final_split,
        },
        kcp: KcpSettings {
            mtu,
            tti,
            uplink_capacity: uplink,
            downlink_capacity: downlink,
            cwnd_multiplier: cwnd,
            max_sending_window: max_window,
        },
        grpc: GrpcSettings {
            idle_timeout: grpc_idle,
            health_check_timeout: grpc_health,
            permit_without_stream: d.grpc_permit,
            initial_windows_size: grpc_window,
        },
        happy_eyeballs: HappyEyeballsSettings {
            enabled: d.happy_enabled,
            try_delay_ms: happy_delay,
            prioritize_ipv6: d.happy_prioritize_ipv6,
            interleave: happy_interleave,
            max_concurrent_try: happy_max,
        },
        hysteria: HysteriaSettings {
            up_mbps: hy_up,
            down_mbps: hy_down,
            hop_interval_secs: hy_hop,
        },
        sniffing: SniffingSettings {
            enabled: d.sniffing_enabled,
            dest_override,
            route_only: d.sniffing_route_only,
        },
        default_fingerprint,
        default_user_agent,
        send_through,
        bind_interface,
        pre_resolve_domains: d.pre_resolve_domains,
        cache_file_enabled: d.cache_file_enabled,
        ipv6_enabled: d.ipv6_enabled,
    })
}

struct DemoStarting {
    core: CoreKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DemoTestKind {
    Tcp,
    Real,
    Speed,
    Udp,
}

struct DemoPendingTest {
    ids: Vec<String>,
    done_at: f64,
    kind: DemoTestKind,
}

struct DemoPendingRefresh {
    id: String,
    done_at: f64,
}

/// Draft for the Export / sharing dialog (share links, Base64 list, v2rayN URIs, full config).
pub struct ExportDraft {
    pub title: String,
    pub ids: Vec<String>,
    pub single_profile: Option<String>,
    /// 0 share links, 1 Base64 link list, 2 v2rayN internal URI, 3 full client config.
    pub format_idx: usize,
    pub preview: String,
    pub path: TextEdit,
    pub error: Option<String>,
}

impl Default for ExportDraft {
    fn default() -> Self {
        Self {
            title: "Export".to_string(),
            ids: Vec::new(),
            single_profile: None,
            format_idx: 0,
            preview: String::new(),
            path: TextEdit::new(""),
            error: None,
        }
    }
}

/// Pending restore awaiting explicit confirmation in [`Dialog::ConfirmRestore`].
pub struct PendingRestore {
    pub text: String,
    pub source: String,
    pub mode: bifrost_core::RestoreMode,
    pub summary: bifrost_core::BackupSummary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteBackupKind {
    Check,
    Upload,
    Download,
}

pub enum RemoteBackupPayload {
    Unit,
    BackupText(String),
}

/// Background WebDAV operation tracked from `State::poll` (never blocks the UI thread).
pub struct RemoteBackupJob {
    pub kind: RemoteBackupKind,
    pub rx: Receiver<Result<RemoteBackupPayload, String>>,
}

/// Per-core update check/download state shown in the Updates dialog.
#[derive(Clone, Default)]
pub struct UpdateCoreState {
    pub path: Option<PathBuf>,
    pub current_version: Option<String>,
    pub latest_version: Option<String>,
    pub newer: bool,
    pub notes: String,
    pub url: String,
    pub prerelease: bool,
    pub asset: Option<ReleaseAsset>,
    pub downloaded: Option<DownloadedCore>,
    pub status: Option<String>,
}

/// Results delivered by background update-check / download / install workers.
pub enum UpdateJobResult {
    App(Result<AppUpdateInfo, String>),
    Core(Result<CoreUpdateInfo, String>),
    Downloaded(Result<(CoreKind, DownloadedCore), String>),
    Installed(CoreKind, Result<PathBuf, String>),
}

pub struct UpdateJob {
    pub rx: Receiver<UpdateJobResult>,
}

pub struct State {
    pub backend: Option<Backend>,
    pub snapshot: Snapshot,
    pub revision: u64,
    pub demo: bool,

    // Navigation
    pub page: Page,
    pub group: GroupFilter,
    pub search: TextEdit,
    pub dialog: Dialog,
    pub menu: Option<MenuKind>,

    // Dialog fields
    pub sub_name: TextEdit,
    pub sub_url: TextEdit,
    pub sub_error: Option<String>,
    pub import_text: TextEdit,
    pub import_group: TextEdit,
    pub import_error: Option<String>,
    pub custom_name: TextEdit,
    pub custom_config: TextEdit,
    pub custom_core: CoreChoice,
    pub custom_error: Option<String>,
    pub rename_name: TextEdit,
    pub rename_error: Option<String>,
    pub sub_edit: SubEditDraft,
    pub server_draft: ServerDraft,

    // 3.9 sharing / export / backup state
    pub share_link: String,
    pub share_title: String,
    pub share_subtitle: String,
    pub share_error: Option<String>,
    pub share_profile_id: Option<String>,
    pub share_qr: Option<rune::Pixels>,
    pub export_draft: ExportDraft,
    pub backup_path: TextEdit,
    pub backup_mode_idx: usize,
    pub backup_error: Option<String>,
    pub backup_status: Option<String>,
    pub restore_pending: Option<PendingRestore>,
    pub restore_error: Option<String>,
    pub webdav_url: TextEdit,
    pub webdav_user: TextEdit,
    pub webdav_pass: TextEdit,
    pub webdav_dir: TextEdit,
    pub webdav_error: Option<String>,
    pub webdav_status: Option<String>,
    pub remote_job: Option<RemoteBackupJob>,

    // 3.10 log viewer / live Clash views / shortcuts / updates
    pub log_filter: TextEdit,
    pub log_source_core: bool,
    pub log_paused: bool,
    pub log_auto_refresh: bool,
    pub log_last_refresh: f64,
    pub clash_tab: usize,
    pub clash_paused: bool,
    pub clash_filter: TextEdit,
    pub clash_mixin: TextEdit,
    pub clash_selected_group: Option<String>,
    pub clash_error: Option<String>,
    pub clash_last_conn_refresh: f64,
    pub clash_last_proxy_refresh: f64,
    pub shortcut_drafts: Vec<(String, TextEdit)>,
    pub shortcuts_in_app: bool,
    pub shortcuts_global: bool,
    pub shortcuts_error: Option<String>,
    pub updates_app_url: TextEdit,
    pub updates_sing_url: TextEdit,
    pub updates_xray_url: TextEdit,
    pub updates_prerelease: bool,
    pub updates_use_proxy: bool,
    pub updates_app_status: Option<String>,
    pub updates_app_info: Option<AppUpdateInfo>,
    pub updates_core: HashMap<String, UpdateCoreState>,
    pub updates_error: Option<String>,
    pub updates_status: Option<String>,
    pub updates_job: Option<UpdateJob>,
    pub hotkey_ids: HashMap<String, rune::ShortcutId>,

    // Multi-select / regex / view state
    pub batch_mode: bool,
    pub multi_selected: HashSet<String>,
    pub regex_input: TextEdit,
    pub regex_applied: String,
    pub regex_error: Option<String>,
    remark_regex: Option<regex::Regex>,
    remark_regex_literal: bool,
    window_observed: Cell<(u32, u32)>,
    window_pending_at: Option<f64>,

    // Settings drafts
    pub s_theme: ThemePref,
    pub s_mixed_port: TextEdit,
    pub s_api_port: TextEdit,
    pub s_sing_box: TextEdit,
    pub s_xray: TextEdit,
    pub s_test_url: TextEdit,
    pub s_timeout: TextEdit,
    pub s_speed_url: TextEdit,
    pub s_speed_timeout: TextEdit,
    pub s_speed_page_size: TextEdit,
    pub s_speed_ping_url: TextEdit,
    pub s_udp_target: TextEdit,
    pub s_mixed_concurrency: TextEdit,
    pub s_real_concurrency: TextEdit,
    pub s_tcp_concurrency: TextEdit,
    pub s_test_preset: String,
    pub s_auto_test_after_update: bool,
    pub s_auto_remove_invalid: bool,
    pub s_auto_sort_after_test: bool,
    pub s_remove_invalid_from_results: bool,
    pub s_user_agent: TextEdit,
    pub s_auto_update: TextEdit,
    pub s_sub_convert_url: TextEdit,
    pub s_sub_update_use_proxy: bool,
    pub s_sub_update_selected_groups: Vec<String>,
    pub s_system_proxy: bool,
    pub s_bypass_lan: bool,
    pub s_keep_older: bool,
    pub s_stats_enabled: bool,
    pub s_ip_api_url: TextEdit,
    pub s_core_map: std::collections::BTreeMap<String, CoreChoice>,
    pub s_sing_box_template: TextEdit,
    pub s_xray_template: TextEdit,
    pub s_tuning: TuningDraft,
    pub s_ui_accent: String,
    pub s_ui_font_idx: usize,
    pub s_ui_scale_idx: usize,
    pub s_ui_language_idx: usize,
    pub s_ui_double_click: bool,
    pub s_log_level: String,
    pub s_log_to_file: bool,
    pub s_clash_conn_ms: TextEdit,
    pub s_clash_proxy_ms: TextEdit,
    pub s_clash_mixin: TextEdit,
    pub s_errors: SettingsErrors,
    /// Routing modal drafts.
    pub routing_draft: RoutingDraft,
    /// DNS modal drafts.
    pub dns_draft: DnsDraft,
    /// TUN / system proxy / tray integration modal drafts.
    pub integration_draft: IntegrationDraft,
    /// App handle attached by main for tray/window integration.
    pub app_handle: Option<rune::AppHandle<State>>,
    /// Live tray icon, managed from `sync_desktop`.
    pub tray: Option<rune::Tray>,
    pub tray_signature: String,
    pub tray_attempted: bool,
    pub last_dock_icon: Option<bool>,

    /// Sidebar sun/moon override of the resolved theme (instant, not persisted).
    pub ui_dark: Option<bool>,
    /// Last poll clock (seconds since start).
    pub clock: f64,

    // Toasts
    pub dismissed: HashSet<u64>,
    pub notice_seen: HashMap<u64, f64>,
    pub local_toasts: Vec<LocalToast>,
    pub next_local_id: u64,

    /// Connection rows ignore stray presses until this clock time after a dialog closes (the
    /// release that dismisses a dialog must never activate the row underneath it).
    pub row_guard_until: f64,

    // Demo timers
    demo_running_at: Option<f64>,
    demo_starting: Option<DemoStarting>,
    demo_pending_tests: Vec<DemoPendingTest>,
    demo_pending_refresh: Vec<DemoPendingRefresh>,
    demo_test_seq: u64,

    pub v2rayn_hint: Option<PathBuf>,
    pub config_dir: PathBuf,
}

pub fn demo_scene_requested() -> bool {
    let args: Vec<String> = std::env::args().collect();
    let has_scene = args
        .windows(2)
        .any(|w| w[0] == "--scene" && w[1].starts_with("demo"));
    let listing = args
        .iter()
        .any(|a| a == "--list-scenes" || a == "--help" || a == "-h" || a.starts_with("--list-"));
    has_scene || listing
}

/// Opening window size restored from saved view preferences (demo/headless
/// mode always starts at the standard 1220x800 frame).
pub fn initial_window_size() -> (f32, f32) {
    if demo_scene_requested() {
        return (1220.0, 800.0);
    }
    let view = bifrost_core::load_state(&bifrost_core::default_config_dir())
        .settings
        .view;
    let w = view
        .window_width
        .map(|v| v as f32)
        .unwrap_or(1220.0)
        .clamp(980.0, 7680.0);
    let h = view
        .window_height
        .map(|v| v as f32)
        .unwrap_or(800.0)
        .clamp(640.0, 4320.0);
    (w, h)
}

impl State {
    pub fn new() -> State {
        let demo = demo_scene_requested();
        let config_dir = bifrost_core::default_config_dir();
        let mut state = State {
            backend: None,
            snapshot: Snapshot::default(),
            revision: 0,
            demo,
            page: Page::Connections,
            group: GroupFilter::All,
            search: TextEdit::new(""),
            dialog: Dialog::None,
            menu: None,
            sub_name: TextEdit::new(""),
            sub_url: TextEdit::new(""),
            sub_error: None,
            import_text: TextEdit::new(""),
            import_group: TextEdit::new("Manual"),
            import_error: None,
            custom_name: TextEdit::new(""),
            custom_config: TextEdit::new(""),
            custom_core: CoreChoice::Auto,
            custom_error: None,
            rename_name: TextEdit::new(""),
            rename_error: None,
            sub_edit: SubEditDraft::default(),
            server_draft: ServerDraft::default(),
            share_link: String::new(),
            share_title: String::new(),
            share_subtitle: String::new(),
            share_error: None,
            share_profile_id: None,
            share_qr: None,
            export_draft: ExportDraft::default(),
            backup_path: TextEdit::new(""),
            backup_mode_idx: 0,
            backup_error: None,
            backup_status: None,
            restore_pending: None,
            restore_error: None,
            webdav_url: TextEdit::new(""),
            webdav_user: TextEdit::new(""),
            webdav_pass: TextEdit::new(""),
            webdav_dir: TextEdit::new(""),
            webdav_error: None,
            webdav_status: None,
            remote_job: None,
            log_filter: TextEdit::new(""),
            log_source_core: false,
            log_paused: false,
            log_auto_refresh: true,
            log_last_refresh: 0.0,
            clash_tab: 0,
            clash_paused: false,
            clash_filter: TextEdit::new(""),
            clash_mixin: TextEdit::new(""),
            clash_selected_group: None,
            clash_error: None,
            clash_last_conn_refresh: 0.0,
            clash_last_proxy_refresh: 0.0,
            shortcut_drafts: Vec::new(),
            shortcuts_in_app: true,
            shortcuts_global: false,
            shortcuts_error: None,
            updates_app_url: TextEdit::new(""),
            updates_sing_url: TextEdit::new(""),
            updates_xray_url: TextEdit::new(""),
            updates_prerelease: false,
            updates_use_proxy: false,
            updates_app_status: None,
            updates_app_info: None,
            updates_core: HashMap::new(),
            updates_error: None,
            updates_status: None,
            updates_job: None,
            hotkey_ids: HashMap::new(),
            batch_mode: false,
            multi_selected: HashSet::new(),
            regex_input: TextEdit::new(""),
            regex_applied: String::new(),
            regex_error: None,
            remark_regex: None,
            remark_regex_literal: false,
            window_observed: Cell::new((0, 0)),
            window_pending_at: None,
            s_theme: ThemePref::System,
            s_mixed_port: TextEdit::new(""),
            s_api_port: TextEdit::new(""),
            s_sing_box: TextEdit::new(""),
            s_xray: TextEdit::new(""),
            s_test_url: TextEdit::new(""),
            s_timeout: TextEdit::new(""),
            s_speed_url: TextEdit::new(""),
            s_speed_timeout: TextEdit::new(""),
            s_speed_page_size: TextEdit::new(""),
            s_speed_ping_url: TextEdit::new(""),
            s_udp_target: TextEdit::new(""),
            s_mixed_concurrency: TextEdit::new(""),
            s_real_concurrency: TextEdit::new(""),
            s_tcp_concurrency: TextEdit::new(""),
            s_test_preset: "balanced".to_string(),
            s_auto_test_after_update: false,
            s_auto_remove_invalid: false,
            s_auto_sort_after_test: false,
            s_remove_invalid_from_results: false,
            s_user_agent: TextEdit::new(""),
            s_auto_update: TextEdit::new(""),
            s_sub_convert_url: TextEdit::new(""),
            s_sub_update_use_proxy: false,
            s_sub_update_selected_groups: Vec::new(),
            s_system_proxy: false,
            s_bypass_lan: true,
            s_keep_older: true,
            s_stats_enabled: false,
            s_ip_api_url: TextEdit::new(""),
            s_core_map: std::collections::BTreeMap::new(),
            s_sing_box_template: TextEdit::new(""),
            s_xray_template: TextEdit::new(""),
            s_tuning: TuningDraft::new(),
            s_ui_accent: "default".to_string(),
            s_ui_font_idx: 0,
            s_ui_scale_idx: 1,
            s_ui_language_idx: 0,
            s_ui_double_click: true,
            s_log_level: "warn".to_string(),
            s_log_to_file: true,
            s_clash_conn_ms: TextEdit::new("1000"),
            s_clash_proxy_ms: TextEdit::new("3000"),
            s_clash_mixin: TextEdit::new(""),
            s_errors: SettingsErrors::default(),
            routing_draft: RoutingDraft::new(),
            dns_draft: DnsDraft::new(),
            integration_draft: IntegrationDraft::new(),
            app_handle: None,
            tray: None,
            tray_signature: String::new(),
            tray_attempted: false,
            last_dock_icon: None,
            ui_dark: None,
            clock: 0.0,
            dismissed: HashSet::new(),
            notice_seen: HashMap::new(),
            local_toasts: Vec::new(),
            next_local_id: LOCAL_ID_BASE,
            row_guard_until: 0.0,
            demo_running_at: None,
            demo_starting: None,
            demo_pending_tests: Vec::new(),
            demo_pending_refresh: Vec::new(),
            demo_test_seq: 0,
            v2rayn_hint: None,
            config_dir,
        };
        if state.demo {
            state.load_demo_data(true);
        }
        state
    }

    // ---------------------------------------------------------------------
    // Lifecycle (live backend)
    // ---------------------------------------------------------------------

    pub fn setup(&mut self, wake: rune::Waker) {
        if self.demo || self.backend.is_some() {
            return;
        }
        let waker: Wake = Arc::new(move || wake());
        let backend = Backend::load(self.config_dir.clone(), waker);
        self.snapshot = backend.snapshot();
        self.revision = backend.revision();
        self.v2rayn_hint = Backend::v2rayn_default_path();
        self.backend = Some(backend);
    }

    pub fn shutdown(&self) {
        if let Some(b) = &self.backend {
            b.shutdown();
        }
    }

    /// Called at the start of every frame. Compares the backend revision, advances demo timers
    /// and toasts, and returns `true` only when visible state changed.
    pub fn poll(&mut self, clock: f64) -> bool {
        self.clock = clock;
        let mut changed = false;
        if !self.demo {
            if let Some(b) = &self.backend {
                let rev = b.revision();
                if rev != self.revision {
                    self.revision = rev;
                    self.snapshot = b.snapshot();
                    changed = true;
                }
            }
        } else {
            changed |= self.advance_demo(clock);
        }
        if !self.demo
            && self.dialog == Dialog::Routing
            && self.routing_draft.url_pending
        {
            let latest = self.snapshot.settings.routing.rules.clone();
            if latest != self.routing_draft.url_base {
                let count = latest.len();
                self.routing_draft.rules = latest;
                self.routing_draft.url_pending = false;
                self.routing_draft.url_base.clear();
                self.routing_draft.editing_new = false;
                if let Some(first) = self.routing_draft.rules.first().cloned() {
                    self.routing_draft.selected = Some(0);
                    self.routing_draft.load_rule(&first);
                } else {
                    self.routing_draft.selected = None;
                    self.routing_draft.clear_rule_fields();
                }
                self.routing_draft.error = None;
                self.routing_draft.status = Some(format!("Imported {count} rules from URL"));
                changed = true;
            }
        }
        if let Some(job) = &self.remote_job {
            match job.rx.try_recv() {
                Ok(result) => {
                    let kind = job.kind;
                    self.remote_job = None;
                    self.handle_remote_result(kind, result);
                    changed = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    let kind = self.remote_job.take().map(|j| j.kind);
                    if let Some(kind) = kind {
                        self.handle_remote_result(
                            kind,
                            Err("WebDAV worker stopped unexpectedly".to_string()),
                        );
                        changed = true;
                    }
                }
            }
        }
        // ---- 3.10 background update jobs + auto-refreshing log/Clash views ----
        let update_result = match &self.updates_job {
            Some(job) => match job.rx.try_recv() {
                Ok(r) => Some(Ok(r)),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    Some(Err("Update worker stopped unexpectedly".to_string()))
                }
            },
            None => None,
        };
        if let Some(res) = update_result {
            self.updates_job = None;
            match res {
                Ok(r) => {
                    self.handle_update_result(r);
                    changed = true;
                }
                Err(e) => {
                    self.updates_error = Some(e);
                    changed = true;
                }
            }
        }
        if self.dialog == Dialog::Logs
            && self.log_auto_refresh
            && !self.log_paused
            && !self.demo
            && self.clock - self.log_last_refresh >= 1.0
        {
            self.log_last_refresh = self.clock;
            if let Some(b) = &self.backend {
                b.refresh_core_log();
            }
        }
        if self.dialog == Dialog::Clash && !self.clash_paused && !self.demo {
            let settings = self.snapshot.settings.clone();
            let conn_secs = settings.clash.connections_interval_ms as f64 / 1000.0;
            let proxy_secs = settings.clash.proxies_interval_ms as f64 / 1000.0;
            if self.clock - self.clash_last_conn_refresh >= conn_secs {
                self.clash_last_conn_refresh = self.clock;
                if let Some(b) = &self.backend {
                    b.refresh_clash_connections();
                }
            }
            if self.clock - self.clash_last_proxy_refresh >= proxy_secs {
                self.clash_last_proxy_refresh = self.clock;
                if let Some(b) = &self.backend {
                    b.refresh_clash_proxies();
                }
            }
        }
        changed |= self.tick_toasts(clock);
        changed |= self.persist_window_if_changed(clock);
        changed
    }

    /// How long until the next poll tick, or `None` when the app is idle and should draw nothing.
    ///
    /// Fast ticks (~180 ms) cover states that change on their own soon: a starting engine, demo
    /// timers, busy flags and local toasts. A running engine (live traffic arrives about once a
    /// second) and backend notices only need a relaxed ~500 ms tick. When stopped or failed with
    /// nothing pending there is no wake at all; the backend waker or user input drives the next
    /// frame.
    pub fn tick_delay(&self) -> Option<Duration> {
        let live_dialog = (self.dialog == Dialog::Logs
            && self.log_auto_refresh
            && !self.log_paused
            && !self.demo)
            || (self.dialog == Dialog::Clash && !self.clash_paused && !self.demo);
        let fast = matches!(self.snapshot.engine, EngineStatus::Starting { .. })
            || self.demo_running_at.is_some()
            || self.any_busy()
            || !self.demo_pending_tests.is_empty()
            || !self.demo_pending_refresh.is_empty()
            || !self.local_toasts.is_empty()
            || self.remote_job.is_some()
            || self.updates_job.is_some()
            || live_dialog;
        if fast {
            return Some(Duration::from_millis(180));
        }
        let slow = matches!(self.snapshot.engine, EngineStatus::Running { .. })
            || !self.visible_backend_notices().is_empty();
        if slow {
            return Some(Duration::from_millis(500));
        }
        None
    }

    pub fn any_busy(&self) -> bool {
        let b = &self.snapshot.busy;
        !b.refreshing_subs.is_empty()
            || b.real_testing
            || b.tcp_testing
            || b.speed_testing
            || b.udp_testing
            || b.importing
    }

    // ---------------------------------------------------------------------
    // Demo data & timers
    // ---------------------------------------------------------------------

    /// Installs the synthetic demo dataset. `connected` starts with a running engine, an active
    /// node and live speeds.
    pub fn load_demo_data(&mut self, connected: bool) {
        let now = now_unix();
        let subs = demo::demo_subscriptions(now);
        let profiles = demo::demo_profiles(&subs, now);
        let first_id = profiles.first().map(|p| p.id.clone());
        let mut delays = HashMap::new();
        for (id, d) in demo::demo_delays(&profiles) {
            delays.insert(
                id,
                match d {
                    DemoDelay::Ok(ms) => DelayState::Ok { ms, real: false },
                    DemoDelay::Failed(m) => DelayState::Failed {
                        message: m.into(),
                        real: false,
                    },
                },
            );
        }
        let traffic = if connected {
            Traffic {
                up_bps: 402_653,
                down_bps: 2_457_600,
                total_up: 214_958_080,
                total_down: 1_286_432_768,
                connections: 14,
            }
        } else {
            Traffic::default()
        };
        let engine = if connected {
            EngineStatus::Running {
                core: CoreKind::SingBox,
                since: now - 2 * demo::HOUR - 5 * 60,
            }
        } else {
            EngineStatus::Stopped
        };
        let mut stats = std::collections::BTreeMap::new();
        let mut ip_info = HashMap::new();
        let mut profile_speeds = HashMap::new();
        let day = now / 86_400;
        for (i, p) in profiles.iter().enumerate() {
            if i < 10 {
                let up = 12_000_000u64 + (i as u64) * 3_100_000;
                let down = 86_000_000u64 + (i as u64) * 17_500_000;
                stats.insert(
                    p.id.clone(),
                    ProfileStats {
                        up: up * 3,
                        down: down * 3,
                        today_up: up,
                        today_down: down,
                        day,
                    },
                );
            }
            if i % 3 == 0 || i == 1 {
                ip_info.insert(
                    p.id.clone(),
                    IpInfo {
                        ip: format!("203.0.113.{}", 20 + i),
                        country: ["JP", "DE", "SG", "US", "NL", "GB"][i % 6].to_string(),
                        asn: format!("AS6450{i} Example Network"),
                    },
                );
            }
        }
        if connected {
            if let Some(id) = &first_id {
                profile_speeds.insert(id.clone(), (402_653u64, 2_457_600u64));
            }
        }
        // Synthetic 3.7 measurement results so scenes show speed / UDP readouts.
        let mut speeds = HashMap::new();
        let mut udp_delays = HashMap::new();
        for (i, p) in profiles.iter().enumerate() {
            match i {
                0 => {
                    speeds.insert(
                        p.id.clone(),
                        SpeedState::Ok {
                            bytes_per_sec: 11_200_000,
                            bytes: 1_048_576,
                            elapsed_ms: 94,
                        },
                    );
                    udp_delays.insert(p.id.clone(), UdpState::Ok { ms: 38 });
                }
                1 => {
                    speeds.insert(
                        p.id.clone(),
                        SpeedState::Ok {
                            bytes_per_sec: 8_400_000,
                            bytes: 1_048_576,
                            elapsed_ms: 125,
                        },
                    );
                }
                2 => {
                    udp_delays.insert(p.id.clone(), UdpState::Ok { ms: 64 });
                }
                5 => {
                    speeds.insert(
                        p.id.clone(),
                        SpeedState::Ok {
                            bytes_per_sec: 15_800_000,
                            bytes: 1_048_576,
                            elapsed_ms: 66,
                        },
                    );
                    udp_delays.insert(p.id.clone(), UdpState::Ok { ms: 121 });
                }
                12 => {
                    speeds.insert(
                        p.id.clone(),
                        SpeedState::Failed {
                            message: "timeout".into(),
                        },
                    );
                    udp_delays.insert(
                        p.id.clone(),
                        UdpState::Failed {
                            message: "timeout".into(),
                        },
                    );
                }
                15 => {
                    speeds.insert(
                        p.id.clone(),
                        SpeedState::Ok {
                            bytes_per_sec: 6_100_000,
                            bytes: 1_048_576,
                            elapsed_ms: 172,
                        },
                    );
                }
                _ => {}
            }
        }
        let clash_connections = if connected {
            demo::demo_clash_connections(&profiles, now)
        } else {
            Vec::new()
        };
        let clash_proxies = if connected {
            demo::demo_proxy_groups(&profiles)
        } else {
            Vec::new()
        };
        self.snapshot = Snapshot {
            subscriptions: subs,
            profiles,
            settings: demo::demo_settings(),
            active_id: if connected { first_id.clone() } else { None },
            selected_id: first_id,
            engine,
            traffic,
            delays,
            speeds,
            udp_delays,
            busy: Busy::default(),
            notices: Vec::new(),
            logs: demo::demo_logs(),
            core_log: demo::demo_core_log(),
            cores: demo::demo_cores(),
            policy_groups: Vec::new(),
            stats,
            profile_speeds,
            ip_info,
            clash_connections,
            clash_proxies,
            clash_error: None,
            revision: 1,
        };
        self.reset_ui();
    }

    /// Resets navigation, dialogs, search and toast bookkeeping (not the snapshot).
    pub fn reset_ui(&mut self) {
        self.page = Page::Connections;
        self.group = GroupFilter::All;
        self.search = TextEdit::new("");
        self.dialog = Dialog::None;
        self.row_guard_until = 0.0;
        self.menu = None;
        self.sub_error = None;
        self.import_error = None;
        self.rename_error = None;
        self.batch_mode = false;
        self.multi_selected.clear();
        self.regex_input = TextEdit::new("");
        self.regex_applied.clear();
        self.regex_error = None;
        self.remark_regex = None;
        self.remark_regex_literal = false;
        self.menu = None;
        self.dismissed.clear();
        self.notice_seen.clear();
        self.local_toasts.clear();
        self.next_local_id = LOCAL_ID_BASE;
        self.demo_running_at = None;
        self.demo_starting = None;
        self.demo_pending_tests.clear();
        self.demo_pending_refresh.clear();
        self.ui_dark = None;
        self.remote_job = None;
        self.restore_pending = None;
        self.backup_error = None;
        self.backup_status = None;
        self.webdav_error = None;
        self.webdav_status = None;
        self.log_filter = TextEdit::new("");
        self.log_source_core = false;
        self.log_paused = false;
        self.log_auto_refresh = true;
        self.log_last_refresh = 0.0;
        self.clash_tab = 0;
        self.clash_paused = false;
        self.clash_filter = TextEdit::new("");
        self.clash_mixin = TextEdit::new("");
        self.clash_selected_group = None;
        self.clash_error = None;
        self.clash_last_conn_refresh = 0.0;
        self.clash_last_proxy_refresh = 0.0;
        self.shortcut_drafts.clear();
        self.shortcuts_error = None;
        self.updates_job = None;
        self.updates_error = None;
        self.updates_status = None;
        self.updates_app_status = None;
        self.updates_app_info = None;
        self.updates_core.clear();
    }

    fn bump_demo(&mut self) {
        self.snapshot.revision = self.snapshot.revision.wrapping_add(1);
    }

    fn advance_demo(&mut self, clock: f64) -> bool {
        let mut changed = false;
        if let Some(at) = self.demo_running_at
            && clock >= at
        {
            self.demo_running_at = None;
            let core = self
                .demo_starting
                .take()
                .map(|s| s.core)
                .unwrap_or(CoreKind::SingBox);
            self.snapshot.engine = EngineStatus::Running {
                core,
                since: now_unix(),
            };
            changed = true;
        }
        // Latency / speed / UDP tests finishing
        let mut i = 0;
        let mut completed_any = false;
        while i < self.demo_pending_tests.len() {
            if clock >= self.demo_pending_tests[i].done_at {
                let pending = self.demo_pending_tests.remove(i);
                for (k, id) in pending.ids.iter().enumerate() {
                    // A newer test may have replaced this entry; still resolve it.
                    match pending.kind {
                        DemoTestKind::Tcp | DemoTestKind::Real => {
                            let real = pending.kind == DemoTestKind::Real;
                            let ms = demo_latency(id, real, self.demo_test_seq, k as u64);
                            self.snapshot.delays.insert(
                                id.clone(),
                                DelayState::Ok { ms, real },
                            );
                        }
                        DemoTestKind::Speed => {
                            let (bytes_per_sec, bytes, elapsed_ms) =
                                demo_speed_sample(id, self.demo_test_seq, k as u64);
                            self.snapshot.speeds.insert(
                                id.clone(),
                                SpeedState::Ok {
                                    bytes_per_sec,
                                    bytes,
                                    elapsed_ms,
                                },
                            );
                        }
                        DemoTestKind::Udp => {
                            let ms = demo_latency(id, true, self.demo_test_seq, k as u64 + 7);
                            self.snapshot
                                .udp_delays
                                .insert(id.clone(), UdpState::Ok { ms });
                        }
                    }
                }
                completed_any = true;
                changed = true;
            } else {
                i += 1;
            }
        }
        if !self
            .demo_pending_tests
            .iter()
            .any(|p| p.kind == DemoTestKind::Tcp)
            && self.snapshot.busy.tcp_testing
        {
            self.snapshot.busy.tcp_testing = false;
            changed = true;
        }
        if !self
            .demo_pending_tests
            .iter()
            .any(|p| p.kind == DemoTestKind::Real)
            && self.snapshot.busy.real_testing
        {
            self.snapshot.busy.real_testing = false;
            changed = true;
        }
        if !self
            .demo_pending_tests
            .iter()
            .any(|p| p.kind == DemoTestKind::Speed)
            && self.snapshot.busy.speed_testing
        {
            self.snapshot.busy.speed_testing = false;
            changed = true;
        }
        if !self
            .demo_pending_tests
            .iter()
            .any(|p| p.kind == DemoTestKind::Udp)
            && self.snapshot.busy.udp_testing
        {
            self.snapshot.busy.udp_testing = false;
            changed = true;
        }
        if completed_any {
            changed |= self.demo_apply_post_test_workflow();
        }
        // Subscription refreshes finishing
        let mut j = 0;
        while j < self.demo_pending_refresh.len() {
            if clock >= self.demo_pending_refresh[j].done_at {
                let pending = self.demo_pending_refresh.remove(j);
                self.finish_demo_refresh(&pending.id);
                changed = true;
            } else {
                j += 1;
            }
        }
        changed
    }

    fn finish_demo_refresh(&mut self, id: &str) {
        self.snapshot.busy.refreshing_subs.remove(id);
        let now = now_unix();
        let Some(idx) = self.snapshot.subscriptions.iter().position(|s| s.id == id) else {
            return;
        };
        let was_error = self.snapshot.subscriptions[idx].last_error.is_some();
        let name = self.snapshot.subscriptions[idx].name.clone();
        self.snapshot.subscriptions[idx].last_error = None;
        self.snapshot.subscriptions[idx].updated_at = Some(now);
        let existing = self
            .snapshot
            .profiles
            .iter()
            .filter(|p| p.sub_id.as_deref() == Some(id))
            .count();
        let mut refreshed_ids: Vec<String> = Vec::new();
        if was_error && existing == 0 {
            let sub = self.snapshot.subscriptions[idx].clone();
            let profiles = demo::recovered_profiles(&sub, now);
            let n = profiles.len();
            refreshed_ids = profiles.iter().map(|p| p.id.clone()).collect();
            self.snapshot.profiles.extend(profiles);
            self.push_local_toast(
                NoticeKind::Success,
                format!("“{name}” is back online · {n} connections loaded"),
            );
        } else if existing == 0 {
            let sub = self.snapshot.subscriptions[idx].clone();
            let profiles = demo::synthetic_profiles(&sub, now);
            // synthetic_profiles already sets the sub id; dedupe against the current list.
            let mut added = 0usize;
            for p in profiles {
                let duplicate = self
                    .snapshot
                    .profiles
                    .iter()
                    .any(|q| q.id == p.id || q.dedupe_key() == p.dedupe_key());
                if !duplicate {
                    refreshed_ids.push(p.id.clone());
                    self.snapshot.profiles.push(p);
                    added += 1;
                }
            }
            self.push_local_toast(
                NoticeKind::Success,
                format!("“{name}” updated · {added} connections loaded"),
            );
        } else {
            self.push_local_toast(
                NoticeKind::Success,
                format!("“{name}” updated · {existing} connections"),
            );
        }
        if self.snapshot.settings.auto_test_after_update && !refreshed_ids.is_empty() {
            self.run_test_kind(refreshed_ids, DemoTestKind::Tcp);
        }
    }

    fn demo_apply_post_test_workflow(&mut self) -> bool {
        let settings = self.snapshot.settings.clone();
        let mut changed = false;
        if settings.auto_remove_invalid {
            let ids: HashSet<String> = self
                .snapshot
                .profiles
                .iter()
                .filter(|p| {
                    matches!(self.snapshot.delays.get(&p.id), Some(DelayState::Failed { .. }))
                        || matches!(
                            self.snapshot.speeds.get(&p.id),
                            Some(SpeedState::Failed { .. })
                        )
                        || matches!(
                            self.snapshot.udp_delays.get(&p.id),
                            Some(UdpState::Failed { .. })
                        )
                })
                .map(|p| p.id.clone())
                .collect();
            if !ids.is_empty() {
                let n = self.demo_delete_ids(&ids);
                if n > 0 {
                    self.push_local_toast(
                        NoticeKind::Info,
                        format!(
                            "Auto-removed {n} invalid {}",
                            if n == 1 { "connection" } else { "connections" }
                        ),
                    );
                    changed = true;
                }
            }
        }
        if settings.auto_sort_after_test {
            let n = sort_profiles_by_delay_in_groups(
                &mut self.snapshot.profiles,
                &self.snapshot.delays,
            );
            if n > 0 {
                self.push_local_toast(
                    NoticeKind::Info,
                    format!("Auto-sorted {n} connections by test result"),
                );
                changed = true;
            }
        }
        if settings.remove_invalid_from_results {
            let before = self.snapshot.delays.len()
                + self.snapshot.speeds.len()
                + self.snapshot.udp_delays.len();
            self.snapshot
                .delays
                .retain(|_, d| !matches!(d, DelayState::Failed { .. }));
            self.snapshot
                .speeds
                .retain(|_, s| !matches!(s, SpeedState::Failed { .. }));
            self.snapshot
                .udp_delays
                .retain(|_, u| !matches!(u, UdpState::Failed { .. }));
            let after = self.snapshot.delays.len()
                + self.snapshot.speeds.len()
                + self.snapshot.udp_delays.len();
            let removed = before.saturating_sub(after);
            if removed > 0 {
                self.push_local_toast(
                    NoticeKind::Info,
                    format!("Cleared {removed} failed test results"),
                );
                changed = true;
            }
        }
        if changed {
            self.bump_demo();
        }
        changed
    }

    // ---------------------------------------------------------------------
    // Toasts
    // ---------------------------------------------------------------------

    pub fn push_local_toast(&mut self, kind: NoticeKind, text: impl Into<String>) {
        let id = self.next_local_id;
        self.next_local_id = self.next_local_id.wrapping_add(1);
        self.local_toasts.push(LocalToast {
            id,
            kind,
            text: text.into(),
            born: self.clock,
        });
        if self.local_toasts.len() > 6 {
            let extra = self.local_toasts.len() - 6;
            self.local_toasts.drain(0..extra);
        }
    }

    fn visible_backend_notices(&self) -> Vec<&bifrost_core::Notice> {
        self.snapshot
            .notices
            .iter()
            .filter(|n| !self.dismissed.contains(&n.id))
            .collect()
    }

    /// The toasts currently on screen: backend notices followed by local toasts, newest last,
    /// capped at three.
    pub fn visible_toasts(&self) -> Vec<ToastItem> {
        let mut items: Vec<ToastItem> = self
            .visible_backend_notices()
            .into_iter()
            .map(|n| ToastItem {
                id: n.id,
                kind: n.kind,
                text: n.text.clone(),
            })
            .collect();
        for t in &self.local_toasts {
            items.push(ToastItem {
                id: t.id,
                kind: t.kind,
                text: t.text.clone(),
            });
        }
        if items.len() > 3 {
            let extra = items.len() - 3;
            items.drain(0..extra);
        }
        items
    }

    fn tick_toasts(&mut self, clock: f64) -> bool {
        let mut changed = false;
        // Local toasts
        let before = self.local_toasts.len();
        self.local_toasts.retain(|t| clock - t.born < TOAST_TTL);
        if self.local_toasts.len() != before {
            changed = true;
        }
        // Backend notices: first-seen timestamps + auto-dismiss after TTL.
        let ids: Vec<u64> = self
            .snapshot
            .notices
            .iter()
            .map(|n| n.id)
            .filter(|id| !self.dismissed.contains(id))
            .collect();
        for id in &ids {
            match self.notice_seen.get(id).copied() {
                None => {
                    self.notice_seen.insert(*id, clock);
                }
                Some(seen) if clock - seen >= TOAST_TTL => {
                    self.dismissed.insert(*id);
                    changed = true;
                }
                _ => {}
            }
        }
        let live: HashSet<u64> = ids.iter().copied().collect();
        self.notice_seen.retain(|id, _| live.contains(id));
        changed
    }

    pub fn dismiss_toast(&mut self, id: u64) {
        if id >= LOCAL_ID_BASE {
            self.local_toasts.retain(|t| t.id != id);
            return;
        }
        self.dismissed.insert(id);
        if self.demo {
            self.snapshot.notices.retain(|n| n.id != id);
        } else if let Some(b) = &self.backend {
            b.dismiss_notice(id);
        }
    }

    // ---------------------------------------------------------------------
    // Queries
    // ---------------------------------------------------------------------

    pub fn active_profile(&self) -> Option<&Profile> {
        let id = self.snapshot.active_id.as_deref()?;
        self.snapshot.profile(id)
    }

    pub fn selected_profile(&self) -> Option<&Profile> {
        let id = self.snapshot.selected_id.as_deref()?;
        self.snapshot.profile(id)
    }

    pub fn is_active(&self, id: &str) -> bool {
        self.snapshot.active_id.as_deref() == Some(id)
            && matches!(
                self.snapshot.engine,
                EngineStatus::Running { .. } | EngineStatus::Starting { .. }
            )
    }

    pub fn is_refreshing(&self, sub_id: &str) -> bool {
        self.snapshot.busy.refreshing_subs.contains(sub_id)
    }

    pub fn sub_name(&self, sub_id: Option<&str>) -> String {
        match sub_id {
            Some(id) => self
                .snapshot
                .subscriptions
                .iter()
                .find(|s| s.id == id)
                .map(|s| s.name.clone())
                .unwrap_or_else(|| "Ungrouped".to_owned()),
            None => "Ungrouped".to_owned(),
        }
    }

    pub fn count_for_sub(&self, sub_id: &str) -> usize {
        self.snapshot
            .profiles
            .iter()
            .filter(|p| p.sub_id.as_deref() == Some(sub_id))
            .count()
    }

    pub fn delay_of(&self, id: &str) -> Option<DelayView<'_>> {
        self.snapshot.delays.get(id).map(|d| match d {
            DelayState::Testing => DelayView::Testing,
            DelayState::Ok { ms, real } => DelayView::Ok {
                ms: *ms,
                real: *real,
            },
            DelayState::Failed { message, real } => DelayView::Failed {
                message: message.as_str(),
                real: *real,
            },
        })
    }

    pub fn speed_of(&self, id: &str) -> Option<&SpeedState> {
        self.snapshot.speeds.get(id)
    }

    pub fn udp_of(&self, id: &str) -> Option<&UdpState> {
        self.snapshot.udp_delays.get(id)
    }

    pub fn query(&self) -> String {
        self.search.text.trim().to_lowercase()
    }

    /// Whether a remarks regex filter is currently applied.
    pub fn has_regex_filter(&self) -> bool {
        self.remark_regex.is_some()
    }

    fn matches_regex_filter(&self, p: &Profile) -> bool {
        match &self.remark_regex {
            Some(re) => re.is_match(&p.remarks),
            None => true,
        }
    }

    /// Apply the remarks regex filter (Enter / Apply). Invalid patterns show
    /// an error and fall back to a case-insensitive literal match.
    pub fn apply_regex_filter(&mut self) {
        let pattern = self.regex_input.text.trim().to_string();
        if pattern.is_empty() {
            self.regex_applied.clear();
            self.regex_error = None;
            self.remark_regex = None;
            self.remark_regex_literal = false;
            return;
        }
        match compile_remarks_filter(&pattern) {
            Ok(re) => {
                self.regex_applied = pattern;
                self.regex_error = None;
                self.remark_regex = re;
                self.remark_regex_literal = false;
            }
            Err(e) => {
                self.regex_applied = pattern.clone();
                self.regex_error = Some(format!("Invalid regex — using literal match ({e})"));
                self.remark_regex = compile_literal_filter(&pattern);
                self.remark_regex_literal = true;
            }
        }
    }

    pub fn clear_regex_filter(&mut self) {
        self.regex_input = TextEdit::new("");
        self.regex_applied.clear();
        self.regex_error = None;
        self.remark_regex = None;
        self.remark_regex_literal = false;
    }

    fn matches_query(&self, p: &Profile, q: &str) -> bool {
        if q.is_empty() {
            return true;
        }
        let group = self.sub_name(p.sub_id.as_deref());
        let hay = format!(
            "{} {} {} {} {} {}",
            p.remarks,
            p.address,
            p.protocol.label(),
            p.protocol.tag(),
            p.transport_label(),
            group
        )
        .to_lowercase();
        q.split_whitespace().all(|term| hay.contains(term))
    }

    pub fn group_sub_id(&self) -> Option<&str> {
        match &self.group {
            GroupFilter::Sub(id) => Some(id.as_str()),
            GroupFilter::All => None,
        }
    }

    pub fn group_sub(&self) -> Option<&Subscription> {
        let id = self.group_sub_id()?;
        self.snapshot.subscriptions.iter().find(|s| s.id == id)
    }

    /// All profiles in the current group matching the search query and regex filter.
    pub fn visible_profiles(&self) -> Vec<&Profile> {
        let q = self.query();
        let group = self.group_sub_id();
        self.snapshot
            .profiles
            .iter()
            .filter(|p| group.is_none_or(|g| p.sub_id.as_deref() == Some(g)))
            .filter(|p| self.matches_query(p, &q))
            .filter(|p| self.matches_regex_filter(p))
            .collect()
    }

    /// Whether the search row should be shown for the current view.
    pub fn show_search(&self) -> bool {
        if self.snapshot.profiles.is_empty() {
            return false;
        }
        !self.query().is_empty()
            || !self.regex_applied.is_empty()
            || !self.regex_input.text.trim().is_empty()
            || !self.visible_profiles().is_empty()
    }

    /// Entries for the connection list, inserting group headers in the All view when not
    /// searching.
    pub fn list_entries(&self) -> Vec<ListEntry<'_>> {
        let q = self.query();
        let filter_active = !q.is_empty() || self.has_regex_filter();
        let mut out = Vec::new();
        if matches!(self.group, GroupFilter::All) && !filter_active {
            let mut placed = vec![false; self.snapshot.profiles.len()];
            for sub in &self.snapshot.subscriptions {
                let mut rows: Vec<&Profile> = Vec::new();
                for (pi, p) in self.snapshot.profiles.iter().enumerate() {
                    if p.sub_id.as_deref() == Some(sub.id.as_str()) {
                        placed[pi] = true;
                        rows.push(p);
                    }
                }
                if !rows.is_empty() {
                    out.push(ListEntry::Header {
                        title: sub.name.as_str(),
                        count: rows.len(),
                        sub_id: Some(sub.id.as_str()),
                        error: false,
                        refreshing: self.is_refreshing(&sub.id),
                        collapsed: sub.collapsed,
                    });
                    if !sub.collapsed {
                        out.extend(rows.into_iter().map(ListEntry::Row));
                    }
                }
            }
            let mut ungrouped: Vec<&Profile> = Vec::new();
            for (pi, p) in self.snapshot.profiles.iter().enumerate() {
                if !placed[pi] {
                    ungrouped.push(p);
                }
            }
            if !ungrouped.is_empty() {
                out.push(ListEntry::Header {
                    title: "Ungrouped",
                    count: ungrouped.len(),
                    sub_id: None,
                    error: false,
                    refreshing: false,
                    collapsed: false,
                });
                out.extend(ungrouped.into_iter().map(ListEntry::Row));
            }
        } else {
            out.extend(self.visible_profiles().into_iter().map(ListEntry::Row));
        }
        out
    }

    pub fn group_title(&self) -> String {
        match &self.group {
            GroupFilter::All => "All connections".to_owned(),
            GroupFilter::Sub(id) => self
                .snapshot
                .subscriptions
                .iter()
                .find(|s| &s.id == id)
                .map(|s| s.name.clone())
                .unwrap_or_else(|| "Connections".to_owned()),
        }
    }

    pub fn group_subtitle(&self) -> String {
        let now = now_unix();
        match self.group_sub() {
            None => {
                let n = self.snapshot.profiles.len();
                let groups = self.snapshot.subscriptions.len();
                format!(
                    "{} {} · {} {}",
                    n,
                    if n == 1 { "connection" } else { "connections" },
                    groups,
                    if groups == 1 { "group" } else { "groups" }
                )
            }
            Some(sub) => {
                let n = self.count_for_sub(&sub.id);
                let nodes = format!(
                    "{} {}",
                    n,
                    if n == 1 { "connection" } else { "connections" }
                );
                match sub.kind {
                    SubKind::Local => format!("Local group · {nodes}"),
                    SubKind::Remote => match (&sub.last_error, sub.updated_at) {
                        (Some(_), _) => format!("{nodes} · update failed"),
                        (None, Some(ts)) => {
                            format!("{nodes} · updated {}", theme::fmt_relative(ts, now))
                        }
                        (None, None) => format!("{nodes} · never updated"),
                    },
                }
            }
        }
    }

    // ---------------------------------------------------------------------
    // Selection & connection control
    // ---------------------------------------------------------------------

    pub fn select_profile(&mut self, id: Option<String>) {
        if self.demo {
            self.snapshot.selected_id = id;
            self.bump_demo();
        } else if let Some(b) = &self.backend {
            b.select_profile(id.as_deref());
        }
    }

    pub fn connect(&mut self, id: &str) {
        if self.demo {
            self.demo_connect(id, false);
        } else if let Some(b) = &self.backend {
            b.connect(id);
        }
    }

    /// Double-click on a row: connect unless that node is already active and connected.
    pub fn row_activate(&mut self, id: &str) {
        self.select_profile(Some(id.to_owned()));
        if self.is_active(id) {
            return;
        }
        self.connect(id);
    }

    pub fn disconnect(&mut self) {
        if self.demo {
            self.snapshot.active_id = None;
            self.snapshot.engine = EngineStatus::Stopped;
            self.snapshot.traffic = Traffic::default();
            self.demo_running_at = None;
            self.demo_starting = None;
            self.bump_demo();
        } else if let Some(b) = &self.backend {
            b.disconnect();
        }
    }

    pub fn reconnect(&mut self) {
        if self.demo {
            if let Some(id) = self.snapshot.active_id.clone() {
                self.demo_connect(&id, true);
            }
        } else if let Some(b) = &self.backend {
            b.reconnect();
        }
    }

    fn demo_connect(&mut self, id: &str, force: bool) {
        let Some(profile) = self.snapshot.profile(id).cloned() else {
            return;
        };
        if !force
            && self.snapshot.active_id.as_deref() == Some(id)
            && matches!(self.snapshot.engine, EngineStatus::Running { .. })
        {
            return;
        }
        let core = match resolve_profile_core(&profile, &self.snapshot.settings) {
            Ok(CoreChoice::Xray) => CoreKind::Xray,
            Ok(CoreChoice::SingBox) | Ok(CoreChoice::Auto) => CoreKind::SingBox,
            Err(e) => {
                self.push_local_toast(
                    NoticeKind::Error,
                    format!("{}: {}", profile.display_name(), e),
                );
                return;
            }
        };
        self.snapshot.active_id = Some(id.to_owned());
        self.snapshot.selected_id = Some(id.to_owned());
        self.snapshot.engine = EngineStatus::Starting {
            core,
            profile: Some(id.to_owned()),
        };
        self.snapshot.traffic = Traffic::default();
        self.demo_starting = Some(DemoStarting { core });
        self.demo_running_at = Some(self.clock + 0.9);
        self.bump_demo();
    }

    /// Header Connect / Disconnect / Retry button.
    pub fn toggle_connect(&mut self) {
        match &self.snapshot.engine {
            EngineStatus::Running { .. } | EngineStatus::Starting { .. } => self.disconnect(),
            EngineStatus::Failed { .. } => {
                if self.snapshot.active_id.is_some() {
                    self.reconnect();
                } else {
                    self.connect_selected_or_first();
                }
            }
            EngineStatus::Stopped => self.connect_selected_or_first(),
        }
    }

    fn connect_selected_or_first(&mut self) {
        let visible_ids: HashSet<String> = self
            .visible_profiles()
            .into_iter()
            .map(|p| p.id.clone())
            .collect();
        let selected = self
            .snapshot
            .selected_id
            .clone()
            .filter(|id| self.snapshot.profile(id).is_some());
        let active = self
            .snapshot
            .active_id
            .clone()
            .filter(|id| self.snapshot.profile(id).is_some());
        // Prefer what the user can see right now, then fall back to any saved selection.
        let target = selected
            .clone()
            .filter(|id| visible_ids.contains(id))
            .or_else(|| active.clone().filter(|id| visible_ids.contains(id)))
            .or_else(|| self.visible_profiles().first().map(|p| p.id.clone()))
            .or(selected)
            .or(active)
            .or_else(|| self.snapshot.profiles.first().map(|p| p.id.clone()));
        if let Some(id) = target {
            self.connect(&id);
        }
    }

    /// Inspector primary button: connect the selected node, or disconnect when it is active.
    pub fn toggle_selected_connection(&mut self) {
        let Some(p) = self.selected_profile().cloned() else {
            return;
        };
        let active = self.snapshot.active_id.as_deref() == Some(p.id.as_str());
        match &self.snapshot.engine {
            EngineStatus::Running { .. } | EngineStatus::Starting { .. } if active => {
                self.disconnect();
            }
            EngineStatus::Failed { .. } if active => self.reconnect(),
            _ => self.connect(&p.id),
        }
    }

    // ---------------------------------------------------------------------
    // Latency tests
    // ---------------------------------------------------------------------

    pub fn test_visible(&mut self, real: bool) {
        let ids: Vec<String> = self
            .visible_profiles()
            .into_iter()
            .map(|p| p.id.clone())
            .collect();
        self.run_test_kind(ids, if real { DemoTestKind::Real } else { DemoTestKind::Tcp });
    }

    pub fn test_one(&mut self, id: &str, real: bool) {
        self.run_test_kind(
            vec![id.to_owned()],
            if real { DemoTestKind::Real } else { DemoTestKind::Tcp },
        );
    }

    pub fn test_speed_visible(&mut self) {
        let ids: Vec<String> = self
            .visible_profiles()
            .into_iter()
            .map(|p| p.id.clone())
            .collect();
        self.run_test_kind(ids, DemoTestKind::Speed);
    }

    pub fn test_speed_one(&mut self, id: &str) {
        self.run_test_kind(vec![id.to_owned()], DemoTestKind::Speed);
    }

    pub fn test_udp_visible(&mut self) {
        let ids: Vec<String> = self
            .visible_profiles()
            .into_iter()
            .map(|p| p.id.clone())
            .collect();
        self.run_test_kind(ids, DemoTestKind::Udp);
    }

    pub fn test_udp_one(&mut self, id: &str) {
        self.run_test_kind(vec![id.to_owned()], DemoTestKind::Udp);
    }

    fn run_tests(&mut self, ids: Vec<String>, real: bool, _all: bool) {
        self.run_test_kind(ids, if real { DemoTestKind::Real } else { DemoTestKind::Tcp });
    }

    fn run_test_kind(&mut self, ids: Vec<String>, kind: DemoTestKind) {
        if ids.is_empty() {
            self.push_local_toast(NoticeKind::Info, "Nothing to test in this view");
            return;
        }
        if self.demo {
            let busy = &mut self.snapshot.busy;
            match kind {
                DemoTestKind::Real if busy.real_testing => {
                    self.push_local_toast(NoticeKind::Info, "A real-delay test is already running");
                    return;
                }
                DemoTestKind::Tcp if busy.tcp_testing => {
                    self.push_local_toast(NoticeKind::Info, "A TCP test is already running");
                    return;
                }
                DemoTestKind::Speed if busy.speed_testing => {
                    self.push_local_toast(NoticeKind::Info, "A speed test is already running");
                    return;
                }
                DemoTestKind::Udp if busy.udp_testing => {
                    self.push_local_toast(NoticeKind::Info, "A UDP test is already running");
                    return;
                }
                _ => {}
            }
            self.demo_test_seq = self.demo_test_seq.wrapping_add(1);
            for id in &ids {
                match kind {
                    DemoTestKind::Tcp | DemoTestKind::Real => {
                        self.snapshot.delays.insert(id.clone(), DelayState::Testing);
                    }
                    DemoTestKind::Speed => {
                        self.snapshot.speeds.insert(id.clone(), SpeedState::Testing);
                    }
                    DemoTestKind::Udp => {
                        self.snapshot.udp_delays.insert(id.clone(), UdpState::Testing);
                    }
                }
            }
            match kind {
                DemoTestKind::Tcp => self.snapshot.busy.tcp_testing = true,
                DemoTestKind::Real => self.snapshot.busy.real_testing = true,
                DemoTestKind::Speed => self.snapshot.busy.speed_testing = true,
                DemoTestKind::Udp => self.snapshot.busy.udp_testing = true,
            }
            let span = 0.75 + ((self.demo_test_seq % 5) as f64) * 0.12;
            self.demo_pending_tests.push(DemoPendingTest {
                ids,
                done_at: self.clock + span,
                kind,
            });
            self.bump_demo();
        } else if let Some(b) = &self.backend {
            match kind {
                DemoTestKind::Tcp => b.test_tcp(ids),
                DemoTestKind::Real => b.test_real(ids),
                DemoTestKind::Speed => b.test_speed(ids),
                DemoTestKind::Udp => b.test_udp(ids),
            }
        }
    }

    pub fn clear_delays(&mut self) {
        if self.demo {
            self.snapshot.delays.clear();
            self.snapshot.speeds.clear();
            self.snapshot.udp_delays.clear();
            self.demo_pending_tests.clear();
            self.snapshot.busy.tcp_testing = false;
            self.snapshot.busy.real_testing = false;
            self.snapshot.busy.speed_testing = false;
            self.snapshot.busy.udp_testing = false;
            self.bump_demo();
        } else if let Some(b) = &self.backend {
            b.clear_delays();
        }
        self.menu = None;
    }

    /// Remove failed entries from the runtime test result maps.
    pub fn clear_invalid_results(&mut self) {
        if self.demo {
            let before = self.snapshot.delays.len()
                + self.snapshot.speeds.len()
                + self.snapshot.udp_delays.len();
            self.snapshot
                .delays
                .retain(|_, d| !matches!(d, DelayState::Failed { .. }));
            self.snapshot
                .speeds
                .retain(|_, s| !matches!(s, SpeedState::Failed { .. }));
            self.snapshot
                .udp_delays
                .retain(|_, u| !matches!(u, UdpState::Failed { .. }));
            let after = self.snapshot.delays.len()
                + self.snapshot.speeds.len()
                + self.snapshot.udp_delays.len();
            let removed = before.saturating_sub(after);
            self.bump_demo();
            self.push_local_toast(
                if removed > 0 {
                    NoticeKind::Info
                } else {
                    NoticeKind::Info
                },
                if removed > 0 {
                    format!(
                        "Cleared {removed} invalid test {}",
                        if removed == 1 { "result" } else { "results" }
                    )
                } else {
                    "No invalid test results to clear".to_string()
                },
            );
        } else if let Some(b) = &self.backend {
            b.remove_invalid_results();
        }
        self.menu = None;
    }

    // ---------------------------------------------------------------------
    // Subscriptions
    // ---------------------------------------------------------------------

    pub fn refresh_subscription(&mut self, id: &str) {
        let Some(sub) = self
            .snapshot
            .subscriptions
            .iter()
            .find(|s| s.id == id)
            .cloned()
        else {
            return;
        };
        if self.demo {
            if sub.kind == SubKind::Local {
                self.push_local_toast(NoticeKind::Info, "Local groups don't need updates");
                return;
            }
            if self.is_refreshing(id) {
                return;
            }
            self.snapshot.busy.refreshing_subs.insert(id.to_owned());
            self.demo_pending_refresh.push(DemoPendingRefresh {
                id: id.to_owned(),
                done_at: self.clock + 1.15,
            });
            self.bump_demo();
        } else if let Some(b) = &self.backend {
            b.refresh_subscription(id);
        }
    }

    /// Update one subscription through the running local mixed proxy.
    pub fn refresh_subscription_via_proxy(&mut self, id: &str) {
        if self.demo {
            if !matches!(self.snapshot.engine, EngineStatus::Running { .. }) {
                self.push_local_toast(
                    NoticeKind::Warning,
                    "Connect first to update via the local proxy",
                );
                return;
            }
            self.refresh_subscription(id);
        } else if let Some(b) = &self.backend {
            b.refresh_subscription_with_proxy(id, true);
        }
    }

    /// Update enabled subscriptions (honouring the workflow selected groups/proxy
    /// settings unless explicit options are supplied).
    pub fn refresh_all_subscriptions(
        &mut self,
        use_proxy: Option<bool>,
        group_ids: Option<Vec<String>>,
    ) {
        let settings = self.snapshot.settings.clone();
        let effective_proxy = use_proxy.unwrap_or(settings.sub_update_use_proxy);
        let selected = match &group_ids {
            Some(ids) if !ids.is_empty() => Some(ids.clone()),
            _ if !settings.sub_update_selected_groups.is_empty() => {
                Some(settings.sub_update_selected_groups.clone())
            }
            _ => None,
        };
        if effective_proxy && !matches!(self.snapshot.engine, EngineStatus::Running { .. }) {
            self.push_local_toast(
                NoticeKind::Warning,
                "Connect first to update subscriptions via the local proxy",
            );
            return;
        }
        if self.demo {
            let ids: Vec<String> = self
                .snapshot
                .subscriptions
                .iter()
                .filter(|s| s.kind == SubKind::Remote && s.enabled)
                .filter(|s| selected.as_ref().is_none_or(|g| g.contains(&s.id)))
                .map(|s| s.id.clone())
                .collect();
            if ids.is_empty() {
                self.push_local_toast(NoticeKind::Info, "No enabled subscriptions to update");
                return;
            }
            for id in ids {
                self.refresh_subscription(&id);
            }
        } else if let Some(b) = &self.backend {
            b.refresh_all_with(SubscriptionRefreshOptions {
                use_proxy,
                group_ids,
            });
        }
    }

    pub fn reorder_subscription(&mut self, id: &str, action: ReorderAction) {
        if self.demo {
            let Some(idx) = self.snapshot.subscriptions.iter().position(|s| s.id == id) else {
                return;
            };
            match action {
                ReorderAction::Up if idx > 0 => {
                    self.snapshot.subscriptions.swap(idx - 1, idx);
                }
                ReorderAction::Down if idx + 1 < self.snapshot.subscriptions.len() => {
                    self.snapshot.subscriptions.swap(idx, idx + 1);
                }
                ReorderAction::Top if idx > 0 => {
                    let sub = self.snapshot.subscriptions.remove(idx);
                    self.snapshot.subscriptions.insert(0, sub);
                }
                ReorderAction::Bottom if idx + 1 < self.snapshot.subscriptions.len() => {
                    let sub = self.snapshot.subscriptions.remove(idx);
                    self.snapshot.subscriptions.push(sub);
                }
                _ => return,
            }
            for (i, sub) in self.snapshot.subscriptions.iter_mut().enumerate() {
                sub.sort = i as u32;
            }
            self.bump_demo();
        } else if let Some(b) = &self.backend {
            b.reorder_subscriptions(&[id.to_owned()], action);
        }
    }

    pub fn set_subscription_collapsed(&mut self, id: &str, collapsed: bool) {
        if self.demo {
            if let Some(sub) = self.snapshot.subscriptions.iter_mut().find(|s| s.id == id) {
                sub.collapsed = collapsed;
            }
            self.bump_demo();
        } else if let Some(b) = &self.backend {
            b.set_subscription_collapsed(id, collapsed);
        }
    }

    pub fn toggle_group_collapsed(&mut self, id: &str) {
        let collapsed = self
            .snapshot
            .subscriptions
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.collapsed)
            .unwrap_or(false);
        self.set_subscription_collapsed(id, !collapsed);
    }

    pub fn copy_group_links(&mut self, id: &str, base64: bool, tx: &mut Tx) {
        let text = if self.demo {
            let profiles = self
                .snapshot
                .profiles
                .iter()
                .filter(|p| p.sub_id.as_deref() == Some(id));
            export_profile_links_text(profiles, base64)
        } else if let Some(b) = &self.backend {
            b.export_group_links(id, base64)
        } else {
            String::new()
        };
        if text.trim().is_empty() {
            self.push_local_toast(NoticeKind::Info, "This group has no exportable links");
            return;
        }
        let count = if base64 {
            1
        } else {
            text.lines().filter(|l| !l.trim().is_empty()).count()
        };
        tx.copy(text);
        tx.announce("Group links copied", rune::LiveRegion::Polite);
        self.push_local_toast(
            NoticeKind::Success,
            if base64 {
                "Copied Base64 link list to clipboard".to_string()
            } else {
                format!(
                    "Copied {count} share {} to clipboard",
                    if count == 1 { "link" } else { "links" }
                )
            },
        );
    }

    pub fn remove_subscription(&mut self, id: &str) {
        if self.demo {
            let Some(sub) = self
                .snapshot
                .subscriptions
                .iter()
                .find(|s| s.id == id)
                .cloned()
            else {
                return;
            };
            let removed_ids: Vec<String> = self
                .snapshot
                .profiles
                .iter()
                .filter(|p| p.sub_id.as_deref() == Some(id))
                .map(|p| p.id.clone())
                .collect();
            self.snapshot.subscriptions.retain(|s| s.id != id);
            self.snapshot
                .profiles
                .retain(|p| p.sub_id.as_deref() != Some(id));
            for pid in &removed_ids {
                self.snapshot.delays.remove(pid);
                self.snapshot.speeds.remove(pid);
                self.snapshot.udp_delays.remove(pid);
                self.snapshot.stats.remove(pid);
                self.snapshot.ip_info.remove(pid);
                self.snapshot.profile_speeds.remove(pid);
            }
            self.snapshot.busy.refreshing_subs.remove(id);
            self.demo_pending_refresh.retain(|r| r.id != id);
            if self
                .snapshot
                .selected_id
                .as_ref()
                .is_some_and(|s| removed_ids.contains(s))
            {
                self.snapshot.selected_id = None;
            }
            if self
                .snapshot
                .active_id
                .as_ref()
                .is_some_and(|s| removed_ids.contains(s))
            {
                self.snapshot.active_id = None;
                self.snapshot.engine = EngineStatus::Stopped;
                self.snapshot.traffic = Traffic::default();
                self.demo_running_at = None;
                self.demo_starting = None;
            }
            self.bump_demo();
            self.push_local_toast(NoticeKind::Info, format!("Removed “{}”", sub.name));
        } else if let Some(b) = &self.backend {
            b.remove_subscription(id);
        }
        if self.group_sub_id() == Some(id) {
            self.group = GroupFilter::All;
        }
    }

    pub fn rename_subscription(&mut self, id: &str, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            self.rename_error = Some("Enter a name for this group.".into());
            return;
        }
        if self.demo {
            if let Some(sub) = self.snapshot.subscriptions.iter_mut().find(|s| s.id == id) {
                sub.name = name.to_owned();
            }
            self.bump_demo();
            self.rename_error = None;
            self.end_dialog();
            self.push_local_toast(NoticeKind::Success, format!("Renamed to “{name}”"));
        } else {
            if let Some(b) = &self.backend {
                b.rename_subscription(id, name);
            }
            self.rename_error = None;
            self.end_dialog();
        }
    }

    pub fn delete_profile(&mut self, id: &str) {
        if self.demo {
            let Some(p) = self.snapshot.profile(id).cloned() else {
                return;
            };
            self.snapshot.profiles.retain(|p| p.id != id);
            self.snapshot.delays.remove(id);
            self.snapshot.speeds.remove(id);
            self.snapshot.udp_delays.remove(id);
            self.snapshot.stats.remove(id);
            self.snapshot.ip_info.remove(id);
            self.snapshot.profile_speeds.remove(id);
            self.multi_selected.remove(id);
            if self.snapshot.selected_id.as_deref() == Some(id) {
                self.snapshot.selected_id = None;
            }
            if self.snapshot.active_id.as_deref() == Some(id) {
                self.snapshot.active_id = None;
                self.snapshot.engine = EngineStatus::Stopped;
                self.snapshot.traffic = Traffic::default();
                self.snapshot.profile_speeds.clear();
                self.demo_running_at = None;
                self.demo_starting = None;
            }
            self.bump_demo();
            self.push_local_toast(NoticeKind::Info, format!("Removed “{}”", p.display_name()));
        } else if let Some(b) = &self.backend {
            self.multi_selected.remove(id);
            b.delete_profile(id);
        }
    }

    // ---------------------------------------------------------------------
    // Servers & profiles management (3.6)
    // ---------------------------------------------------------------------

    pub fn open_add_server(&mut self) {
        let mut base = Profile::default();
        base.protocol = Protocol::Vless;
        base.tls = bifrost_core::TlsMode::Tls;
        let sub = self.group_sub_id().map(str::to_string);
        self.server_draft = ServerDraft::new(&base, sub);
        self.dialog = Dialog::ServerForm(None);
        self.menu = None;
    }

    pub fn open_edit_server(&mut self, id: &str) {
        let Some(p) = self.snapshot.profile(id).cloned() else {
            return;
        };
        self.server_draft = ServerDraft::from_profile(&p);
        self.dialog = Dialog::ServerForm(Some(id.to_string()));
        self.menu = None;
    }

    pub fn open_view_dialog(&mut self) {
        self.dialog = Dialog::View;
        self.menu = None;
    }

    pub fn open_rename_profile(&mut self, id: &str) {
        let Some(p) = self.snapshot.profile(id) else {
            return;
        };
        self.rename_name = TextEdit::new(p.remarks.clone());
        self.rename_name.focused = true;
        self.rename_error = None;
        self.dialog = Dialog::RenameProfile(id.to_string());
        self.menu = None;
    }

    pub fn submit_rename_profile(&mut self) {
        let Dialog::RenameProfile(id) = self.dialog.clone() else {
            return;
        };
        let name = self.rename_name.text.trim().to_string();
        if name.is_empty() {
            self.rename_error = Some("Enter remarks for this connection.".into());
            return;
        }
        if self.demo {
            if let Some(p) = self.snapshot.profiles.iter_mut().find(|p| p.id == id) {
                p.remarks = name.clone();
                if p.protocol != Protocol::Custom {
                    p.raw_link = None;
                }
            }
            self.bump_demo();
            self.push_local_toast(NoticeKind::Success, "Remarks updated");
        } else if let Some(b) = &self.backend {
            b.rename_profile(&id, &name);
        }
        self.rename_error = None;
        self.end_dialog();
    }

    /// Validate and save the manual Add/Edit server dialog.
    pub fn submit_server(&mut self) -> bool {
        let editing = self.server_draft.editing_id.clone();
        let profile = match self.server_draft.build_profile() {
            Ok(p) => p,
            Err(e) => {
                self.server_draft.error = Some(e);
                return false;
            }
        };
        if self.demo {
            if let Some(id) = &editing {
                let Some(idx) = self.snapshot.profiles.iter().position(|p| &p.id == id) else {
                    self.server_draft.error = Some("Server no longer exists.".into());
                    return false;
                };
                if self
                    .snapshot
                    .profiles
                    .iter()
                    .enumerate()
                    .any(|(i, p)| i != idx && p.dedupe_key() == profile.dedupe_key())
                {
                    self.server_draft.error = Some("Another connection already uses these settings.".into());
                    return false;
                }
                let mut updated = profile.clone();
                updated.id = id.clone();
                self.snapshot.delays.remove(id);
                self.snapshot.speeds.remove(id);
                self.snapshot.udp_delays.remove(id);
                self.snapshot.profiles[idx] = updated;
                self.snapshot.selected_id = Some(id.clone());
                self.bump_demo();
                self.push_local_toast(NoticeKind::Success, "Server updated");
            } else {
                if self
                    .snapshot
                    .profiles
                    .iter()
                    .any(|p| p.dedupe_key() == profile.dedupe_key())
                {
                    self.server_draft.error =
                        Some("A connection with these settings already exists.".into());
                    return false;
                }
                let mut newp = profile.clone();
                let sub_id = match newp.sub_id.clone().filter(|s| !s.trim().is_empty()) {
                    Some(id) if self.snapshot.subscriptions.iter().any(|s| s.id == id) => Some(id),
                    Some(_) => {
                        self.server_draft.error = Some("Selected group was not found.".into());
                        return false;
                    }
                    None => {
                        let group_name = "Manual";
                        match self
                            .snapshot
                            .subscriptions
                            .iter()
                            .find(|s| s.kind == SubKind::Local && s.name == group_name)
                        {
                            Some(sub) => Some(sub.id.clone()),
                            None => {
                                let sort = self
                                    .snapshot
                                    .subscriptions
                                    .iter()
                                    .map(|s| s.sort + 1)
                                    .max()
                                    .unwrap_or(0);
                                let mut sub = Subscription::local(group_name);
                                sub.sort = sort;
                                let id = sub.id.clone();
                                self.snapshot.subscriptions.push(sub);
                                Some(id)
                            }
                        }
                    }
                };
                newp.sub_id = sub_id;
                if self.snapshot.profiles.iter().any(|p| p.id == newp.id) {
                    let base = newp.id.clone();
                    let mut n = 2usize;
                    while self
                        .snapshot
                        .profiles
                        .iter()
                        .any(|p| p.id == format!("{base}-{n}"))
                    {
                        n += 1;
                    }
                    newp.id = format!("{base}-{n}");
                }
                let id = newp.id.clone();
                let name = newp.display_name().to_string();
                self.snapshot.profiles.push(newp);
                self.snapshot.selected_id = Some(id.clone());
                self.bump_demo();
                self.push_local_toast(NoticeKind::Success, format!("Added server {name}"));
            }
            self.end_dialog();
            true
        } else if let Some(b) = &self.backend {
            let result = if editing.is_some() {
                b.update_profile(profile)
            } else {
                b.add_profile(profile)
            };
            match result {
                Ok(id) => {
                    b.select_profile(Some(&id));
                    self.end_dialog();
                    self.push_local_toast(NoticeKind::Success, "Server saved");
                    true
                }
                Err(e) => {
                    self.server_draft.error = Some(e);
                    false
                }
            }
        } else {
            false
        }
    }

    pub fn clone_profile(&mut self, id: &str) -> Option<String> {
        if self.demo {
            let idx = self.snapshot.profiles.iter().position(|p| p.id == id)?;
            let orig = self.snapshot.profiles[idx].clone();
            let mut clone = orig.clone();
            let base_name = orig.remarks.trim();
            clone.remarks = if base_name.is_empty() {
                format!("{} copy", orig.protocol.label())
            } else {
                format!("{base_name} (copy)")
            };
            clone.raw_link = None;
            clone.added_at = now_unix();
            clone.id = clone.compute_id();
            let base = clone.id.clone();
            let mut n = 2usize;
            while self.snapshot.profiles.iter().any(|p| p.id == clone.id) {
                clone.id = format!("{base}-{n}");
                n += 1;
            }
            let new_id = clone.id.clone();
            let name = clone.display_name().to_string();
            self.snapshot.profiles.insert(idx + 1, clone);
            self.snapshot.selected_id = Some(new_id.clone());
            self.bump_demo();
            self.push_local_toast(NoticeKind::Success, format!("Cloned server {name}"));
            Some(new_id)
        } else if let Some(b) = &self.backend {
            let id = b.clone_profile(id)?;
            b.select_profile(Some(&id));
            self.push_local_toast(NoticeKind::Success, "Server cloned");
            Some(id)
        } else {
            None
        }
    }

    fn demo_delete_ids(&mut self, ids: &HashSet<String>) -> usize {
        let before = self.snapshot.profiles.len();
        let removed: Vec<String> = self
            .snapshot
            .profiles
            .iter()
            .filter(|p| ids.contains(&p.id))
            .map(|p| p.id.clone())
            .collect();
        self.snapshot.profiles.retain(|p| !ids.contains(&p.id));
        let n = before.saturating_sub(self.snapshot.profiles.len());
        if n == 0 {
            return 0;
        }
        for id in &removed {
            self.snapshot.delays.remove(id);
            self.snapshot.speeds.remove(id);
            self.snapshot.udp_delays.remove(id);
            self.snapshot.stats.remove(id);
            self.snapshot.ip_info.remove(id);
            self.snapshot.profile_speeds.remove(id);
            self.multi_selected.remove(id);
        }
        if self
            .snapshot
            .selected_id
            .as_ref()
            .is_some_and(|s| removed.contains(s))
        {
            self.snapshot.selected_id = None;
        }
        if self
            .snapshot
            .active_id
            .as_ref()
            .is_some_and(|a| removed.contains(a))
        {
            self.snapshot.active_id = None;
            self.snapshot.engine = EngineStatus::Stopped;
            self.snapshot.traffic = Traffic::default();
            self.snapshot.profile_speeds.clear();
            self.demo_running_at = None;
            self.demo_starting = None;
        }
        n
    }

    pub fn delete_profiles(&mut self, ids: &[String]) {
        let ids: Vec<String> = ids.to_vec();
        if ids.is_empty() {
            return;
        }
        if self.demo {
            let set: HashSet<String> = ids.iter().cloned().collect();
            let n = self.demo_delete_ids(&set);
            self.bump_demo();
            if n > 0 {
                self.push_local_toast(
                    NoticeKind::Info,
                    format!("Removed {n} {}", if n == 1 { "connection" } else { "connections" }),
                );
            }
        } else if let Some(b) = &self.backend {
            for id in &ids {
                self.multi_selected.remove(id);
            }
            b.delete_profiles(&ids);
        }
    }

    pub fn toggle_batch_mode(&mut self) {
        self.batch_mode = !self.batch_mode;
        if !self.batch_mode {
            self.multi_selected.clear();
        }
        self.menu = None;
    }

    pub fn toggle_multi_selected(&mut self, id: &str) {
        if !self.multi_selected.remove(id) {
            self.multi_selected.insert(id.to_string());
        }
    }

    pub fn select_all_visible(&mut self) {
        let ids: Vec<String> = self
            .visible_profiles()
            .into_iter()
            .map(|p| p.id.clone())
            .collect();
        for id in ids {
            self.multi_selected.insert(id);
        }
    }

    pub fn clear_multi_selected(&mut self) {
        self.multi_selected.clear();
    }

    pub fn batch_ids(&self) -> Vec<String> {
        let existing: HashSet<&str> = self.snapshot.profiles.iter().map(|p| p.id.as_str()).collect();
        let mut ids: Vec<String> = self
            .multi_selected
            .iter()
            .filter(|id| existing.contains(id.as_str()))
            .cloned()
            .collect();
        // Keep snapshot order for predictable batch test/export/move.
        let order: HashMap<&str, usize> = self
            .snapshot
            .profiles
            .iter()
            .enumerate()
            .map(|(i, p)| (p.id.as_str(), i))
            .collect();
        ids.sort_by_key(|id| order.get(id.as_str()).copied().unwrap_or(usize::MAX));
        ids
    }

    pub fn batch_test(&mut self, real: bool) {
        let ids = self.batch_ids();
        if ids.is_empty() {
            self.push_local_toast(NoticeKind::Info, "Select at least one connection first");
            return;
        }
        self.run_tests(ids, real, false);
    }

    pub fn batch_speed(&mut self) {
        let ids = self.batch_ids();
        if ids.is_empty() {
            self.push_local_toast(NoticeKind::Info, "Select at least one connection first");
            return;
        }
        self.run_test_kind(ids, DemoTestKind::Speed);
    }

    pub fn batch_udp(&mut self) {
        let ids = self.batch_ids();
        if ids.is_empty() {
            self.push_local_toast(NoticeKind::Info, "Select at least one connection first");
            return;
        }
        self.run_test_kind(ids, DemoTestKind::Udp);
    }

    pub fn batch_delete(&mut self) {
        let ids = self.batch_ids();
        if ids.is_empty() {
            self.push_local_toast(NoticeKind::Info, "Select at least one connection first");
            return;
        }
        self.delete_profiles(&ids);
        self.multi_selected.clear();
        self.menu = None;
    }

    pub fn batch_export(&mut self, tx: &mut Tx) {
        let ids = self.batch_ids();
        if ids.is_empty() {
            self.push_local_toast(NoticeKind::Info, "Select at least one connection first");
            return;
        }
        let text = if self.demo {
            ids.iter()
                .filter_map(|id| self.snapshot.profile(id))
                .filter_map(|p| {
                    p.raw_link
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .or_else(|| bifrost_core::profile_to_link(p))
                        .or_else(|| demo_link_for(p))
                })
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            self.backend
                .as_ref()
                .map(|b| b.export_profiles_links(&ids))
                .unwrap_or_default()
        };
        if text.is_empty() {
            self.push_local_toast(NoticeKind::Warning, "No share links could be exported");
            return;
        }
        let count = text.lines().count();
        tx.copy(text);
        tx.announce("Share links copied", rune::LiveRegion::Polite);
        self.push_local_toast(
            NoticeKind::Success,
            format!("Exported {count} share {} to clipboard", if count == 1 { "link" } else { "links" }),
        );
    }

    pub fn batch_move_group(&mut self, sub_id: Option<String>) {
        let ids = self.batch_ids();
        if ids.is_empty() {
            self.push_local_toast(NoticeKind::Info, "Select at least one connection first");
            return;
        }
        if self.demo {
            if let Some(target) = sub_id.as_deref()
                && !self.snapshot.subscriptions.iter().any(|s| s.id == target)
            {
                self.push_local_toast(NoticeKind::Warning, "Target group not found");
                return;
            }
            let mut changed = 0usize;
            for p in self.snapshot.profiles.iter_mut() {
                if ids.contains(&p.id) && p.sub_id != sub_id {
                    p.sub_id = sub_id.clone();
                    changed += 1;
                }
            }
            self.bump_demo();
            self.push_local_toast(
                NoticeKind::Success,
                format!("Moved {changed} {}", if changed == 1 { "connection" } else { "connections" }),
            );
        } else if let Some(b) = &self.backend {
            b.move_profiles_to_group(&ids, sub_id.as_deref());
        }
        self.menu = None;
    }

    pub fn batch_reorder(&mut self, action: ReorderAction) {
        let ids = self.batch_ids();
        if ids.is_empty() {
            self.push_local_toast(NoticeKind::Info, "Select at least one connection first");
            return;
        }
        if self.demo {
            let moved = reorder_profiles(&mut self.snapshot.profiles, &ids, action);
            self.bump_demo();
            self.push_local_toast(
                NoticeKind::Success,
                format!("Moved {moved} {}", if moved == 1 { "connection" } else { "connections" }),
            );
        } else if let Some(b) = &self.backend {
            b.reorder_profiles(&ids, action);
        }
        self.menu = None;
    }

    pub fn drop_profile_on(&mut self, drag_id: &str, target_id: &str) {
        if drag_id == target_id {
            return;
        }
        if self.demo {
            if move_profile_before_vec(&mut self.snapshot.profiles, drag_id, target_id) {
                self.bump_demo();
            }
        } else if let Some(b) = &self.backend {
            b.move_profile_before(drag_id, target_id);
        }
    }

    pub fn sort_by_delay(&mut self, ascending: bool) {
        let group = self.group_sub_id().map(str::to_string);
        if self.demo {
            let n = sort_profiles_by_delay_vec(
                &mut self.snapshot.profiles,
                &self.snapshot.delays,
                group.as_deref(),
                ascending,
            );
            self.bump_demo();
            self.push_local_toast(
                NoticeKind::Info,
                format!("Sorted {n} connections by test result"),
            );
        } else if let Some(b) = &self.backend {
            b.sort_profiles_by_delay(group.as_deref(), ascending);
        }
        self.menu = None;
    }

    pub fn remove_duplicates(&mut self) {
        if self.demo {
            let keep_older = self.snapshot.settings.keep_older_on_dedupe;
            let active = self.snapshot.active_id.clone();
            let outcome = dedupe_profiles(
                &mut self.snapshot.profiles,
                &mut self.snapshot.stats,
                keep_older,
                active.as_deref(),
            );
            for id in &outcome.removed {
                self.snapshot.delays.remove(id);
                self.snapshot.speeds.remove(id);
                self.snapshot.udp_delays.remove(id);
                self.snapshot.profile_speeds.remove(id);
                self.snapshot.ip_info.remove(id);
                self.multi_selected.remove(id);
            }
            if let Some(sel) = self.snapshot.selected_id.clone()
                && let Some(kept) = outcome.remap.get(&sel)
            {
                self.snapshot.selected_id = Some(kept.clone());
            }
            let n = outcome.removed.len();
            self.bump_demo();
            self.push_local_toast(
                if n > 0 { NoticeKind::Success } else { NoticeKind::Info },
                if n > 0 {
                    format!("Removed {n} duplicate {}", if n == 1 { "connection" } else { "connections" })
                } else {
                    "No duplicate connections found".to_string()
                },
            );
        } else if let Some(b) = &self.backend {
            b.remove_duplicate_profiles();
        }
        self.menu = None;
    }

    pub fn remove_insecure(&mut self) {
        if self.demo {
            let ids: HashSet<String> = self
                .snapshot
                .profiles
                .iter()
                .filter(|p| profile_is_insecure(p))
                .map(|p| p.id.clone())
                .collect();
            let n = self.demo_delete_ids(&ids);
            self.bump_demo();
            self.push_local_toast(
                if n > 0 { NoticeKind::Success } else { NoticeKind::Info },
                if n > 0 {
                    format!("Removed {n} insecure {}", if n == 1 { "connection" } else { "connections" })
                } else {
                    "No insecure connections found".to_string()
                },
            );
        } else if let Some(b) = &self.backend {
            b.remove_insecure_profiles();
        }
        self.menu = None;
    }

    pub fn remove_failed(&mut self) {
        if self.demo {
            let ids: HashSet<String> = self
                .snapshot
                .profiles
                .iter()
                .filter(|p| {
                    matches!(self.snapshot.delays.get(&p.id), Some(DelayState::Failed { .. }))
                        || matches!(
                            self.snapshot.speeds.get(&p.id),
                            Some(SpeedState::Failed { .. })
                        )
                        || matches!(
                            self.snapshot.udp_delays.get(&p.id),
                            Some(UdpState::Failed { .. })
                        )
                })
                .map(|p| p.id.clone())
                .collect();
            let n = self.demo_delete_ids(&ids);
            self.bump_demo();
            self.push_local_toast(
                if n > 0 { NoticeKind::Success } else { NoticeKind::Info },
                if n > 0 {
                    format!("Removed {n} invalid {}", if n == 1 { "connection" } else { "connections" })
                } else {
                    "No failed connections to remove".to_string()
                },
            );
        } else if let Some(b) = &self.backend {
            b.remove_failed_profiles();
        }
        self.menu = None;
    }

    pub fn lookup_ip_info_for(&mut self, id: &str) {
        if self.demo {
            if !matches!(self.snapshot.engine, EngineStatus::Running { .. }) {
                self.push_local_toast(
                    NoticeKind::Warning,
                    "Connect first to look up the current connection's IP",
                );
                return;
            }
            let Some(p) = self.snapshot.profile(id).cloned() else {
                return;
            };
            let seed = format!("ip:{}", p.address);
            let h = fnv1a64(seed.as_bytes());
            let countries = ["JP", "DE", "SG", "US", "NL", "GB", "FR"];
            let info = IpInfo {
                ip: format!("203.0.113.{}", 40 + (h % 180) as u8),
                country: countries[(h % countries.len() as u64) as usize].to_string(),
                asn: format!("AS{} Example Network", 64500 + (h % 40)),
            };
            let summary = info.summary();
            self.snapshot.ip_info.insert(id.to_string(), info);
            self.bump_demo();
            self.push_local_toast(NoticeKind::Success, format!("Connection IP: {summary}"));
        } else if let Some(b) = &self.backend {
            b.lookup_ip_info(Some(id));
            self.push_local_toast(NoticeKind::Info, "Looking up connection IP…");
        }
    }

    pub fn clear_all_statistics(&mut self) {
        if self.demo {
            self.snapshot.stats.clear();
            self.snapshot.profile_speeds.clear();
            self.bump_demo();
            self.push_local_toast(NoticeKind::Info, "Cleared all traffic statistics");
        } else if let Some(b) = &self.backend {
            b.clear_all_statistics();
            self.push_local_toast(NoticeKind::Info, "Cleared all traffic statistics");
        }
    }

    pub fn profile_stats(&self, id: &str) -> Option<ProfileStats> {
        self.snapshot.stats.get(id).copied()
    }

    pub fn ip_info_for(&self, id: &str) -> Option<&IpInfo> {
        self.snapshot.ip_info.get(id)
    }

    pub fn ip_lookup_busy(&self, id: &str) -> bool {
        self.snapshot.busy.ip_lookup.contains(id)
    }

    // ---- view preferences ------------------------------------------------

    fn apply_view_change(&mut self, view: ViewSettings) {
        let mut settings = self.snapshot.settings.clone();
        settings.view = view;
        self.apply_settings_change(settings, "", false);
    }

    pub fn set_view_flag(&mut self, name: &str, value: bool) {
        let mut view = self.snapshot.settings.view.clone();
        match name {
            "protocol" => view.show_protocol = value,
            "remarks" => view.show_remarks = value,
            "address" => view.show_address = value,
            "port" => view.show_port = value,
            "network" => view.show_network = value,
            "security" => view.show_security = value,
            "subscription" => view.show_subscription = value,
            "delay" => view.show_delay = value,
            "speed" => view.show_speed = value,
            "ip" => view.show_ip = value,
            "today" => view.show_today = value,
            "total" => view.show_total = value,
            "hide_ip" => view.hide_ip_column = value,
            "auto_fit" => view.auto_fit_columns = value,
            "drag_sort" => view.drag_sort = value,
            "double_click" => view.double_click_activate = value,
            "stats" => {
                let mut settings = self.snapshot.settings.clone();
                settings.stats_enabled = value;
                self.apply_settings_change(settings, "", false);
                return;
            }
            _ => return,
        }
        self.apply_view_change(view);
    }

    pub fn set_view_frozen(&mut self, n: u8) {
        let mut view = self.snapshot.settings.view.clone();
        view.frozen_columns = n.min(4);
        self.apply_view_change(view);
    }

    pub fn set_view_orientation(&mut self, vertical: bool) {
        let mut view = self.snapshot.settings.view.clone();
        view.orientation = if vertical {
            ListOrientation::Vertical
        } else {
            ListOrientation::Horizontal
        };
        self.apply_view_change(view);
    }

    pub fn set_view_row_height(&mut self, idx: usize) {
        let mut view = self.snapshot.settings.view.clone();
        view.row_height = match idx {
            0 => RowHeight::Compact,
            2 => RowHeight::Comfortable,
            _ => RowHeight::Standard,
        };
        self.apply_view_change(view);
    }

    pub fn reset_window_size(&mut self) {
        let mut view = self.snapshot.settings.view.clone();
        view.window_width = None;
        view.window_height = None;
        self.window_observed.set((0, 0));
        self.window_pending_at = None;
        self.apply_view_change(view);
        self.push_local_toast(NoticeKind::Info, "Saved window size cleared");
    }

    pub fn observe_window(&self, size: (f32, f32)) {
        let w = size.0.max(0.0).round() as u32;
        let h = size.1.max(0.0).round() as u32;
        if w > 0 && h > 0 {
            self.window_observed.set((w, h));
        }
    }

    fn persist_window_if_changed(&mut self, clock: f64) -> bool {
        let (w, h) = self.window_observed.get();
        if w < 980 || h < 640 {
            return false;
        }
        let view = &self.snapshot.settings.view;
        if view.window_width == Some(w) && view.window_height == Some(h) {
            self.window_pending_at = None;
            return false;
        }
        match self.window_pending_at {
            None => {
                self.window_pending_at = Some(clock);
                false
            }
            Some(at) if clock - at < 0.6 => false,
            Some(_) => {
                self.window_pending_at = None;
                let mut next = view.clone();
                next.window_width = Some(w);
                next.window_height = Some(h);
                self.apply_view_change(next);
                true
            }
        }
    }

    /// Import text into a (possibly new) local group. Returns `true` when the dialog may close.
    pub fn import_links(&mut self, text: &str, group: &str) -> bool {
        let text = text.trim();
        if text.is_empty() {
            self.import_error = Some("Paste at least one share link (one per line).".into());
            return false;
        }
        let group_name = if group.trim().is_empty() {
            "Manual"
        } else {
            group.trim()
        };
        if self.demo {
            let now = now_unix();
            let mut parsed: Vec<Profile> = Vec::new();
            for item in parse_links(text).into_iter().flatten() {
                parsed.push(item);
            }
            if parsed.is_empty() {
                self.import_error = Some(
                    "No valid share links were found. Supported: vless://, vmess://, trojan://, ss://, hysteria2://, tuic://, wireguard:// …"
                        .into(),
                );
                return false;
            }
            let sub = match self
                .snapshot
                .subscriptions
                .iter()
                .find(|s| s.kind == SubKind::Local && s.name.eq_ignore_ascii_case(group_name))
                .cloned()
            {
                Some(s) => s,
                None => {
                    let sort = self
                        .snapshot
                        .subscriptions
                        .iter()
                        .map(|s| s.sort + 1)
                        .max()
                        .unwrap_or(0);
                    let mut s = Subscription::local(group_name);
                    s.sort = sort;
                    s.updated_at = Some(now);
                    self.snapshot.subscriptions.push(s.clone());
                    s
                }
            };
            let mut added = 0usize;
            let mut skipped = 0usize;
            for mut p in parsed {
                if p.id.is_empty() {
                    p.assign_id();
                }
                if p.added_at == 0 {
                    p.added_at = now;
                }
                p.sub_id = Some(sub.id.clone());
                let duplicate = self
                    .snapshot
                    .profiles
                    .iter()
                    .any(|q| q.id == p.id || q.dedupe_key() == p.dedupe_key());
                if duplicate {
                    skipped += 1;
                } else {
                    self.snapshot.profiles.push(p);
                    added += 1;
                }
            }
            if added == 0 {
                self.import_error = Some("Those links are already in your connection list.".into());
                return false;
            }
            self.bump_demo();
            let mut msg = format!(
                "Imported {added} {} into “{}”",
                if added == 1 { "link" } else { "links" },
                sub.name
            );
            if skipped > 0 {
                msg.push_str(&format!(" · {skipped} duplicate skipped"));
            }
            self.push_local_toast(NoticeKind::Success, msg);
            self.import_error = None;
            true
        } else {
            if let Some(b) = &self.backend {
                b.import_links(text, Some(group_name));
            }
            self.import_error = None;
            self.push_local_toast(
                NoticeKind::Info,
                format!("Importing links into “{group_name}”…"),
            );
            true
        }
    }

    pub fn import_v2rayn(&mut self) {
        if self.demo {
            self.push_local_toast(
                NoticeKind::Success,
                "Imported 3 connections from v2rayN (demo)",
            );
            return;
        }
        if let Some(b) = &self.backend {
            b.import_v2rayn(None);
        }
    }

    // ---------------------------------------------------------------------
    // Dialogs
    // ---------------------------------------------------------------------

    pub fn open_add_sub(&mut self) {
        self.dialog = Dialog::AddSub;
        self.menu = None;
        self.sub_name = TextEdit::new("");
        self.sub_url = TextEdit::new("");
        self.sub_url.focused = true;
        self.sub_error = None;
    }

    pub fn open_import_links(&mut self) {
        self.dialog = Dialog::ImportLinks;
        self.menu = None;
        self.import_text = TextEdit::new("");
        self.import_group = TextEdit::new("Manual");
        self.import_error = None;
    }

    pub fn open_import_custom(&mut self) {
        self.dialog = Dialog::ImportCustom;
        self.menu = None;
        self.custom_name = TextEdit::new("");
        self.custom_config = TextEdit::new("");
        self.custom_core = CoreChoice::Auto;
        self.custom_error = None;
    }

    pub fn open_settings(&mut self) {
        self.dialog = Dialog::Settings;
        self.menu = None;
        self.init_settings_draft();
    }

    pub fn open_routing(&mut self) {
        self.dialog = Dialog::Routing;
        self.menu = None;
        self.routing_draft = RoutingDraft::from_settings(&self.snapshot.settings);
    }

    fn routing_apply_rule(&mut self) -> bool {
        let mut rule = self.routing_draft.build_rule();
        self.routing_draft.error = None;
        if self.routing_draft.editing_new || self.routing_draft.selected.is_none() {
            let seed = serde_json::to_string(&rule).unwrap_or_else(|_| rule.compute_id());
            rule.id = unique_rule_id(&seed, &self.routing_draft.rules);
            self.routing_draft.rules.push(rule.clone());
            let idx = self.routing_draft.rules.len() - 1;
            self.routing_draft.selected = Some(idx);
            self.routing_draft.editing_new = false;
            self.routing_draft.status = Some(format!("Added rule {}", idx + 1));
        } else if let Some(idx) = self.routing_draft.selected {
            if idx >= self.routing_draft.rules.len() {
                self.routing_draft.error = Some("Select a rule first.".into());
                return false;
            }
            let existing_id = self.routing_draft.rules[idx].id.clone();
            rule.id = if existing_id.is_empty() {
                rule.id
            } else {
                existing_id
            };
            self.routing_draft.rules[idx] = rule.clone();
            self.routing_draft.status = Some(format!("Updated rule {}", idx + 1));
        } else {
            return false;
        }
        self.routing_draft.load_rule(&rule);
        true
    }

    pub fn routing_select(&mut self, idx: usize) {
        let Some(rule) = self.routing_draft.rules.get(idx).cloned() else {
            return;
        };
        self.routing_draft.selected = Some(idx);
        self.routing_draft.editing_new = false;
        self.routing_draft.error = None;
        self.routing_draft.load_rule(&rule);
    }

    pub fn routing_new_rule(&mut self) {
        self.routing_draft.selected = None;
        self.routing_draft.editing_new = true;
        self.routing_draft.error = None;
        self.routing_draft.status = Some("Editing new rule".into());
        self.routing_draft.clear_rule_fields();
    }

    pub fn routing_apply(&mut self) {
        self.routing_apply_rule();
    }

    pub fn routing_delete_selected(&mut self) {
        let Some(idx) = self.routing_draft.selected else {
            self.routing_draft.error = Some("Select a rule to delete.".into());
            return;
        };
        if idx >= self.routing_draft.rules.len() {
            self.routing_draft.error = Some("Select a rule to delete.".into());
            return;
        }
        self.routing_draft.rules.remove(idx);
        self.routing_draft.editing_new = false;
        self.routing_draft.error = None;
        if self.routing_draft.rules.is_empty() {
            self.routing_draft.selected = None;
            self.routing_draft.clear_rule_fields();
            self.routing_draft.status = Some("Rule deleted".into());
        } else {
            let next = idx.min(self.routing_draft.rules.len() - 1);
            let rule = self.routing_draft.rules[next].clone();
            self.routing_draft.selected = Some(next);
            self.routing_draft.load_rule(&rule);
            self.routing_draft.status = Some(format!("Rule deleted · {} remain", self.routing_draft.rules.len()));
        }
    }

    pub fn routing_move_selected(&mut self, up: bool) {
        let Some(idx) = self.routing_draft.selected else {
            return;
        };
        let other = if up {
            if idx == 0 {
                return;
            }
            idx - 1
        } else {
            if idx + 1 >= self.routing_draft.rules.len() {
                return;
            }
            idx + 1
        };
        self.routing_draft.rules.swap(idx, other);
        self.routing_draft.selected = Some(other);
        self.routing_draft.status = Some(format!("Moved rule to position {}", other + 1));
    }

    pub fn routing_toggle_rule(&mut self, idx: usize) {
        let Some(rule) = self.routing_draft.rules.get_mut(idx) else {
            return;
        };
        rule.enabled = !rule.enabled;
        let enabled = rule.enabled;
        if self.routing_draft.selected == Some(idx) {
            self.routing_draft.enabled = enabled;
        }
    }

    pub fn routing_apply_preset(&mut self) {
        let preset = RoutingPreset::ALL
            .get(self.routing_draft.preset_idx)
            .copied()
            .unwrap_or(RoutingPreset::Default);
        let rules = preset_rules(preset);
        let count = rules.len();
        self.routing_draft.rules = rules;
        self.routing_draft.editing_new = false;
        self.routing_draft.error = None;
        if let Some(first) = self.routing_draft.rules.first().cloned() {
            self.routing_draft.selected = Some(0);
            self.routing_draft.load_rule(&first);
        } else {
            self.routing_draft.selected = None;
            self.routing_draft.clear_rule_fields();
        }
        self.routing_draft.status = Some(format!(
            "Applied {} preset ({count} rules). Press Save to keep.",
            preset.label()
        ));
    }

    pub fn routing_import_rules(&mut self, replace: bool) {
        let text = self.routing_draft.import_text.text.clone();
        match parse_rules_text(&text) {
            Ok(parsed) => {
                let count = parsed.len();
                let mut rules = if replace {
                    parsed
                } else {
                    let mut combined = self.routing_draft.rules.clone();
                    combined.extend(parsed);
                    combined
                };
                rules = sanitize_rules(rules);
                self.routing_draft.rules = rules;
                self.routing_draft.editing_new = false;
                self.routing_draft.error = None;
                if let Some(first) = self.routing_draft.rules.first().cloned() {
                    self.routing_draft.selected = Some(0);
                    self.routing_draft.load_rule(&first);
                } else {
                    self.routing_draft.selected = None;
                    self.routing_draft.clear_rule_fields();
                }
                self.routing_draft.status = Some(format!("Imported {count} rules"));
            }
            Err(e) => {
                self.routing_draft.error = Some(e);
                self.routing_draft.status = None;
            }
        }
    }

    pub fn routing_load_import_file(&mut self) {
        let path = self.routing_draft.import_path.text.trim().to_string();
        if path.is_empty() {
            self.routing_draft.error = Some("Enter a file path to import.".into());
            return;
        }
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                self.routing_draft.import_text = TextEdit::new(text);
                self.routing_import_rules(false);
            }
            Err(e) => {
                self.routing_draft.error = Some(format!("Could not read {path}: {e}"));
            }
        }
    }

    pub fn routing_paste_import(&mut self, tx: &mut Tx) {
        tx.read_clipboard(
            |s: &mut State, content: &rune::ClipboardContent, _tx: &mut Tx| {
                let text = content.text().trim().to_owned();
                if text.is_empty() {
                    s.routing_draft.error = Some("The clipboard has no text to paste.".into());
                    return;
                }
                s.routing_draft.import_text.replace_text(text);
                s.routing_draft.error = None;
                s.routing_draft.status = Some("Pasted rules into the import box".into());
            },
        );
    }

    pub fn routing_import_url(&mut self) {
        let url = self.routing_draft.import_url.text.trim().to_string();
        if url.is_empty() {
            self.routing_draft.error = Some("Enter an http(s) URL to import rules from.".into());
            return;
        }
        if self.demo {
            self.routing_draft.error = None;
            self.routing_draft.status = Some("URL import is available in live mode".into());
            return;
        }
        if let Some(b) = &self.backend {
            self.routing_draft.error = None;
            self.routing_draft.url_base = self.snapshot.settings.routing.rules.clone();
            self.routing_draft.url_pending = true;
            self.routing_draft.status = Some("Fetching routing rules from URL…".into());
            b.import_routing_rules_url(url, false);
        } else {
            self.routing_draft.error = Some("Backend unavailable.".into());
        }
    }

    pub fn routing_export(&mut self, json: bool, all: bool) {
        let rules: Vec<RoutingRule> = if all {
            self.routing_draft.rules.clone()
        } else if let Some(idx) = self.routing_draft.selected {
            self.routing_draft
                .rules
                .get(idx)
                .cloned()
                .map(|r| vec![r])
                .unwrap_or_default()
        } else {
            self.routing_draft.rules.clone()
        };
        if rules.is_empty() {
            self.routing_draft.error = Some("No rules to export.".into());
            return;
        }
        let out = if json {
            export_rules_json(&rules)
        } else {
            Ok(export_rules_text(&rules))
        };
        match out {
            Ok(text) => {
                self.routing_draft.error = None;
                self.routing_draft.export_text = TextEdit::new(text);
                self.routing_draft.status = Some(if all {
                    format!("Exported all {} rules", rules.len())
                } else if self.routing_draft.selected.is_some() {
                    "Exported selected rule".into()
                } else {
                    format!("Exported {} rules", rules.len())
                });
            }
            Err(e) => {
                self.routing_draft.error = Some(e);
            }
        }
    }

    pub fn routing_copy_export(&mut self, tx: &mut Tx, json: bool, all: bool) {
        self.routing_export(json, all);
        let text = self.routing_draft.export_text.text.clone();
        if !text.trim().is_empty() {
            tx.copy(text);
            tx.announce("Routing rules copied", rune::LiveRegion::Polite);
            self.push_local_toast(NoticeKind::Success, "Routing rules copied to clipboard");
        }
    }

    fn routing_from_draft(&self) -> Result<RoutingSettings, String> {
        let parse_port = |text: &str, label: &str| -> Result<u16, String> {
            let t = text.trim();
            if t.is_empty() {
                return Ok(0);
            }
            match t.parse::<u16>() {
                Ok(p) if p > 0 => Ok(p),
                _ => Err(format!("{label}: enter 1–65535 or leave empty.")),
            }
        };
        let second_port = parse_port(&self.routing_draft.second_port.text, "Second port")?;
        let lan_port = parse_port(&self.routing_draft.lan_port.text, "LAN port")?;
        let reserved = [self.snapshot.settings.mixed_port, self.snapshot.settings.api_port];
        if second_port != 0 && reserved.contains(&second_port) {
            return Err("Second port must differ from the mixed and API ports.".into());
        }
        if lan_port != 0 && reserved.contains(&lan_port) {
            return Err("LAN port must differ from the mixed and API ports.".into());
        }
        if second_port != 0 && second_port == lan_port {
            return Err("Second port and LAN port must differ.".into());
        }
        let interval: u32 = match self.routing_draft.geo_interval.text.trim().parse() {
            Ok(v) if v <= 8760 => v,
            _ => return Err("Geo auto-update interval: enter 0–8760 hours.".into()),
        };
        let strategies_xray = ["AsIs", "IPIfNonMatch", "IPOnDemand"];
        let strategies_sbox = ["prefer_ipv4", "prefer_ipv6", "ipv4_only", "ipv6_only"];
        let freedom_xray = ["AsIs", "UseIP", "UseIPv4", "UseIPv6"];
        let freedom_sbox = ["", "prefer_ipv4", "prefer_ipv6", "ipv4_only", "ipv6_only"];
        let rules = sanitize_rules(self.routing_draft.rules.clone());
        let mut routing = RoutingSettings {
            rules,
            default_outbound: {
                let v = self.routing_draft.default_outbound.text.trim();
                if v.is_empty() { "proxy".to_string() } else { v.to_string() }
            },
            routing_domain_strategy_xray: strategies_xray
                .get(self.routing_draft.strategy_xray_idx)
                .unwrap_or(&"AsIs")
                .to_string(),
            routing_domain_strategy_singbox: strategies_sbox
                .get(self.routing_draft.strategy_singbox_idx)
                .unwrap_or(&"prefer_ipv4")
                .to_string(),
            freedom_domain_strategy_xray: freedom_xray
                .get(self.routing_draft.freedom_xray_idx)
                .unwrap_or(&"AsIs")
                .to_string(),
            freedom_domain_strategy_singbox: freedom_sbox
                .get(self.routing_draft.freedom_singbox_idx)
                .unwrap_or(&"")
                .to_string(),
            geo_source_url: self.routing_draft.geo_source.text.trim().to_string(),
            srs_source_url: self.routing_draft.srs_source.text.trim().to_string(),
            route_rules_template_source_url: self
                .routing_draft
                .template_source
                .text
                .trim()
                .to_string(),
            geo_update_interval_hours: interval,
            last_geo_update: self.snapshot.settings.routing.last_geo_update,
            preset: RoutingPreset::ALL
                .get(self.routing_draft.preset_idx)
                .copied()
                .unwrap_or(RoutingPreset::Default)
                .tag()
                .to_string(),
            custom_ruleset_path_singbox: self
                .routing_draft
                .custom_singbox
                .text
                .trim()
                .to_string(),
            custom_ruleset_path_xray: self
                .routing_draft
                .custom_xray
                .text
                .trim()
                .to_string(),
            second_port,
            lan_port,
        };
        sanitize_routing(&mut routing, &reserved);
        Ok(routing)
    }

    pub fn routing_save(&mut self) -> bool {
        if self.routing_draft.editing_new || self.routing_draft.selected.is_some() {
            if !self.routing_apply_rule() {
                return false;
            }
        }
        let routing = match self.routing_from_draft() {
            Ok(r) => r,
            Err(e) => {
                self.routing_draft.error = Some(e);
                return false;
            }
        };
        self.end_dialog();
        if self.demo {
            self.snapshot.settings.routing = routing;
            self.bump_demo();
            self.push_local_toast(NoticeKind::Success, "Routing settings saved");
        } else if let Some(b) = &self.backend {
            self.snapshot.settings.routing = routing.clone();
            b.update_routing(routing);
            self.push_local_toast(NoticeKind::Success, "Routing settings saved");
        }
        true
    }

    pub fn routing_update_geo(&mut self) {
        let routing = match self.routing_from_draft() {
            Ok(r) => r,
            Err(e) => {
                self.routing_draft.error = Some(e);
                return;
            }
        };
        self.routing_draft.error = None;
        if self.demo {
            let mut routing = routing;
            routing.last_geo_update = Some(now_unix());
            self.snapshot.settings.routing = routing;
            self.bump_demo();
            self.routing_draft.status = Some("Geo update simulated in demo mode".into());
            self.push_local_toast(
                NoticeKind::Info,
                "Geo sources would be downloaded in live mode",
            );
        } else if let Some(b) = &self.backend {
            self.snapshot.settings.routing = routing.clone();
            b.update_routing(routing);
            b.update_geo_sources();
            self.routing_draft.status =
                Some("Downloading geo files and referenced rule sets…".into());
            self.push_local_toast(NoticeKind::Info, "Geo update started in background");
        }
    }

    pub fn open_dns(&mut self) {
        self.dialog = Dialog::Dns;
        self.menu = None;
        self.dns_draft = DnsDraft::from_settings(&self.snapshot.settings);
    }

    fn dns_draft_build(&self, include_raw: bool) -> DnsSettings {
        let d = &self.dns_draft;
        DnsSettings {
            enabled: d.enabled,
            use_system_hosts: d.use_system_hosts,
            add_common_hosts: d.add_common_hosts,
            hosts: d.hosts.text.trim().to_string(),
            direct_dns: d.direct_dns.text.trim().to_string(),
            remote_dns: d.remote_dns.text.trim().to_string(),
            bootstrap_dns: d.bootstrap_dns.text.trim().to_string(),
            direct_expected_ips: d.direct_expected_ips.text.trim().to_string(),
            fakeip_enabled: d.fakeip_enabled,
            fakeip_global: d.fakeip_global,
            fakeip_ipv4_range: d.fakeip_ipv4_range.text.trim().to_string(),
            fakeip_ipv6_enabled: d.fakeip_ipv6_enabled,
            fakeip_ipv6_range: d.fakeip_ipv6_range.text.trim().to_string(),
            fakeip_filter: d.fakeip_filter.text.trim().to_string(),
            block_aaaa: d.block_aaaa,
            block_binding_query: d.block_binding_query,
            block_svcb_https: d.block_svcb_https,
            serve_stale: d.serve_stale,
            parallel_query: d.parallel_query,
            strategy_freedom: DNS_STRATEGIES
                .get(d.strategy_freedom_idx)
                .copied()
                .unwrap_or("AsIs")
                .to_string(),
            strategy_proxy: DNS_STRATEGIES
                .get(d.strategy_proxy_idx)
                .copied()
                .unwrap_or("AsIs")
                .to_string(),
            strategy_proxy_dial: DNS_STRATEGIES
                .get(d.strategy_proxy_dial_idx)
                .copied()
                .unwrap_or("AsIs")
                .to_string(),
            xray_dns_json: if include_raw {
                d.xray_dns_json.text.trim().to_string()
            } else {
                String::new()
            },
            singbox_dns_json: if include_raw {
                d.singbox_dns_json.text.trim().to_string()
            } else {
                String::new()
            },
        }
    }

    fn dns_from_draft(&self) -> Result<DnsSettings, String> {
        validate_hosts_table(&self.dns_draft.hosts.text)?;
        validate_expected_ips(&self.dns_draft.direct_expected_ips.text)?;
        let mut settings = self.dns_draft_build(true);
        if settings.fakeip_enabled {
            validate_fakeip_ranges(&settings)?;
        }
        if !settings.xray_dns_json.is_empty() {
            validate_dns_json_text(&settings.xray_dns_json, "Xray")?;
        }
        if !settings.singbox_dns_json.is_empty() {
            validate_dns_json_text(&settings.singbox_dns_json, "sing-box")?;
        }
        sanitize_dns(&mut settings);
        if settings.fakeip_enabled {
            validate_fakeip_ranges(&settings)?;
        }
        Ok(settings)
    }

    pub fn dns_import_default(&mut self, xray: bool) {
        let mut basic = self.dns_draft_build(false);
        basic.enabled = true;
        sanitize_dns(&mut basic);
        let mut settings = self.snapshot.settings.clone();
        settings.dns = basic;
        let text = if xray {
            default_xray_dns_json(&settings)
        } else {
            default_singbox_dns_json(&settings)
        };
        if xray {
            self.dns_draft.xray_dns_json = TextEdit::new(text);
        } else {
            self.dns_draft.singbox_dns_json = TextEdit::new(text);
        }
        self.dns_draft.error = None;
        self.dns_draft.status = Some(format!(
            "Imported default {} DNS JSON",
            if xray { "Xray" } else { "sing-box" }
        ));
    }

    pub fn dns_toggle_rule(&mut self, idx: usize) {
        if let Some(rule) = self.dns_draft.rules.get_mut(idx) {
            rule.enabled = !rule.enabled;
        }
    }

    pub fn dns_delete_rule(&mut self, idx: usize) {
        if idx < self.dns_draft.rules.len() {
            self.dns_draft.rules.remove(idx);
            self.dns_draft.error = None;
            self.dns_draft.status = Some("DNS rule deleted".into());
        }
    }

    pub fn dns_open_routing(&mut self, new_rule: bool) {
        let mut settings = self.snapshot.settings.clone();
        settings.routing.rules = self.dns_draft.rules.clone();
        self.dialog = Dialog::Routing;
        self.menu = None;
        self.routing_draft = RoutingDraft::from_settings(&settings);
        if new_rule {
            self.routing_draft.selected = None;
            self.routing_draft.editing_new = true;
            self.routing_draft.clear_rule_fields();
            self.routing_draft.rule_type_idx = 1;
            self.routing_draft.status = Some("Editing new DNS rule".into());
        } else if let Some(idx) = self
            .routing_draft
            .rules
            .iter()
            .position(|r| matches!(r.rule_type, RuleType::Dns | RuleType::All))
        {
            let rule = self.routing_draft.rules[idx].clone();
            self.routing_draft.selected = Some(idx);
            self.routing_draft.editing_new = false;
            self.routing_draft.load_rule(&rule);
        }
    }

    pub fn dns_save(&mut self) -> bool {
        let dns = match self.dns_from_draft() {
            Ok(d) => d,
            Err(e) => {
                self.dns_draft.error = Some(e);
                self.dns_draft.status = None;
                return false;
            }
        };
        let mut new_settings = self.snapshot.settings.clone();
        new_settings.dns = dns;
        new_settings.happy_eyeballs.enabled = self.dns_draft.happy_eyeballs;
        new_settings.routing.rules = sanitize_rules(self.dns_draft.rules.clone());
        self.end_dialog();
        if self.demo {
            self.snapshot.settings = new_settings;
            self.bump_demo();
            self.push_local_toast(NoticeKind::Success, "DNS settings saved");
        } else if let Some(b) = &self.backend {
            self.snapshot.settings = new_settings.clone();
            b.update_settings(new_settings);
            self.push_local_toast(NoticeKind::Success, "DNS settings saved");
        }
        true
    }

    // ---------------------------------------------------------------------
    // TUN / system proxy / tray integration
    // ---------------------------------------------------------------------

    pub fn open_integration(&mut self) {
        self.dialog = Dialog::Integration;
        self.menu = None;
        self.integration_draft = IntegrationDraft::from_settings(&self.snapshot.settings);
    }

    pub fn integration_save(&mut self) -> bool {
        let (sysproxy_enabled, tun, sp, tray, start_on_boot) =
            match self.integration_draft.build() {
                Ok(v) => v,
                Err(e) => {
                    self.integration_draft.error = Some(e);
                    self.integration_draft.status = None;
                    return false;
                }
            };
        let mut new_settings = self.snapshot.settings.clone();
        new_settings.system_proxy = sysproxy_enabled;
        new_settings.tun = tun;
        new_settings.system_proxy_settings = sp;
        new_settings.tray = tray;
        new_settings.start_on_boot = start_on_boot;
        self.end_dialog();
        self.apply_settings_change(
            new_settings,
            "TUN & system integration saved",
            true,
        );
        true
    }

    pub fn integration_restart_elevated(&mut self, tx: &mut Tx) {
        if self.demo {
            self.push_local_toast(
                NoticeKind::Info,
                "Restart with elevated privileges (demo)",
            );
            return;
        }
        let result = match &self.backend {
            Some(b) => b.restart_elevated(),
            None => Err("Backend unavailable".to_string()),
        };
        match result {
            Ok(()) => {
                self.shutdown();
                tx.quit();
            }
            Err(e) => {
                self.push_local_toast(
                    NoticeKind::Error,
                    format!("Elevated restart failed: {e}"),
                );
            }
        }
    }

    pub fn integration_uwp_loopback(&mut self) {
        if self.demo {
            self.push_local_toast(
                NoticeKind::Info,
                "UWP loopback exemption (Windows only, demo)",
            );
            return;
        }
        let result = match &self.backend {
            Some(b) => b.enable_uwp_loopback(),
            None => Err("Backend unavailable".to_string()),
        };
        match result {
            Ok(()) => self.push_local_toast(
                NoticeKind::Success,
                "UWP loopback exemption applied",
            ),
            Err(e) => self.push_local_toast(
                NoticeKind::Warning,
                format!("UWP loopback: {e}"),
            ),
        }
    }

    fn apply_settings_change(&mut self, new_settings: Settings, message: &str, toast: bool) {
        if self.demo {
            self.snapshot.settings = new_settings;
            self.bump_demo();
        } else if let Some(b) = &self.backend {
            self.snapshot.settings = new_settings.clone();
            b.update_settings(new_settings);
        }
        self.sync_hotkeys();
        if toast {
            self.push_local_toast(NoticeKind::Success, message);
        }
    }

    pub fn set_system_proxy_enabled(&mut self, enabled: bool) {
        if self.snapshot.settings.system_proxy == enabled {
            return;
        }
        let mut s = self.snapshot.settings.clone();
        s.system_proxy = enabled;
        self.apply_settings_change(
            s,
            if enabled {
                "System proxy enabled"
            } else {
                "System proxy disabled"
            },
            true,
        );
    }

    pub fn toggle_system_proxy_from_tray(&mut self) {
        let next = !self.snapshot.settings.system_proxy;
        self.set_system_proxy_enabled(next);
    }

    pub fn toggle_tun_from_tray(&mut self) {
        let mut s = self.snapshot.settings.clone();
        s.tun.enabled = !s.tun.enabled;
        bifrost_core::sanitize_tun(&mut s.tun);
        let msg = if s.tun.enabled {
            "TUN mode enabled"
        } else {
            "TUN mode disabled"
        };
        self.apply_settings_change(s, msg, true);
    }

    /// Attach the Rune app handle so tray, hide-to-tray and dock settings can be applied.
    pub fn attach_handle(&mut self, handle: rune::AppHandle<State>) {
        let tray = self.snapshot.settings.tray.clone();
        handle.set_dock_icon(tray.show_in_dock);
        self.last_dock_icon = Some(tray.show_in_dock);
        if tray.enabled && tray.auto_hide_on_startup {
            handle.hide();
        }
        self.app_handle = Some(handle);
        self.sync_hotkeys();
    }

    pub fn should_hide_on_close(&self) -> bool {
        let t = &self.snapshot.settings.tray;
        t.enabled && t.hide_on_close
    }

    /// Hide the main window to the tray. Returns true when handled.
    pub fn hide_to_tray(&mut self) -> bool {
        if !self.should_hide_on_close() {
            return false;
        }
        if let Some(h) = &self.app_handle {
            h.hide();
            return true;
        }
        false
    }

    pub fn show_window(&mut self) {
        if let Some(h) = &self.app_handle {
            h.open();
        }
    }

    /// Create/update/remove the system tray icon and apply macOS dock visibility.
    /// Called from the app poll loop; no-op in demo/headless modes without a handle.
    pub fn sync_desktop(&mut self, _tx: &mut Tx) -> bool {
        if self.demo || self.app_handle.is_none() {
            return false;
        }
        let settings = self.snapshot.settings.clone();
        if self.last_dock_icon != Some(settings.tray.show_in_dock) {
            if let Some(h) = &self.app_handle {
                h.set_dock_icon(settings.tray.show_in_dock);
            }
            self.last_dock_icon = Some(settings.tray.show_in_dock);
        }
        if !settings.tray.enabled {
            if self.tray.is_some() {
                self.tray = None;
                self.tray_signature.clear();
            }
            self.tray_attempted = false;
            return false;
        }
        if self.tray.is_none() && !self.tray_attempted {
            self.tray_attempted = true;
            let handle = self.app_handle.clone().expect("app handle checked above");
            let spec = rune::TraySpec::new(
                "dev.bifrost.app",
                "Bifrost",
                tray_icon_rgba(),
            )
            .tooltip("Bifrost")
            .menu(build_tray_menu(&self.snapshot));
            let event_handle = handle.clone();
            let on_event = move |event: rune::TrayEvent| match event {
                rune::TrayEvent::Activate { token } => {
                    if let Some(token) = token {
                        event_handle.activate(token);
                    } else {
                        event_handle.open();
                    }
                }
                rune::TrayEvent::Menu(id) => match id.as_str() {
                    "show" => event_handle.open(),
                    "quit" => event_handle.quit(),
                    "toggle" => event_handle.update(|s: &mut State, _tx: &mut Tx| {
                        s.toggle_connect();
                    }),
                    "proxy" => event_handle.update(|s: &mut State, _tx: &mut Tx| {
                        s.toggle_system_proxy_from_tray();
                    }),
                    "tun" => event_handle.update(|s: &mut State, _tx: &mut Tx| {
                        s.toggle_tun_from_tray();
                    }),
                    other => {
                        if let Some(pid) = other.strip_prefix("server:") {
                            let pid = pid.to_string();
                            event_handle.update(move |s: &mut State, _tx: &mut Tx| {
                                s.connect(&pid);
                            });
                        }
                    }
                },
                _ => {}
            };
            match rune::Tray::new(spec, on_event) {
                Ok(tray) => {
                    self.tray_signature = tray_signature(&self.snapshot);
                    self.tray = Some(tray);
                }
                Err(e) => {
                    self.push_local_toast(
                        NoticeKind::Warning,
                        format!("Tray icon unavailable: {e}"),
                    );
                }
            }
        }
        if let Some(tray) = &self.tray {
            let sig = tray_signature(&self.snapshot);
            if sig != self.tray_signature {
                tray.set_menu(build_tray_menu(&self.snapshot));
                self.tray_signature = sig;
            }
        }
        false
    }

    pub fn open_rename(&mut self, id: &str) {
        let Some(sub) = self.snapshot.subscriptions.iter().find(|s| s.id == id) else {
            return;
        };
        self.dialog = Dialog::RenameSub(id.to_owned());
        self.rename_name = TextEdit::new(sub.name.clone());
        self.rename_name.focused = true;
        self.rename_error = None;
        self.menu = None;
    }

    pub fn open_edit_sub(&mut self, id: &str) {
        let Some(sub) = self.snapshot.subscriptions.iter().find(|s| s.id == id) else {
            return;
        };
        self.sub_edit = SubEditDraft::from_subscription(sub);
        self.sub_edit.name.focused = true;
        self.dialog = Dialog::EditSub(id.to_owned());
        self.menu = None;
    }

    /// Validate and save the per-subscription settings dialog. Returns true on success.
    pub fn submit_edit_sub(&mut self) -> bool {
        let Dialog::EditSub(id) = self.dialog.clone() else {
            return false;
        };
        let Some(existing) = self
            .snapshot
            .subscriptions
            .iter()
            .find(|s| s.id == id)
            .cloned()
        else {
            self.sub_edit.error = Some("Subscription not found.".into());
            return false;
        };
        let name = self.sub_edit.name.text.trim().to_owned();
        if name.is_empty() {
            self.sub_edit.error = Some("Subscription name can't be empty.".into());
            return false;
        }
        let is_local = existing.kind == SubKind::Local;
        let url_text = self.sub_edit.urls.text.trim().to_owned();
        let urls = if is_local {
            Vec::new()
        } else {
            let urls = parse_subscription_url_list(&url_text);
            if urls.is_empty() {
                self.sub_edit.error = Some("Enter at least one subscription URL.".into());
                return false;
            }
            for u in &urls {
                if let Err(msg) = theme::validate_sub_url(u) {
                    self.sub_edit.error =
                        Some(format!("Subscription URL list: {msg} (in “{u}”)"));
                    return false;
                }
            }
            urls
        };
        if !is_local {
            if let Some(other) = self.snapshot.subscriptions.iter().find(|s| {
                s.id != id
                    && s.kind == SubKind::Remote
                    && urls.iter().any(|u| s.url.trim() == u || s.all_urls().contains(u))
            }) {
                self.sub_edit.error = Some(format!(
                    "This URL is already used by “{}”.",
                    other.name
                ));
                return false;
            }
        }
        let filter = self.sub_edit.filter.text.trim().to_owned();
        if let Err(e) = compile_remarks_filter(&filter) {
            self.sub_edit.error = Some(format!("Filter regex: {e}"));
            return false;
        }
        let headers_json = self.sub_edit.headers_json.text.trim().to_owned();
        if let Err(e) = parse_extra_headers_json(&headers_json) {
            self.sub_edit.error = Some(format!("Headers JSON: {e}"));
            return false;
        }
        let target_raw = CONVERT_TARGETS
            .get(self.sub_edit.convert_target_idx)
            .copied()
            .unwrap_or("");
        let convert_target = match normalize_convert_target(target_raw) {
            Ok(t) => t,
            Err(e) => {
                self.sub_edit.error = Some(e);
                return false;
            }
        };
        if !convert_target.is_empty()
            && self.snapshot.settings.sub_convert_url.trim().is_empty()
        {
            self.sub_edit.error = Some(
                "Conversion URL: set a subscription conversion service URL in Settings first."
                    .into(),
            );
            return false;
        }
        let sort = match self.sub_edit.sort.text.trim().parse::<u32>() {
            Ok(v) => v,
            Err(_) => {
                self.sub_edit.error = Some("Sort order must be a non-negative integer.".into());
                return false;
            }
        };
        let pre_resolve_domains = match self.sub_edit.pre_resolve_mode {
            0 => None,
            1 => Some(true),
            _ => Some(false),
        };
        let edit = SubscriptionEdit {
            name: name.clone(),
            urls: url_text,
            enabled: self.sub_edit.enabled,
            sort: Some(sort),
            user_agent: self.sub_edit.user_agent.text.trim().to_owned(),
            filter,
            convert_target,
            memo: self.sub_edit.memo.text.trim().to_owned(),
            headers_json,
            pre_resolve_domains,
        };
        if self.demo {
            let Some(sub) = self.snapshot.subscriptions.iter_mut().find(|s| s.id == id) else {
                self.sub_edit.error = Some("Subscription not found.".into());
                return false;
            };
            sub.name = edit.name.clone();
            if !is_local {
                let mut list = parse_subscription_url_list(&edit.urls);
                if !list.is_empty() {
                    sub.url = list.remove(0);
                    sub.extra_urls = list;
                }
                sub.last_error = None;
            }
            sub.enabled = edit.enabled;
            sub.sort = sort;
            sub.user_agent = edit.user_agent.clone();
            sub.filter = edit.filter.clone();
            sub.convert_target = edit.convert_target.clone();
            sub.memo = edit.memo.clone();
            sub.headers_json = edit.headers_json.clone();
            sub.pre_resolve_domains = edit.pre_resolve_domains;
            self.snapshot.subscriptions.sort_by_key(|s| s.sort);
            self.sub_edit.error = None;
            self.end_dialog();
            self.bump_demo();
            self.push_local_toast(NoticeKind::Success, format!("Saved “{name}”"));
            true
        } else if let Some(b) = &self.backend {
            match b.update_subscription_settings(&id, edit) {
                Ok(()) => {
                    self.sub_edit.error = None;
                    self.end_dialog();
                    self.push_local_toast(NoticeKind::Success, format!("Saved “{name}”"));
                    true
                }
                Err(e) => {
                    self.sub_edit.error = Some(e);
                    false
                }
            }
        } else {
            false
        }
    }

    pub fn open_confirm_delete_sub(&mut self, id: &str) {
        if self.snapshot.subscriptions.iter().any(|s| s.id == id) {
            self.dialog = Dialog::ConfirmDeleteSub(id.to_owned());
            self.menu = None;
        }
    }

    pub fn open_confirm_delete_profile(&mut self, id: &str) {
        if self.snapshot.profile(id).is_some() {
            self.dialog = Dialog::ConfirmDeleteProfile(id.to_owned());
            self.menu = None;
        }
    }

    pub fn close_dialog(&mut self) {
        if self.dialog == Dialog::ConfirmRestore {
            self.restore_pending = None;
            self.restore_error = None;
        }
        self.end_dialog();
    }

    /// Closes the active dialog and briefly shields the list from the dismissing click.
    fn end_dialog(&mut self) {
        self.dialog = Dialog::None;
        self.row_guard_until = self.clock + 0.45;
    }

    /// Whether connection rows accept presses right now.
    pub fn rows_clickable(&self) -> bool {
        self.clock >= self.row_guard_until
    }

    fn init_settings_draft(&mut self) {
        let s = &self.snapshot.settings;
        self.s_theme = s.theme;
        self.s_mixed_port = TextEdit::new(s.mixed_port.to_string());
        self.s_api_port = TextEdit::new(s.api_port.to_string());
        self.s_sing_box = TextEdit::new(s.sing_box_path.clone());
        self.s_xray = TextEdit::new(s.xray_path.clone());
        self.s_test_url = TextEdit::new(s.test_url.clone());
        self.s_timeout = TextEdit::new(s.test_timeout_ms.to_string());
        self.s_speed_url = TextEdit::new(s.speed_test_url.clone());
        self.s_speed_timeout = TextEdit::new(s.speed_test_timeout_ms.to_string());
        self.s_speed_page_size = TextEdit::new(s.speed_test_page_size_kb.to_string());
        self.s_speed_ping_url = TextEdit::new(s.speed_ping_test_url.clone());
        self.s_udp_target = TextEdit::new(s.udp_test_target.clone());
        self.s_mixed_concurrency = TextEdit::new(s.mixed_concurrency_count.to_string());
        self.s_real_concurrency = TextEdit::new(s.real_test_concurrency.to_string());
        self.s_tcp_concurrency = TextEdit::new(s.tcp_test_concurrency.to_string());
        self.s_test_preset = s.test_preset.clone();
        self.s_auto_test_after_update = s.auto_test_after_update;
        self.s_auto_remove_invalid = s.auto_remove_invalid;
        self.s_auto_sort_after_test = s.auto_sort_after_test;
        self.s_remove_invalid_from_results = s.remove_invalid_from_results;
        self.s_user_agent = TextEdit::new(s.sub_user_agent.clone());
        self.s_auto_update = TextEdit::new(s.auto_update_hours.to_string());
        self.s_sub_convert_url = TextEdit::new(s.sub_convert_url.clone());
        self.s_sub_update_use_proxy = s.sub_update_use_proxy;
        self.s_sub_update_selected_groups = s.sub_update_selected_groups.clone();
        self.s_system_proxy = s.system_proxy;
        self.s_bypass_lan = s.bypass_lan;
        self.s_keep_older = s.keep_older_on_dedupe;
        self.s_stats_enabled = s.stats_enabled;
        self.s_ip_api_url = TextEdit::new(s.ip_api_url.clone());
        self.s_core_map = s.core_map.clone();
        self.s_sing_box_template = TextEdit::new(s.sing_box_template.clone().unwrap_or_default());
        self.s_xray_template = TextEdit::new(s.xray_template.clone().unwrap_or_default());
        self.s_tuning = TuningDraft::from_settings(s);
        self.s_ui_accent = if s.ui.accent.trim().is_empty() {
            "default".to_string()
        } else {
            s.ui.accent.clone()
        };
        self.s_ui_font_idx = bifrost_core::FONT_FAMILIES
            .iter()
            .position(|f| f.eq_ignore_ascii_case(&s.ui.font_family))
            .unwrap_or(0);
        self.s_ui_scale_idx = match s.ui.font_scale_percent {
            v if v <= 95 => 0,
            v if v <= 105 => 1,
            v if v <= 115 => 2,
            _ => 3,
        };
        self.s_ui_language_idx = if s.ui.language.eq_ignore_ascii_case("zh-CN") {
            1
        } else {
            0
        };
        self.s_ui_double_click = s.view.double_click_activate;
        self.s_log_level = bifrost_core::config::canonical_log_level(&s.log.level).to_string();
        self.s_log_to_file = s.log.to_file;
        self.s_clash_conn_ms = TextEdit::new(s.clash.connections_interval_ms.to_string());
        self.s_clash_proxy_ms = TextEdit::new(s.clash.proxies_interval_ms.to_string());
        self.s_clash_mixin = TextEdit::new(s.clash.mixin_json.clone().unwrap_or_default());
        self.s_clash_mixin.focused = false;
        self.s_errors = SettingsErrors::default();
    }

    pub fn log_level_index(&self) -> usize {
        match bifrost_core::config::canonical_log_level(&self.s_log_level) {
            "debug" => 0,
            "info" => 1,
            "warn" => 2,
            "error" => 3,
            _ => 4,
        }
    }

    pub fn set_log_level_index(&mut self, idx: usize) {
        self.s_log_level = match idx {
            0 => "debug",
            1 => "info",
            2 => "warn",
            3 => "error",
            _ => "none",
        }
        .to_string();
    }

    /// Apply a quick test preset to the Settings draft: 0 fast, 1 balanced,
    /// 2 thorough.
    pub fn apply_test_preset(&mut self, idx: usize) {
        let (tag, timeout, mixed, real, tcp, speed_timeout, speed_page) = match idx {
            0 => ("fast", 2000, 16, 16, 64, 3000, 256),
            2 => ("thorough", 10_000, 8, 8, 16, 30_000, 4096),
            _ => ("balanced", 5000, 10, 10, 32, 10_000, 1024),
        };
        self.s_test_preset = tag.to_string();
        self.s_timeout = TextEdit::new(timeout.to_string());
        self.s_mixed_concurrency = TextEdit::new(mixed.to_string());
        self.s_real_concurrency = TextEdit::new(real.to_string());
        self.s_tcp_concurrency = TextEdit::new(tcp.to_string());
        self.s_speed_timeout = TextEdit::new(speed_timeout.to_string());
        self.s_speed_page_size = TextEdit::new(speed_page.to_string());
    }

    /// Segment index of the draft quick preset.
    pub fn test_preset_index(&self) -> usize {
        match self.s_test_preset.as_str() {
            "fast" => 0,
            "thorough" => 2,
            _ => 1,
        }
    }

    /// Submit the Add-subscription dialog. Returns `true` when accepted.
    pub fn submit_add_sub(&mut self) -> bool {
        let url = self.sub_url.text.trim().to_owned();
        if let Err(msg) = theme::validate_sub_url(&url) {
            self.sub_error = Some(msg.to_owned());
            return false;
        }
        let name = self.sub_name.text.trim().to_owned();
        let name = if name.is_empty() { None } else { Some(name) };
        self.sub_error = None;
        self.end_dialog();
        if self.demo {
            self.demo_add_subscription(url, name);
        } else if let Some(b) = &self.backend {
            b.add_subscription(url, name);
        }
        self.sub_name = TextEdit::new("");
        self.sub_url = TextEdit::new("");
        true
    }

    fn demo_add_subscription(&mut self, url: String, name: Option<String>) {
        let now = now_unix();
        if let Some(existing) = self
            .snapshot
            .subscriptions
            .iter()
            .find(|s| s.kind == SubKind::Remote && s.url == url)
            .cloned()
        {
            self.push_local_toast(
                NoticeKind::Info,
                format!("“{}” is already added — refreshing", existing.name),
            );
            self.refresh_subscription(&existing.id);
            return;
        }
        let title = name.unwrap_or_else(|| theme::suggested_sub_name(&url));
        let sort = self
            .snapshot
            .subscriptions
            .iter()
            .map(|s| s.sort + 1)
            .max()
            .unwrap_or(0);
        let mut sub = Subscription::remote(title.clone(), url);
        sub.sort = sort;
        sub.updated_at = Some(now);
        sub.update_interval_hours = Some(24);
        self.snapshot.subscriptions.push(sub.clone());
        let profiles = demo::synthetic_profiles(&sub, now);
        let n = profiles.len();
        self.snapshot.profiles.extend(profiles);
        self.bump_demo();
        self.push_local_toast(
            NoticeKind::Success,
            format!("Added “{title}” · {n} connections imported"),
        );
    }

    pub fn submit_import(&mut self) -> bool {
        if self.import_links(
            &self.import_text.text.clone(),
            &self.import_group.text.clone(),
        ) {
            self.end_dialog();
            self.import_text = TextEdit::new("");
            true
        } else {
            false
        }
    }

    /// Submit the custom full-config dialog. Returns `true` when accepted.
    pub fn submit_custom_config(&mut self) -> bool {
        let config = self.custom_config.text.trim().to_owned();
        let name = self.custom_name.text.trim().to_owned();
        if config.is_empty() {
            self.custom_error = Some("Paste a full Xray or sing-box JSON config.".into());
            return false;
        }
        let core_hint = if self.custom_core.is_auto() {
            None
        } else {
            Some(self.custom_core)
        };
        let profile = match bifrost_core::profile_from_custom_config(&config, &name, core_hint) {
            Ok(p) => p,
            Err(e) => {
                self.custom_error = Some(e.to_string());
                return false;
            }
        };
        if self.demo {
            let mut p = profile;
            if self
                .snapshot
                .profiles
                .iter()
                .any(|x| x.dedupe_key() == p.dedupe_key())
            {
                self.custom_error = Some("This custom config is already imported.".into());
                return false;
            }
            let group_name = "Custom";
            let sub_id = match self
                .snapshot
                .subscriptions
                .iter()
                .find(|s| s.kind == SubKind::Local && s.name == group_name)
            {
                Some(sub) => sub.id.clone(),
                None => {
                    let sub = Subscription::local(group_name);
                    let id = sub.id.clone();
                    self.snapshot.subscriptions.push(sub);
                    id
                }
            };
            p.sub_id = Some(sub_id);
            let display = p.display_name().to_string();
            self.snapshot.profiles.push(p);
            self.end_dialog();
            self.bump_demo();
            self.push_local_toast(
                NoticeKind::Success,
                format!("Added custom config {display}"),
            );
            true
        } else if let Some(b) = &self.backend {
            match b.add_custom_profile(&name, &config, core_hint) {
                Some(_) => {
                    self.end_dialog();
                    self.push_local_toast(NoticeKind::Success, "Custom config added");
                    true
                }
                None => {
                    self.custom_error = Some("Invalid custom config — see logs/toasts.".into());
                    false
                }
            }
        } else {
            false
        }
    }

    /// Generate one URL-test policy group per detected region.
    pub fn generate_region_groups(&mut self) {
        if self.demo {
            let generated = bifrost_core::generate_region_policy_groups(
                &self.snapshot.profiles,
                PolicyGroupKind::UrlTest,
            );
            let mut added = 0usize;
            for group in generated {
                let existing = self.snapshot.policy_groups.iter_mut().find(|g| {
                    g.name == group.name && g.kind == group.kind
                });
                if let Some(existing) = existing {
                    if existing.members != group.members {
                        existing.members = group.members;
                        added += 1;
                    }
                } else {
                    self.snapshot.policy_groups.push(group);
                    added += 1;
                }
            }
            self.bump_demo();
            self.push_local_toast(
                if added > 0 {
                    NoticeKind::Success
                } else {
                    NoticeKind::Info
                },
                if added > 0 {
                    format!("Generated {added} region policy groups")
                } else {
                    "Region policy groups are already up to date".to_string()
                },
            );
        } else if let Some(b) = &self.backend {
            b.generate_region_groups(PolicyGroupKind::UrlTest, None);
            self.push_local_toast(NoticeKind::Info, "Generating region policy groups…");
        }
    }

    pub fn submit_rename(&mut self) {
        let Dialog::RenameSub(id) = self.dialog.clone() else {
            return;
        };
        self.rename_subscription(&id, &self.rename_name.text.clone());
    }

    pub fn confirm_delete(&mut self) {
        match self.dialog.clone() {
            Dialog::ConfirmDeleteSub(id) => {
                self.end_dialog();
                self.remove_subscription(&id);
            }
            Dialog::ConfirmDeleteProfile(id) => {
                self.end_dialog();
                self.delete_profile(&id);
            }
            _ => {}
        }
    }

    /// Validate the settings draft, build `Settings` and apply it. Returns `true` on success.
    pub fn submit_settings(&mut self) -> bool {
        let mut errors = SettingsErrors::default();
        let mixed = parse_port(&self.s_mixed_port.text);
        let api = parse_port(&self.s_api_port.text);
        if mixed.is_none() {
            errors.mixed_port = Some("Enter a port between 1 and 65535.".into());
        }
        match api {
            None => errors.api_port = Some("Enter a port between 1 and 65535.".into()),
            Some(a) if Some(a) == mixed => {
                errors.api_port = Some("API port must differ from the mixed port.".into())
            }
            _ => {}
        }
        let test_url = self.s_test_url.text.trim().to_owned();
        if theme::validate_sub_url(&test_url).is_err() {
            errors.test_url = Some("Enter a valid http(s) URL.".into());
        }
        let timeout = self
            .s_timeout
            .text
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|v| (500..=60_000).contains(v));
        if timeout.is_none() {
            errors.timeout = Some("500–60000 ms.".into());
        }
        let speed_test_url = self.s_speed_url.text.trim().to_owned();
        if theme::validate_sub_url(&speed_test_url).is_err() {
            errors.speed_test_url = Some("Enter a valid http(s) speed test URL.".into());
        }
        let speed_timeout = self
            .s_speed_timeout
            .text
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|v| (500..=60_000).contains(v));
        if speed_timeout.is_none() {
            errors.speed_timeout = Some("500–60000 ms.".into());
        }
        let speed_page_size = self
            .s_speed_page_size
            .text
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|v| (1..=65_536).contains(v));
        if speed_page_size.is_none() {
            errors.speed_page_size = Some("1–65536 KB.".into());
        }
        let speed_ping_url = self.s_speed_ping_url.text.trim().to_owned();
        if !speed_ping_url.is_empty() && theme::validate_sub_url(&speed_ping_url).is_err() {
            errors.speed_ping_url =
                Some("Enter a valid http(s) URL, or leave empty to use the test URL.".into());
        }
        let udp_target = self.s_udp_target.text.trim().to_owned();
        if let Err(msg) = parse_udp_target(&udp_target) {
            errors.udp_target = Some(msg);
        }
        let parse_workers = |text: &str| {
            text.trim()
                .parse::<u32>()
                .ok()
                .filter(|v| (1..=128).contains(v))
        };
        let mixed_concurrency = parse_workers(&self.s_mixed_concurrency.text);
        if mixed_concurrency.is_none() {
            errors.mixed_concurrency = Some("1–128 workers.".into());
        }
        let real_concurrency = parse_workers(&self.s_real_concurrency.text);
        if real_concurrency.is_none() {
            errors.real_concurrency = Some("1–128 workers.".into());
        }
        let tcp_concurrency = parse_workers(&self.s_tcp_concurrency.text);
        if tcp_concurrency.is_none() {
            errors.tcp_concurrency = Some("1–128 workers.".into());
        }
        let auto_update = self
            .s_auto_update
            .text
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|v| *v <= 168);
        if auto_update.is_none() {
            errors.auto_update = Some("0–168 hours (0 = off).".into());
        }
        let sub_convert_url = self.s_sub_convert_url.text.trim().to_owned();
        if let Err(msg) = validate_convert_service_url(&sub_convert_url) {
            errors.sub_convert_url = Some(msg);
        }
        let parsed_tuning = match parse_tuning(&self.s_tuning) {
            Ok(v) => Some(v),
            Err(msg) => {
                errors.transport = Some(msg);
                None
            }
        };
        let ip_api_url = self.s_ip_api_url.text.trim().to_owned();
        if !ip_api_url.is_empty() && theme::validate_sub_url(&ip_api_url).is_err() {
            errors.ip_api_url = Some("Enter a valid http(s) IP API URL, or leave empty to disable.".into());
        }
        let clash_conn = self
            .s_clash_conn_ms
            .text
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|v| (250..=10_000).contains(v));
        let clash_proxy = self
            .s_clash_proxy_ms
            .text
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|v| (500..=30_000).contains(v));
        if clash_conn.is_none() || clash_proxy.is_none() {
            errors.clash_intervals =
                Some("Connections 250–10000 ms; proxy groups 500–30000 ms.".into());
        }
        let mixin_text = self.s_clash_mixin.text.trim().to_string();
        let mixin_parsed: Result<Option<String>, String> = if mixin_text.is_empty() {
            Ok(None)
        } else {
            match serde_json::from_str::<serde_json::Value>(&mixin_text) {
                Ok(v) if v.is_object() => Ok(Some(mixin_text.clone())),
                Ok(_) => Err("Mixin must be a JSON object.".into()),
                Err(e) => Err(format!("Invalid mixin JSON: {e}")),
            }
        };
        if let Err(msg) = &mixin_parsed {
            errors.mixin = Some(msg.clone());
        }
        let has_errors = errors.mixed_port.is_some()
            || errors.api_port.is_some()
            || errors.test_url.is_some()
            || errors.timeout.is_some()
            || errors.speed_test_url.is_some()
            || errors.speed_timeout.is_some()
            || errors.speed_page_size.is_some()
            || errors.speed_ping_url.is_some()
            || errors.udp_target.is_some()
            || errors.mixed_concurrency.is_some()
            || errors.real_concurrency.is_some()
            || errors.tcp_concurrency.is_some()
            || errors.auto_update.is_some()
            || errors.sub_convert_url.is_some()
            || errors.template.is_some()
            || errors.transport.is_some()
            || errors.ip_api_url.is_some()
            || errors.clash_intervals.is_some()
            || errors.mixin.is_some();
        self.s_errors = errors;
        if has_errors {
            return false;
        }
        let Some(tuning) = parsed_tuning else {
            return false;
        };
        let sing_template = validate_template_text(&self.s_sing_box_template.text);
        let xray_template = validate_template_text(&self.s_xray_template.text);
        if let Err(msg) = &sing_template {
            self.s_errors.template = Some(format!("sing-box template: {msg}"));
            return false;
        }
        if let Err(msg) = &xray_template {
            self.s_errors.template = Some(format!("Xray template: {msg}"));
            return false;
        }
        let user_agent = if self.s_user_agent.text.trim().is_empty() {
            Settings::default().sub_user_agent
        } else {
            self.s_user_agent.text.trim().to_owned()
        };
        let mut view = self.snapshot.settings.view.clone();
        view.double_click_activate = self.s_ui_double_click;
        let ui_font = bifrost_core::FONT_FAMILIES
            .get(self.s_ui_font_idx)
            .copied()
            .unwrap_or("Inter")
            .to_string();
        let ui_scale = [90u16, 100, 110, 125]
            .get(self.s_ui_scale_idx)
            .copied()
            .unwrap_or(100);
        let ui_language = bifrost_core::LANGUAGES
            .get(self.s_ui_language_idx)
            .map(|(id, _)| (*id).to_string())
            .unwrap_or_else(|| "en".to_string());
        let new_settings = Settings {
            mixed_port: mixed.unwrap_or(20808),
            api_port: api.unwrap_or(20809),
            sing_box_path: self.s_sing_box.text.trim().to_owned(),
            xray_path: self.s_xray.text.trim().to_owned(),
            test_url,
            test_timeout_ms: timeout.unwrap_or(5000),
            speed_test_url,
            speed_test_timeout_ms: speed_timeout.unwrap_or(10_000),
            speed_test_page_size_kb: speed_page_size.unwrap_or(1024),
            speed_ping_test_url: speed_ping_url,
            udp_test_target: udp_target,
            mixed_concurrency_count: mixed_concurrency.unwrap_or(10),
            real_test_concurrency: real_concurrency.unwrap_or(10),
            tcp_test_concurrency: tcp_concurrency.unwrap_or(32),
            test_preset: self.s_test_preset.clone(),
            auto_test_after_update: self.s_auto_test_after_update,
            auto_remove_invalid: self.s_auto_remove_invalid,
            auto_sort_after_test: self.s_auto_sort_after_test,
            remove_invalid_from_results: self.s_remove_invalid_from_results,
            sub_user_agent: user_agent,
            sub_convert_url,
            sub_update_use_proxy: self.s_sub_update_use_proxy,
            sub_update_selected_groups: self.s_sub_update_selected_groups.clone(),
            auto_update_hours: auto_update.unwrap_or(0),
            theme: self.s_theme,
            system_proxy: self.s_system_proxy,
            bypass_lan: self.s_bypass_lan,
            keep_older_on_dedupe: self.s_keep_older,
            stats_enabled: self.s_stats_enabled,
            ip_api_url,
            view,
            core_map: self
                .s_core_map
                .iter()
                .filter(|(_, c)| !c.is_auto())
                .map(|(k, c)| (k.clone(), *c))
                .collect(),
            sing_box_template: sing_template.unwrap_or(None),
            xray_template: xray_template.unwrap_or(None),
            mux: tuning.mux,
            fragment: tuning.fragment,
            kcp: tuning.kcp,
            grpc: tuning.grpc,
            happy_eyeballs: tuning.happy_eyeballs,
            hysteria: tuning.hysteria,
            sniffing: tuning.sniffing,
            default_fingerprint: if tuning.default_fingerprint.is_empty() {
                Settings::default().default_fingerprint
            } else {
                tuning.default_fingerprint
            },
            default_user_agent: if tuning.default_user_agent.is_empty() {
                Settings::default().default_user_agent
            } else {
                tuning.default_user_agent
            },
            send_through: tuning.send_through,
            bind_interface: tuning.bind_interface,
            pre_resolve_domains: tuning.pre_resolve_domains,
            cache_file_enabled: tuning.cache_file_enabled,
            ipv6_enabled: tuning.ipv6_enabled,
            routing: self.snapshot.settings.routing.clone(),
            dns: self.snapshot.settings.dns.clone(),
            tun: self.snapshot.settings.tun.clone(),
            system_proxy_settings: self.snapshot.settings.system_proxy_settings.clone(),
            tray: self.snapshot.settings.tray.clone(),
            start_on_boot: self.snapshot.settings.start_on_boot,
            webdav: self.snapshot.settings.webdav.clone(),
            log: bifrost_core::LogSettings {
                level: bifrost_core::config::canonical_log_level(&self.s_log_level).to_string(),
                to_file: self.s_log_to_file,
            },
            ui: bifrost_core::UiSettings {
                accent: self.s_ui_accent.clone(),
                font_family: ui_font,
                font_scale_percent: ui_scale,
                language: ui_language,
            },
            hotkeys: self.snapshot.settings.hotkeys.clone(),
            updates: self.snapshot.settings.updates.clone(),
            clash: bifrost_core::ClashSettings {
                connections_interval_ms: clash_conn.unwrap_or(1000),
                proxies_interval_ms: clash_proxy.unwrap_or(3000),
                sort: self.snapshot.settings.clash.sort.clone(),
                mixin_json: mixin_parsed.unwrap_or(None),
            },
        };
        self.end_dialog();
        if self.demo {
            self.snapshot.settings = new_settings;
            // Reflect custom core paths in the demo availability list.
            let sb = self.snapshot.settings.sing_box_path.clone();
            if !sb.is_empty() {
                self.snapshot.cores.sing_box = Some(PathBuf::from(sb));
            }
            let xr = self.snapshot.settings.xray_path.clone();
            if !xr.is_empty() {
                self.snapshot.cores.xray = Some(PathBuf::from(xr));
            }
            self.bump_demo();
            self.push_local_toast(NoticeKind::Success, "Settings saved");
        } else if let Some(b) = &self.backend {
            b.update_settings(new_settings);
            self.sync_hotkeys();
            self.push_local_toast(NoticeKind::Success, "Settings saved");
        }
        true
    }

    // ---------------------------------------------------------------------
    // 3.9 Import / export / sharing / backup
    // ---------------------------------------------------------------------

    fn apply_direct_import(&mut self, text: &str) -> bool {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            self.push_local_toast(NoticeKind::Warning, "The clipboard has no share links");
            return false;
        }
        let mut valid = 0usize;
        for item in parse_links(trimmed) {
            if item.is_ok() {
                valid += 1;
            }
        }
        if valid == 0 {
            self.push_local_toast(
                NoticeKind::Warning,
                "No valid share links found in the clipboard",
            );
            return false;
        }
        if self.demo {
            let ok = self.import_links(trimmed, "Manual");
            if !ok {
                let msg = self
                    .import_error
                    .take()
                    .unwrap_or_else(|| "No new connections imported".to_string());
                self.push_local_toast(NoticeKind::Warning, msg);
                return false;
            }
            true
        } else if let Some(b) = &self.backend {
            b.import_links(trimmed, Some("Manual"));
            self.push_local_toast(
                NoticeKind::Info,
                format!(
                    "Importing {valid} {} from clipboard into Manual…",
                    if valid == 1 { "link" } else { "links" }
                ),
            );
            true
        } else {
            false
        }
    }

    fn import_qr_bytes(&mut self, bytes: &[u8]) -> bool {
        match bifrost_core::decode_qr_image_bytes(bytes) {
            Ok(found) => {
                let joined = found.join("\n");
                let has_links = parse_links(&joined).into_iter().any(|p| p.is_ok());
                if has_links {
                    self.push_local_toast(
                        NoticeKind::Info,
                        format!(
                            "Scanned {} QR {}",
                            found.len(),
                            if found.len() == 1 { "code" } else { "codes" }
                        ),
                    );
                    self.apply_direct_import(&joined)
                } else if let Some(first) = found.first() {
                    let candidate = first.trim();
                    if candidate.starts_with("http://") || candidate.starts_with("https://") {
                        // A QR with a subscription URL opens the Add subscription dialog prefilled.
                        self.open_add_sub();
                        self.sub_url = TextEdit::new(candidate.to_owned());
                        self.sub_url.focused = false;
                        self.push_local_toast(
                            NoticeKind::Info,
                            "Scanned a subscription URL — press Add subscription to load it",
                        );
                    } else {
                        self.push_local_toast(
                            NoticeKind::Warning,
                            "The QR code does not contain a share link or subscription URL",
                        );
                    }
                    false
                } else {
                    false
                }
            }
            Err(e) => {
                self.push_local_toast(NoticeKind::Warning, format!("QR scan failed: {e}"));
                false
            }
        }
    }

    /// One-click import of share links from the clipboard (falls back to a clipboard image QR).
    pub fn import_from_clipboard(&mut self, tx: &mut Tx) {
        self.menu = None;
        tx.read_clipboard(
            |s: &mut State, content: &rune::ClipboardContent, _tx: &mut Tx| {
                let text = content.text().trim().to_owned();
                if !text.is_empty() {
                    s.apply_direct_import(&text);
                    return;
                }
                if let Some(image) = content.image() {
                    s.import_qr_bytes(image.png());
                    return;
                }
                s.push_local_toast(
                    NoticeKind::Warning,
                    "Clipboard has no share links or image to scan",
                );
            },
        );
    }

    /// Scan a QR code from a clipboard image (e.g. a screenshot).
    pub fn scan_clipboard_qr(&mut self, tx: &mut Tx) {
        self.menu = None;
        tx.read_clipboard(
            |s: &mut State, content: &rune::ClipboardContent, _tx: &mut Tx| {
                match content.image() {
                    Some(image) => {
                        s.import_qr_bytes(image.png());
                    }
                    None => s.push_local_toast(
                        NoticeKind::Warning,
                        "Clipboard has no image — copy a QR screenshot first",
                    ),
                }
            },
        );
    }

    /// Scan a QR code from an image file on disk.
    pub fn import_qr_file(&mut self, path: PathBuf) {
        match std::fs::read(&path) {
            Ok(bytes) => {
                self.import_qr_bytes(&bytes);
            }
            Err(e) => {
                self.push_local_toast(
                    NoticeKind::Warning,
                    format!("Could not read image: {e}"),
                );
            }
        }
    }

    /// Native image picker for QR scanning.
    pub fn pick_qr_file(&mut self, tx: &mut Tx) {
        self.menu = None;
        if self.demo {
            self.push_local_toast(
                NoticeKind::Info,
                "Open an image with a QR code (demo — use Import links)",
            );
            return;
        }
        let options = rune::FileDialogOptions {
            title: "Scan QR code image".into(),
            confirm_label: Some("Scan".into()),
            ..Default::default()
        }
        .filter("Images", &["png", "jpg", "jpeg", "gif", "webp", "bmp"]);
        tx.open_file(options, |s: &mut State, result, _tx| match result {
            Ok(Some(path)) => s.import_qr_file(path),
            Ok(None) => {}
            Err(e) => s.push_local_toast(
                NoticeKind::Warning,
                format!("Could not open image picker: {e}"),
            ),
        });
    }

    fn make_qr(text: &str) -> (Option<rune::Pixels>, Option<String>) {
        match bifrost_core::qr::encode_text(text) {
            Ok(matrix) => {
                let (w, h, rgba) = matrix.render_rgba(6, 4, [0, 0, 0], [255, 255, 255]);
                (Some(rune::Pixels::from_rgba(w, h, rgba)), None)
            }
            Err(e) => (None, Some(e)),
        }
    }

    fn set_share(
        &mut self,
        title: String,
        subtitle: String,
        link: String,
        profile_id: Option<String>,
        error: Option<String>,
    ) {
        self.share_title = title;
        self.share_subtitle = subtitle;
        self.share_link = link;
        self.share_profile_id = profile_id;
        self.share_error = error;
        self.share_qr = None;
        if self.share_error.is_none() {
            if self.share_link.trim().is_empty() {
                self.share_error = Some("No share link is available".to_string());
            } else {
                let (pixels, err) = Self::make_qr(&self.share_link);
                self.share_qr = pixels;
                self.share_error = err;
            }
        }
    }

    /// Open the share modal (QR + link) for a connection.
    pub fn open_share_profile(&mut self, id: &str) {
        let Some(p) = self.snapshot.profile(id).cloned() else {
            return;
        };
        let link = if self.demo {
            demo_link_for(&p).unwrap_or_default()
        } else {
            p.raw_link
                .clone()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| bifrost_core::profile_to_link(&p))
                .or_else(|| self.backend.as_ref().and_then(|b| b.copy_link(id)))
                .unwrap_or_default()
        };
        let title = format!("Share “{}”", p.display_name());
        self.set_share(
            title,
            "Connection share link".to_string(),
            link,
            Some(id.to_string()),
            None,
        );
        self.dialog = Dialog::Share;
        self.menu = None;
    }

    /// Open the share modal (QR + link) for a subscription URL.
    pub fn open_share_subscription(&mut self, id: &str) {
        let Some(sub) = self.snapshot.subscriptions.iter().find(|s| s.id == id).cloned() else {
            return;
        };
        let link = if sub.is_remote() {
            sub.all_urls().into_iter().next().unwrap_or_default()
        } else {
            String::new()
        };
        let error = if sub.is_remote() && link.trim().is_empty() {
            Some("This subscription has no URL".to_string())
        } else if !sub.is_remote() {
            Some(
                "Local groups have no subscription URL — share a connection or copy the group links instead."
                    .to_string(),
            )
        } else {
            None
        };
        self.set_share(
            format!("Share “{}”", sub.name),
            if !sub.is_remote() {
                "Local group".to_string()
            } else if sub.all_urls().len() > 1 {
                format!(
                    "Subscription link · {} URLs (showing the first)",
                    sub.all_urls().len()
                )
            } else {
                "Subscription link".to_string()
            },
            link,
            None,
            error,
        );
        self.dialog = Dialog::Share;
        self.menu = None;
    }

    pub fn copy_share_link(&mut self, tx: &mut Tx, base64: bool) {
        let text = if base64 {
            if self.share_link.trim().is_empty() {
                String::new()
            } else {
                bifrost_core::base64_encode_text(&self.share_link)
            }
        } else {
            self.share_link.clone()
        };
        if text.trim().is_empty() {
            self.push_local_toast(NoticeKind::Warning, "No share link to copy");
            return;
        }
        tx.copy(text);
        tx.announce("Share link copied", rune::LiveRegion::Polite);
        self.push_local_toast(
            NoticeKind::Success,
            if base64 {
                "Copied Base64 share link to clipboard"
            } else {
                "Copied share link to clipboard"
            },
        );
    }

    /// Export text for the currently selected format/scope (no clipboard side effects).
    pub fn export_text(&self) -> Result<String, String> {
        let draft = &self.export_draft;
        let profiles: Vec<&Profile> = draft
            .ids
            .iter()
            .filter_map(|id| self.snapshot.profile(id))
            .collect();
        match draft.format_idx {
            0 => Ok(bifrost_core::export_profile_links_text(profiles, false)),
            1 => Ok(bifrost_core::export_profile_links_text(profiles, true)),
            2 => Ok(bifrost_core::export_inner_uris(profiles)),
            _ => {
                let Some(id) = draft.single_profile.as_deref() else {
                    return Err(
                        "Full client config export is available for a single connection"
                            .to_string(),
                    );
                };
                self.build_full_config_text(id)
            }
        }
    }

    fn refresh_export_preview(&mut self) {
        match self.export_text() {
            Ok(text) => {
                self.export_draft.preview = text;
                self.export_draft.error = None;
            }
            Err(e) => {
                self.export_draft.preview.clear();
                self.export_draft.error = Some(e);
            }
        }
    }

    fn default_export_path(&self, format_idx: usize) -> String {
        let ext = if format_idx == 3 { "json" } else { "txt" };
        let stamp = now_unix();
        self.config_dir
            .join("exports")
            .join(format!("bifrost-export-{stamp}.{ext}"))
            .to_string_lossy()
            .to_string()
    }

    /// Open the export modal for a set of connection ids.
    pub fn open_export(
        &mut self,
        ids: Vec<String>,
        title: impl Into<String>,
        default_format: usize,
    ) {
        let existing: Vec<String> = ids
            .iter()
            .filter(|id| self.snapshot.profile(id).is_some())
            .cloned()
            .collect();
        let single = if existing.len() == 1 {
            Some(existing[0].clone())
        } else {
            None
        };
        let format_idx = default_format.min(3);
        self.export_draft = ExportDraft {
            title: title.into(),
            ids: existing,
            single_profile: single,
            format_idx,
            preview: String::new(),
            path: TextEdit::new(self.default_export_path(format_idx)),
            error: None,
        };
        self.refresh_export_preview();
        self.dialog = Dialog::Export;
        self.menu = None;
    }

    pub fn open_export_profile(&mut self, id: &str) {
        if let Some(p) = self.snapshot.profile(id).cloned() {
            self.open_export(vec![id.to_string()], format!("Export “{}”", p.display_name()), 0);
        }
    }

    pub fn open_export_all(&mut self) {
        let ids: Vec<String> = self
            .snapshot
            .profiles
            .iter()
            .map(|p| p.id.clone())
            .collect();
        self.open_export(ids, "Export all connections", 0);
    }

    pub fn open_export_group(&mut self, sub_id: &str) {
        let name = self
            .snapshot
            .subscriptions
            .iter()
            .find(|s| s.id == sub_id)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "group".to_string());
        let ids: Vec<String> = self
            .snapshot
            .profiles
            .iter()
            .filter(|p| p.sub_id.as_deref() == Some(sub_id))
            .map(|p| p.id.clone())
            .collect();
        self.open_export(ids, format!("Export “{name}”"), 0);
    }

    pub fn open_export_selected(&mut self) {
        let ids = self.batch_ids();
        if ids.is_empty() {
            self.push_local_toast(NoticeKind::Info, "Select at least one connection first");
            return;
        }
        self.open_export(ids, "Export selected connections", 0);
    }

    pub fn set_export_format(&mut self, idx: usize) {
        self.export_draft.format_idx = idx.min(3);
        if self.export_draft.path.text.trim().is_empty() {
            let path = self.default_export_path(self.export_draft.format_idx);
            self.export_draft.path = TextEdit::new(path);
        }
        self.refresh_export_preview();
    }

    pub fn copy_export_text(&mut self, tx: &mut Tx) {
        self.refresh_export_preview();
        if let Some(err) = self.export_draft.error.clone() {
            self.push_local_toast(NoticeKind::Error, err);
            return;
        }
        let text = self.export_draft.preview.clone();
        if text.trim().is_empty() {
            self.push_local_toast(
                NoticeKind::Warning,
                "Nothing exportable for this selection and format",
            );
            return;
        }
        let is_full = self.export_draft.format_idx == 3;
        tx.copy(text);
        tx.announce("Export copied", rune::LiveRegion::Polite);
        self.push_local_toast(
            NoticeKind::Success,
            if is_full {
                "Full client config copied to clipboard".to_string()
            } else {
                "Export copied to clipboard".to_string()
            },
        );
    }

    pub fn export_to_file(&mut self) {
        self.refresh_export_preview();
        if let Some(err) = self.export_draft.error.clone() {
            self.push_local_toast(NoticeKind::Error, err);
            return;
        }
        let raw_path = self.export_draft.path.text.trim().to_owned();
        if raw_path.is_empty() {
            self.export_draft.error = Some("Choose a destination file path.".into());
            return;
        }
        let text = self.export_draft.preview.clone();
        if text.trim().is_empty() {
            self.export_draft.error = Some("Nothing exportable for this selection".into());
            return;
        }
        if self.demo {
            self.export_draft.error = None;
            self.push_local_toast(
                NoticeKind::Success,
                format!("Exported to {raw_path} (demo)"),
            );
            return;
        }
        let path = Path::new(&raw_path);
        let result: Result<(), String> = if self.export_draft.format_idx == 3 {
            if let Some(id) = self.export_draft.single_profile.clone() {
                if let Some(backend) = &self.backend {
                    backend.export_full_config_to_file(&id, path)
                } else {
                    bifrost_core::write_private_file(path, &format!("{text}\n"))
                }
            } else {
                Err("Full client config export needs one connection".to_string())
            }
        } else {
            bifrost_core::write_private_file(path, &format!("{text}\n"))
        };
        match result {
            Ok(()) => {
                self.export_draft.error = None;
                self.push_local_toast(
                    NoticeKind::Success,
                    format!("Exported to {raw_path}"),
                );
            }
            Err(e) => {
                self.export_draft.error = Some(e.clone());
                self.push_local_toast(NoticeKind::Error, e);
            }
        }
    }

    pub fn pick_export_file(&mut self, tx: &mut Tx) {
        if self.demo {
            self.push_local_toast(NoticeKind::Info, "Choose a path and press Export to file");
            return;
        }
        let current = self.export_draft.path.text.trim().to_owned();
        let file_name = Path::new(&current)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| {
                if self.export_draft.format_idx == 3 {
                    "bifrost-config.json".to_string()
                } else {
                    "bifrost-export.txt".to_string()
                }
            });
        let options = rune::FileDialogOptions {
            title: "Export to file".into(),
            file_name: Some(file_name),
            ..Default::default()
        }
        .filter(
            if self.export_draft.format_idx == 3 {
                "JSON"
            } else {
                "Text"
            },
            &[if self.export_draft.format_idx == 3 {
                "json"
            } else {
                "txt"
            }],
        );
        tx.save_file(options, |s: &mut State, result, _tx| match result {
            Ok(Some(path)) => {
                s.export_draft.path =
                    TextEdit::new(path.to_string_lossy().to_string());
                s.export_to_file();
            }
            Ok(None) => {}
            Err(e) => s.push_local_toast(
                NoticeKind::Warning,
                format!("Could not open save dialog: {e}"),
            ),
        });
    }

    fn webdav_from_draft(&self) -> WebDavSettings {
        WebDavSettings {
            url: self.webdav_url.text.trim().to_string(),
            username: self.webdav_user.text.trim().to_string(),
            password: self.webdav_pass.text.clone(),
            directory: self.webdav_dir.text.trim().to_string(),
        }
    }

    fn init_backup_draft(&mut self) {
        let wd = self.snapshot.settings.webdav.clone();
        self.webdav_url = TextEdit::new(wd.url);
        self.webdav_user = TextEdit::new(wd.username);
        self.webdav_pass = TextEdit::new(wd.password);
        self.webdav_dir = TextEdit::new(if wd.directory.trim().is_empty() {
            bifrost_core::DEFAULT_WEBDAV_DIR.to_string()
        } else {
            wd.directory
        });
        self.backup_path = TextEdit::new(
            bifrost_core::default_backup_path(&self.config_dir)
                .to_string_lossy()
                .to_string(),
        );
        self.backup_mode_idx = 0;
        self.backup_error = None;
        self.backup_status = None;
        self.webdav_error = None;
        self.webdav_status = None;
        self.restore_pending = None;
        self.restore_error = None;
        self.remote_job = None;
    }

    pub fn open_backup_dialog(&mut self) {
        self.init_backup_draft();
        self.dialog = Dialog::Backup;
        self.menu = None;
    }

    pub fn set_backup_mode(&mut self, idx: usize) {
        self.backup_mode_idx = idx.min(1);
    }

    pub fn save_webdav_settings(&mut self) -> bool {
        let mut wd = self.webdav_from_draft();
        if let Err(e) = bifrost_core::validate_webdav_settings_for_save(&wd) {
            self.webdav_error = Some(e);
            return false;
        }
        if let Ok(dir) = bifrost_core::normalize_webdav_directory(&wd.directory) {
            wd.directory = dir;
        }
        let mut settings = self.snapshot.settings.clone();
        settings.webdav = wd;
        if self.demo {
            self.snapshot.settings = settings;
            self.bump_demo();
        } else if let Some(b) = &self.backend {
            b.update_settings(settings);
        } else {
            self.webdav_error = Some("Backend unavailable".into());
            return false;
        }
        self.webdav_error = None;
        self.webdav_status = Some("WebDAV settings saved".into());
        self.push_local_toast(NoticeKind::Success, "WebDAV settings saved");
        true
    }

    fn start_remote_job(
        &mut self,
        kind: RemoteBackupKind,
        wd: WebDavSettings,
        backup_text: Option<String>,
    ) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.remote_job = Some(RemoteBackupJob { kind, rx });
        std::thread::spawn(move || {
            let result = match kind {
                RemoteBackupKind::Check => {
                    bifrost_core::webdav_check_connection(&wd)
                        .map(|_| RemoteBackupPayload::Unit)
                }
                RemoteBackupKind::Upload => bifrost_core::webdav_put_backup(
                    &wd,
                    &backup_text.unwrap_or_default(),
                )
                .map(|_| RemoteBackupPayload::Unit),
                RemoteBackupKind::Download => {
                    bifrost_core::webdav_get_backup(&wd)
                        .map(RemoteBackupPayload::BackupText)
                }
            };
            let _ = tx.send(result);
        });
    }

    pub fn webdav_check(&mut self) {
        if self.remote_job.is_some() {
            self.push_local_toast(NoticeKind::Info, "A WebDAV operation is already running");
            return;
        }
        if !self.save_webdav_settings() {
            return;
        }
        if self.demo {
            self.webdav_error = None;
            self.webdav_status = Some("Connection OK (demo)".into());
            self.push_local_toast(NoticeKind::Success, "WebDAV connection OK (demo)");
            return;
        }
        let wd = self.webdav_from_draft();
        self.webdav_error = None;
        self.webdav_status = Some("Checking connection…".into());
        self.start_remote_job(RemoteBackupKind::Check, wd, None);
    }

    pub fn webdav_upload_backup(&mut self) {
        if self.remote_job.is_some() {
            self.push_local_toast(NoticeKind::Info, "A WebDAV operation is already running");
            return;
        }
        if !self.save_webdav_settings() {
            return;
        }
        if self.demo {
            self.webdav_error = None;
            self.webdav_status = Some("Backup uploaded to WebDAV (demo)".into());
            self.push_local_toast(NoticeKind::Success, "Backup uploaded to WebDAV (demo)");
            return;
        }
        let backup_text = match self.backend.as_ref().map(|b| b.backup_json()) {
            Some(Ok(text)) => text,
            Some(Err(e)) => {
                self.webdav_error = Some(e.clone());
                self.push_local_toast(NoticeKind::Error, e);
                return;
            }
            None => {
                self.webdav_error = Some("Backend unavailable".into());
                return;
            }
        };
        let wd = self.webdav_from_draft();
        self.webdav_error = None;
        self.webdav_status = Some("Uploading backup to WebDAV…".into());
        self.start_remote_job(RemoteBackupKind::Upload, wd, Some(backup_text));
    }

    pub fn webdav_download_restore(&mut self) {
        if self.remote_job.is_some() {
            self.push_local_toast(NoticeKind::Info, "A WebDAV operation is already running");
            return;
        }
        if !self.save_webdav_settings() {
            return;
        }
        if self.demo {
            self.webdav_error = None;
            self.webdav_status = Some("Downloaded remote backup for review (demo)".into());
            self.push_local_toast(
                NoticeKind::Info,
                "Remote backup ready to restore (demo)",
            );
            return;
        }
        let wd = self.webdav_from_draft();
        self.webdav_error = None;
        self.webdav_status = Some("Downloading remote backup…".into());
        self.start_remote_job(RemoteBackupKind::Download, wd, None);
    }

    fn handle_remote_result(
        &mut self,
        kind: RemoteBackupKind,
        result: Result<RemoteBackupPayload, String>,
    ) {
        match kind {
            RemoteBackupKind::Check => match result {
                Ok(_) => {
                    self.webdav_error = None;
                    self.webdav_status = Some("Connection OK".into());
                    self.push_local_toast(NoticeKind::Success, "WebDAV connection OK");
                }
                Err(e) => {
                    self.webdav_status = None;
                    self.webdav_error = Some(e.clone());
                    self.push_local_toast(
                        NoticeKind::Error,
                        format!("WebDAV check failed: {e}"),
                    );
                }
            },
            RemoteBackupKind::Upload => match result {
                Ok(_) => {
                    self.webdav_error = None;
                    self.webdav_status = Some("Backup uploaded".into());
                    self.push_local_toast(
                        NoticeKind::Success,
                        format!("Backup uploaded to {}", bifrost_core::WEBDAV_FILE_NAME),
                    );
                }
                Err(e) => {
                    self.webdav_status = None;
                    self.webdav_error = Some(e.clone());
                    self.push_local_toast(
                        NoticeKind::Error,
                        format!("WebDAV upload failed: {e}"),
                    );
                }
            },
            RemoteBackupKind::Download => match result {
                Ok(RemoteBackupPayload::BackupText(text)) => {
                    match bifrost_core::parse_backup(&text) {
                        Ok((_state, summary)) => {
                            self.webdav_error = None;
                            self.webdav_status =
                                Some(format!("Validated remote backup: {}", summary.describe()));
                            self.prepare_pending_restore(
                                text,
                                "WebDAV remote backup".to_string(),
                                summary,
                            );
                        }
                        Err(e) => {
                            self.webdav_status = None;
                            self.webdav_error =
                                Some(format!("Remote backup is invalid: {e}"));
                            self.push_local_toast(
                                NoticeKind::Error,
                                format!("Remote backup is invalid: {e}"),
                            );
                        }
                    }
                }
                Ok(RemoteBackupPayload::Unit) => {}
                Err(e) => {
                    self.webdav_status = None;
                    self.webdav_error = Some(e.clone());
                    self.push_local_toast(
                        NoticeKind::Error,
                        format!("WebDAV download failed: {e}"),
                    );
                }
            },
        }
    }

    fn prepare_pending_restore(
        &mut self,
        text: String,
        source: String,
        summary: bifrost_core::BackupSummary,
    ) {
        let mode = if self.backup_mode_idx == 1 {
            bifrost_core::RestoreMode::Replace
        } else {
            bifrost_core::RestoreMode::Merge
        };
        self.restore_pending = Some(PendingRestore {
            text,
            source,
            mode,
            summary,
        });
        self.restore_error = None;
        self.dialog = Dialog::ConfirmRestore;
    }

    pub fn local_backup_to_path(&mut self, path_str: Option<&str>) {
        let raw = path_str
            .map(str::to_string)
            .unwrap_or_else(|| self.backup_path.text.trim().to_string());
        let raw = raw.trim().to_string();
        if raw.is_empty() {
            self.backup_error = Some("Choose a backup file path first.".into());
            return;
        }
        if self.demo {
            let summary = format!(
                "{} profiles · {} subscriptions",
                self.snapshot.profiles.len(),
                self.snapshot.subscriptions.len()
            );
            self.backup_error = None;
            self.backup_status = Some(format!("Saved backup to {raw} (demo) · {summary}"));
            self.push_local_toast(
                NoticeKind::Success,
                "Backup saved (demo — nothing written to disk)",
            );
            return;
        }
        let Some(backend) = &self.backend else {
            self.backup_error = Some("Backend unavailable".into());
            return;
        };
        match backend.export_backup_to_file(Path::new(&raw)) {
            Ok(info) => {
                self.backup_error = None;
                self.backup_status = Some(format!(
                    "Saved backup to {raw} ({} bytes · {})",
                    info.bytes,
                    info.summary.describe()
                ));
                self.push_local_toast(NoticeKind::Success, "Backup saved");
            }
            Err(e) => {
                self.backup_error = Some(e.clone());
                self.push_local_toast(NoticeKind::Error, format!("Backup failed: {e}"));
            }
        }
    }

    pub fn pick_backup_save_file(&mut self, tx: &mut Tx) {
        if self.demo {
            self.push_local_toast(
                NoticeKind::Info,
                "Enter a path and press Save backup (demo)",
            );
            return;
        }
        let options = rune::FileDialogOptions {
            title: "Save Bifrost backup".into(),
            file_name: Some("bifrost-backup.json".into()),
            ..Default::default()
        }
        .filter("Bifrost backup", &["json"]);
        tx.save_file(options, |s: &mut State, result, _tx| match result {
            Ok(Some(path)) => {
                s.backup_path = TextEdit::new(path.to_string_lossy().to_string());
                s.local_backup_to_path(None);
            }
            Ok(None) => {}
            Err(e) => s.push_local_toast(
                NoticeKind::Warning,
                format!("Could not open save dialog: {e}"),
            ),
        });
    }

    pub fn load_restore_from_path(&mut self) -> bool {
        let raw = self.backup_path.text.trim().to_string();
        if raw.is_empty() {
            self.backup_error = Some("Choose a backup file path first.".into());
            return false;
        }
        match bifrost_core::validate_backup_file(Path::new(&raw)) {
            Ok((_state, summary)) => {
                let text = match bifrost_core::read_backup_file(Path::new(&raw)) {
                    Ok(t) => t,
                    Err(e) => {
                        self.backup_error = Some(e.clone());
                        return false;
                    }
                };
                self.backup_error = None;
                self.prepare_pending_restore(text, raw, summary);
                true
            }
            Err(e) => {
                self.backup_status = None;
                self.backup_error = Some(e.clone());
                self.push_local_toast(
                    NoticeKind::Error,
                    format!("Backup validation failed: {e}"),
                );
                false
            }
        }
    }

    pub fn pick_restore_file(&mut self, tx: &mut Tx) {
        if self.demo {
            self.push_local_toast(
                NoticeKind::Info,
                "Enter a backup path and press Review restore (demo)",
            );
            return;
        }
        let options = rune::FileDialogOptions {
            title: "Restore from backup".into(),
            confirm_label: Some("Open".into()),
            ..Default::default()
        }
        .filter("Bifrost backup", &["json"]);
        tx.open_file(options, |s: &mut State, result, _tx| match result {
            Ok(Some(path)) => {
                s.backup_path = TextEdit::new(path.to_string_lossy().to_string());
                s.load_restore_from_path();
            }
            Ok(None) => {}
            Err(e) => s.push_local_toast(
                NoticeKind::Warning,
                format!("Could not open file picker: {e}"),
            ),
        });
    }

    pub fn confirm_restore(&mut self) {
        let Some(pending) = self.restore_pending.take() else {
            self.end_dialog();
            return;
        };
        self.end_dialog();
        if self.demo {
            match bifrost_core::parse_backup(&pending.text) {
                Ok((incoming, _)) => {
                    let mut current = bifrost_core::PersistedState {
                        version: 1,
                        subscriptions: self.snapshot.subscriptions.clone(),
                        profiles: self.snapshot.profiles.clone(),
                        settings: self.snapshot.settings.clone(),
                        active_id: self.snapshot.active_id.clone(),
                        selected_id: self.snapshot.selected_id.clone(),
                        policy_groups: self.snapshot.policy_groups.clone(),
                        stats: self.snapshot.stats.clone(),
                    };
                    let summary = bifrost_core::apply_restore(&mut current, incoming, pending.mode);
                    self.snapshot.subscriptions = current.subscriptions;
                    self.snapshot.profiles = current.profiles;
                    self.snapshot.settings = current.settings;
                    self.snapshot.policy_groups = current.policy_groups;
                    self.snapshot.stats = current.stats;
                    self.snapshot.active_id = current.active_id;
                    self.snapshot.selected_id = current.selected_id;
                    if pending.mode == bifrost_core::RestoreMode::Replace {
                        self.snapshot.engine = EngineStatus::Stopped;
                        self.snapshot.traffic = Traffic::default();
                        self.snapshot.delays.clear();
                        self.snapshot.speeds.clear();
                        self.snapshot.udp_delays.clear();
                        self.snapshot.profile_speeds.clear();
                        self.snapshot.ip_info.clear();
                    }
                    self.bump_demo();
                    self.restore_error = None;
                    self.backup_status = Some(summary.message());
                    self.push_local_toast(NoticeKind::Success, summary.message());
                }
                Err(e) => {
                    self.restore_error = Some(e.clone());
                    self.push_local_toast(NoticeKind::Error, e);
                }
            }
        } else if let Some(b) = &self.backend {
            match b.restore_backup_text(&pending.text, pending.mode) {
                Ok(summary) => {
                    self.restore_error = None;
                    self.backup_status = Some(summary.message());
                    self.push_local_toast(NoticeKind::Success, summary.message());
                }
                Err(e) => {
                    self.restore_error = Some(e.clone());
                    self.push_local_toast(NoticeKind::Error, format!("Restore failed: {e}"));
                }
            }
        }
    }

    pub fn cancel_restore(&mut self) {
        self.restore_pending = None;
        self.restore_error = None;
        self.end_dialog();
    }

    pub fn open_confirm_reset(&mut self) {
        self.dialog = Dialog::ConfirmReset;
        self.menu = None;
    }

    pub fn confirm_reset(&mut self) {
        self.end_dialog();
        if self.demo {
            let cores = self.snapshot.cores.clone();
            self.snapshot.subscriptions.clear();
            self.snapshot.profiles.clear();
            self.snapshot.policy_groups.clear();
            self.snapshot.settings = Settings::default();
            self.snapshot.active_id = None;
            self.snapshot.selected_id = None;
            self.snapshot.engine = EngineStatus::Stopped;
            self.snapshot.traffic = Traffic::default();
            self.snapshot.delays.clear();
            self.snapshot.speeds.clear();
            self.snapshot.udp_delays.clear();
            self.snapshot.stats.clear();
            self.snapshot.profile_speeds.clear();
            self.snapshot.ip_info.clear();
            self.snapshot.cores = cores;
            self.multi_selected.clear();
            self.batch_mode = false;
            self.group = GroupFilter::All;
            self.page = Page::Connections;
            self.bump_demo();
            self.push_local_toast(NoticeKind::Success, "Configuration reset to defaults");
        } else if let Some(b) = &self.backend {
            b.reset_configuration();
            self.multi_selected.clear();
            self.batch_mode = false;
            self.group = GroupFilter::All;
            self.page = Page::Connections;
            self.push_local_toast(NoticeKind::Success, "Configuration reset to defaults");
        }
    }

    pub fn open_storage_folder(&mut self, tx: &mut Tx) {
        self.menu = None;
        if self.demo {
            self.push_local_toast(
                NoticeKind::Info,
                format!("Storage folder: {} (demo)", display_path(&self.config_dir)),
            );
            return;
        }
        let _ = std::fs::create_dir_all(&self.config_dir);
        let result = tx
            .open_path(&self.config_dir)
            .or_else(|_| bifrost_core::open_folder(&self.config_dir));
        match result {
            Ok(()) => self.push_local_toast(
                NoticeKind::Info,
                format!("Opening {}", display_path(&self.config_dir)),
            ),
            Err(e) => self.push_local_toast(
                NoticeKind::Error,
                format!("Could not open storage folder: {e}"),
            ),
        }
    }

    // ---------------------------------------------------------------------
    // Clipboard / links
    // ---------------------------------------------------------------------

    pub fn copy_proxy(&mut self, tx: &mut Tx) {
        let addr = self.snapshot.mixed_addr();
        tx.copy(addr);
        tx.announce("Local proxy address copied", rune::LiveRegion::Polite);
        self.push_local_toast(NoticeKind::Success, "Proxy address copied to clipboard");
    }

    pub fn copy_link(&mut self, id: &str, tx: &mut Tx) {
        let link = if self.demo {
            self.snapshot.profile(id).and_then(demo_link_for)
        } else {
            self.backend.as_ref().and_then(|b| b.copy_link(id))
        };
        match link {
            Some(link) => {
                tx.copy(link);
                tx.announce("Share link copied", rune::LiveRegion::Polite);
                self.push_local_toast(NoticeKind::Success, "Share link copied to clipboard");
            }
            None => {
                self.push_local_toast(
                    NoticeKind::Warning,
                    "No share link available for this connection",
                );
            }
        }
    }

    fn build_full_config_text(&self, id: &str) -> Result<String, String> {
        if self.demo {
            let Some(p) = self.snapshot.profile(id).cloned() else {
                return Err("Connection not found".to_string());
            };
            let settings = self.snapshot.settings.clone();
            let choice = resolve_profile_core(&p, &settings)?;
            let opts = bifrost_core::SingleOptions {
                mixed_port: settings.mixed_port,
            };
            let value = if p.protocol == Protocol::Custom {
                bifrost_core::build_custom_runtime_config(
                    &p,
                    choice,
                    settings.mixed_port,
                    if choice == CoreChoice::Xray {
                        settings.xray_template.as_deref()
                    } else {
                        settings.sing_box_template.as_deref()
                    },
                )
            } else if choice == CoreChoice::Xray {
                bifrost_core::build_xray_config_with_settings(
                    &p,
                    &self.snapshot.profiles,
                    &self.snapshot.policy_groups,
                    &opts,
                    settings.xray_template.as_deref(),
                    &settings,
                )
            } else {
                bifrost_core::build_singbox_single_with_settings(
                    &p,
                    &opts,
                    settings.sing_box_template.as_deref(),
                    &settings,
                )
            };
            match value {
                Ok(v) => serde_json::to_string_pretty(&v).map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            }
        } else if let Some(b) = &self.backend {
            b.full_config(id)
        } else {
            Err("Backend unavailable".to_string())
        }
    }

    pub fn copy_full_config(&mut self, id: &str, tx: &mut Tx) {
        match self.build_full_config_text(id) {
            Ok(text) => {
                tx.copy(text);
                tx.announce("Full client config copied", rune::LiveRegion::Polite);
                self.push_local_toast(
                    NoticeKind::Success,
                    "Full client config copied to clipboard",
                );
            }
            Err(e) => {
                self.push_local_toast(NoticeKind::Error, format!("Could not build config: {e}"));
            }
        }
    }

    pub fn copy_address(&mut self, address: &str, tx: &mut Tx) {
        tx.copy(address.to_owned());
        tx.announce("Server address copied", rune::LiveRegion::Polite);
    }

    pub fn paste_into_import(&mut self, tx: &mut Tx) {
        tx.read_clipboard(
            |s: &mut State, content: &rune::ClipboardContent, _tx: &mut Tx| {
                let text = content.text().trim().to_owned();
                if text.is_empty() {
                    s.push_local_toast(NoticeKind::Warning, "The clipboard has no text to paste");
                    return;
                }
                s.import_text.replace_text(text);
                s.import_error = None;
            },
        );
    }

    // ---------------------------------------------------------------------
    // 3.10 Logs, Clash live views, shortcuts, updates
    // ---------------------------------------------------------------------

    pub fn open_logs(&mut self) {
        self.dialog = Dialog::Logs;
        self.menu = None;
        self.log_paused = false;
        if !self.demo && let Some(b) = &self.backend {
            b.refresh_core_log();
        }
        self.log_last_refresh = self.clock;
    }

    pub fn open_clash(&mut self) {
        self.dialog = Dialog::Clash;
        self.menu = None;
        self.clash_tab = 0;
        self.clash_paused = false;
        self.clash_error = self.snapshot.clash_error.clone();
        self.clash_filter = TextEdit::new("");
        self.clash_mixin = TextEdit::new(
            self.snapshot
                .settings
                .clash
                .mixin_json
                .clone()
                .unwrap_or_default(),
        );
        self.clash_mixin.focused = false;
        self.clash_selected_group = self.snapshot.clash_proxies.first().map(|g| g.name.clone());
        if !self.demo && let Some(b) = &self.backend {
            b.refresh_clash_connections();
            b.refresh_clash_proxies();
        }
        self.clash_last_conn_refresh = self.clock;
        self.clash_last_proxy_refresh = self.clock;
    }

    pub fn open_shortcuts(&mut self) {
        self.dialog = Dialog::Shortcuts;
        self.menu = None;
        self.shortcuts_error = None;
        let hk = self.snapshot.settings.hotkeys.clone();
        self.shortcuts_in_app = hk.in_app_enabled;
        self.shortcuts_global = hk.global_enabled;
        self.rebuild_shortcut_drafts();
    }

    fn rebuild_shortcut_drafts(&mut self) {
        let hk = self.snapshot.settings.hotkeys.clone();
        self.shortcut_drafts = HOTKEY_ACTIONS
            .iter()
            .map(|action| {
                let raw = hk
                    .bindings
                    .get(action.id)
                    .cloned()
                    .unwrap_or_else(|| action.default_binding.to_string());
                let text = if raw.trim().is_empty() {
                    String::new()
                } else {
                    display_binding(&raw)
                };
                (action.id.to_string(), TextEdit::new(text))
            })
            .collect();
    }

    pub fn reset_shortcut_drafts(&mut self) {
        self.shortcut_drafts = HOTKEY_ACTIONS
            .iter()
            .map(|action| {
                (
                    action.id.to_string(),
                    TextEdit::new(display_binding(action.default_binding)),
                )
            })
            .collect();
        self.shortcuts_error = None;
    }

    pub fn save_shortcuts(&mut self) -> bool {
        let mut bindings = std::collections::BTreeMap::new();
        for (id, edit) in &self.shortcut_drafts {
            let raw = edit.text.trim();
            if raw.is_empty() {
                bindings.insert(id.clone(), String::new());
                continue;
            }
            match normalize_binding(raw) {
                Ok(norm) => {
                    bindings.insert(id.clone(), norm);
                }
                Err(e) => {
                    let label = action_by_id(id).map(|a| a.label).unwrap_or(id.as_str());
                    self.shortcuts_error = Some(format!("{label}: {e}"));
                    return false;
                }
            }
        }
        let mut hk = HotkeySettings {
            in_app_enabled: self.shortcuts_in_app,
            global_enabled: self.shortcuts_global,
            bindings,
        };
        sanitize_hotkeys(&mut hk);
        let conflicts = conflicting_actions(&hk);
        if !conflicts.is_empty() {
            let names: Vec<&str> = conflicts
                .iter()
                .filter_map(|id| action_by_id(id).map(|a| a.label))
                .collect();
            self.shortcuts_error = Some(format!(
                "Conflicting shortcuts: {} — each binding must be unique.",
                names.join(", ")
            ));
            return false;
        }
        self.shortcuts_error = None;
        let mut settings = self.snapshot.settings.clone();
        settings.hotkeys = hk;
        self.apply_settings_change(settings, "Keyboard shortcuts saved", true);
        true
    }

    /// Input adapter from Rune key events to the pure-Rust hotkey matcher.
    pub fn hotkey_input_from_event(event: &rune::KeyEvent) -> Option<HotkeyInput> {
        use rune::Key;
        let key = match &event.key {
            Key::Command(c) => c.to_ascii_lowercase().to_string(),
            Key::Text(t) => {
                let trimmed = t.trim();
                if t == " " {
                    "space".to_string()
                } else if trimmed.chars().count() == 1 {
                    trimmed.to_ascii_lowercase()
                } else {
                    return None;
                }
            }
            Key::Function(n) if (1..=24).contains(n) => format!("f{n}"),
            Key::Enter => "enter".to_string(),
            Key::Escape => "escape".to_string(),
            Key::Tab => "tab".to_string(),
            Key::Backspace => "backspace".to_string(),
            Key::Delete => "delete".to_string(),
            Key::Insert => "insert".to_string(),
            Key::Home => "home".to_string(),
            Key::End => "end".to_string(),
            Key::PageUp => "pageup".to_string(),
            Key::PageDown => "pagedown".to_string(),
            Key::Left => "left".to_string(),
            Key::Right => "right".to_string(),
            Key::Up => "up".to_string(),
            Key::Down => "down".to_string(),
            Key::PrintScreen => "printscreen".to_string(),
            _ => return None,
        };
        let (ctrl, meta) = if cfg!(target_os = "macos") {
            (event.mods.ctrl && !event.mods.cmd, event.mods.cmd)
        } else {
            (event.mods.ctrl || event.mods.cmd, event.mods.logo)
        };
        Some(HotkeyInput {
            ctrl,
            alt: event.mods.alt,
            shift: event.mods.shift,
            meta,
            key,
        })
    }

    pub fn match_in_app_hotkey(&self, event: &rune::KeyEvent) -> Option<HotkeyAction> {
        let hk = &self.snapshot.settings.hotkeys;
        if !hk.in_app_enabled {
            return None;
        }
        let input = Self::hotkey_input_from_event(event)?;
        match_action(hk, &input).copied()
    }

    pub fn trigger_hotkey_by_id(&mut self, id: &str, tx: &mut Tx) {
        if let Some(action) = action_by_id(id) {
            self.trigger_hotkey_action(*action, tx);
        }
    }

    pub fn trigger_hotkey_action(&mut self, action: HotkeyAction, tx: &mut Tx) {
        match action.id {
            "show_window" => self.show_window(),
            "toggle_connection" => self.toggle_connect(),
            "cycle_server" => self.cycle_server(),
            "multi_test" => self.multi_test(),
            "search" => {
                if self.dialog == Dialog::None && self.page == Page::Connections {
                    tx.focus("search", true);
                }
            }
            "toggle_system_proxy" => self.toggle_system_proxy_from_tray(),
            "toggle_tun" => self.toggle_tun_from_tray(),
            "open_routing" => self.open_routing(),
            "open_dns" => self.open_dns(),
            "open_logs" => self.open_logs(),
            "open_clash" => self.open_clash(),
            "open_shortcuts" => self.open_shortcuts(),
            _ => {}
        }
    }

    /// Cycle to the next profile in the current view; connect when the engine was running.
    pub fn cycle_server(&mut self) {
        let visible_ids: Vec<String> = self
            .visible_profiles()
            .into_iter()
            .map(|p| p.id.clone())
            .collect();
        let ids: Vec<String> = if visible_ids.is_empty() {
            self.snapshot.profiles.iter().map(|p| p.id.clone()).collect()
        } else {
            visible_ids
        };
        if ids.is_empty() {
            return;
        }
        let current = self
            .snapshot
            .active_id
            .clone()
            .or_else(|| self.snapshot.selected_id.clone());
        let next_idx = current
            .as_ref()
            .and_then(|id| ids.iter().position(|x| x == id))
            .map(|i| (i + 1) % ids.len())
            .unwrap_or(0);
        let next_id = ids[next_idx].clone();
        let name = self
            .snapshot
            .profile(&next_id)
            .map(|p| p.display_name().to_string())
            .unwrap_or_else(|| "server".to_string());
        let was_running = self.snapshot.connected()
            || matches!(self.snapshot.engine, EngineStatus::Starting { .. });
        self.select_profile(Some(next_id.clone()));
        if was_running {
            self.connect(&next_id);
        } else {
            self.push_local_toast(NoticeKind::Info, format!("Selected {name}"));
        }
    }

    /// Ctrl+E analogue: start real-delay, speed and UDP tests for visible connections.
    pub fn multi_test(&mut self) {
        let ids: Vec<String> = self
            .visible_profiles()
            .into_iter()
            .map(|p| p.id.clone())
            .collect();
        if ids.is_empty() {
            self.push_local_toast(NoticeKind::Info, "No connections in view to test");
            return;
        }
        self.test_visible(true);
        self.test_speed_visible();
        self.test_udp_visible();
        self.push_local_toast(NoticeKind::Info, "Multi-test started");
    }

    /// Register/unregister OS-global shortcuts for the current settings (live mode only).
    pub fn sync_hotkeys(&mut self) {
        if self.demo {
            return;
        }
        let Some(handle) = self.app_handle.clone() else {
            return;
        };
        for (_, id) in self.hotkey_ids.drain() {
            let _ = handle.unregister_shortcut(id);
        }
        let hk = self.snapshot.settings.hotkeys.clone();
        if !hk.global_enabled {
            return;
        }
        let mut errors: Vec<String> = Vec::new();
        for action in HOTKEY_ACTIONS.iter().filter(|a| a.global) {
            let Some(binding) = effective_binding(&hk, action.id) else {
                continue;
            };
            let shortcut: rune::Shortcut = match binding.parse() {
                Ok(s) => s,
                Err(_) => {
                    errors.push(format!("{}: invalid shortcut {binding}", action.label));
                    continue;
                }
            };
            let action_id = action.id.to_string();
            let handler = move |s: &mut State, tx: &mut Tx| {
                s.trigger_hotkey_by_id(&action_id, tx);
            };
            match handle.register_shortcut_named(
                shortcut,
                format!("bifrost-{}", action.id),
                action.description.to_string(),
                handler,
            ) {
                Ok(id) => {
                    self.hotkey_ids.insert(action.id.to_string(), id);
                }
                Err(e) => errors.push(format!("{}: {e}", action.label)),
            }
        }
        if !errors.is_empty() {
            self.push_local_toast(
                NoticeKind::Warning,
                format!("Global shortcuts unavailable: {}", errors.join("; ")),
            );
        }
    }

    /// Input adapter for the in-app key handler in `main.rs`.
    pub fn handle_in_app_hotkey(&mut self, event: &rune::KeyEvent, tx: &mut Tx) -> bool {
        if self.dialog != Dialog::None {
            return false;
        }
        let Some(action) = self.match_in_app_hotkey(event) else {
            return false;
        };
        self.trigger_hotkey_action(action, tx);
        true
    }

    // ---- Log viewer -------------------------------------------------------

    pub fn filtered_log_lines(&self) -> (Vec<String>, Option<String>) {
        let source: Vec<String> = if self.log_source_core {
            if self.snapshot.core_log.trim().is_empty() {
                Vec::new()
            } else {
                self.snapshot
                    .core_log
                    .lines()
                    .map(str::to_string)
                    .collect()
            }
        } else {
            self.snapshot.logs.clone()
        };
        filter_log_lines(&source, &self.log_filter.text)
    }

    pub fn clear_logs_action(&mut self) {
        self.snapshot.logs.clear();
        self.snapshot.core_log.clear();
        if self.demo {
            self.bump_demo();
            self.push_local_toast(NoticeKind::Info, "Logs cleared (demo)");
        } else if let Some(b) = &self.backend {
            b.clear_logs();
            self.push_local_toast(NoticeKind::Info, "Logs cleared");
        }
    }

    pub fn refresh_logs_now(&mut self) {
        if self.demo {
            self.log_last_refresh = self.clock;
            self.push_local_toast(NoticeKind::Info, "Demo log refresh");
        } else if let Some(b) = &self.backend {
            b.refresh_core_log();
            self.log_last_refresh = self.clock;
        }
    }

    // ---- Clash live views -------------------------------------------------

    pub fn refresh_clash_now(&mut self) {
        if self.demo {
            self.clash_last_conn_refresh = self.clock;
            self.clash_last_proxy_refresh = self.clock;
            self.clash_error = None;
            self.push_local_toast(NoticeKind::Info, "Demo Clash view refreshed");
        } else if let Some(b) = &self.backend {
            b.refresh_clash_connections();
            b.refresh_clash_proxies();
            self.clash_last_conn_refresh = self.clock;
            self.clash_last_proxy_refresh = self.clock;
        }
    }

    pub fn set_clash_sort(&mut self, idx: usize) {
        let sort = match idx {
            1 => "rule",
            2 => "traffic",
            3 => "chains",
            4 => "age",
            _ => "host",
        };
        if self.snapshot.settings.clash.sort == sort {
            return;
        }
        let mut settings = self.snapshot.settings.clone();
        settings.clash.sort = sort.to_string();
        self.apply_settings_change(settings, "", false);
    }

    pub fn clash_sort_index(&self) -> usize {
        match self.snapshot.settings.clash.sort.as_str() {
            "rule" => 1,
            "traffic" => 2,
            "chains" => 3,
            "age" => 4,
            _ => 0,
        }
    }

    pub fn set_clash_connections_interval(&mut self, ms: u32) {
        let mut settings = self.snapshot.settings.clone();
        if settings.clash.connections_interval_ms == ms {
            return;
        }
        settings.clash.connections_interval_ms = ms;
        self.apply_settings_change(settings, "", false);
    }

    pub fn set_clash_proxies_interval(&mut self, ms: u32) {
        let mut settings = self.snapshot.settings.clone();
        if settings.clash.proxies_interval_ms == ms {
            return;
        }
        settings.clash.proxies_interval_ms = ms;
        self.apply_settings_change(settings, "", false);
    }

    pub fn save_clash_mixin(&mut self) -> bool {
        let raw = self.clash_mixin.text.trim().to_string();
        let mixin = if raw.is_empty() {
            None
        } else {
            match serde_json::from_str::<serde_json::Value>(&raw) {
                Ok(v) if v.is_object() => Some(raw),
                Ok(_) => {
                    self.clash_error = Some("Mixin must be a JSON object.".to_string());
                    return false;
                }
                Err(e) => {
                    self.clash_error = Some(format!("Invalid mixin JSON: {e}"));
                    return false;
                }
            }
        };
        let mut settings = self.snapshot.settings.clone();
        settings.clash.mixin_json = mixin;
        self.clash_error = None;
        self.apply_settings_change(settings, "sing-box mixin saved", true);
        true
    }

    pub fn close_clash_connection_action(&mut self, id: &str) {
        if self.demo {
            self.snapshot.clash_connections.retain(|c| c.id != id);
            self.bump_demo();
            self.push_local_toast(NoticeKind::Success, "Connection closed (demo)");
        } else if let Some(b) = &self.backend {
            b.close_clash_connection(id);
        }
    }

    pub fn close_all_clash_connections_action(&mut self) {
        if self.demo {
            self.snapshot.clash_connections.clear();
            self.bump_demo();
            self.push_local_toast(NoticeKind::Success, "All connections closed (demo)");
        } else if let Some(b) = &self.backend {
            b.close_all_clash_connections();
        }
    }

    pub fn switch_clash_member(&mut self, group: &str, member: &str) {
        if self.demo {
            for g in &mut self.snapshot.clash_proxies {
                if g.name == group {
                    g.now = member.to_string();
                    for m in &mut g.members {
                        m.now = m.name == member;
                    }
                }
            }
            self.bump_demo();
            self.push_local_toast(
                NoticeKind::Success,
                format!("Switched {group} to {member} (demo)"),
            );
        } else if let Some(b) = &self.backend {
            b.switch_clash_proxy(group, member);
        }
    }

    // ---- Updates & cores --------------------------------------------------

    pub fn open_updates(&mut self) {
        self.dialog = Dialog::Updates;
        self.menu = None;
        let u = self.snapshot.settings.updates.clone();
        self.updates_app_url = TextEdit::new(u.app_update_url.clone());
        self.updates_sing_url = TextEdit::new(u.sing_box_update_url.clone());
        self.updates_xray_url = TextEdit::new(u.xray_update_url.clone());
        self.updates_prerelease = u.include_prerelease;
        self.updates_use_proxy = u.use_proxy;
        self.updates_error = None;
        self.updates_status = None;
        self.updates_app_info = None;
        self.updates_core.clear();
        let cores = &self.snapshot.cores;
        for kind in [CoreKind::SingBox, CoreKind::Xray] {
            self.updates_core.insert(
                core_state_key(kind).to_string(),
                UpdateCoreState {
                    path: match kind {
                        CoreKind::SingBox => cores.sing_box.clone(),
                        CoreKind::Xray => cores.xray.clone(),
                    },
                    ..UpdateCoreState::default()
                },
            );
        }
        if self.demo {
            self.populate_demo_updates();
        }
    }

    fn populate_demo_updates(&mut self) {
        let current = bifrost_core::app_version().to_string();
        let info = AppUpdateInfo {
            current_version: current.clone(),
            latest_version: "0.2.0".to_string(),
            newer: true,
            url: "https://github.com/roninlp/bifrost/releases/tag/v0.2.0".to_string(),
            notes: "Demo release notes: logging, live Clash views, i18n and shortcut polish.".to_string(),
            prerelease: false,
        };
        self.updates_app_status = Some(format!(
            "Update available: {current} → 0.2.0 (demo)"
        ));
        self.updates_app_info = Some(info);
        if let Some(entry) = self.updates_core.get_mut(core_state_key(CoreKind::SingBox)) {
            entry.current_version = Some("1.13.19".into());
            entry.latest_version = Some("1.13.19".into());
            entry.status = Some("Up to date (demo)".into());
        }
        if let Some(entry) = self.updates_core.get_mut(core_state_key(CoreKind::Xray)) {
            entry.current_version = Some("26.7.28".into());
            entry.latest_version = Some("26.7.28".into());
            entry.status = Some("Up to date (demo)".into());
        }
        self.updates_status = Some("Demo update status — no network requests are made in demo mode.".into());
    }

    pub fn save_updates_settings(&mut self) -> bool {
        let validate = |raw: &str, label: &str| -> Result<String, String> {
            let t = raw.trim();
            if t.is_empty() || theme::validate_sub_url(t).is_ok() {
                Ok(t.to_string())
            } else {
                Err(format!("{label}: enter a valid http(s) URL or leave empty."))
            }
        };
        let app_url = match validate(&self.updates_app_url.text, "Bifrost feed") {
            Ok(v) => v,
            Err(e) => {
                self.updates_error = Some(e);
                return false;
            }
        };
        let sing_url = match validate(&self.updates_sing_url.text, "sing-box feed") {
            Ok(v) => v,
            Err(e) => {
                self.updates_error = Some(e);
                return false;
            }
        };
        let xray_url = match validate(&self.updates_xray_url.text, "Xray feed") {
            Ok(v) => v,
            Err(e) => {
                self.updates_error = Some(e);
                return false;
            }
        };
        self.updates_error = None;
        let mut settings = self.snapshot.settings.clone();
        settings.updates = UpdateSettings {
            app_update_url: app_url,
            sing_box_update_url: sing_url,
            xray_update_url: xray_url,
            include_prerelease: self.updates_prerelease,
            use_proxy: self.updates_use_proxy,
            auto_check: settings.updates.auto_check,
        };
        self.apply_settings_change(settings, "", false);
        true
    }

    fn update_proxy_url(&self, settings: &Settings) -> Option<String> {
        if settings.updates.use_proxy && self.snapshot.connected() {
            Some(format!("http://127.0.0.1:{}", settings.mixed_port))
        } else {
            None
        }
    }

    fn spawn_update_job<F>(&mut self, f: F)
    where
        F: FnOnce() -> UpdateJobResult + Send + 'static,
    {
        if self.updates_job.is_some() {
            self.updates_status = Some("An update task is already running…".into());
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        self.updates_job = Some(UpdateJob { rx });
    }

    pub fn check_app_update_now(&mut self) {
        if self.demo {
            self.populate_demo_updates();
            self.push_local_toast(NoticeKind::Info, "App update check simulated (demo)");
            return;
        }
        if !self.save_updates_settings() {
            return;
        }
        let settings = self.snapshot.settings.clone();
        let proxy = self.update_proxy_url(&settings);
        self.updates_status = Some("Checking Bifrost release feed…".into());
        self.spawn_update_job(move || {
            UpdateJobResult::App(bifrost_core::check_app_update(&settings.updates, proxy.as_deref()))
        });
    }

    pub fn check_core_update_now(&mut self, kind: CoreKind) {
        if self.demo {
            if let Some(entry) = self.updates_core.get_mut(core_state_key(kind)) {
                let latest = match kind {
                    CoreKind::SingBox => "1.14.0",
                    CoreKind::Xray => "26.8.1",
                };
                entry.latest_version = Some(latest.to_string());
                entry.newer = true;
                entry.status = Some(format!("Update available: {latest} (demo)"));
                entry.asset = Some(ReleaseAsset {
                    name: match kind {
                        CoreKind::SingBox => "sing-box-1.14.0-linux-amd64.tar.gz",
                        CoreKind::Xray => "Xray-linux-64.zip",
                    }
                    .to_string(),
                    browser_download_url: "https://example.test/demo-asset".into(),
                    size: 12_345_678,
                    digest: Some(format!("sha256:{}", "0".repeat(64))),
                });
            }
            self.push_local_toast(NoticeKind::Info, "Core update check simulated (demo)");
            return;
        }
        if !self.save_updates_settings() {
            return;
        }
        let settings = self.snapshot.settings.clone();
        let proxy = self.update_proxy_url(&settings);
        self.updates_status = Some(format!("Checking {} release feed…", kind.label()));
        self.spawn_update_job(move || {
            let current = bifrost_core::find_core(kind, &settings)
                .ok()
                .and_then(|bin| bifrost_core::core_version(kind, &bin).ok());
            let result =
                bifrost_core::check_core_update(&settings.updates, kind, current.as_deref(), proxy.as_deref());
            UpdateJobResult::Core(result)
        });
    }

    pub fn download_core_update_now(&mut self, kind: CoreKind) {
        if self.demo {
            if let Some(entry) = self.updates_core.get_mut(core_state_key(kind)) {
                let asset = entry.asset.clone();
                if let Some(asset) = asset {
                    let path = self
                        .config_dir
                        .join("updates")
                        .join(&asset.name);
                    let dl = DownloadedCore {
                        path,
                        asset_name: asset.name.clone(),
                        bytes: asset.size,
                        sha256: "demo".to_string(),
                    };
                    entry.status = Some(format!(
                        "Downloaded {} ({} bytes, demo)",
                        dl.asset_name, dl.bytes
                    ));
                    entry.downloaded = Some(dl);
                }
            }
            self.push_local_toast(NoticeKind::Info, "Core download simulated (demo)");
            return;
        }
        let Some(entry) = self.updates_core.get(core_state_key(kind)).cloned() else {
            self.updates_error = Some("Open the updater first.".into());
            return;
        };
        let Some(asset) = entry.asset else {
            self.updates_error = Some("Check for an update first — no matching asset selected.".into());
            return;
        };
        let settings = self.snapshot.settings.clone();
        let proxy = self.update_proxy_url(&settings);
        let dir = bifrost_core::updates_dir(&self.config_dir);
        self.updates_error = None;
        self.updates_status = Some(format!("Downloading {}…", asset.name));
        self.spawn_update_job(move || {
            let result = bifrost_core::download_core_asset(
                &asset,
                proxy.as_deref(),
                &dir,
                256 * 1024 * 1024,
            )
            .map(|dl| (kind, dl));
            UpdateJobResult::Downloaded(result)
        });
    }

    pub fn chest_core_target_path(&self, kind: CoreKind) -> PathBuf {
        let settings = &self.snapshot.settings;
        let configured = match kind {
            CoreKind::SingBox => settings.sing_box_path.trim(),
            CoreKind::Xray => settings.xray_path.trim(),
        };
        if !configured.is_empty() {
            PathBuf::from(configured)
        } else {
            self.config_dir
                .join("bin")
                .join(match kind {
                    CoreKind::SingBox => "sing-box",
                    CoreKind::Xray => "xray",
                })
        }
    }

    pub fn install_core_update_now(&mut self, kind: CoreKind) {
        let target = self.chest_core_target_path(kind);
        if self.demo {
            if let Some(entry) = self.updates_core.get_mut(core_state_key(kind)) {
                if entry.downloaded.is_none() {
                    entry.status = Some("Download an asset first (demo).".into());
                    return;
                }
                entry.status = Some(format!("Installed to {} (demo)", display_path(&target)));
                entry.path = Some(target);
            }
            self.push_local_toast(NoticeKind::Info, "Core install simulated (demo)");
            return;
        }
        let Some(entry) = self.updates_core.get(core_state_key(kind)).cloned() else {
            self.updates_error = Some("Open the updater first.".into());
            return;
        };
        let Some(downloaded) = entry.downloaded else {
            self.updates_error = Some("Download the update asset before installing.".into());
            return;
        };
        let work_dir = bifrost_core::updates_dir(&self.config_dir)
            .join(format!("extract-{}", core_state_key(kind)));
        self.updates_error = None;
        self.updates_status = Some(format!("Installing {}…", kind.label()));
        self.spawn_update_job(move || {
            let result = bifrost_core::prepare_core_binary(&downloaded.path, kind, &work_dir)
                .and_then(|prepared| bifrost_core::install_core_binary(&prepared, &target))
                .map(|_| target);
            UpdateJobResult::Installed(kind, result)
        });
    }

    pub fn update_geo_now(&mut self) {
        if self.demo {
            let mut routing = self.snapshot.settings.routing.clone();
            routing.last_geo_update = Some(now_unix());
            self.snapshot.settings.routing = routing;
            self.bump_demo();
            self.push_local_toast(NoticeKind::Info, "Geo update simulated in demo mode");
        } else if let Some(b) = &self.backend {
            b.update_geo_sources();
            self.push_local_toast(NoticeKind::Info, "Geo update started in background");
        }
        self.updates_status = Some("Geo sources / rule sets download started.".into());
    }

    fn handle_update_result(&mut self, result: UpdateJobResult) {
        match result {
            UpdateJobResult::App(Ok(info)) => {
                let status = if info.newer {
                    format!(
                        "Update available: {} → {}",
                        info.current_version, info.latest_version
                    )
                } else {
                    format!(
                        "You are up to date ({}; latest {})",
                        info.current_version, info.latest_version
                    )
                };
                self.updates_app_status = Some(status.clone());
                self.updates_status = Some(status);
                self.updates_app_info = Some(info);
                self.updates_error = None;
            }
            UpdateJobResult::App(Err(e)) => {
                self.updates_error = Some(e);
                self.updates_status = None;
            }
            UpdateJobResult::Core(Ok(info)) => {
                let entry = self
                    .updates_core
                    .entry(core_state_key(info.kind).to_string())
                    .or_default();
                entry.current_version = info.current_version.clone();
                entry.latest_version = Some(info.latest_version.clone());
                entry.newer = info.newer;
                entry.notes = info.notes.clone();
                entry.url = info.url.clone();
                entry.prerelease = info.prerelease;
                entry.asset = info.asset.clone();
                entry.status = Some(match (&info.current_version, info.newer) {
                    (Some(cur), true) => {
                        format!("Update available: {cur} → {}", info.latest_version)
                    }
                    (Some(cur), false) => {
                        format!("Up to date ({cur}; latest {})", info.latest_version)
                    }
                    (None, _) => format!("Latest release: {}", info.latest_version),
                });
                if info.asset.is_none() {
                    entry.status = Some(format!(
                        "{} — no matching asset for this platform",
                        entry.status.clone().unwrap_or_default()
                    ));
                }
                self.updates_error = None;
                self.updates_status = Some(format!("{} check complete", info.kind.label()));
            }
            UpdateJobResult::Core(Err(e)) => {
                self.updates_error = Some(e);
                self.updates_status = None;
            }
            UpdateJobResult::Downloaded(Ok((kind, dl))) => {
                let entry = self
                    .updates_core
                    .entry(core_state_key(kind).to_string())
                    .or_default();
                let msg = format!(
                    "Downloaded {} ({:.1} MB, sha256 {})",
                    dl.asset_name,
                    dl.bytes as f64 / 1_048_576.0,
                    &dl.sha256[..dl.sha256.len().min(12)]
                );
                entry.status = Some(msg.clone());
                entry.downloaded = Some(dl);
                self.updates_status = Some(msg);
                self.updates_error = None;
            }
            UpdateJobResult::Downloaded(Err(e)) => {
                self.updates_error = Some(e);
                self.updates_status = None;
            }
            UpdateJobResult::Installed(kind, Ok(path)) => {
                let text = path.to_string_lossy().to_string();
                if let Some(entry) = self.updates_core.get_mut(core_state_key(kind)) {
                    entry.path = Some(path.clone());
                    entry.downloaded = None;
                    entry.status = Some(format!("Installed to {}", display_path(&path)));
                }
                let mut settings = self.snapshot.settings.clone();
                match kind {
                    CoreKind::SingBox => settings.sing_box_path = text.clone(),
                    CoreKind::Xray => settings.xray_path = text.clone(),
                }
                self.apply_settings_change(
                    settings,
                    &format!("{} installed", kind.label()),
                    true,
                );
                self.updates_status = Some(format!(
                    "{} installed to {}",
                    kind.label(),
                    display_path(&path)
                ));
                self.updates_error = None;
            }
            UpdateJobResult::Installed(_kind, Err(e)) => {
                self.updates_error = Some(e);
                self.updates_status = None;
            }
        }
    }

    pub fn theme_dark(&self, system_dark: bool) -> bool {
        match self.ui_dark {
            Some(dark) => dark,
            None => self.snapshot.settings.theme.is_dark(system_dark),
        }
    }
}

fn core_state_key(kind: CoreKind) -> &'static str {
    match kind {
        CoreKind::SingBox => "sing-box",
        CoreKind::Xray => "xray",
    }
}

fn demo_link_for(p: &Profile) -> Option<String> {
    if let Some(raw) = p
        .raw_link
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(raw.to_owned());
    }
    let scheme = p.protocol.tag();
    let remarks = p.display_name().replace(' ', "%20").replace('#', "%23");
    Some(format!(
        "{scheme}://demo@{}/?remarks=#{}",
        p.endpoint(),
        remarks
    ))
}

fn tray_signature(s: &Snapshot) -> String {
    let ids: Vec<&str> = s
        .profiles
        .iter()
        .take(80)
        .map(|p| p.id.as_str())
        .collect();
    format!(
        "{}|{:?}|{:?}|{}|{}|{}|{}",
        s.connected(),
        s.active_id,
        s.engine,
        ids.join(","),
        s.settings.system_proxy,
        s.settings.tun.enabled,
        s.settings.tray.enabled,
    )
}

/// Build the tray menu: show, connect toggle, server switcher, quick mode
/// toggles (system proxy / TUN) and quit.
pub fn build_tray_menu(s: &Snapshot) -> Vec<rune::TrayItem> {
    use rune::TrayItem;
    let mut items = vec![
        TrayItem::action("show", "Show Bifrost"),
        TrayItem::Separator,
    ];
    let connected = s.connected();
    let toggle_label = if s.engine_core().is_some() {
        if connected { "Disconnect" } else { "Connecting…" }
    } else if s.active_id.is_some() {
        "Connect"
    } else {
        "Disconnect"
    };
    let can_toggle = s.active_id.is_some() || connected;
    items.push(
        TrayItem::action("toggle", toggle_label)
            .enabled(can_toggle),
    );
    let mut servers: Vec<TrayItem> = s
        .profiles
        .iter()
        .take(80)
        .map(|p| {
            TrayItem::check(
                format!("server:{}", p.id),
                p.display_name(),
                s.active_id.as_deref() == Some(p.id.as_str()),
            )
        })
        .collect();
    if servers.is_empty() {
        servers.push(TrayItem::action("noservers", "No servers").enabled(false));
    }
    items.push(TrayItem::submenu("Switch server", servers));
    items.push(TrayItem::Separator);
    items.push(TrayItem::check(
        "proxy",
        "System proxy",
        s.settings.system_proxy,
    ));
    items.push(TrayItem::check("tun", "TUN mode", s.settings.tun.enabled));
    items.push(TrayItem::Separator);
    items.push(TrayItem::action("quit", "Quit Bifrost"));
    items
}

/// 32x32 ember-coloured RGBA icon for the system tray.
fn tray_icon_rgba() -> rune::TrayIcon {
    let size = 32u32;
    let mut px = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - 15.5;
            let dy = y as f32 - 15.5;
            let d = (dx * dx + dy * dy).sqrt();
            let i = ((y * size + x) * 4) as usize;
            if d <= 13.5 {
                let edge = ((14.0 - d) / 2.0).clamp(0.0, 1.0);
                px[i] = 216;
                px[i + 1] = 92;
                px[i + 2] = 44;
                px[i + 3] = (edge * 255.0) as u8;
                if d <= 6.0 {
                    px[i] = 250;
                    px[i + 1] = 240;
                    px[i + 2] = 232;
                }
            }
        }
    }
    rune::TrayIcon::rgba(size, size, px)
}

fn parse_port(text: &str) -> Option<u16> {
    text.trim().parse::<u16>().ok().filter(|p| *p >= 1)
}

fn validate_dns_json_text(text: &str, core: &str) -> Result<(), String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let value: serde_json::Value =
        serde_json::from_str(trimmed).map_err(|e| format!("{core} DNS JSON: {e}"))?;
    if !value.is_object() {
        return Err(format!("{core} DNS JSON must be an object"));
    }
    if let Some(servers) = value.get("servers")
        && !servers.is_array()
    {
        return Err(format!("{core} DNS JSON: `servers` must be an array"));
    }
    Ok(())
}

fn validate_template_text(text: &str) -> Result<Option<String>, &'static str> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let value: serde_json::Value =
        serde_json::from_str(trimmed).map_err(|_| "not valid JSON")?;
    if !value.is_object() {
        return Err("must be a JSON object");
    }
    Ok(Some(trimmed.to_string()))
}

fn demo_latency(id: &str, real: bool, seq: u64, salt: u64) -> u32 {
    let seed = format!("{id}:{seq}:{salt}:{}", if real { "r" } else { "t" });
    let h = fnv1a64(seed.as_bytes());
    if real {
        90 + (h % 360) as u32
    } else {
        14 + (h % 240) as u32
    }
}

/// Deterministic synthetic speed sample `(bytes_per_sec, bytes, elapsed_ms)`.
fn demo_speed_sample(id: &str, seq: u64, salt: u64) -> (u64, u64, u64) {
    let seed = format!("{id}:{seq}:{salt}:speed");
    let h = fnv1a64(seed.as_bytes());
    let bytes = 1_048_576u64;
    let bytes_per_sec = 3_000_000 + (h % 18_000_000);
    let elapsed_ms = (((bytes as f64) / (bytes_per_sec as f64)) * 1000.0)
        .round()
        .max(1.0) as u64;
    (bytes_per_sec, bytes, elapsed_ms)
}

/// Apply a custom core path helper used by the settings dialog's "Import from v2rayN" hint.
pub fn display_path(path: &std::path::Path) -> String {
    let text = path.to_string_lossy();
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        if let Ok(rest) = path.strip_prefix(&home) {
            return format!("~/{}", rest.to_string_lossy());
        }
    }
    text.into_owned()
}

// Keep `Protocol` import used by future helpers without warnings.
#[allow(dead_code)]
fn _protocol_tag(p: Protocol) -> &'static str {
    p.tag()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bifrost_core::Notice;

    #[test]
    fn tuning_draft_validates_and_parses() {
        let draft = TuningDraft::new();
        let parsed = parse_tuning(&draft).expect("defaults valid");
        assert_eq!(parsed.mux.xray_concurrency, 8);
        assert_eq!(parsed.fragment.packets, "tlshello");
        assert_eq!(parsed.kcp.mtu, 1350);
        assert_eq!(parsed.grpc.idle_timeout, 60);
        assert_eq!(parsed.hysteria.hop_interval_secs, 30);
        assert_eq!(parsed.sniffing.dest_override, vec!["http", "tls"]);

        let mut bad = TuningDraft::new();
        bad.fragment_packets = TextEdit::new("not-a-range");
        assert!(parse_tuning(&bad).is_err());
        let mut bad2 = TuningDraft::new();
        bad2.send_through = TextEdit::new("999.1.1.1");
        assert!(parse_tuning(&bad2).is_err());
        let mut bad3 = TuningDraft::new();
        bad3.sniffing_dest_override = TextEdit::new("http,ftp");
        assert!(parse_tuning(&bad3).is_err());
        let mut good = TuningDraft::new();
        good.fragment_packets = TextEdit::new("1-3");
        good.fragment_lengths = TextEdit::new("50-100, 100-200");
        good.fragment_delays = TextEdit::new("10-20,0");
        good.fragment_max_split = TextEdit::new("5-10");
        good.send_through = TextEdit::new("127.0.0.2");
        good.sniffing_dest_override = TextEdit::new("HTTP, tls,quic,fakedns");
        let parsed = parse_tuning(&good).expect("valid tuning");
        assert_eq!(parsed.fragment.max_split, "5-10");
        assert_eq!(parsed.send_through, "127.0.0.2");
        assert_eq!(parsed.sniffing.dest_override, vec!["http", "tls", "quic", "fakedns"]);
    }

    #[test]
    fn tick_delay_tracks_activity_and_goes_idle() {
        let mut s = State::new();
        // Stopped with nothing pending: no wake loop at all.
        assert_eq!(s.tick_delay(), None);

        // Starting: fast ticks so the transition into Running is noticed promptly.
        s.snapshot.engine = EngineStatus::Starting {
            core: CoreKind::SingBox,
            profile: None,
        };
        assert_eq!(s.tick_delay(), Some(Duration::from_millis(180)));

        // Running: relaxed ticks for traffic updates (~1 s cadence from the backend).
        s.snapshot.engine = EngineStatus::Running {
            core: CoreKind::SingBox,
            since: 1,
        };
        assert_eq!(s.tick_delay(), Some(Duration::from_millis(500)));

        // Busy flags request fast ticks even while stopped.
        s.snapshot.engine = EngineStatus::Stopped;
        s.snapshot.busy.tcp_testing = true;
        assert_eq!(s.tick_delay(), Some(Duration::from_millis(180)));
        s.snapshot.busy.tcp_testing = false;
        assert_eq!(s.tick_delay(), None);

        // Local toasts need fast ticks for their countdown; once gone the app is idle again.
        s.push_local_toast(NoticeKind::Info, "Copied");
        assert_eq!(s.tick_delay(), Some(Duration::from_millis(180)));
        s.local_toasts.clear();
        assert_eq!(s.tick_delay(), None);

        // Backend notices only need the relaxed tick, and stop counting once dismissed.
        s.snapshot.notices.push(Notice {
            id: 7,
            kind: NoticeKind::Info,
            text: "Notice".into(),
        });
        assert_eq!(s.tick_delay(), Some(Duration::from_millis(500)));
        s.dismiss_toast(7);
        assert_eq!(s.tick_delay(), None);
    }

    #[test]
    fn routing_draft_add_edit_reorder_import_export_and_save() {
        let mut s = State::new();
        s.demo = true;
        s.snapshot.settings = Settings::default();
        s.open_routing();
        assert_eq!(s.dialog, Dialog::Routing);

        // Add via editor.
        s.routing_new_rule();
        s.routing_draft.remark = TextEdit::new("Suffix rule");
        s.routing_draft.domain_suffix = TextEdit::new("domain:example.invalid, b.invalid");
        s.routing_draft.ports = TextEdit::new("80, 1000-2000");
        s.routing_draft.inbound_tags = TextEdit::new("mixed-in, socks2");
        s.routing_draft.outbound = TextEdit::new("direct");
        s.routing_apply();
        assert_eq!(s.routing_draft.rules.len(), 1);
        let rule = &s.routing_draft.rules[0];
        assert_eq!(rule.domain_suffix, vec!["example.invalid", "b.invalid"]);
        assert_eq!(rule.inbound_tags, vec!["socks", "socks2"]);
        assert_eq!(rule.ports, vec!["80", "1000-2000"]);
        assert_eq!(s.routing_draft.selected, Some(0));
        let first_id = rule.id.clone();

        // Edit selected rule in place keeps its id.
        s.routing_draft.outbound = TextEdit::new("block");
        s.routing_apply();
        assert_eq!(s.routing_draft.rules.len(), 1);
        assert_eq!(s.routing_draft.rules[0].outbound, "block");
        assert_eq!(s.routing_draft.rules[0].id, first_id);

        // Add a second rule and reorder.
        s.routing_new_rule();
        s.routing_draft.remark = TextEdit::new("Second");
        s.routing_draft.domain_keyword = TextEdit::new("ads");
        s.routing_draft.outbound = TextEdit::new("proxy");
        s.routing_apply();
        assert_eq!(s.routing_draft.rules.len(), 2);
        let second_id = s.routing_draft.rules[1].id.clone();
        s.routing_move_selected(true);
        assert_eq!(s.routing_draft.rules[0].id, second_id);
        assert_eq!(s.routing_draft.selected, Some(0));

        // Toggle enable/disable and delete.
        s.routing_toggle_rule(0);
        assert!(!s.routing_draft.rules[0].enabled);
        s.routing_toggle_rule(0);
        assert!(s.routing_draft.rules[0].enabled);
        s.routing_select(1);
        s.routing_delete_selected();
        assert_eq!(s.routing_draft.rules.len(), 1);

        // Import text (append) and JSON (replace).
        s.routing_draft.import_text =
            TextEdit::new("outbound=direct | domain_full=imported.example | remark=Imported");
        s.routing_import_rules(false);
        assert_eq!(s.routing_draft.rules.len(), 2);
        s.routing_draft.import_text = TextEdit::new(
            r#"[{"remark":"JSON rule","domain_suffix":["json.example"],"outbound":"direct"}]"#,
        );
        s.routing_import_rules(true);
        assert_eq!(s.routing_draft.rules.len(), 1);
        assert_eq!(s.routing_draft.rules[0].remark, "JSON rule");
        assert_eq!(s.routing_draft.rules[0].domain_suffix, vec!["json.example"]);

        // Export preview (selected / JSON).
        s.routing_select(0);
        s.routing_export(true, false);
        assert!(s.routing_draft.export_text.text.contains("json.example"));
        s.routing_export(false, true);
        assert!(s.routing_draft.export_text.text.contains("domain_suffix=json.example"));

        // Preset replaces the rule list.
        s.routing_draft.preset_idx = 1; // China
        s.routing_apply_preset();
        assert!(s.routing_draft.rules.len() >= 4);
        assert!(s.routing_draft
            .rules
            .iter()
            .any(|r| r.geoip == vec!["cn"]));

        // Invalid port collision blocks save; valid settings save and close.
        s.routing_draft.second_port = TextEdit::new(s.snapshot.settings.mixed_port.to_string());
        assert!(!s.routing_save());
        assert!(s.routing_draft.error.as_deref().unwrap_or("").contains("Second port"));
        s.routing_draft.second_port = TextEdit::new("20812");
        s.routing_draft.lan_port = TextEdit::new("20813");
        s.routing_draft.default_outbound = TextEdit::new("direct");
        s.routing_draft.strategy_xray_idx = 2;
        s.routing_draft.strategy_singbox_idx = 2;
        s.routing_draft.geo_interval = TextEdit::new("24");
        assert!(s.routing_save());
        assert_eq!(s.dialog, Dialog::None);
        let saved = &s.snapshot.settings.routing;
        assert_eq!(saved.default_outbound, "direct");
        assert_eq!(saved.second_port, 20812);
        assert_eq!(saved.lan_port, 20813);
        assert_eq!(saved.routing_domain_strategy_xray, "IPOnDemand");
        assert_eq!(saved.routing_domain_strategy_singbox, "ipv4_only");
        assert_eq!(saved.geo_update_interval_hours, 24);
        assert_eq!(saved.preset, "china");
        assert!(saved.rules.len() >= 4);
    }

    #[test]
    fn dns_draft_validates_imports_and_saves_shared_rules() {
        let mut s = State::new();
        s.demo = true;
        s.snapshot.settings = Settings::default();
        s.open_dns();
        assert_eq!(s.dialog, Dialog::Dns);

        s.dns_draft.enabled = true;
        s.dns_draft.hosts = TextEdit::new("bad line");
        assert!(!s.dns_save());
        assert!(s.dns_draft.error.as_deref().unwrap_or("").contains("Hosts"));
        s.dns_draft.hosts = TextEdit::new("a.example 203.0.113.5");
        s.dns_draft.direct_expected_ips = TextEdit::new("not-an-ip");
        assert!(!s.dns_save());
        s.dns_draft.direct_expected_ips = TextEdit::new("geoip:CN, 192.168.0.0/16");
        s.dns_draft.fakeip_enabled = true;
        s.dns_draft.fakeip_ipv4_range = TextEdit::new("bad");
        assert!(!s.dns_save());
        s.dns_draft.fakeip_ipv4_range = TextEdit::new("198.18.0.0/15");
        s.dns_draft.xray_dns_json = TextEdit::new("[1]");
        assert!(!s.dns_save());
        s.dns_draft.xray_dns_json = TextEdit::new("");
        assert!(s.dns_save());
        assert_eq!(s.dialog, Dialog::None);

        let saved = &s.snapshot.settings;
        assert!(saved.dns.enabled);
        assert!(saved.dns.fakeip_enabled);
        assert_eq!(saved.dns.hosts, "a.example 203.0.113.5");
        assert_eq!(saved.dns.direct_expected_ips, "geoip:cn, 192.168.0.0/16");

        // Import defaults + strategies + Happy Eyeballs sharing + DNS rule list.
        s.open_dns();
        s.dns_import_default(true);
        assert!(s.dns_draft.xray_dns_json.text.contains("\"servers\""));
        s.dns_import_default(false);
        assert!(s.dns_draft.singbox_dns_json.text.contains("\"servers\""));
        s.dns_draft.xray_dns_json = TextEdit::new("");
        s.dns_draft.singbox_dns_json = TextEdit::new("");
        s.dns_draft.strategy_freedom_idx = 2;
        s.dns_draft.strategy_proxy_idx = 1;
        s.dns_draft.strategy_proxy_dial_idx = 3;
        s.dns_draft.happy_eyeballs = true;
        s.dns_draft.block_aaaa = true;
        let mut dns_rule = RoutingRule::new("DNS example", "direct");
        dns_rule.rule_type = RuleType::Dns;
        dns_rule.domain_suffix = vec!["dns.example".into()];
        s.dns_draft.rules.push(dns_rule);
        assert!(s.dns_save());
        let saved = &s.snapshot.settings;
        assert_eq!(saved.dns.strategy_freedom, "UseIPv4");
        assert_eq!(saved.dns.strategy_proxy, "UseIP");
        assert_eq!(saved.dns.strategy_proxy_dial, "UseIPv6");
        assert!(saved.happy_eyeballs.enabled);
        assert!(saved.dns.block_aaaa);
        assert!(saved
            .routing
            .rules
            .iter()
            .any(|r| r.rule_type == RuleType::Dns
                && r.domain_suffix == vec!["dns.example"]));

        s.open_dns();
        let idx = s
            .dns_draft
            .rules
            .iter()
            .position(|r| r.rule_type == RuleType::Dns)
            .unwrap();
        s.dns_toggle_rule(idx);
        assert!(!s.dns_draft.rules[idx].enabled);
        s.dns_delete_rule(idx);
        assert!(!s
            .dns_draft
            .rules
            .iter()
            .any(|r| r.domain_suffix == vec!["dns.example"]));
    }

    #[test]
    fn integration_draft_validates_and_saves_tun_system_tray() {
        let mut s = State::new();
        s.demo = true;
        s.snapshot.settings = Settings::default();
        s.open_integration();
        assert_eq!(s.dialog, Dialog::Integration);

        // Valid save with TUN, PAC system proxy, tray and autostart settings.
        s.integration_draft.tun_enabled = true;
        s.integration_draft.tun_stack = "gvisor".to_string();
        s.integration_draft.tun_mtu = TextEdit::new("1400");
        s.integration_draft.tun_route_exclude = TextEdit::new("10.0.0.0/8, bad");
        assert!(!s.integration_save());
        assert!(s.integration_draft.error.as_deref().unwrap_or("").contains("CIDR"));
        s.integration_draft.tun_route_exclude = TextEdit::new("10.0.0.0/8");
        s.integration_draft.tun_icmp_policy = "block".to_string();
        s.integration_draft.tun_dns_mode = "gateway".to_string();
        s.integration_draft.sysproxy_enabled = true;
        s.integration_draft.sysproxy_mode = "set".to_string();
        s.integration_draft.sysproxy_type = "pac".to_string();
        s.integration_draft.sysproxy_pac = TextEdit::new("");
        assert!(!s.integration_save());
        assert!(s.integration_draft.error.as_deref().unwrap_or("").contains("PAC"));
        s.integration_draft.sysproxy_pac =
            TextEdit::new("https://pac.example.test/proxy.pac");
        s.integration_draft.sysproxy_exceptions =
            TextEdit::new("*.example.test, *.example.test; intranet.local");
        s.integration_draft.tray_enabled = true;
        s.integration_draft.tray_hide_on_close = true;
        s.integration_draft.start_on_boot = true;
        assert!(s.integration_save());
        assert_eq!(s.dialog, Dialog::None);

        let saved = &s.snapshot.settings;
        assert!(saved.tun.enabled);
        assert_eq!(saved.tun.stack, "gvisor");
        assert_eq!(saved.tun.mtu, 1400);
        assert_eq!(saved.tun.route_exclude_addresses, "10.0.0.0/8");
        assert_eq!(saved.tun.icmp_policy, "block");
        assert_eq!(saved.tun.dns_mode, "gateway");
        assert!(saved.system_proxy);
        assert_eq!(saved.system_proxy_settings.proxy_type, "pac");
        assert_eq!(
            saved.system_proxy_settings.pac_url,
            "https://pac.example.test/proxy.pac"
        );
        assert_eq!(
            saved.system_proxy_settings.exceptions,
            "*.example.test, intranet.local"
        );
        assert!(saved.tray.enabled);
        assert!(saved.tray.hide_on_close);
        assert!(saved.start_on_boot);

        // Tray menu includes show, connect, server switcher, mode toggles and quit.
        let menu = build_tray_menu(&s.snapshot);
        let ids: Vec<String> = menu
            .iter()
            .filter_map(|item| match item {
                rune::TrayItem::Action { id, .. } => Some(id.clone()),
                rune::TrayItem::Check { id, .. } => Some(id.clone()),
                rune::TrayItem::KeyEquivalent { .. } => None,
                _ => None,
            })
            .collect();
        assert!(ids.contains(&"show".to_string()));
        assert!(ids.contains(&"toggle".to_string()));
        assert!(ids.contains(&"proxy".to_string()));
        assert!(ids.contains(&"tun".to_string()));
        assert!(ids.contains(&"quit".to_string()));
        assert!(menu
            .iter()
            .any(|i| matches!(i, rune::TrayItem::Submenu { label, .. } if label == "Switch server")));

        // Quick tray toggles persist through the demo settings snapshot.
        let before = s.snapshot.settings.tun.enabled;
        s.toggle_tun_from_tray();
        assert_eq!(s.snapshot.settings.tun.enabled, !before);
        let before_proxy = s.snapshot.settings.system_proxy;
        s.toggle_system_proxy_from_tray();
        assert_eq!(s.snapshot.settings.system_proxy, !before_proxy);

        // Tray hidden-to-close only applies when tray is enabled and configured.
        assert!(s.should_hide_on_close());
        let mut s2 = State::new();
        s2.demo = true;
        s2.snapshot.settings = Settings::default();
        s2.open_integration();
        s2.integration_draft.tun_mtu = TextEdit::new("100");
        assert!(!s2.integration_save());
        assert!(s2.integration_draft.error.as_deref().unwrap_or("").contains("MTU"));
    }
    #[test]
    fn server_management_batch_filter_view_stats_and_window() {
        let mut s = State::new();
        s.demo = true;
        s.load_demo_data(true);
        assert!(!s.snapshot.profiles.is_empty());

        // ---- Manual add / edit via the server dialog draft ----
        let before = s.snapshot.profiles.len();
        s.open_add_server();
        assert_eq!(s.dialog, Dialog::ServerForm(None));
        s.server_draft.remarks = TextEdit::new("Manual demo server");
        s.server_draft.address = TextEdit::new("203.0.113.200");
        s.server_draft.port = TextEdit::new("443");
        s.server_draft.uuid = TextEdit::new("11111111-2222-3333-4444-555555555555");
        s.server_draft.network_idx = 1; // WS
        s.server_draft.tls_idx = 1;
        s.server_draft.path = TextEdit::new("/ws");
        s.server_draft.sni = TextEdit::new("manual.example.net");
        assert!(s.submit_server());
        assert_eq!(s.snapshot.profiles.len(), before + 1);
        assert_eq!(s.dialog, Dialog::None);
        let added = s
            .snapshot
            .profiles
            .iter()
            .find(|p| p.remarks == "Manual demo server")
            .unwrap()
            .clone();
        assert_eq!(added.address, "203.0.113.200");
        assert!(added.sub_id.is_some());

        // Duplicate add is rejected by the form.
        s.open_add_server();
        s.server_draft.remarks = TextEdit::new("Duplicate");
        s.server_draft.address = TextEdit::new("203.0.113.200");
        s.server_draft.port = TextEdit::new("443");
        s.server_draft.uuid = TextEdit::new("11111111-2222-3333-4444-555555555555");
        s.server_draft.network_idx = 1;
        s.server_draft.tls_idx = 1;
        s.server_draft.path = TextEdit::new("/ws");
        s.server_draft.sni = TextEdit::new("manual.example.net");
        assert!(!s.submit_server());
        assert!(s.server_draft.error.is_some());
        s.close_dialog();

        // Edit keeps the id stable and updates fields.
        s.open_edit_server(&added.id);
        assert_eq!(s.dialog, Dialog::ServerForm(Some(added.id.clone())));
        s.server_draft.remarks = TextEdit::new("Manual demo edited");
        s.server_draft.port = TextEdit::new("8443");
        assert!(s.submit_server());
        let edited = s.snapshot.profile(&added.id).unwrap();
        assert_eq!(edited.remarks, "Manual demo edited");
        assert_eq!(edited.port, 8443);

        // ---- Clone / rename / move / batch ----
        let clone_id = s.clone_profile(&added.id).unwrap();
        assert_eq!(
            s.snapshot.profile(&clone_id).unwrap().remarks,
            "Manual demo edited (copy)"
        );
        s.open_rename_profile(&clone_id);
        s.rename_name = TextEdit::new("Renamed clone");
        s.submit_rename_profile();
        assert_eq!(
            s.snapshot.profile(&clone_id).unwrap().remarks,
            "Renamed clone"
        );

        s.batch_mode = true;
        s.multi_selected.insert(clone_id.clone());
        s.multi_selected.insert(added.id.clone());
        let manual_group = s
            .snapshot
            .subscriptions
            .iter()
            .find(|sub| sub.name == "Manual")
            .unwrap()
            .id
            .clone();
        s.batch_move_group(Some(manual_group.clone()));
        assert_eq!(
            s.snapshot.profile(&clone_id).unwrap().sub_id.as_deref(),
            Some(manual_group.as_str())
        );
        s.batch_reorder(ReorderAction::Top);
        let group_order: Vec<String> = s
            .snapshot
            .profiles
            .iter()
            .filter(|p| p.sub_id.as_deref() == Some(manual_group.as_str()))
            .map(|p| p.id.clone())
            .collect();
        assert!(group_order.contains(&clone_id));
        assert!(group_order.contains(&added.id));
        assert!(group_order
            .iter()
            .take(2)
            .all(|id| id == &clone_id || id == &added.id));

        // Drag-drop reorder: move `added` before `clone`.
        s.drop_profile_on(&added.id, &clone_id);
        assert!(
            s.snapshot
                .profiles
                .iter()
                .position(|p| p.id == added.id)
                .unwrap()
                < s.snapshot
                    .profiles
                    .iter()
                    .position(|p| p.id == clone_id)
                    .unwrap()
        );

        // Select all visible + batch delete removes selection.
        s.select_all_visible();
        let selected = s.batch_ids().len();
        assert!(selected > 0);
        let before_delete = s.snapshot.profiles.len();
        s.multi_selected.clear();
        s.multi_selected.insert(clone_id.clone());
        s.batch_delete();
        assert_eq!(s.snapshot.profiles.len(), before_delete - 1);
        assert!(s.multi_selected.is_empty());

        // ---- Regex filter with validation/fallback ----
        s.regex_input = TextEdit::new("Tokyo|Osaka");
        s.apply_regex_filter();
        assert!(s.regex_error.is_none());
        let filtered_len = {
            let filtered = s.visible_profiles();
            assert!(!filtered.is_empty());
            assert!(filtered
                .iter()
                .all(|p| p.remarks.contains("Tokyo") || p.remarks.contains("Osaka")));
            filtered.len()
        };
        s.regex_input = TextEdit::new("([");
        s.apply_regex_filter();
        assert!(s.regex_error.is_some());
        assert!(s.has_regex_filter());
        s.clear_regex_filter();
        assert!(!s.has_regex_filter());
        assert!(s.visible_profiles().len() > filtered_len);

        // ---- Sorting / cleanup ----
        let failed_before = s
            .snapshot
            .delays
            .values()
            .filter(|d| matches!(d, DelayState::Failed { .. }))
            .count();
        assert!(failed_before > 0);
        s.sort_by_delay(true);
        s.remove_failed();
        assert!(!s
            .snapshot
            .delays
            .values()
            .any(|d| matches!(d, DelayState::Failed { .. })));
        // Clone a profile then dedupe removes it (keep older default true).
        let dedupe_src = s.snapshot.profiles[0].id.clone();
        let dup_id = s.clone_profile(&dedupe_src).unwrap();
        assert!(s.snapshot.profile(&dup_id).is_some());
        s.remove_duplicates();
        assert!(s.snapshot.profile(&dup_id).is_none());
        assert!(s.snapshot.profile(&dedupe_src).is_some());
        // Insecure cleanup.
        let mut insecure = Profile {
            protocol: Protocol::Trojan,
            remarks: "Insecure demo".into(),
            address: "203.0.113.222".into(),
            port: 443,
            password: Some("pw".into()),
            tls: bifrost_core::TlsMode::None,
            ..Profile::default()
        };
        insecure.assign_id();
        s.snapshot.profiles.push(insecure.clone());
        s.remove_insecure();
        assert!(s.snapshot.profile(&insecure.id).is_none());

        // ---- View prefs / persisted settings ----
        s.set_view_flag("today", true);
        s.set_view_flag("total", true);
        s.set_view_flag("ip", true);
        s.set_view_flag("hide_ip", true);
        s.set_view_flag("auto_fit", true);
        s.set_view_flag("drag_sort", true);
        assert!(s.snapshot.settings.view.show_today);
        assert!(s.snapshot.settings.view.show_total);
        assert!(!s.snapshot.settings.view.ip_visible());
        s.set_view_flag("hide_ip", false);
        s.set_view_frozen(3);
        assert_eq!(s.snapshot.settings.view.frozen_columns, 3);
        s.set_view_orientation(false);
        assert_eq!(
            s.snapshot.settings.view.orientation,
            ListOrientation::Horizontal
        );
        s.set_view_orientation(true);
        s.set_view_row_height(0);
        assert_eq!(s.snapshot.settings.view.row_height, RowHeight::Compact);
        s.set_view_row_height(2);
        assert_eq!(
            s.snapshot.settings.view.row_height,
            RowHeight::Comfortable
        );

        // ---- Stats + IP lookup ----
        assert!(!s.snapshot.stats.is_empty());
        let first = s.snapshot.profiles[0].id.clone();
        s.lookup_ip_info_for(&first);
        assert!(s.snapshot.ip_info.contains_key(&first));
        s.clear_all_statistics();
        assert!(s.snapshot.stats.is_empty());

        // ---- Window size debounce persistence ----
        s.observe_window((1500.0, 900.0));
        assert!(!s.persist_window_if_changed(0.0));
        assert!(s.persist_window_if_changed(1.0));
        assert_eq!(s.snapshot.settings.view.window_width, Some(1500));
        assert_eq!(s.snapshot.settings.view.window_height, Some(900));
        s.open_view_dialog();
        assert_eq!(s.dialog, Dialog::View);
        s.close_dialog();
        s.open_rename_profile(&first);
        assert!(matches!(s.dialog, Dialog::RenameProfile(_)));
    }

    #[test]
    fn testing_settings_presets_validation_and_demo_measurements() {
        let mut s = State::new();
        s.demo = true;
        s.load_demo_data(false);
        s.open_settings();
        assert_eq!(s.dialog, Dialog::Settings);
        assert_eq!(s.s_test_preset, "balanced");

        // Invalid testing values surface per-field errors and keep the dialog open.
        s.s_speed_url = TextEdit::new("not a url");
        s.s_speed_timeout = TextEdit::new("10");
        s.s_speed_page_size = TextEdit::new("0");
        s.s_speed_ping_url = TextEdit::new("ftp://bad");
        s.s_udp_target = TextEdit::new("missing-port");
        s.s_mixed_concurrency = TextEdit::new("0");
        s.s_real_concurrency = TextEdit::new("999");
        s.s_tcp_concurrency = TextEdit::new("0");
        assert!(!s.submit_settings());
        assert_eq!(s.dialog, Dialog::Settings);
        assert!(s.s_errors.speed_test_url.is_some());
        assert!(s.s_errors.speed_timeout.is_some());
        assert!(s.s_errors.speed_page_size.is_some());
        assert!(s.s_errors.speed_ping_url.is_some());
        assert!(s.s_errors.udp_target.is_some());
        assert!(s.s_errors.mixed_concurrency.is_some());
        assert!(s.s_errors.real_concurrency.is_some());
        assert!(s.s_errors.tcp_concurrency.is_some());

        // Quick presets populate the draft and validation recovers.
        s.apply_test_preset(0);
        assert_eq!(s.s_test_preset, "fast");
        assert_eq!(s.s_timeout.text, "2000");
        assert_eq!(s.s_mixed_concurrency.text, "16");
        assert_eq!(s.s_speed_page_size.text, "256");
        s.apply_test_preset(2);
        assert_eq!(s.s_test_preset, "thorough");
        assert_eq!(s.s_tcp_concurrency.text, "16");
        assert_eq!(s.s_speed_timeout.text, "30000");
        s.apply_test_preset(1);

        // Valid custom testing settings save and round-trip into the snapshot.
        s.s_speed_url = TextEdit::new("http://127.0.0.1:9/speed");
        s.s_speed_timeout = TextEdit::new("2500");
        s.s_speed_page_size = TextEdit::new("128");
        s.s_speed_ping_url = TextEdit::new("http://127.0.0.1:9/ping");
        s.s_udp_target = TextEdit::new("ntp:127.0.0.1:12345");
        s.s_mixed_concurrency = TextEdit::new("6");
        s.s_real_concurrency = TextEdit::new("7");
        s.s_tcp_concurrency = TextEdit::new("8");
        s.s_auto_test_after_update = true;
        s.s_auto_remove_invalid = true;
        s.s_auto_sort_after_test = true;
        s.s_remove_invalid_from_results = true;
        assert!(s.submit_settings());
        assert_eq!(s.dialog, Dialog::None);
        let cfg = s.snapshot.settings.clone();
        assert_eq!(cfg.speed_test_url, "http://127.0.0.1:9/speed");
        assert_eq!(cfg.speed_test_timeout_ms, 2500);
        assert_eq!(cfg.speed_test_page_size_kb, 128);
        assert_eq!(cfg.speed_ping_test_url, "http://127.0.0.1:9/ping");
        assert_eq!(cfg.udp_test_target, "ntp:127.0.0.1:12345");
        assert_eq!(cfg.mixed_concurrency_count, 6);
        assert_eq!(cfg.real_test_concurrency, 7);
        assert_eq!(cfg.tcp_test_concurrency, 8);
        assert!(cfg.auto_test_after_update);
        assert!(cfg.auto_remove_invalid);
        assert!(cfg.auto_sort_after_test);
        assert!(cfg.remove_invalid_from_results);

        // Disable auto workflow flags for the synthetic demo measurement timers.
        s.snapshot.settings.auto_remove_invalid = false;
        s.snapshot.settings.auto_sort_after_test = false;
        s.snapshot.settings.remove_invalid_from_results = false;
        let id = s.snapshot.profiles[1].id.clone();
        s.test_speed_one(&id);
        assert!(matches!(s.snapshot.speeds.get(&id), Some(SpeedState::Testing)));
        assert!(s.snapshot.busy.speed_testing);
        let clock = s.clock + 2.0;
        s.advance_demo(clock);
        assert!(matches!(s.snapshot.speeds.get(&id), Some(SpeedState::Ok { .. })));
        assert!(!s.snapshot.busy.speed_testing);

        s.test_udp_one(&id);
        assert!(matches!(s.snapshot.udp_delays.get(&id), Some(UdpState::Testing)));
        assert!(s.snapshot.busy.udp_testing);
        s.advance_demo(clock + 4.0);
        assert!(matches!(s.snapshot.udp_delays.get(&id), Some(UdpState::Ok { .. })));
        assert!(!s.snapshot.busy.udp_testing);

        // Clear invalid results removes failed demo entries without deleting profiles.
        assert!(s
            .snapshot
            .speeds
            .values()
            .any(|v| matches!(v, SpeedState::Failed { .. })));
        let before_profiles = s.snapshot.profiles.len();
        s.clear_invalid_results();
        assert_eq!(s.snapshot.profiles.len(), before_profiles);
        assert!(!s
            .snapshot
            .speeds
            .values()
            .any(|v| matches!(v, SpeedState::Failed { .. })));
        assert!(!s
            .snapshot
            .udp_delays
            .values()
            .any(|v| matches!(v, UdpState::Failed { .. })));
        assert!(!s
            .snapshot
            .delays
            .values()
            .any(|v| matches!(v, DelayState::Failed { .. })));

        s.clear_delays();
        assert!(s.snapshot.delays.is_empty());
        assert!(s.snapshot.speeds.is_empty());
        assert!(s.snapshot.udp_delays.is_empty());
    }

    #[test]
    fn subscription_edit_draft_validates_and_group_ops_work_in_demo() {
        let mut s = State::new();
        s.demo = true;
        s.load_demo_data(true);
        let id = s
            .snapshot
            .subscriptions
            .iter()
            .find(|x| x.kind == SubKind::Remote)
            .unwrap()
            .id
            .clone();
        s.open_edit_sub(&id);
        assert_eq!(s.dialog, Dialog::EditSub(id.clone()));

        // Invalid headers JSON / regex / URL list / convert target+URL keep the dialog open.
        s.sub_edit.headers_json = TextEdit::new("{bad");
        assert!(!s.submit_edit_sub());
        assert!(s.sub_edit.error.as_deref().unwrap_or("").contains("Headers JSON"));
        s.sub_edit.headers_json = TextEdit::new(r#"{"X-Token":"ok"}"#);
        s.sub_edit.filter = TextEdit::new("(");
        assert!(!s.submit_edit_sub());
        assert!(s.sub_edit.error.as_deref().unwrap_or("").contains("Filter regex"));
        s.sub_edit.filter = TextEdit::new("Tokyo");
        s.sub_edit.urls = TextEdit::new("ftp://bad.example/sub");
        assert!(!s.submit_edit_sub());
        assert!(s.sub_edit.error.as_deref().unwrap_or("").contains("URL"));
        s.sub_edit.urls = TextEdit::new(
            "https://a.example/sub\nhttps://b.example/sub",
        );
        s.sub_edit.convert_target_idx = 2; // clash
        assert!(!s.submit_edit_sub());
        assert!(s.sub_edit.error.as_deref().unwrap_or("").contains("Conversion URL"));
        s.snapshot.settings.sub_convert_url = "https://sub.example/sub?url={0}".into();

        s.sub_edit.user_agent = TextEdit::new("DemoUA/1");
        s.sub_edit.enabled = false;
        s.sub_edit.sort = TextEdit::new("9");
        s.sub_edit.memo = TextEdit::new("note");
        s.sub_edit.pre_resolve_mode = 2; // forced off
        assert!(s.submit_edit_sub());
        assert_eq!(s.dialog, Dialog::None);
        let sub = s
            .snapshot
            .subscriptions
            .iter()
            .find(|x| x.id == id)
            .unwrap();
        assert_eq!(sub.url, "https://a.example/sub");
        assert_eq!(sub.extra_urls, vec!["https://b.example/sub"]);
        assert!(!sub.enabled);
        assert_eq!(sub.sort, 9);
        assert_eq!(sub.user_agent, "DemoUA/1");
        assert_eq!(sub.filter, "Tokyo");
        assert_eq!(sub.convert_target, "clash");
        assert_eq!(sub.memo, "note");
        assert_eq!(sub.headers_json, r#"{"X-Token":"ok"}"#);
        assert_eq!(sub.pre_resolve_domains, Some(false));
        assert_eq!(s.snapshot.subscriptions.last().unwrap().id, id);

        // Group ordering + collapse persist in the demo snapshot.
        let first = s.snapshot.subscriptions[0].id.clone();
        s.reorder_subscription(&id, ReorderAction::Top);
        assert_eq!(s.snapshot.subscriptions[0].id, id);
        s.reorder_subscription(&id, ReorderAction::Down);
        assert_eq!(s.snapshot.subscriptions[0].id, first);
        s.set_subscription_collapsed(&first, true);
        assert!(s.snapshot.subscriptions[0].collapsed);
        let headers: Vec<_> = s
            .list_entries()
            .into_iter()
            .filter_map(|e| match e {
                ListEntry::Header {
                    sub_id, collapsed, ..
                } => sub_id.map(|sid| (sid.to_string(), collapsed)),
                _ => None,
            })
            .collect();
        assert!(headers.iter().any(|(sid, c)| *sid == first && *c));
    }

    #[test]
    fn share_export_backup_webdav_and_reset_work_in_demo() {
        let mut s = State::new();
        s.demo = true;
        s.load_demo_data(true);
        let pid = s.snapshot.profiles[0].id.clone();

        // Share QR modal for profile and subscription.
        s.open_share_profile(&pid);
        assert_eq!(s.dialog, Dialog::Share);
        assert!(s.share_error.is_none(), "{:?}", s.share_error);
        assert!(s.share_qr.is_some());
        assert!(s.share_link.contains("://"));
        let sub_id = s
            .snapshot
            .subscriptions
            .iter()
            .find(|x| x.kind == SubKind::Remote)
            .unwrap()
            .id
            .clone();
        s.open_share_subscription(&sub_id);
        assert!(s.share_error.is_none());
        assert!(s.share_qr.is_some());
        assert!(s.share_link.starts_with("https://"));
        let local_id = s
            .snapshot
            .subscriptions
            .iter()
            .find(|x| x.kind == SubKind::Local)
            .unwrap()
            .id
            .clone();
        s.open_share_subscription(&local_id);
        assert!(s.share_error.is_some());
        assert!(s.share_qr.is_none());

        // Export formats for a single connection.
        s.open_export_profile(&pid);
        assert_eq!(s.dialog, Dialog::Export);
        assert_eq!(s.export_draft.format_idx, 0);
        assert!(s.export_draft.preview.contains("://"));
        s.set_export_format(1);
        let expected_b64 = bifrost_core::base64_encode_text(&bifrost_core::export_profile_links_text(
            s.snapshot.profile(&pid),
            false,
        ));
        assert_eq!(s.export_draft.preview, expected_b64);
        s.set_export_format(2);
        assert!(s.export_draft.preview.starts_with("v2rayn://"));
        s.set_export_format(3);
        assert!(s.export_draft.preview.contains("\"inbounds\""));
        assert!(s.export_draft.error.is_none());

        // Multi-profile full config export is rejected with a readable error.
        s.open_export_all();
        s.set_export_format(3);
        assert!(s.export_draft.error.is_some());

        // Demo file exports do not touch disk.
        let export_path = "/tmp/bifrost-demo-export-never-created.txt";
        let _ = std::fs::remove_file(export_path);
        s.open_export_profile(&pid);
        s.export_draft.path = TextEdit::new(export_path);
        s.export_to_file();
        assert!(!Path::new(export_path).exists());
        assert!(s.export_draft.error.is_none());

        // Backup dialog demo: local save is simulated; WebDAV settings save/check/upload/download.
        s.open_backup_dialog();
        assert_eq!(s.dialog, Dialog::Backup);
        assert!(s.backup_path.text.contains("backups"));
        let backup_path = "/tmp/bifrost-demo-backup-never-created.json";
        let _ = std::fs::remove_file(backup_path);
        s.local_backup_to_path(Some(backup_path));
        assert!(!Path::new(backup_path).exists());
        assert!(s.backup_status.as_deref().unwrap_or("").contains("demo"));
        assert!(s.backup_error.is_none());

        s.webdav_url = TextEdit::new(" https://dav.example.net/remote ");
        s.webdav_user = TextEdit::new(" demo ");
        s.webdav_pass = TextEdit::new("demo-password");
        s.webdav_dir = TextEdit::new(" /custom/dir/ ");
        assert!(s.save_webdav_settings());
        let wd = &s.snapshot.settings.webdav;
        assert_eq!(wd.url, "https://dav.example.net/remote");
        assert_eq!(wd.username, "demo");
        assert_eq!(wd.password, "demo-password");
        assert_eq!(wd.directory, "custom/dir");
        s.webdav_check();
        assert!(s.webdav_status.as_deref().unwrap_or("").contains("Connection OK"));
        assert!(s.webdav_error.is_none());
        s.webdav_upload_backup();
        assert!(s.webdav_status.as_deref().unwrap_or("").contains("uploaded"));
        s.webdav_download_restore();
        assert!(s.webdav_status.as_deref().unwrap_or("").contains("Downloaded"));

        s.webdav_url = TextEdit::new("ftp://bad.example");
        assert!(!s.save_webdav_settings());
        assert!(s.webdav_error.is_some());

        // Reset confirmation clears data and restores defaults.
        s.open_confirm_reset();
        assert_eq!(s.dialog, Dialog::ConfirmReset);
        s.confirm_reset();
        assert_eq!(s.dialog, Dialog::None);
        assert!(s.snapshot.profiles.is_empty());
        assert!(s.snapshot.subscriptions.is_empty());
        assert_eq!(s.snapshot.settings.mixed_port, 20808);
    }

    #[test]
    fn ui_logging_clash_shortcuts_updates_and_settings_310() {
        let mut s = State::new();
        s.demo = true;
        s.load_demo_data(true);

        // ---- Log viewer: regex filter, invalid regex fallback, core source, clear ----
        s.open_logs();
        assert_eq!(s.dialog, Dialog::Logs);
        s.log_filter = TextEdit::new("error|warning");
        let (lines, warn) = s.filtered_log_lines();
        assert!(warn.is_none());
        assert_eq!(lines.len(), 2);
        s.log_filter = TextEdit::new("[10:00");
        let (fallback, warn) = s.filtered_log_lines();
        assert!(warn.is_some());
        assert!(!fallback.is_empty());
        s.log_filter = TextEdit::new("");
        s.log_source_core = true;
        let (core_lines, _) = s.filtered_log_lines();
        assert!(core_lines.iter().any(|l| l.contains("WARN")));
        s.log_paused = true;
        s.log_auto_refresh = false;
        s.refresh_logs_now();
        s.clear_logs_action();
        assert!(s.snapshot.logs.is_empty());
        assert!(s.snapshot.core_log.is_empty());
        let (empty, _) = s.filtered_log_lines();
        assert!(empty.is_empty());

        // ---- Live Clash views in demo ----
        s.open_clash();
        assert_eq!(s.dialog, Dialog::Clash);
        assert!(!s.snapshot.clash_connections.is_empty());
        assert!(!s.snapshot.clash_proxies.is_empty());
        let n_conns = s.snapshot.clash_connections.len();
        let first_id = s.snapshot.clash_connections[0].id.clone();
        s.close_clash_connection_action(&first_id);
        assert_eq!(s.snapshot.clash_connections.len(), n_conns - 1);
        s.set_clash_sort(2); // traffic
        assert_eq!(s.snapshot.settings.clash.sort, "traffic");
        s.set_clash_connections_interval(2000);
        assert_eq!(s.snapshot.settings.clash.connections_interval_ms, 2000);
        s.set_clash_proxies_interval(5000);
        assert_eq!(s.snapshot.settings.clash.proxies_interval_ms, 5000);
        let group = s.snapshot.clash_proxies[0].name.clone();
        let target = s.snapshot.clash_proxies[0]
            .members
            .iter()
            .find(|m| !m.now)
            .map(|m| m.name.clone())
            .unwrap();
        s.switch_clash_member(&group, &target);
        assert_eq!(s.snapshot.clash_proxies[0].now, target);
        s.clash_mixin = TextEdit::new("[1,2]");
        assert!(!s.save_clash_mixin());
        assert!(s.clash_error.is_some());
        s.clash_mixin = TextEdit::new(r#"{"log":{"timestamp":true}}"#);
        assert!(s.save_clash_mixin());
        assert_eq!(
            s.snapshot.settings.clash.mixin_json.as_deref(),
            Some(r#"{"log":{"timestamp":true}}"#)
        );
        s.close_all_clash_connections_action();
        assert!(s.snapshot.clash_connections.is_empty());
        s.load_demo_data(false);
        s.open_clash();
        assert!(s.snapshot.clash_connections.is_empty());

        // ---- Shortcut matching, editing, conflicts, reset ----
        s.load_demo_data(true);
        let ev = rune::KeyEvent {
            key: rune::Key::Command('e'),
            mods: rune::Mods::CMD,
        };
        assert_eq!(
            s.match_in_app_hotkey(&ev).map(|a| a.id),
            Some("multi_test")
        );
        s.snapshot.settings.hotkeys.in_app_enabled = false;
        assert!(s.match_in_app_hotkey(&ev).is_none());
        s.snapshot.settings.hotkeys.in_app_enabled = true;

        s.open_shortcuts();
        assert_eq!(s.dialog, Dialog::Shortcuts);
        assert_eq!(s.shortcut_drafts.len(), HOTKEY_ACTIONS.len());
        // Invalid binding is rejected with an inline error.
        let idx = s
            .shortcut_drafts
            .iter()
            .position(|(id, _)| id == "multi_test")
            .unwrap();
        s.shortcut_drafts[idx].1 = TextEdit::new("not a chord");
        assert!(!s.save_shortcuts());
        assert!(s.shortcuts_error.is_some());
        // Conflict with search (Mod+F) is rejected.
        s.shortcut_drafts[idx].1 = TextEdit::new("Mod+F");
        assert!(!s.save_shortcuts());
        assert!(s.shortcuts_error.as_deref().unwrap_or("").contains("Conflicting"));
        // Valid custom binding saves; empty disables.
        s.shortcut_drafts[idx].1 = TextEdit::new("Alt+M");
        let search_idx = s
            .shortcut_drafts
            .iter()
            .position(|(id, _)| id == "search")
            .unwrap();
        s.shortcut_drafts[search_idx].1 = TextEdit::new("");
        s.shortcuts_global = true;
        assert!(s.save_shortcuts());
        assert_eq!(
            s.snapshot.settings.hotkeys.bindings.get("multi_test").map(String::as_str),
            Some("Alt+M")
        );
        assert_eq!(
            s.snapshot.settings.hotkeys.bindings.get("search").map(String::as_str),
            Some("")
        );
        assert!(s.snapshot.settings.hotkeys.global_enabled);
        let alt_m = rune::KeyEvent {
            key: rune::Key::Text("m".into()),
            mods: rune::Mods {
                alt: true,
                ..rune::Mods::NONE
            },
        };
        assert_eq!(s.match_in_app_hotkey(&alt_m).map(|a| a.id), Some("multi_test"));
        s.reset_shortcut_drafts();
        assert_eq!(s.shortcut_drafts[idx].1.text, "Ctrl+E");

        // ---- Updates dialog demo interactions ----
        s.open_updates();
        assert_eq!(s.dialog, Dialog::Updates);
        assert!(s.updates_app_status.is_some());
        s.updates_app_url = TextEdit::new("ftp://bad");
        assert!(!s.save_updates_settings());
        assert!(s.updates_error.is_some());
        s.updates_app_url = TextEdit::new("https://api.github.com/repos/example/bifrost/releases/latest");
        s.updates_prerelease = true;
        s.updates_use_proxy = true;
        assert!(s.save_updates_settings());
        assert!(s.snapshot.settings.updates.include_prerelease);
        assert!(s.snapshot.settings.updates.use_proxy);
        s.check_app_update_now();
        s.check_core_update_now(CoreKind::SingBox);
        assert!(s.updates_core.get("sing-box").unwrap().asset.is_some());
        s.download_core_update_now(CoreKind::SingBox);
        assert!(s.updates_core.get("sing-box").unwrap().downloaded.is_some());
        s.install_core_update_now(CoreKind::SingBox);
        assert!(s
            .updates_core
            .get("sing-box")
            .unwrap()
            .status
            .as_deref()
            .unwrap_or("")
            .contains("Installed"));
        let before_geo = s.snapshot.settings.routing.last_geo_update;
        s.update_geo_now();
        assert!(s.snapshot.settings.routing.last_geo_update.is_some());
        assert_ne!(s.snapshot.settings.routing.last_geo_update, before_geo);

        // ---- Settings validation for 3.10 drafts ----
        s.open_settings();
        s.s_clash_conn_ms = TextEdit::new("10");
        assert!(!s.submit_settings());
        assert!(s.s_errors.clash_intervals.is_some());
        s.s_clash_conn_ms = TextEdit::new("1500");
        s.s_clash_proxy_ms = TextEdit::new("4000");
        s.s_clash_mixin = TextEdit::new("[1,2]");
        assert!(!s.submit_settings());
        assert!(s.s_errors.mixin.is_some());
        s.s_clash_mixin = TextEdit::new(r#"{"log":{"timestamp":true}}"#);
        s.s_ui_accent = "violet".into();
        s.s_ui_font_idx = 1;
        s.s_ui_scale_idx = 2;
        s.s_ui_language_idx = 1;
        s.s_ui_double_click = false;
        s.s_log_level = "info".into();
        s.s_log_to_file = false;
        assert!(s.submit_settings());
        let st = &s.snapshot.settings;
        assert_eq!(st.ui.accent, "violet");
        assert_eq!(st.ui.font_family, "IBM Plex Mono");
        assert_eq!(st.ui.font_scale_percent, 110);
        assert_eq!(st.ui.language, "zh-CN");
        assert!(!st.view.double_click_activate);
        assert_eq!(st.log.level, "info");
        assert!(!st.log.to_file);
        assert_eq!(st.clash.connections_interval_ms, 1500);
        assert_eq!(st.clash.proxies_interval_ms, 4000);
        assert_eq!(st.clash.mixin_json.as_deref(), Some(r#"{"log":{"timestamp":true}}"#));

        // View dialog toggle updates the persisted setting.
        s.set_view_flag("double_click", true);
        assert!(s.snapshot.settings.view.double_click_activate);
    }

}
