//! The UI's only handle: a non-blocking, thread-safe backend around
//! `PersistedState`, subscription fetching, the engine and latency tests.
//!
//! All commands return immediately. State mutations happen under a short-held
//! mutex, every rebuild bumps `revision` and calls the wake callback *after*
//! releasing locks, persistence runs on a dedicated saver thread and all
//! process/network/filesystem-heavy work happens on worker threads.

use crate::config::{
    PoolOptions, SingleOptions, build_custom_runtime_config, build_singbox_pool_with_settings,
    build_singbox_single_with_settings, build_xray_config_with_settings, is_connectable_with,
    pre_resolve_server_domain, profile_from_custom_config, resolve_profile_core,
    sing_box_supported,
};
use crate::engine::{
    self, ConnectionRecord, CoreAvailability, CoreKind, Engine, EngineEvent, ProxyGroup,
    RealTestOptions, Traffic, find_core,
};
use crate::model::{
    CoreChoice, IpInfo, Notice, NoticeKind, PersistedState, PolicyGroup, PolicyGroupKind, Profile,
    ProfileStats, Protocol, RoutingSettings, Settings, SubKind,
    Subscription, SubscriptionEdit, TlsMode, TransportOverrides, WebDavSettings, now_unix,
    parse_subscription_url_list, stable_id,
};
use crate::profiles::{
    DedupeOutcome, ReorderAction, compile_remarks_filter, dedupe_profiles, move_profile_before,
    prepare_manual_profile, profile_is_insecure, reorder_profiles, sort_profiles_by_delay,
    sort_profiles_by_delay_in_groups,
};
use crate::routing::parse_rules_text;
use crate::store::{load_state, save_state};
use crate::subscription::{
    FetchedSubscription, SubFetchOptions, fetch_subscription_with_options,
    parse_extra_headers_json, parse_subscription_body, validate_subscription_url,
};
use crate::v2rayn::import_to_state;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Callback used to tell the UI that a new snapshot is available.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// Result of writing a local backup file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupExportInfo {
    pub bytes: usize,
    pub summary: crate::backup::BackupSummary,
}

// ---------------------------------------------------------------------------
// Public snapshot types

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum EngineStatus {
    #[default]
    Stopped,
    Starting {
        core: CoreKind,
        profile: Option<String>,
    },
    Running {
        core: CoreKind,
        since: i64,
    },
    Failed {
        message: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DelayState {
    Testing,
    Ok { ms: u32, real: bool },
    Failed { message: String, real: bool },
}

/// Download speed-test result stored per profile alongside latency results.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpeedState {
    Testing,
    Ok {
        bytes_per_sec: u64,
        bytes: u64,
        elapsed_ms: u64,
    },
    Failed {
        message: String,
    },
}

/// UDP delay-test result stored per profile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UdpState {
    Testing,
    Ok { ms: u32 },
    Failed { message: String },
}

/// Options for a bulk subscription update. `None` fields inherit the persisted
/// subscription workflow settings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SubscriptionRefreshOptions {
    /// `Some(true)` forces the running local mixed proxy, `Some(false)` forces direct,
    /// `None` honours `Settings.sub_update_use_proxy`.
    pub use_proxy: Option<bool>,
    /// Explicit group/subscription ids; `None`/empty honours
    /// `Settings.sub_update_selected_groups` (which itself empty means all enabled).
    pub group_ids: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Busy {
    pub refreshing_subs: HashSet<String>,
    pub real_testing: bool,
    pub tcp_testing: bool,
    pub speed_testing: bool,
    pub udp_testing: bool,
    pub importing: bool,
    pub ip_lookup: HashSet<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub subscriptions: Vec<Subscription>,
    pub profiles: Vec<Profile>,
    pub settings: Settings,
    pub active_id: Option<String>,
    pub selected_id: Option<String>,
    pub engine: EngineStatus,
    pub traffic: Traffic,
    pub delays: HashMap<String, DelayState>,
    pub speeds: HashMap<String, SpeedState>,
    pub udp_delays: HashMap<String, UdpState>,
    pub busy: Busy,
    pub notices: Vec<Notice>,
    pub logs: Vec<String>,
    pub core_log: String,
    pub cores: CoreAvailability,
    pub policy_groups: Vec<PolicyGroup>,
    pub stats: BTreeMap<String, ProfileStats>,
    pub profile_speeds: HashMap<String, (u64, u64)>,
    pub ip_info: HashMap<String, IpInfo>,
    /// Live active connections from the Clash API `/connections` (sing-box pool).
    pub clash_connections: Vec<ConnectionRecord>,
    /// Proxy groups from the Clash API `/proxies` (sing-box pool).
    pub clash_proxies: Vec<ProxyGroup>,
    /// Last Clash API error or unsupported message, if any.
    pub clash_error: Option<String>,
    pub revision: u64,
}

impl Snapshot {
    pub fn profile(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    pub fn connected(&self) -> bool {
        matches!(&self.engine, EngineStatus::Running { .. })
    }

    pub fn engine_core(&self) -> Option<CoreKind> {
        match &self.engine {
            EngineStatus::Running { core, .. } | EngineStatus::Starting { core, .. } => Some(*core),
            _ => None,
        }
    }

    pub fn count_for_sub(&self, sub_id: &str) -> usize {
        self.profiles
            .iter()
            .filter(|p| p.sub_id.as_deref() == Some(sub_id))
            .count()
    }

    pub fn unassigned_count(&self) -> usize {
        self.profiles.iter().filter(|p| p.sub_id.is_none()).count()
    }

    pub fn policy_group(&self, id: &str) -> Option<&PolicyGroup> {
        self.policy_groups.iter().find(|g| g.id == id)
    }

    /// `host:port` of the local mixed proxy (always `127.0.0.1`).
    pub fn mixed_addr(&self) -> String {
        format!("127.0.0.1:{}", self.settings.mixed_port)
    }
}

// ---------------------------------------------------------------------------
// Internal state

struct Ctx {
    subscriptions: Vec<Subscription>,
    profiles: Vec<Profile>,
    policy_groups: Vec<PolicyGroup>,
    settings: Settings,
    active_id: Option<String>,
    selected_id: Option<String>,
    engine: EngineStatus,
    traffic: Traffic,
    delays: HashMap<String, DelayState>,
    speeds: HashMap<String, SpeedState>,
    udp_delays: HashMap<String, UdpState>,
    stats: BTreeMap<String, ProfileStats>,
    profile_speeds: HashMap<String, (u64, u64)>,
    ip_info: HashMap<String, IpInfo>,
    busy_ip_lookup: HashSet<String>,
    stats_dirty: bool,
    notices: Vec<Notice>,
    next_notice_id: u64,
    logs: Vec<String>,
    core_log: String,
    clash_connections: Vec<ConnectionRecord>,
    clash_proxies: Vec<ProxyGroup>,
    clash_error: Option<String>,
    busy_refresh: HashSet<String>,
    busy_real: usize,
    busy_tcp: usize,
    busy_speed: usize,
    busy_udp: usize,
    busy_importing: usize,
    cores: CoreAvailability,
    revision: u64,
    snapshot: Snapshot,
}

impl Ctx {
    fn new(state: PersistedState, cores: CoreAvailability) -> Self {
        let mut subscriptions = state.subscriptions;
        subscriptions.sort_by_key(|s| s.sort);
        let mut ctx = Self {
            subscriptions,
            profiles: state.profiles,
            policy_groups: state.policy_groups,
            settings: state.settings,
            active_id: state.active_id,
            selected_id: state.selected_id,
            engine: EngineStatus::Stopped,
            traffic: Traffic::default(),
            delays: HashMap::new(),
            speeds: HashMap::new(),
            udp_delays: HashMap::new(),
            stats: state.stats,
            profile_speeds: HashMap::new(),
            ip_info: HashMap::new(),
            busy_ip_lookup: HashSet::new(),
            stats_dirty: false,
            notices: Vec::new(),
            next_notice_id: 0,
            logs: Vec::new(),
            core_log: String::new(),
            clash_connections: Vec::new(),
            clash_proxies: Vec::new(),
            clash_error: None,
            busy_refresh: HashSet::new(),
            busy_real: 0,
            busy_tcp: 0,
            busy_speed: 0,
            busy_udp: 0,
            busy_importing: 0,
            cores,
            revision: 0,
            snapshot: Snapshot::default(),
        };
        ctx.rebuild_snapshot(false);
        ctx
    }

    fn persisted(&self) -> PersistedState {
        PersistedState {
            version: 1,
            subscriptions: self.subscriptions.clone(),
            profiles: self.profiles.clone(),
            settings: self.settings.clone(),
            active_id: self.active_id.clone(),
            selected_id: self.selected_id.clone(),
            policy_groups: self.policy_groups.clone(),
            stats: self.stats.clone(),
        }
    }

    fn rebuild_snapshot(&mut self, bump: bool) {
        if bump {
            self.revision = self.revision.saturating_add(1);
        }
        self.snapshot = Snapshot {
            subscriptions: self.subscriptions.clone(),
            profiles: self.profiles.clone(),
            settings: self.settings.clone(),
            active_id: self.active_id.clone(),
            selected_id: self.selected_id.clone(),
            engine: self.engine.clone(),
            traffic: self.traffic,
            delays: self.delays.clone(),
            speeds: self.speeds.clone(),
            udp_delays: self.udp_delays.clone(),
            busy: Busy {
                refreshing_subs: self.busy_refresh.clone(),
                real_testing: self.busy_real > 0,
                tcp_testing: self.busy_tcp > 0,
                speed_testing: self.busy_speed > 0,
                udp_testing: self.busy_udp > 0,
                importing: self.busy_importing > 0,
                ip_lookup: self.busy_ip_lookup.clone(),
            },
            notices: self.notices.clone(),
            logs: self.logs.clone(),
            core_log: self.core_log.clone(),
            cores: self.cores.clone(),
            policy_groups: self.policy_groups.clone(),
            stats: self.stats.clone(),
            profile_speeds: self.profile_speeds.clone(),
            ip_info: self.ip_info.clone(),
            clash_connections: self.clash_connections.clone(),
            clash_proxies: self.clash_proxies.clone(),
            clash_error: self.clash_error.clone(),
            revision: self.revision,
        };
    }

    fn rebuild(&mut self) {
        self.rebuild_snapshot(true);
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn short(s: &str, max: usize) -> String {
    let t = s.trim().replace(['\n', '\r'], " ");
    if t.chars().count() <= max {
        return t;
    }
    let cut: String = t.chars().take(max.saturating_sub(1)).collect();
    format!("{cut}…")
}

fn push_notice(ctx: &mut Ctx, kind: NoticeKind, text: impl Into<String>) {
    ctx.next_notice_id = ctx.next_notice_id.saturating_add(1);
    let id = ctx.next_notice_id;
    ctx.notices.push(Notice {
        id,
        kind,
        text: text.into(),
    });
    const MAX_NOTICES: usize = 12;
    if ctx.notices.len() > MAX_NOTICES {
        let drop_n = ctx.notices.len() - MAX_NOTICES;
        ctx.notices.drain(0..drop_n);
    }
}

fn fmt_hms(unix: i64) -> String {
    let secs = unix.rem_euclid(86_400);
    format!(
        "{:02}:{:02}:{:02}",
        secs / 3600,
        (secs % 3600) / 60,
        secs % 60
    )
}

fn push_log(ctx: &mut Ctx, line: impl AsRef<str>) {
    let stamp = fmt_hms(now_unix());
    ctx.logs.push(format!("[{stamp}] {}", line.as_ref()));
    const MAX_LOGS: usize = 200;
    if ctx.logs.len() > MAX_LOGS {
        let drop_n = ctx.logs.len() - MAX_LOGS;
        ctx.logs.drain(0..drop_n);
    }
}

fn find_or_create_local_group(ctx: &mut Ctx, name: &str) -> String {
    if let Some(sub) = ctx
        .subscriptions
        .iter()
        .find(|s| s.kind == SubKind::Local && s.name == name)
    {
        return sub.id.clone();
    }
    let base = stable_id("s", &format!("local:{name}"));
    let mut id = base.clone();
    let mut n = 2usize;
    while ctx.subscriptions.iter().any(|s| s.id == id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    let sort = ctx
        .subscriptions
        .iter()
        .map(|s| s.sort)
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    let mut sub = Subscription::local(name);
    sub.id = id.clone();
    sub.sort = sort;
    ctx.subscriptions.push(sub);
    id
}

fn remove_profiles_from_ctx(ctx: &mut Ctx, ids: &HashSet<String>) -> (usize, bool) {
    let before = ctx.profiles.len();
    let removed_ids: HashSet<String> = ctx
        .profiles
        .iter()
        .filter(|p| ids.contains(p.id.as_str()))
        .map(|p| p.id.clone())
        .collect();
    ctx.profiles.retain(|p| !ids.contains(p.id.as_str()));
    let removed = before.saturating_sub(ctx.profiles.len());
    if removed == 0 {
        return (0, false);
    }
    for id in &removed_ids {
        ctx.delays.remove(id);
        ctx.speeds.remove(id);
        ctx.udp_delays.remove(id);
        ctx.stats.remove(id);
        ctx.profile_speeds.remove(id);
        ctx.ip_info.remove(id);
    }
    if let Some(sel) = ctx.selected_id.clone()
        && removed_ids.contains(&sel)
    {
        ctx.selected_id = None;
    }
    let mut active_removed = false;
    if let Some(active) = ctx.active_id.clone()
        && removed_ids.contains(&active)
    {
        ctx.active_id = None;
        ctx.engine = EngineStatus::Stopped;
        ctx.traffic = Traffic::default();
                        ctx.clash_connections.clear();
                        ctx.clash_proxies.clear();
        ctx.profile_speeds.clear();
        active_removed = true;
    }
    (removed, active_removed)
}

fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_string()))
        .filter(|h| !h.trim().is_empty())
        .unwrap_or_else(|| "Subscription".to_string())
}

fn is_http_url(raw: &str) -> bool {
    matches!(
        url::Url::parse(raw),
        Ok(u) if matches!(u.scheme(), "http" | "https") && u.host_str().is_some()
    )
}

fn sanitize_settings(mut s: Settings) -> Settings {
    let defaults = Settings::default();
    if s.mixed_port == 0 {
        s.mixed_port = 20808;
    }
    if s.api_port == 0 {
        s.api_port = 20809;
    }
    if s.mixed_port == s.api_port {
        s.api_port = if s.mixed_port == 20809 { 20810 } else { 20809 };
        if s.api_port == s.mixed_port {
            s.api_port = s.mixed_port.wrapping_add(1).max(1);
        }
    }
    s.test_timeout_ms = s.test_timeout_ms.clamp(500, 60_000);
    s.sing_box_path = s.sing_box_path.trim().to_string();
    s.xray_path = s.xray_path.trim().to_string();
    s.test_url = s.test_url.trim().to_string();
    if s.test_url.is_empty() {
        s.test_url = defaults.test_url.clone();
    }
    // ---- 3.7 testing & measurement settings -----------------------------
    s.speed_test_url = s.speed_test_url.trim().to_string();
    if !is_http_url(&s.speed_test_url) {
        s.speed_test_url = defaults.speed_test_url.clone();
    }
    if s.speed_test_timeout_ms == 0 {
        s.speed_test_timeout_ms = defaults.speed_test_timeout_ms;
    }
    s.speed_test_timeout_ms = s.speed_test_timeout_ms.clamp(500, 60_000);
    if s.speed_test_page_size_kb == 0 {
        s.speed_test_page_size_kb = defaults.speed_test_page_size_kb;
    }
    s.speed_test_page_size_kb = s.speed_test_page_size_kb.clamp(1, 65_536);
    s.speed_ping_test_url = s.speed_ping_test_url.trim().to_string();
    if !s.speed_ping_test_url.is_empty() && !is_http_url(&s.speed_ping_test_url) {
        s.speed_ping_test_url.clear();
    }
    s.udp_test_target = s.udp_test_target.trim().to_string();
    if crate::measure::parse_udp_target(&s.udp_test_target).is_err() {
        s.udp_test_target = defaults.udp_test_target.clone();
    }
    if s.mixed_concurrency_count == 0 {
        s.mixed_concurrency_count = defaults.mixed_concurrency_count;
    }
    s.mixed_concurrency_count = s.mixed_concurrency_count.clamp(1, 128);
    if s.real_test_concurrency == 0 {
        s.real_test_concurrency = defaults.real_test_concurrency;
    }
    s.real_test_concurrency = s.real_test_concurrency.clamp(1, 128);
    if s.tcp_test_concurrency == 0 {
        s.tcp_test_concurrency = defaults.tcp_test_concurrency;
    }
    s.tcp_test_concurrency = s.tcp_test_concurrency.clamp(1, 128);
    s.test_preset = s.test_preset.trim().to_ascii_lowercase();
    if !matches!(
        s.test_preset.as_str(),
        "fast" | "balanced" | "thorough" | "custom"
    ) {
        s.test_preset = defaults.test_preset.clone();
    }
    s.sub_user_agent = s.sub_user_agent.trim().to_string();
    if s.sub_user_agent.is_empty() {
        s.sub_user_agent = Settings::default().sub_user_agent;
    }
    // ---- 3.8 subscription workflow / conversion settings ----------------
    s.sub_convert_url = s.sub_convert_url.trim().to_string();
    if crate::subscription::validate_convert_service_url(&s.sub_convert_url).is_err() {
        s.sub_convert_url.clear();
    }
    let mut selected_groups: Vec<String> = Vec::new();
    for id in s.sub_update_selected_groups {
        let id = id.trim().to_string();
        if !id.is_empty() && !selected_groups.contains(&id) {
            selected_groups.push(id);
        }
    }
    s.sub_update_selected_groups = selected_groups;
    s.core_map = s
        .core_map
        .into_iter()
        .filter_map(|(k, v)| {
            let key = k.trim().to_ascii_lowercase();
            (!key.is_empty() && !v.is_auto()).then_some((key, v))
        })
        .collect();
    s.sing_box_template = s
        .sing_box_template
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());
    s.xray_template = s
        .xray_template
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());

    // ---- transport / connection tuning sanitization ---------------------
    if s.mux.xray_concurrency == 0 {
        s.mux.xray_concurrency = defaults.mux.xray_concurrency;
    }
    s.mux.xray_concurrency = s.mux.xray_concurrency.clamp(1, 1024);
    s.mux.xray_xudp_concurrency = s.mux.xray_xudp_concurrency.clamp(-1, 1024);
    s.mux.xray_xudp_proxy_udp443 = match s.mux.xray_xudp_proxy_udp443.trim().to_ascii_lowercase().as_str() {
        "allow" => "allow".to_string(),
        "skip" => "skip".to_string(),
        _ => "reject".to_string(),
    };
    s.mux.singbox_protocol = match s.mux.singbox_protocol.trim().to_ascii_lowercase().as_str() {
        "h2mux" => "h2mux".to_string(),
        "yamux" => "yamux".to_string(),
        _ => "smux".to_string(),
    };
    if s.mux.singbox_max_connections == 0 {
        s.mux.singbox_max_connections = defaults.mux.singbox_max_connections;
    }
    s.mux.singbox_max_connections = s.mux.singbox_max_connections.clamp(1, 1024);

    s.fragment.packets = s.fragment.packets.trim().to_ascii_lowercase();
    if s.fragment.packets.is_empty() {
        s.fragment.packets = defaults.fragment.packets.clone();
    }
    s.fragment.lengths = s.fragment.lengths.trim().to_string();
    if s.fragment.lengths.is_empty() {
        s.fragment.lengths = defaults.fragment.lengths.clone();
    }
    s.fragment.delays = s.fragment.delays.trim().to_string();
    if s.fragment.delays.is_empty() {
        s.fragment.delays = defaults.fragment.delays.clone();
    }
    s.fragment.max_split = s.fragment.max_split.trim().to_string();
    if s.fragment.max_split.is_empty() {
        s.fragment.max_split = defaults.fragment.max_split.clone();
    }

    if s.kcp.mtu < 21 {
        s.kcp.mtu = defaults.kcp.mtu;
    }
    s.kcp.mtu = s.kcp.mtu.clamp(21, 65_535);
    if s.kcp.tti == 0 {
        s.kcp.tti = defaults.kcp.tti;
    }
    s.kcp.tti = s.kcp.tti.clamp(10, 1000);
    s.kcp.uplink_capacity = s.kcp.uplink_capacity.min(100_000);
    s.kcp.downlink_capacity = s.kcp.downlink_capacity.min(100_000);
    if s.kcp.cwnd_multiplier == 0 {
        s.kcp.cwnd_multiplier = defaults.kcp.cwnd_multiplier;
    }
    s.kcp.cwnd_multiplier = s.kcp.cwnd_multiplier.clamp(1, 1000);
    if s.kcp.max_sending_window == 0 {
        s.kcp.max_sending_window = defaults.kcp.max_sending_window;
    }
    s.kcp.max_sending_window = s.kcp.max_sending_window.max(s.kcp.mtu);

    if s.grpc.idle_timeout == 0 {
        s.grpc.idle_timeout = defaults.grpc.idle_timeout;
    }
    s.grpc.idle_timeout = s.grpc.idle_timeout.clamp(1, 86_400);
    if s.grpc.health_check_timeout == 0 {
        s.grpc.health_check_timeout = defaults.grpc.health_check_timeout;
    }
    s.grpc.health_check_timeout = s.grpc.health_check_timeout.clamp(1, 86_400);
    s.grpc.initial_windows_size = s.grpc.initial_windows_size.min(16_777_216);

    if s.happy_eyeballs.try_delay_ms == 0 {
        s.happy_eyeballs.try_delay_ms = defaults.happy_eyeballs.try_delay_ms;
    }
    s.happy_eyeballs.try_delay_ms = s.happy_eyeballs.try_delay_ms.clamp(1, 10_000);
    if s.happy_eyeballs.interleave == 0 {
        s.happy_eyeballs.interleave = defaults.happy_eyeballs.interleave;
    }
    s.happy_eyeballs.interleave = s.happy_eyeballs.interleave.clamp(1, 64);
    if s.happy_eyeballs.max_concurrent_try == 0 {
        s.happy_eyeballs.max_concurrent_try = defaults.happy_eyeballs.max_concurrent_try;
    }
    s.happy_eyeballs.max_concurrent_try = s.happy_eyeballs.max_concurrent_try.clamp(1, 64);

    s.hysteria.up_mbps = s.hysteria.up_mbps.min(100_000);
    s.hysteria.down_mbps = s.hysteria.down_mbps.min(100_000);
    if s.hysteria.hop_interval_secs < 5 {
        s.hysteria.hop_interval_secs = defaults.hysteria.hop_interval_secs;
    }

    s.default_fingerprint = s.default_fingerprint.trim().to_string();
    if s.default_fingerprint.is_empty() {
        s.default_fingerprint = defaults.default_fingerprint.clone();
    }
    s.default_user_agent = s.default_user_agent.trim().to_string();
    if s.default_user_agent.is_empty() {
        s.default_user_agent = defaults.default_user_agent.clone();
    }
    s.send_through = s.send_through.trim().to_string();
    if !s.send_through.is_empty() && s.send_through.parse::<std::net::Ipv4Addr>().is_err() {
        s.send_through.clear();
    }
    s.bind_interface = s.bind_interface.trim().to_string();

    let mut override_types: Vec<String> = Vec::new();
    for item in s.sniffing.dest_override {
        let v = item.trim().to_ascii_lowercase();
        if matches!(v.as_str(), "http" | "tls" | "quic" | "fakedns") && !override_types.contains(&v) {
            override_types.push(v);
        }
    }
    s.sniffing.dest_override = override_types;

    // ---- routing rules / geo sources / extra inbound ports ---------------
    crate::routing::sanitize_routing(&mut s.routing, &[s.mixed_port, s.api_port]);
    crate::dns::sanitize_dns(&mut s.dns);
    crate::tun::sanitize_tun(&mut s.tun);
    crate::system_proxy::sanitize_settings(&mut s.system_proxy_settings);
    s.view.frozen_columns = s.view.frozen_columns.min(4);
    s.view.window_width = s
        .view
        .window_width
        .filter(|w| (980..=7680).contains(w));
    s.view.window_height = s
        .view
        .window_height
        .filter(|h| (640..=4320).contains(h));
    s.ip_api_url = s.ip_api_url.trim().to_string();
    if !s.ip_api_url.is_empty()
        && !matches!(
            url::Url::parse(&s.ip_api_url),
            Ok(u) if matches!(u.scheme(), "http" | "https") && u.host_str().is_some()
        )
    {
        s.ip_api_url = Settings::default().ip_api_url;
    }
    // ---- 3.9 WebDAV backup settings --------------------------------------
    s.webdav.url = s.webdav.url.trim().to_string();
    s.webdav.username = s.webdav.username.trim().to_string();
    s.webdav.directory = crate::webdav::normalize_directory(&s.webdav.directory)
        .unwrap_or_else(|_| crate::webdav::DEFAULT_WEBDAV_DIR.to_string());
    // ---- 3.10 logging, UI, hotkeys, updates, Clash views -----------------
    s.log.level = crate::config::canonical_log_level(&s.log.level).to_string();
    let ui_defaults = crate::model::UiSettings::default();
    let accent = s.ui.accent.trim().to_ascii_lowercase();
    s.ui.accent = if crate::model::ACCENT_PRESETS.iter().any(|(id, _)| *id == accent) {
        accent
    } else {
        ui_defaults.accent.clone()
    };
    let font = s.ui.font_family.trim();
    s.ui.font_family = if crate::model::FONT_FAMILIES
        .iter()
        .any(|f| f.eq_ignore_ascii_case(font))
    {
        crate::model::FONT_FAMILIES
            .iter()
            .find(|f| f.eq_ignore_ascii_case(font))
            .map(|f| (*f).to_string())
            .unwrap_or(ui_defaults.font_family.clone())
    } else {
        ui_defaults.font_family.clone()
    };
    if s.ui.font_scale_percent == 0 {
        s.ui.font_scale_percent = ui_defaults.font_scale_percent;
    }
    s.ui.font_scale_percent = s.ui.font_scale_percent.clamp(85, 140);
    let lang = s.ui.language.trim();
    s.ui.language = if crate::model::LANGUAGES
        .iter()
        .any(|(id, _)| id.eq_ignore_ascii_case(lang))
    {
        crate::model::LANGUAGES
            .iter()
            .find(|(id, _)| id.eq_ignore_ascii_case(lang))
            .map(|(id, _)| (*id).to_string())
            .unwrap_or(ui_defaults.language.clone())
    } else {
        ui_defaults.language.clone()
    };
    crate::hotkeys::sanitize_hotkeys(&mut s.hotkeys);
    let upd_defaults = crate::model::UpdateSettings::default();
    for (field, default) in [
        (&mut s.updates.app_update_url, &upd_defaults.app_update_url),
        (&mut s.updates.sing_box_update_url, &upd_defaults.sing_box_update_url),
        (&mut s.updates.xray_update_url, &upd_defaults.xray_update_url),
    ] {
        *field = field.trim().to_string();
        if !field.is_empty() && !is_http_url(field) {
            *field = (*default).clone();
        }
    }
    let clash_defaults = crate::model::ClashSettings::default();
    if s.clash.connections_interval_ms == 0 {
        s.clash.connections_interval_ms = clash_defaults.connections_interval_ms;
    }
    s.clash.connections_interval_ms = s.clash.connections_interval_ms.clamp(250, 10_000);
    if s.clash.proxies_interval_ms == 0 {
        s.clash.proxies_interval_ms = clash_defaults.proxies_interval_ms;
    }
    s.clash.proxies_interval_ms = s.clash.proxies_interval_ms.clamp(500, 30_000);
    let sort = s.clash.sort.trim().to_ascii_lowercase();
    s.clash.sort = if matches!(sort.as_str(), "host" | "rule" | "traffic" | "chains" | "age") {
        sort
    } else {
        clash_defaults.sort.clone()
    };
    s.clash.mixin_json = s
        .clash
        .mixin_json
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty())
        .filter(|m| {
            serde_json::from_str::<serde_json::Value>(m)
                .map(|v| v.is_object())
                .unwrap_or(false)
        });
    s
}

// ---------------------------------------------------------------------------
// Saver thread

struct Saver {
    pending: Mutex<Option<PersistedState>>,
    cv: Condvar,
    stop: AtomicBool,
    handle: Mutex<Option<JoinHandle<()>>>,
}

impl Saver {
    fn new(dir: PathBuf) -> Arc<Self> {
        let saver = Arc::new(Self {
            pending: Mutex::new(None),
            cv: Condvar::new(),
            stop: AtomicBool::new(false),
            handle: Mutex::new(None),
        });
        let worker = saver.clone();
        if let Ok(handle) = thread::Builder::new()
            .name("bifrost-saver".into())
            .spawn(move || saver_loop(worker, dir))
        {
            *lock(&saver.handle) = Some(handle);
        }
        saver
    }

    fn enqueue(&self, state: PersistedState) {
        let mut pending = lock(&self.pending);
        *pending = Some(state);
        self.cv.notify_one();
    }

    fn shutdown(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.cv.notify_all();
        let handle = lock(&self.handle).take();
        if let Some(h) = handle {
            let _ = h.join();
        }
    }
}

fn saver_loop(saver: Arc<Saver>, dir: PathBuf) {
    loop {
        let next = {
            let mut pending = lock(&saver.pending);
            while pending.is_none() && !saver.stop.load(Ordering::SeqCst) {
                pending = saver.cv.wait(pending).unwrap_or_else(|e| e.into_inner());
            }
            pending.take()
        };
        match next {
            Some(state) => {
                let _ = save_state(&dir, &state);
            }
            None => {
                if saver.stop.load(Ordering::SeqCst) {
                    break;
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Inner

struct Inner {
    dir: PathBuf,
    wake: Wake,
    state: Mutex<Ctx>,
    engine: Mutex<Engine>,
    run_dir: PathBuf,
    saver: Arc<Saver>,
    shutdown: AtomicBool,
    system_proxy_applied: AtomicBool,
    proxy_warned: AtomicBool,
    sched_lock: Mutex<()>,
    sched_cv: Condvar,
    sched_running: AtomicBool,
    sched_handle: Mutex<Option<JoinHandle<()>>>,
    active_workers: Mutex<usize>,
    workers_cv: Condvar,
    last_stats_save: Mutex<Instant>,
}

struct WorkerToken {
    inner: Arc<Inner>,
}

impl Drop for WorkerToken {
    fn drop(&mut self) {
        let mut count = lock(&self.inner.active_workers);
        *count = count.saturating_sub(1);
        if *count == 0 {
            self.inner.workers_cv.notify_all();
        }
    }
}

fn spawn_tracked<F>(inner: &Arc<Inner>, f: F)
where
    F: FnOnce(Arc<Inner>) + Send + 'static,
{
    {
        let mut count = lock(&inner.active_workers);
        *count += 1;
    }
    let inner2 = inner.clone();
    let spawned = thread::Builder::new()
        .name("bifrost-worker".into())
        .spawn(move || {
            let _token = WorkerToken {
                inner: inner2.clone(),
            };
            f(inner2);
        });
    if spawned.is_err() {
        let mut count = lock(&inner.active_workers);
        *count = count.saturating_sub(1);
        if *count == 0 {
            inner.workers_cv.notify_all();
        }
    }
}

impl Inner {
    /// Mutate state under the lock, optionally persist, rebuild the snapshot,
    /// then call wake() after releasing the lock.
    fn update<F>(&self, persist: bool, f: F)
    where
        F: FnOnce(&mut Ctx),
    {
        {
            let mut ctx = lock(&self.state);
            f(&mut ctx);
            if persist {
                self.saver.enqueue(ctx.persisted());
                ctx.stats_dirty = false;
            }
            ctx.rebuild();
        }
        (self.wake)();
    }

    fn enqueue_save(&self, ctx: &Ctx) {
        self.saver.enqueue(ctx.persisted());
    }

    fn wake_now(&self) {
        (self.wake)();
    }

    fn set_system_proxy(&self, settings: &Settings, active: bool) {
        let detailed = &settings.system_proxy_settings;
        let want_set =
            crate::system_proxy::effective_action(detailed, active) == Some(true);
        if crate::system_proxy::is_disabled_by_env() {
            self.system_proxy_applied
                .store(active && want_set, Ordering::SeqCst);
            return;
        }
        match crate::system_proxy::apply_settings(detailed, settings.mixed_port, active) {
            Ok(()) => {
                self.system_proxy_applied
                    .store(active && want_set, Ordering::SeqCst);
                if active && want_set {
                    self.proxy_warned.store(false, Ordering::SeqCst);
                }
            }
            Err(e) => {
                if !active || !want_set {
                    self.system_proxy_applied.store(false, Ordering::SeqCst);
                }
                if !self.proxy_warned.swap(true, Ordering::SeqCst) {
                    self.update(false, |ctx| {
                        push_notice(
                            ctx,
                            NoticeKind::Warning,
                            format!(
                                "System proxy {} failed: {}",
                                if active && want_set { "enable" } else { "clear" },
                                short(&e, 140)
                            ),
                        );
                    });
                }
            }
        }
    }

    fn clear_proxy_if_applied(&self) {
        if self.system_proxy_applied.swap(false, Ordering::SeqCst) {
            let settings = lock(&self.state).settings.clone();
            let mut detailed = settings.system_proxy_settings.clone();
            detailed.mode = "clear".to_string();
            let _ = crate::system_proxy::apply_settings(&detailed, settings.mixed_port, false);
        }
    }

    // ---- mutations ------------------------------------------------------

    fn add_subscription(self: &Arc<Self>, url: String, name: Option<String>) {
        let urls = parse_subscription_url_list(&url);
        let valid = !urls.is_empty()
            && urls.iter().all(|u| validate_subscription_url(u).is_ok());
        if !valid {
            self.update(false, |ctx| {
                push_notice(
                    ctx,
                    NoticeKind::Error,
                    "Invalid subscription URL — use an http(s) URL with a host",
                );
            });
            return;
        }
        let primary_url = urls[0].clone();
        let extra_urls: Vec<String> = urls.into_iter().skip(1).collect();
        let name = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        let allow_rename = name.is_none();
        let default_name = host_of(&primary_url);
        let mut existing: Option<String> = None;
        self.update(true, |ctx| {
            if let Some(sub) = ctx.subscriptions.iter().find(|s| {
                s.kind == SubKind::Remote
                    && (s.url.trim() == primary_url
                        || s.all_urls().iter().any(|u| u == &primary_url))
            }) {
                existing = Some(sub.id.clone());
                push_notice(ctx, NoticeKind::Info, "Already added — refreshing");
                return;
            }
            let mut id = stable_id("s", &primary_url);
            let mut n = 2usize;
            while ctx.subscriptions.iter().any(|s| s.id == id) {
                id = format!("{}-{n}", stable_id("s", &primary_url));
                n += 1;
            }
            let sort = ctx
                .subscriptions
                .iter()
                .map(|s| s.sort)
                .max()
                .unwrap_or(0)
                .saturating_add(1);
            let sub = Subscription {
                id,
                name: name.clone().unwrap_or(default_name),
                url: primary_url.clone(),
                kind: SubKind::Remote,
                enabled: true,
                sort,
                extra_urls,
                ..Subscription::default()
            };
            ctx.subscriptions.push(sub);
        });
        if let Some(id) = existing {
            self.spawn_fetch(id, false);
        } else if let Some(id) = self.state_snapshot_sub_id(&primary_url) {
            self.spawn_fetch(id, allow_rename);
        }
    }

    fn state_snapshot_sub_id(&self, url: &str) -> Option<String> {
        lock(&self.state)
            .subscriptions
            .iter()
            .find(|s| {
                s.kind == SubKind::Remote
                    && (s.url.trim() == url || s.all_urls().iter().any(|u| u == url))
            })
            .map(|s| s.id.clone())
    }

    fn refresh_subscription(self: &Arc<Self>, id: &str) {
        self.refresh_subscription_with(id, None);
    }

    fn refresh_subscription_with(self: &Arc<Self>, id: &str, use_proxy: Option<bool>) {
        let mut spawn = false;
        self.update(false, |ctx| {
            let Some(sub) = ctx.subscriptions.iter().find(|s| s.id == id) else {
                push_notice(ctx, NoticeKind::Warning, "Subscription not found");
                return;
            };
            if sub.kind == SubKind::Local {
                push_notice(ctx, NoticeKind::Warning, "Local groups can't be refreshed");
                return;
            }
            if ctx.busy_refresh.contains(id) {
                return;
            }
            spawn = true;
        });
        if spawn {
            self.spawn_fetch_with(id.to_string(), false, use_proxy);
        }
    }

    fn refresh_all(self: &Arc<Self>, options: SubscriptionRefreshOptions) {
        let (ids, use_proxy) = {
            let ctx = lock(&self.state);
            let selected = match options.group_ids {
                Some(ids) if !ids.is_empty() => Some(ids),
                _ if !ctx.settings.sub_update_selected_groups.is_empty() => {
                    Some(ctx.settings.sub_update_selected_groups.clone())
                }
                _ => None,
            };
            let ids: Vec<String> = ctx
                .subscriptions
                .iter()
                .filter(|s| s.kind == SubKind::Remote && s.enabled)
                .filter(|s| selected.as_ref().is_none_or(|g| g.contains(&s.id)))
                .filter(|s| !ctx.busy_refresh.contains(&s.id))
                .map(|s| s.id.clone())
                .collect();
            let use_proxy = options
                .use_proxy
                .unwrap_or(ctx.settings.sub_update_use_proxy);
            (ids, use_proxy)
        };
        if ids.is_empty() {
            return;
        }
        spawn_tracked(self, move |inner| {
            for id in ids {
                if inner.shutdown.load(Ordering::SeqCst) {
                    break;
                }
                fetch_sub_blocking(&inner, &id, false, Some(use_proxy));
            }
        });
    }

    fn spawn_fetch(self: &Arc<Self>, id: String, allow_rename: bool) {
        self.spawn_fetch_with(id, allow_rename, None);
    }

    fn spawn_fetch_with(
        self: &Arc<Self>,
        id: String,
        allow_rename: bool,
        use_proxy: Option<bool>,
    ) {
        if self.shutdown.load(Ordering::SeqCst) {
            return;
        }
        spawn_tracked(self, move |inner| {
            fetch_sub_blocking(&inner, &id, allow_rename, use_proxy);
        });
    }

    fn update_subscription_settings(
        &self,
        id: &str,
        edit: SubscriptionEdit,
    ) -> Result<(), String> {
        let mut result: Result<(), String> = Ok(());
        self.update(true, |ctx| {
            let Some(idx) = ctx.subscriptions.iter().position(|s| s.id == id) else {
                result = Err("Subscription not found".to_string());
                return;
            };
            let is_local = ctx.subscriptions[idx].kind == SubKind::Local;
            let name = edit.name.trim().to_string();
            if name.is_empty() {
                result = Err("Subscription name can't be empty".to_string());
                return;
            }
            let mut urls = if is_local {
                Vec::new()
            } else {
                parse_subscription_url_list(&edit.urls)
            };
            if !is_local {
                if urls.is_empty() {
                    result = Err("Enter at least one subscription URL.".to_string());
                    return;
                }
                for u in &urls {
                    if let Err(e) = validate_subscription_url(u) {
                        result = Err(format!("Invalid subscription URL “{u}”: {e}"));
                        return;
                    }
                }
                if let Some(other) = ctx.subscriptions.iter().find(|s| {
                    s.id != id
                        && s.kind == SubKind::Remote
                        && urls.iter().any(|u| s.url.trim() == u || s.all_urls().contains(u))
                }) {
                    result = Err(format!(
                        "This URL is already used by subscription “{}”.",
                        other.name
                    ));
                    return;
                }
            }
            let convert_target =
                match crate::subscription::normalize_convert_target(&edit.convert_target) {
                    Ok(t) => t,
                    Err(e) => {
                        result = Err(e);
                        return;
                    }
                };
            if let Err(e) = parse_extra_headers_json(&edit.headers_json) {
                result = Err(format!("Invalid headers JSON: {e}"));
                return;
            }
            if let Err(e) = compile_remarks_filter(&edit.filter) {
                result = Err(format!("Invalid filter regex: {e}"));
                return;
            }
            let sort = edit.sort.unwrap_or(ctx.subscriptions[idx].sort);
            let old_url = ctx.subscriptions[idx].url.clone();
            let old_extra = ctx.subscriptions[idx].extra_urls.clone();
            let sub = &mut ctx.subscriptions[idx];
            sub.name = name;
            if !is_local {
                let primary = urls.remove(0);
                sub.url = primary;
                sub.extra_urls = urls;
            }
            if sub.url != old_url || sub.extra_urls != old_extra {
                sub.last_error = None;
            }
            sub.enabled = edit.enabled;
            sub.sort = sort;
            sub.user_agent = edit.user_agent.trim().to_string();
            sub.filter = edit.filter.trim().to_string();
            sub.convert_target = convert_target;
            sub.memo = edit.memo.trim().to_string();
            sub.headers_json = edit.headers_json.trim().to_string();
            sub.pre_resolve_domains = edit.pre_resolve_domains;
            ctx.subscriptions.sort_by_key(|s| s.sort);
            result = Ok(());
        });
        result
    }

    fn reorder_subscriptions(&self, ids: &[String], action: ReorderAction) -> usize {
        let selected: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let mut found = 0usize;
        self.update(true, |ctx| {
            found = ctx
                .subscriptions
                .iter()
                .filter(|s| selected.contains(s.id.as_str()))
                .count();
            if found == 0 {
                return;
            }
            match action {
                ReorderAction::Up => {
                    for idx in 0..ctx.subscriptions.len() {
                        if !selected.contains(ctx.subscriptions[idx].id.as_str()) {
                            continue;
                        }
                        if let Some(prev) = (0..idx).rev().find(|&j| {
                            !selected.contains(ctx.subscriptions[j].id.as_str())
                        }) {
                            ctx.subscriptions.swap(prev, idx);
                        }
                    }
                }
                ReorderAction::Down => {
                    for idx in (0..ctx.subscriptions.len()).rev() {
                        if !selected.contains(ctx.subscriptions[idx].id.as_str()) {
                            continue;
                        }
                        if let Some(next) = (idx + 1..ctx.subscriptions.len())
                            .find(|&j| !selected.contains(ctx.subscriptions[j].id.as_str()))
                        {
                            ctx.subscriptions.swap(idx, next);
                        }
                    }
                }
                ReorderAction::Top | ReorderAction::Bottom => {
                    let mut selected_subs: Vec<Subscription> = Vec::new();
                    let mut rest: Vec<Subscription> = Vec::new();
                    for sub in ctx.subscriptions.drain(..) {
                        if selected.contains(sub.id.as_str()) {
                            selected_subs.push(sub);
                        } else {
                            rest.push(sub);
                        }
                    }
                    if action == ReorderAction::Top {
                        selected_subs.extend(rest);
                        ctx.subscriptions = selected_subs;
                    } else {
                        rest.extend(selected_subs);
                        ctx.subscriptions = rest;
                    }
                }
            }
            for (i, sub) in ctx.subscriptions.iter_mut().enumerate() {
                sub.sort = i as u32;
            }
        });
        found
    }

    fn set_subscription_collapsed(&self, id: &str, collapsed: bool) {
        self.update(true, |ctx| {
            if let Some(sub) = ctx.subscriptions.iter_mut().find(|s| s.id == id) {
                sub.collapsed = collapsed;
            }
        });
    }

    fn export_group_links(&self, sub_id: &str, base64: bool) -> String {
        let ctx = lock(&self.state);
        let profiles = ctx
            .profiles
            .iter()
            .filter(|p| p.sub_id.as_deref() == Some(sub_id));
        export_profile_links_text(profiles, base64)
    }

    fn remove_subscription(self: &Arc<Self>, id: &str) {
        let mut removed_active = false;
        let mut spawn_stop = false;
        self.update(true, |ctx| {
            let Some(idx) = ctx.subscriptions.iter().position(|s| s.id == id) else {
                return;
            };
            let name = ctx.subscriptions[idx].name.clone();
            ctx.subscriptions.remove(idx);
            let removed_ids: HashSet<String> = ctx
                .profiles
                .iter()
                .filter(|p| p.sub_id.as_deref() == Some(id))
                .map(|p| p.id.clone())
                .collect();
            ctx.profiles.retain(|p| p.sub_id.as_deref() != Some(id));
            for pid in &removed_ids {
                ctx.delays.remove(pid);
                ctx.speeds.remove(pid);
                ctx.udp_delays.remove(pid);
                ctx.stats.remove(pid);
                ctx.profile_speeds.remove(pid);
                ctx.ip_info.remove(pid);
            }
            if let Some(active) = ctx.active_id.as_deref()
                && removed_ids.contains(active)
            {
                removed_active = true;
            }
            if let Some(sel) = ctx.selected_id.as_deref()
                && removed_ids.contains(sel)
            {
                ctx.selected_id = None;
            }
            if removed_active {
                ctx.active_id = None;
                ctx.selected_id = None;
                ctx.engine = EngineStatus::Stopped;
                ctx.traffic = Traffic::default();
                        ctx.clash_connections.clear();
                        ctx.clash_proxies.clear();
                spawn_stop = true;
            }
            push_notice(ctx, NoticeKind::Info, format!("Removed {name}"));
        });
        if spawn_stop {
            spawn_stop_engine_worker(self);
        }
    }

    fn rename_subscription(&self, id: &str, name: &str) {
        let new_name = name.trim().to_string();
        let mut changed = false;
        self.update(false, |ctx| {
            let Some(sub) = ctx.subscriptions.iter_mut().find(|s| s.id == id) else {
                return;
            };
            if new_name.is_empty() {
                push_notice(ctx, NoticeKind::Warning, "Subscription name can't be empty");
                return;
            }
            if sub.name != new_name {
                sub.name = new_name;
                changed = true;
            }
        });
        if changed {
            let mut ctx = lock(&self.state);
            self.enqueue_save(&ctx);
            ctx.rebuild();
            drop(ctx);
            self.wake_now();
        }
    }

    fn import_links(self: &Arc<Self>, text: &str, group_name: Option<&str>) {
        let pre_resolve = lock(&self.state).settings.pre_resolve_domains;
        let parsed = crate::link::parse_links(text);
        let mut ok_profiles = Vec::new();
        let mut errors = 0usize;
        for item in parsed {
            match item {
                Ok(mut p) => {
                    if pre_resolve && pre_resolve_server_domain(&mut p) {
                        p.assign_id();
                    }
                    ok_profiles.push(p);
                }
                Err(_) => errors += 1,
            }
        }
        if ok_profiles.is_empty() {
            self.update(false, |ctx| {
                push_notice(
                    ctx,
                    NoticeKind::Error,
                    format!("No valid links found ({errors} skipped)"),
                );
            });
            return;
        }
        let group = group_name
            .map(|g| g.trim().to_string())
            .filter(|g| !g.is_empty())
            .unwrap_or_else(|| "Manual".to_string());
        self.update(true, |ctx| {
            let existing_idx = ctx
                .subscriptions
                .iter()
                .position(|s| s.kind == SubKind::Local && s.name == group);
            let mut created_new = false;
            let sub_id = if let Some(idx) = existing_idx {
                ctx.subscriptions[idx].id.clone()
            } else {
                let base = stable_id("s", &format!("local:{group}"));
                let mut id = base.clone();
                let mut n = 2usize;
                while ctx.subscriptions.iter().any(|s| s.id == id) {
                    id = format!("{base}-{n}");
                    n += 1;
                }
                let sort = ctx
                    .subscriptions
                    .iter()
                    .map(|s| s.sort)
                    .max()
                    .unwrap_or(0)
                    .saturating_add(1);
                ctx.subscriptions.push(Subscription {
                    sort,
                    ..Subscription::local(group.clone())
                });
                if let Some(last) = ctx.subscriptions.last_mut() {
                    last.id = id.clone();
                }
                created_new = true;
                id
            };
            let keep_older = ctx.settings.keep_older_on_dedupe;
            let mut seen_keys: HashSet<String> =
                ctx.profiles.iter().map(|p| p.dedupe_key()).collect();
            let mut used_ids: HashSet<String> = ctx.profiles.iter().map(|p| p.id.clone()).collect();
            let mut imported = 0usize;
            let mut duplicates = 0usize;
            let mut replaced = 0usize;
            let mut new_profiles = Vec::new();
            for mut p in ok_profiles {
                let key = p.dedupe_key();
                if !seen_keys.insert(key.clone()) {
                    if !keep_older
                        && let Some(existing_idx) = ctx
                            .profiles
                            .iter()
                            .position(|existing| existing.dedupe_key() == key)
                    {
                        let existing_id = ctx.profiles[existing_idx].id.clone();
                        if p.id.trim().is_empty() {
                            p.assign_id();
                        }
                        p.id = existing_id.clone();
                        p.sub_id = Some(sub_id.clone());
                        p.added_at = if p.added_at > 0 { p.added_at } else { now_unix() };
                        p.raw_link = p.raw_link.take();
                        ctx.delays.remove(&existing_id);
                        ctx.speeds.remove(&existing_id);
                        ctx.udp_delays.remove(&existing_id);
                        ctx.profiles[existing_idx] = p;
                        replaced += 1;
                    } else {
                        duplicates += 1;
                    }
                    continue;
                }
                if p.id.trim().is_empty() {
                    p.assign_id();
                }
                if used_ids.contains(&p.id) {
                    let base = p.id.clone();
                    let mut candidate = format!("{base}-2");
                    let mut n = 3usize;
                    while used_ids.contains(&candidate) {
                        candidate = format!("{base}-{n}");
                        n += 1;
                    }
                    p.id = candidate;
                }
                used_ids.insert(p.id.clone());
                p.sub_id = Some(sub_id.clone());
                if p.added_at == 0 {
                    p.added_at = now_unix();
                }
                new_profiles.push(p);
                imported += 1;
            }
            if imported == 0 && replaced == 0 {
                if created_new {
                    ctx.subscriptions.retain(|s| s.id != sub_id);
                }
                push_notice(
                    ctx,
                    NoticeKind::Error,
                    format!("No new connections imported ({duplicates} duplicates skipped)"),
                );
                return;
            }
            ctx.profiles.extend(new_profiles);
            let mut msg = format!("Imported {imported} links into {group}");
            if replaced > 0 {
                msg.push_str(&format!(" · {replaced} duplicates updated"));
            }
            msg.push_str(&format!(" ({duplicates} duplicates skipped)"));
            push_notice(ctx, NoticeKind::Success, msg);
        });
    }

    fn delete_profile(self: &Arc<Self>, id: &str) {
        let mut spawn_stop = false;
        self.update(true, |ctx| {
            let before = ctx.profiles.len();
            ctx.profiles.retain(|p| p.id != id);
            if ctx.profiles.len() == before {
                return;
            }
            ctx.delays.remove(id);
            ctx.speeds.remove(id);
            ctx.udp_delays.remove(id);
            ctx.stats.remove(id);
            ctx.profile_speeds.remove(id);
            ctx.ip_info.remove(id);
            if ctx.selected_id.as_deref() == Some(id) {
                ctx.selected_id = None;
            }
            if ctx.active_id.as_deref() == Some(id) {
                ctx.active_id = None;
                ctx.selected_id = None;
                ctx.engine = EngineStatus::Stopped;
                ctx.traffic = Traffic::default();
                        ctx.clash_connections.clear();
                        ctx.clash_proxies.clear();
                ctx.profile_speeds.clear();
                spawn_stop = true;
            }
        });
        if spawn_stop {
            spawn_stop_engine_worker(self);
        }
    }

    // ---- manual profiles / batch management -----------------------------

    fn add_profile(self: &Arc<Self>, profile: Profile) -> Result<String, String> {
        let mut result: Result<String, String> = Err("Could not add server".to_string());
        self.update(true, |ctx| {
            let mut p = match prepare_manual_profile(profile, None) {
                Ok(p) => p,
                Err(e) => {
                    result = Err(e);
                    return;
                }
            };
            if let Some(existing) = ctx
                .profiles
                .iter()
                .find(|existing| existing.dedupe_key() == p.dedupe_key())
            {
                result = Err(format!(
                    "{} is already in the connection list",
                    existing.display_name()
                ));
                return;
            }
            p.sub_id = match p.sub_id.clone().filter(|s| !s.trim().is_empty()) {
                Some(sub_id) => {
                    if !ctx.subscriptions.iter().any(|s| s.id == sub_id) {
                        result = Err("Selected group was not found".to_string());
                        return;
                    }
                    Some(sub_id)
                }
                None => Some(find_or_create_local_group(ctx, "Manual")),
            };
            // Keep ids unique even for cloned/manual profiles sharing a dedupe key hash.
            if ctx.profiles.iter().any(|x| x.id == p.id) {
                let base = p.id.clone();
                let mut n = 2usize;
                while ctx.profiles.iter().any(|x| x.id == format!("{base}-{n}")) {
                    n += 1;
                }
                p.id = format!("{base}-{n}");
            }
            let id = p.id.clone();
            let name = p.display_name().to_string();
            ctx.profiles.push(p);
            push_notice(ctx, NoticeKind::Success, format!("Added server {name}"));
            result = Ok(id);
        });
        result
    }

    fn update_profile(self: &Arc<Self>, profile: Profile) -> Result<String, String> {
        let id = profile.id.trim().to_string();
        if id.is_empty() {
            return Err("Server id is missing".to_string());
        }
        let mut result: Result<String, String> = Err("Server not found".to_string());
        let mut restart = false;
        self.update(true, |ctx| {
            let Some(idx) = ctx.profiles.iter().position(|p| p.id == id) else {
                result = Err("Server not found".to_string());
                return;
            };
            let old = ctx.profiles[idx].clone();
            let mut p = match prepare_manual_profile(profile, Some(&id)) {
                Ok(p) => p,
                Err(e) => {
                    result = Err(e);
                    return;
                }
            };
            if let Some(sub_id) = p.sub_id.clone().filter(|s| !s.trim().is_empty())
                && !ctx.subscriptions.iter().any(|s| s.id == sub_id)
            {
                result = Err("Selected group was not found".to_string());
                return;
            }
            if ctx
                .profiles
                .iter()
                .enumerate()
                .any(|(i, x)| i != idx && x.dedupe_key() == p.dedupe_key())
            {
                result = Err(format!(
                    "{} already uses these connection settings",
                    p.display_name()
                ));
                return;
            }
            if p.added_at <= 0 {
                p.added_at = old.added_at;
            }
            if p.sub_id.as_deref().is_some_and(|s| s.trim().is_empty()) {
                p.sub_id = None;
            }
            let conn_changed = old.dedupe_key() != p.dedupe_key();
            if conn_changed {
                ctx.delays.remove(&id);
            }
            let name = p.display_name().to_string();
            ctx.profiles[idx] = p;
            result = Ok(id.clone());
            push_notice(ctx, NoticeKind::Info, format!("Updated server {name}"));
            if conn_changed
                && ctx.active_id.as_deref() == Some(id.as_str())
                && matches!(
                    ctx.engine,
                    EngineStatus::Running { .. } | EngineStatus::Starting { .. }
                )
            {
                restart = true;
            }
        });
        if restart {
            self.connect_inner(&id, false);
        }
        result
    }

    fn save_profile(self: &Arc<Self>, profile: Profile) -> Result<String, String> {
        let exists = {
            let id = profile.id.trim();
            !id.is_empty() && lock(&self.state).profiles.iter().any(|p| p.id == id)
        };
        if exists {
            self.update_profile(profile)
        } else {
            let mut p = profile;
            p.id.clear();
            self.add_profile(p)
        }
    }

    fn clone_profile(&self, id: &str) -> Option<String> {
        let mut out = None;
        self.update(true, |ctx| {
            let Some(idx) = ctx.profiles.iter().position(|p| p.id == id) else {
                push_notice(ctx, NoticeKind::Warning, "Connection not found");
                return;
            };
            let orig = ctx.profiles[idx].clone();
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
            while ctx.profiles.iter().any(|p| p.id == clone.id) {
                clone.id = format!("{base}-{n}");
                n += 1;
            }
            let new_id = clone.id.clone();
            let name = clone.display_name().to_string();
            ctx.profiles.insert(idx + 1, clone);
            push_notice(ctx, NoticeKind::Success, format!("Cloned server {name}"));
            out = Some(new_id);
        });
        out
    }

    fn rename_profile(&self, id: &str, remarks: &str) -> bool {
        let remarks = remarks.trim().to_string();
        let mut ok = false;
        self.update(true, |ctx| {
            let Some(p) = ctx.profiles.iter_mut().find(|p| p.id == id) else {
                return;
            };
            if p.protocol != Protocol::Custom {
                p.raw_link = None;
            }
            p.remarks = remarks.clone();
            ok = true;
        });
        ok
    }

    fn move_profiles_to_group(&self, ids: &[String], sub_id: Option<&str>) -> usize {
        let target = sub_id.map(str::trim).filter(|s| !s.is_empty());
        let mut changed = 0usize;
        self.update(true, |ctx| {
            if let Some(target) = target
                && !ctx.subscriptions.iter().any(|s| s.id == target)
            {
                push_notice(ctx, NoticeKind::Warning, "Target group not found");
                return;
            }
            for p in ctx.profiles.iter_mut() {
                if ids.iter().any(|id| id == &p.id)
                    && p.sub_id.as_deref() != target
                {
                    p.sub_id = target.map(str::to_string);
                    changed += 1;
                }
            }
            if changed > 0 {
                push_notice(
                    ctx,
                    NoticeKind::Success,
                    format!(
                        "Moved {changed} {}",
                        if changed == 1 { "connection" } else { "connections" }
                    ),
                );
            }
        });
        changed
    }

    fn reorder_profiles(&self, ids: &[String], action: ReorderAction) -> usize {
        let mut id_set: HashSet<String> = ids.iter().cloned().collect();
        if id_set.is_empty() {
            return 0;
        }
        let mut moved = 0usize;
        self.update(true, |ctx| {
            let existing: Vec<String> = ctx
                .profiles
                .iter()
                .filter(|p| id_set.contains(&p.id))
                .map(|p| p.id.clone())
                .collect();
            if existing.is_empty() {
                return;
            }
            id_set = existing.into_iter().collect();
            let ids_vec: Vec<String> = ids
                .iter()
                .filter(|id| id_set.contains(*id))
                .cloned()
                .collect();
            moved = reorder_profiles(&mut ctx.profiles, &ids_vec, action);
        });
        moved
    }

    fn move_profile_before(&self, drag_id: &str, target_id: &str) -> bool {
        let mut moved = false;
        self.update(true, |ctx| {
            moved = move_profile_before(&mut ctx.profiles, drag_id, target_id);
        });
        moved
    }

    fn delete_profiles(self: &Arc<Self>, ids: &[String]) -> usize {
        let id_set: HashSet<String> = ids.iter().cloned().collect();
        if id_set.is_empty() {
            return 0;
        }
        let mut removed = 0usize;
        let mut spawn_stop = false;
        self.update(true, |ctx| {
            let (n, active_removed) = remove_profiles_from_ctx(ctx, &id_set);
            removed = n;
            spawn_stop = active_removed;
            if n > 0 {
                push_notice(
                    ctx,
                    NoticeKind::Info,
                    format!(
                        "Removed {n} {}",
                        if n == 1 { "connection" } else { "connections" }
                    ),
                );
            }
        });
        if spawn_stop {
            spawn_stop_engine_worker(self);
        }
        removed
    }

    fn sort_profiles_by_delay(&self, sub_id: Option<&str>, ascending: bool) -> usize {
        let mut count = 0usize;
        self.update(true, |ctx| {
            count = sort_profiles_by_delay(&mut ctx.profiles, &ctx.delays, sub_id, ascending);
            if count > 0 {
                push_notice(
                    ctx,
                    NoticeKind::Info,
                    format!("Sorted {count} connections by test result"),
                );
            }
        });
        count
    }

    fn remove_duplicate_profiles(self: &Arc<Self>) -> usize {
        let mut removed = 0usize;
        let mut spawn_stop = false;
        self.update(true, |ctx| {
            let keep_older = ctx.settings.keep_older_on_dedupe;
            let protected = ctx.active_id.clone();
            let DedupeOutcome { removed: removed_ids, remap } = dedupe_profiles(
                &mut ctx.profiles,
                &mut ctx.stats,
                keep_older,
                protected.as_deref(),
            );
            removed = removed_ids.len();
            for id in &removed_ids {
                ctx.delays.remove(id);
                ctx.speeds.remove(id);
                ctx.udp_delays.remove(id);
                ctx.profile_speeds.remove(id);
                ctx.ip_info.remove(id);
            }
            if let Some(sel) = ctx.selected_id.clone()
                && let Some(kept) = remap.get(&sel)
            {
                ctx.selected_id = Some(kept.clone());
            }
            if removed == 0 {
                push_notice(ctx, NoticeKind::Info, "No duplicate connections found");
            } else {
                push_notice(
                    ctx,
                    NoticeKind::Success,
                    format!(
                        "Removed {removed} duplicate {}",
                        if removed == 1 { "connection" } else { "connections" }
                    ),
                );
            }
            // Active profile is protected by dedupe, so no engine stop is needed.
            let _ = &mut spawn_stop;
        });
        removed
    }

    fn remove_insecure_profiles(self: &Arc<Self>) -> usize {
        let mut removed = 0usize;
        let mut spawn_stop = false;
        self.update(true, |ctx| {
            let ids: HashSet<String> = ctx
                .profiles
                .iter()
                .filter(|p| profile_is_insecure(p))
                .map(|p| p.id.clone())
                .collect();
            let (n, active_removed) = remove_profiles_from_ctx(ctx, &ids);
            removed = n;
            spawn_stop = active_removed;
            if n == 0 {
                push_notice(ctx, NoticeKind::Info, "No insecure connections found");
            } else {
                push_notice(
                    ctx,
                    NoticeKind::Success,
                    format!(
                        "Removed {n} insecure {}",
                        if n == 1 { "connection" } else { "connections" }
                    ),
                );
            }
        });
        if spawn_stop {
            spawn_stop_engine_worker(self);
        }
        removed
    }

    fn remove_failed_profiles(self: &Arc<Self>) -> usize {
        let mut removed = 0usize;
        let mut spawn_stop = false;
        self.update(true, |ctx| {
            let ids: HashSet<String> = ctx
                .profiles
                .iter()
                .filter(|p| {
                    matches!(ctx.delays.get(&p.id), Some(DelayState::Failed { .. }))
                        || matches!(ctx.speeds.get(&p.id), Some(SpeedState::Failed { .. }))
                        || matches!(ctx.udp_delays.get(&p.id), Some(UdpState::Failed { .. }))
                })
                .map(|p| p.id.clone())
                .collect();
            let (n, active_removed) = remove_profiles_from_ctx(ctx, &ids);
            removed = n;
            spawn_stop = active_removed;
            if n == 0 {
                push_notice(ctx, NoticeKind::Info, "No failed connections to remove");
            } else {
                push_notice(
                    ctx,
                    NoticeKind::Success,
                    format!(
                        "Removed {n} invalid {}",
                        if n == 1 { "connection" } else { "connections" }
                    ),
                );
            }
        });
        if spawn_stop {
            spawn_stop_engine_worker(self);
        }
        removed
    }

    fn export_profiles_links(&self, ids: &[String]) -> String {
        let ctx = lock(&self.state);
        let profiles = ids
            .iter()
            .filter_map(|id| ctx.profiles.iter().find(|p| &p.id == id));
        export_profile_links_text(profiles, false)
    }

    fn clear_all_statistics(&self) {
        self.update(true, |ctx| {
            ctx.stats.clear();
            ctx.profile_speeds.clear();
            push_notice(ctx, NoticeKind::Info, "Cleared all traffic statistics");
        });
    }

    // ---- 3.9 backups / restore / reset -----------------------------------

    fn backup_json(&self) -> Result<String, String> {
        let state = { lock(&self.state).persisted() };
        crate::backup::encode_backup(&state)
    }

    fn remote_backup_json(&self) -> Result<String, String> {
        crate::backup::encode_backup(&crate::backup::redact_state_secrets(&self.backup_state()))
    }

    fn backup_state(&self) -> PersistedState {
        lock(&self.state).persisted()
    }

    fn export_backup_to_file(&self, path: &Path) -> Result<BackupExportInfo, String> {
        let state = self.backup_state();
        let text = crate::backup::encode_backup(&state)?;
        crate::backup::write_private_file(path, &text)?;
        let summary = crate::backup::BackupSummary {
            format: crate::backup::BACKUP_FORMAT.to_string(),
            created_at: Some(now_unix()),
            subscriptions: state.subscriptions.len(),
            profiles: state.profiles.len(),
            policy_groups: state.policy_groups.len(),
            raw_state: false,
        };
        Ok(BackupExportInfo {
            bytes: text.len(),
            summary,
        })
    }

    fn restore_backup_text(
        self: &Arc<Self>,
        text: &str,
        mode: crate::backup::RestoreMode,
    ) -> Result<crate::backup::RestoreSummary, String> {
        let (incoming, _) = crate::backup::parse_backup(text)?;
        let mut spawn_stop = false;
        let summary;
        {
            let mut ctx = lock(&self.state);
            let mut current = ctx.persisted();
            summary = crate::backup::apply_restore(&mut current, incoming, mode);
            ctx.subscriptions = current.subscriptions;
            ctx.subscriptions.sort_by_key(|s| s.sort);
            ctx.profiles = current.profiles;
            ctx.policy_groups = current.policy_groups;
            ctx.stats = current.stats;
            match mode {
                crate::backup::RestoreMode::Merge => {
                    ctx.stats_dirty = true;
                }
                crate::backup::RestoreMode::Replace => {
                    let was_running = matches!(
                        ctx.engine,
                        EngineStatus::Running { .. } | EngineStatus::Starting { .. }
                    ) || ctx.active_id.is_some();
                    ctx.settings = sanitize_settings(current.settings);
                    let valid_selected = current
                        .selected_id
                        .filter(|id| ctx.profiles.iter().any(|p| &p.id == id));
                    ctx.selected_id = valid_selected;
                    ctx.active_id = None;
                    ctx.delays.clear();
                    ctx.speeds.clear();
                    ctx.udp_delays.clear();
                    ctx.profile_speeds.clear();
                    ctx.ip_info.clear();
                    ctx.busy_ip_lookup.clear();
                    if was_running {
                        ctx.engine = EngineStatus::Stopped;
                        ctx.traffic = Traffic::default();
                        ctx.clash_connections.clear();
                        ctx.clash_proxies.clear();
                        spawn_stop = true;
                    }
                }
            }
            for id in ctx
                .stats
                .keys()
                .filter(|id| !ctx.profiles.iter().any(|p| &p.id == *id))
                .cloned()
                .collect::<Vec<_>>()
            {
                ctx.stats.remove(&id);
            }
            push_notice(&mut ctx, NoticeKind::Success, summary.message());
            self.enqueue_save(&ctx);
            ctx.rebuild();
        }
        self.wake_now();
        if spawn_stop {
            spawn_stop_engine_worker(self);
        }
        if mode == crate::backup::RestoreMode::Replace {
            let (auto_hours, geo_hours) = {
                let ctx = lock(&self.state);
                (
                    ctx.settings.auto_update_hours,
                    ctx.settings.routing.geo_update_interval_hours,
                )
            };
            if auto_hours > 0 || geo_hours > 0 {
                start_scheduler(self);
            } else {
                notify_scheduler(self);
            }
        }
        Ok(summary)
    }

    fn reset_configuration(self: &Arc<Self>) {
        let mut spawn_stop = false;
        {
            let mut ctx = lock(&self.state);
            let was_running = matches!(
                ctx.engine,
                EngineStatus::Running { .. } | EngineStatus::Starting { .. }
            ) || ctx.active_id.is_some();
            ctx.subscriptions.clear();
            ctx.profiles.clear();
            ctx.policy_groups.clear();
            ctx.settings = sanitize_settings(Settings::default());
            ctx.active_id = None;
            ctx.selected_id = None;
            ctx.stats.clear();
            ctx.delays.clear();
            ctx.speeds.clear();
            ctx.udp_delays.clear();
            ctx.profile_speeds.clear();
            ctx.ip_info.clear();
            ctx.busy_ip_lookup.clear();
            ctx.stats_dirty = true;
            if was_running {
                ctx.engine = EngineStatus::Stopped;
                ctx.traffic = Traffic::default();
                        ctx.clash_connections.clear();
                        ctx.clash_proxies.clear();
                spawn_stop = true;
            }
            push_notice(&mut ctx, NoticeKind::Success, "Configuration reset to defaults");
            self.enqueue_save(&ctx);
            ctx.rebuild();
        }
        self.wake_now();
        if spawn_stop {
            spawn_stop_engine_worker(self);
        }
        notify_scheduler(self);
    }

    fn lookup_ip_info(self: &Arc<Self>, id: Option<&str>) {
        let mut target: Option<String> = None;
        let mut api_url = String::new();
        let mut proxy_url: Option<String> = None;
        self.update(false, |ctx| {
            let running = matches!(&ctx.engine, EngineStatus::Running { .. });
            if !running {
                push_notice(
                    ctx,
                    NoticeKind::Warning,
                    "Connect first to look up the current connection's IP",
                );
                return;
            }
            let chosen = ctx
                .active_id
                .clone()
                .or_else(|| id.map(str::to_string));
            let Some(chosen) = chosen else {
                push_notice(ctx, NoticeKind::Warning, "No active connection to look up");
                return;
            };
            if ctx.busy_ip_lookup.contains(&chosen) {
                return;
            }
            api_url = ctx.settings.ip_api_url.trim().to_string();
            if api_url.is_empty() {
                push_notice(
                    ctx,
                    NoticeKind::Warning,
                    "Set an IP API URL in Settings to look up connection info",
                );
                return;
            }
            proxy_url = Some(format!("http://127.0.0.1:{}", ctx.settings.mixed_port));
            ctx.busy_ip_lookup.insert(chosen.clone());
            target = Some(chosen);
        });
        let Some(target) = target else {
            return;
        };
        if api_url.is_empty() {
            return;
        }
        let url = api_url;
        spawn_tracked(self, move |inner| {
            let result = crate::ipinfo::fetch_ip_info(&url, proxy_url.as_deref());
            inner.update(true, |ctx| {
                ctx.busy_ip_lookup.remove(&target);
                match result {
                    Ok(info) => {
                        let summary = info.summary();
                        ctx.ip_info.insert(target.clone(), info);
                        push_notice(
                            ctx,
                            NoticeKind::Success,
                            format!("Connection IP: {summary}"),
                        );
                    }
                    Err(e) => {
                        push_notice(
                            ctx,
                            NoticeKind::Error,
                            format!("IP lookup failed: {}", short(&e, 140)),
                        );
                    }
                }
            });
        });
    }

    fn select_profile(&self, id: Option<&str>) {
        let mut sel = id.map(str::to_string);
        if let Some(s) = &sel {
            let exists = lock(&self.state).profiles.iter().any(|p| &p.id == s);
            if !exists {
                sel = None;
            }
        }
        self.update(true, |ctx| {
            ctx.selected_id = sel;
        });
    }

    fn copy_link(&self, id: &str) -> Option<String> {
        let profile = lock(&self.state)
            .profiles
            .iter()
            .find(|p| p.id == id)
            .cloned()?;
        if let Some(raw) = profile.raw_link.as_deref().map(str::trim)
            && !raw.is_empty()
        {
            return Some(raw.to_string());
        }
        profile_to_link(&profile)
    }

    // ---- engine ---------------------------------------------------------

    fn connect(self: &Arc<Self>, id: &str) {
        self.connect_inner(id, true);
    }

    fn connect_inner(self: &Arc<Self>, id: &str, allow_pool_switch: bool) {
        let mut error_notice: Option<String> = None;
        let mut valid = false;
        self.update(true, |ctx| {
            let Some(profile) = ctx.profiles.iter().find(|p| p.id == id).cloned() else {
                error_notice = Some("Connection not found".to_string());
                return;
            };
            let core = match resolve_profile_core(&profile, &ctx.settings) {
                Ok(CoreChoice::Xray) => CoreKind::Xray,
                Ok(CoreChoice::SingBox) => CoreKind::SingBox,
                Ok(CoreChoice::Auto) => CoreKind::SingBox,
                Err(e) => {
                    error_notice = Some(format!(
                        "{} isn't supported by the bundled cores (unsupported): {}",
                        profile.display_name(),
                        short(&e, 160)
                    ));
                    return;
                }
            };
            if matches!(ctx.engine, EngineStatus::Running { .. })
                && let Some(kind) = ctx.cores.missing_for(core, &ctx.settings)
            {
                error_notice = Some(format!("Set up {} before switching connections", kind.label()));
                return;
            }
            ctx.active_id = Some(id.to_string());
            ctx.selected_id = Some(id.to_string());
            ctx.engine = EngineStatus::Starting {
                core,
                profile: Some(id.to_string()),
            };
            ctx.traffic = Traffic::default();
                        ctx.clash_connections.clear();
                        ctx.clash_proxies.clear();
            ctx.profile_speeds.clear();
            valid = true;
        });
        if !valid {
            if let Some(text) = error_notice {
                self.update(false, |ctx| push_notice(ctx, NoticeKind::Error, text));
            }
            return;
        }
        let req = id.to_string();
        spawn_tracked(self, move |inner| {
            run_connect(inner, req, allow_pool_switch);
        });
    }

    fn disconnect(self: &Arc<Self>) {
        self.update(true, |ctx| {
            ctx.active_id = None;
            ctx.engine = EngineStatus::Stopped;
            ctx.traffic = Traffic::default();
                        ctx.clash_connections.clear();
                        ctx.clash_proxies.clear();
            ctx.profile_speeds.clear();
            push_log(ctx, "Disconnecting");
        });
        spawn_stop_engine_worker(self);
    }

    fn reconnect(self: &Arc<Self>) {
        let active = { lock(&self.state).active_id.clone() };
        if let Some(id) = active {
            self.connect_inner(&id, false);
        }
    }

    // ---- latency tests --------------------------------------------------

    fn test_tcp(self: &Arc<Self>, ids: Vec<String>) {
        type TcpTestStart = (Vec<(String, String, u16)>, Settings);
        let mut start: Option<TcpTestStart> = None;
        self.update(false, |ctx| {
            if ctx.busy_tcp > 0 {
                push_notice(ctx, NoticeKind::Info, "A TCP test is already running");
                return;
            }
            let mut list = Vec::new();
            for id in &ids {
                if let Some(p) = ctx.profiles.iter().find(|p| &p.id == id) {
                    ctx.delays.insert(id.clone(), DelayState::Testing);
                    list.push((id.clone(), p.address.clone(), p.port));
                }
            }
            if list.is_empty() {
                return;
            }
            ctx.busy_tcp += 1;
            start = Some((list, ctx.settings.clone()));
        });
        let Some((list, settings)) = start else {
            return;
        };
        spawn_tracked(self, move |inner| {
            let reachable = AtomicUsize::new(0);
            let failed = AtomicUsize::new(0);
            let weak = Arc::downgrade(&inner);
            let on_result = |id: &str, res: Result<u32, String>| {
                match &res {
                    Ok(_) => {
                        reachable.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(_) => {
                        failed.fetch_add(1, Ordering::Relaxed);
                    }
                }
                if let Some(inner) = weak.upgrade() {
                    inner.update(false, |ctx| {
                        let state = match res {
                            Ok(ms) => DelayState::Ok { ms, real: false },
                            Err(msg) => DelayState::Failed {
                                message: short(&msg, 80),
                                real: false,
                            },
                        };
                        ctx.delays.insert(id.to_string(), state);
                    });
                }
            };
            let timeout = Duration::from_millis(settings.test_timeout_ms.clamp(500, 60_000) as u64);
            let concurrency = settings.tcp_test_concurrency.max(1) as usize;
            engine::tcp_test(&list, timeout, concurrency, &on_result);
            let ok = reachable.load(Ordering::Relaxed);
            let bad = failed.load(Ordering::Relaxed);
            inner.update(false, |ctx| {
                ctx.busy_tcp = ctx.busy_tcp.saturating_sub(1);
                push_notice(
                    ctx,
                    if ok > 0 {
                        NoticeKind::Success
                    } else {
                        NoticeKind::Warning
                    },
                    format!("TCP test done: {ok} reachable, {bad} failed"),
                );
            });
            apply_post_test_workflow(&inner);
        });
    }

    fn test_real(self: &Arc<Self>, ids: Vec<String>) {
        let mut start: Option<(Vec<Profile>, Settings)> = None;
        self.update(false, |ctx| {
            if ctx.busy_real > 0 {
                push_notice(
                    ctx,
                    NoticeKind::Info,
                    "A real-delay test is already running",
                );
                return;
            }
            let mut list = Vec::new();
            for id in &ids {
                if let Some(p) = ctx.profiles.iter().find(|p| &p.id == id) {
                    if is_connectable_with(p, &ctx.settings) {
                        ctx.delays.insert(id.clone(), DelayState::Testing);
                        list.push(p.clone());
                    } else {
                        ctx.delays.insert(
                            id.clone(),
                            DelayState::Failed {
                                message: "unsupported".to_string(),
                                real: true,
                            },
                        );
                    }
                }
            }
            if list.is_empty() {
                return;
            }
            ctx.busy_real += 1;
            start = Some((list, ctx.settings.clone()));
        });
        let Some((profiles, settings)) = start else {
            return;
        };
        let run_dir = self.run_dir.clone();
        spawn_tracked(self, move |inner| {
            let reachable = AtomicUsize::new(0);
            let failed = AtomicUsize::new(0);
            let weak = Arc::downgrade(&inner);
            let on_result = |id: &str, res: Result<u32, String>| {
                match &res {
                    Ok(_) => {
                        reachable.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(_) => {
                        failed.fetch_add(1, Ordering::Relaxed);
                    }
                }
                if let Some(inner) = weak.upgrade() {
                    inner.update(false, |ctx| {
                        let state = match res {
                            Ok(ms) => DelayState::Ok { ms, real: true },
                            Err(msg) => DelayState::Failed {
                                message: short(&msg, 80),
                                real: true,
                            },
                        };
                        ctx.delays.insert(id.to_string(), state);
                    });
                }
            };
            engine::real_test(
                &run_dir,
                &profiles,
                &settings,
                RealTestOptions {
                    concurrency: settings.real_test_concurrency.max(1) as usize,
                    on_result: &on_result,
                },
            );
            let ok = reachable.load(Ordering::Relaxed);
            let bad = failed.load(Ordering::Relaxed);
            inner.update(false, |ctx| {
                ctx.busy_real = ctx.busy_real.saturating_sub(1);
                push_notice(
                    ctx,
                    if ok > 0 {
                        NoticeKind::Success
                    } else {
                        NoticeKind::Warning
                    },
                    format!("Real test done: {ok} reachable, {bad} failed"),
                );
            });
            apply_post_test_workflow(&inner);
        });
    }

    fn test_speed(self: &Arc<Self>, ids: Vec<String>) {
        let mut start: Option<(Vec<Profile>, Settings)> = None;
        self.update(false, |ctx| {
            if ctx.busy_speed > 0 {
                push_notice(ctx, NoticeKind::Info, "A speed test is already running");
                return;
            }
            let mut list = Vec::new();
            for id in &ids {
                if let Some(p) = ctx.profiles.iter().find(|p| &p.id == id) {
                    if is_connectable_with(p, &ctx.settings) {
                        ctx.speeds.insert(id.clone(), SpeedState::Testing);
                        list.push(p.clone());
                    } else {
                        ctx.speeds.insert(
                            id.clone(),
                            SpeedState::Failed {
                                message: "unsupported".to_string(),
                            },
                        );
                    }
                }
            }
            if list.is_empty() {
                return;
            }
            ctx.busy_speed += 1;
            start = Some((list, ctx.settings.clone()));
        });
        let Some((profiles, settings)) = start else {
            return;
        };
        let run_dir = self.run_dir.clone();
        spawn_tracked(self, move |inner| {
            let ok = AtomicUsize::new(0);
            let failed = AtomicUsize::new(0);
            let weak = Arc::downgrade(&inner);
            let on_result = |id: &str, res: Result<crate::measure::SpeedSample, String>| {
                match &res {
                    Ok(_) => {
                        ok.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(_) => {
                        failed.fetch_add(1, Ordering::Relaxed);
                    }
                }
                if let Some(inner) = weak.upgrade() {
                    inner.update(false, |ctx| {
                        let state = match res {
                            Ok(sample) => SpeedState::Ok {
                                bytes_per_sec: sample.bytes_per_sec,
                                bytes: sample.bytes,
                                elapsed_ms: sample.elapsed_ms,
                            },
                            Err(msg) => SpeedState::Failed {
                                message: short(&msg, 80),
                            },
                        };
                        ctx.speeds.insert(id.to_string(), state);
                    });
                }
            };
            let concurrency = settings.mixed_concurrency_count.max(1) as usize;
            engine::speed_test(&run_dir, &profiles, &settings, concurrency, &on_result);
            let okn = ok.load(Ordering::Relaxed);
            let bad = failed.load(Ordering::Relaxed);
            inner.update(false, |ctx| {
                ctx.busy_speed = ctx.busy_speed.saturating_sub(1);
                push_notice(
                    ctx,
                    if okn > 0 {
                        NoticeKind::Success
                    } else {
                        NoticeKind::Warning
                    },
                    format!("Speed test done: {okn} ok, {bad} failed"),
                );
            });
            apply_post_test_workflow(&inner);
        });
    }

    fn test_udp(self: &Arc<Self>, ids: Vec<String>) {
        let mut start: Option<(Vec<Profile>, Settings)> = None;
        self.update(false, |ctx| {
            if ctx.busy_udp > 0 {
                push_notice(ctx, NoticeKind::Info, "A UDP test is already running");
                return;
            }
            let mut list = Vec::new();
            for id in &ids {
                if let Some(p) = ctx.profiles.iter().find(|p| &p.id == id) {
                    if is_connectable_with(p, &ctx.settings) {
                        ctx.udp_delays.insert(id.clone(), UdpState::Testing);
                        list.push(p.clone());
                    } else {
                        ctx.udp_delays.insert(
                            id.clone(),
                            UdpState::Failed {
                                message: "unsupported".to_string(),
                            },
                        );
                    }
                }
            }
            if list.is_empty() {
                return;
            }
            ctx.busy_udp += 1;
            start = Some((list, ctx.settings.clone()));
        });
        let Some((profiles, settings)) = start else {
            return;
        };
        let run_dir = self.run_dir.clone();
        spawn_tracked(self, move |inner| {
            let ok = AtomicUsize::new(0);
            let failed = AtomicUsize::new(0);
            let weak = Arc::downgrade(&inner);
            let on_result = |id: &str, res: Result<u32, String>| {
                match &res {
                    Ok(_) => {
                        ok.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(_) => {
                        failed.fetch_add(1, Ordering::Relaxed);
                    }
                }
                if let Some(inner) = weak.upgrade() {
                    inner.update(false, |ctx| {
                        let state = match res {
                            Ok(ms) => UdpState::Ok { ms },
                            Err(msg) => UdpState::Failed {
                                message: short(&msg, 80),
                            },
                        };
                        ctx.udp_delays.insert(id.to_string(), state);
                    });
                }
            };
            let concurrency = settings.mixed_concurrency_count.max(1) as usize;
            engine::udp_test(&run_dir, &profiles, &settings, concurrency, &on_result);
            let okn = ok.load(Ordering::Relaxed);
            let bad = failed.load(Ordering::Relaxed);
            inner.update(false, |ctx| {
                ctx.busy_udp = ctx.busy_udp.saturating_sub(1);
                push_notice(
                    ctx,
                    if okn > 0 {
                        NoticeKind::Success
                    } else {
                        NoticeKind::Warning
                    },
                    format!("UDP test done: {okn} reachable, {bad} failed"),
                );
            });
            apply_post_test_workflow(&inner);
        });
    }

    fn test_all(self: &Arc<Self>, real: bool) {
        let ids: Vec<String> = {
            let ctx = lock(&self.state);
            ctx.profiles
                .iter()
                .filter(|p| !real || is_connectable_with(p, &ctx.settings))
                .map(|p| p.id.clone())
                .collect()
        };
        if ids.is_empty() {
            return;
        }
        if real {
            self.test_real(ids);
        } else {
            self.test_tcp(ids);
        }
    }

    fn remove_invalid_results(&self) -> usize {
        let mut removed = 0usize;
        self.update(false, |ctx| {
            removed = clear_failed_result_entries(ctx);
            if removed > 0 {
                push_notice(
                    ctx,
                    NoticeKind::Info,
                    format!(
                        "Cleared {removed} invalid test {}",
                        if removed == 1 { "result" } else { "results" }
                    ),
                );
            }
        });
        removed
    }

    fn clear_delays(&self) {
        self.update(false, |ctx| {
            ctx.delays.clear();
            ctx.speeds.clear();
            ctx.udp_delays.clear();
        });
    }

    fn dismiss_notice(&self, id: u64) {
        self.update(false, |ctx| {
            ctx.notices.retain(|n| n.id != id);
        });
    }

    // ---- logging & Clash live views (3.10) ------------------------------

    fn refresh_core_log(&self) {
        let path = self.dir.join("logs/core.log");
        let text = match engine::read_log_tail(&path, 2000, 128 * 1024) {
            Ok(t) => t,
            Err(e) => format!("(could not read core log: {e})"),
        };
        self.update(false, |ctx| {
            ctx.core_log = text;
        });
    }

    fn clear_logs(&self) {
        let path = self.dir.join("logs/core.log");
        let error = engine::clear_log_file(&path).err();
        self.update(false, |ctx| {
            ctx.logs.clear();
            ctx.core_log.clear();
            if let Some(e) = error {
                push_notice(
                    ctx,
                    NoticeKind::Warning,
                    format!("Core log could not be cleared: {}", short(&e, 120)),
                );
            } else {
                push_notice(ctx, NoticeKind::Info, "Logs cleared");
            }
        });
    }

    fn clash_api_port(&self) -> Result<u16, String> {
        let eng = lock(&self.engine);
        let running = matches!(
            &lock(&self.state).engine,
            EngineStatus::Running { .. } | EngineStatus::Starting { .. }
        );
        if !running {
            return Err("Not connected — connect with sing-box to use Clash live views".to_string());
        }
        if eng.current_kind() == Some(CoreKind::SingBox) && eng.is_pool() && eng.is_running() {
            return eng
                .api_port()
                .ok_or_else(|| "Clash API port is not available".to_string());
        }
        if eng.current_kind() == Some(CoreKind::Xray) {
            return Err(
                "Clash live views are unavailable for single-profile Xray connections".to_string(),
            );
        }
        Err("Clash live views need the sing-box pool engine".to_string())
    }

    fn refresh_clash_connections(self: &Arc<Self>) {
        let api = match self.clash_api_port() {
            Ok(p) => p,
            Err(e) => {
                self.update(false, |ctx| {
                    ctx.clash_connections.clear();
                    ctx.clash_proxies.clear();
                    ctx.clash_error = Some(e);
                });
                return;
            }
        };
        spawn_tracked(self, move |inner| {
            if inner.shutdown.load(Ordering::SeqCst) {
                return;
            }
            match engine::read_connections(api) {
                Ok(totals) => inner.update(false, |ctx| {
                    ctx.clash_connections = totals.records;
                    ctx.clash_error = None;
                }),
                Err(e) => inner.update(false, |ctx| {
                    ctx.clash_error =
                        Some(format!("Clash API: {}", short(&e.to_string(), 140)));
                }),
            }
        });
    }

    fn refresh_clash_proxies(self: &Arc<Self>) {
        let api = match self.clash_api_port() {
            Ok(p) => p,
            Err(e) => {
                self.update(false, |ctx| {
                    ctx.clash_proxies.clear();
                    ctx.clash_error = Some(e);
                });
                return;
            }
        };
        spawn_tracked(self, move |inner| {
            if inner.shutdown.load(Ordering::SeqCst) {
                return;
            }
            match engine::read_proxies(api) {
                Ok(groups) => inner.update(false, |ctx| {
                    ctx.clash_proxies = groups;
                    ctx.clash_error = None;
                }),
                Err(e) => inner.update(false, |ctx| {
                    ctx.clash_error =
                        Some(format!("Clash API: {}", short(&e.to_string(), 140)));
                }),
            }
        });
    }

    fn close_clash_connection(self: &Arc<Self>, id: String) {
        let api = match self.clash_api_port() {
            Ok(p) => p,
            Err(e) => {
                self.update(false, |ctx| {
                    ctx.clash_error = Some(e.clone());
                    push_notice(ctx, NoticeKind::Warning, e);
                });
                return;
            }
        };
        spawn_tracked(self, move |inner| {
            if inner.shutdown.load(Ordering::SeqCst) {
                return;
            }
            match engine::close_connection(api, &id) {
                Ok(()) => inner.update(false, |ctx| {
                    ctx.clash_connections.retain(|c| c.id != id);
                    push_log(ctx, "Closed active connection");
                    push_notice(ctx, NoticeKind::Success, "Connection closed");
                }),
                Err(e) => inner.update(false, |ctx| {
                    push_notice(
                        ctx,
                        NoticeKind::Error,
                        format!("Could not close connection: {}", short(&e.to_string(), 120)),
                    );
                }),
            }
        });
    }

    fn close_all_clash_connections(self: &Arc<Self>) {
        let api = match self.clash_api_port() {
            Ok(p) => p,
            Err(e) => {
                self.update(false, |ctx| {
                    ctx.clash_error = Some(e.clone());
                    push_notice(ctx, NoticeKind::Warning, e);
                });
                return;
            }
        };
        spawn_tracked(self, move |inner| {
            if inner.shutdown.load(Ordering::SeqCst) {
                return;
            }
            match engine::close_all_connections(api) {
                Ok(()) => inner.update(false, |ctx| {
                    ctx.clash_connections.clear();
                    push_log(ctx, "Closed all active connections");
                    push_notice(ctx, NoticeKind::Success, "All connections closed");
                }),
                Err(e) => inner.update(false, |ctx| {
                    push_notice(
                        ctx,
                        NoticeKind::Error,
                        format!(
                            "Could not close connections: {}",
                            short(&e.to_string(), 120)
                        ),
                    );
                }),
            }
        });
    }

    fn switch_clash_proxy(self: &Arc<Self>, group: String, member: String) {
        let api = match self.clash_api_port() {
            Ok(p) => p,
            Err(e) => {
                self.update(false, |ctx| {
                    ctx.clash_error = Some(e.clone());
                    push_notice(ctx, NoticeKind::Warning, e);
                });
                return;
            }
        };
        spawn_tracked(self, move |inner| {
            if inner.shutdown.load(Ordering::SeqCst) {
                return;
            }
            match engine::switch_proxy(api, &group, &member) {
                Ok(()) => {
                    inner.update(false, |ctx| {
                        for g in &mut ctx.clash_proxies {
                            if g.name == group {
                                g.now = member.clone();
                                for m in &mut g.members {
                                    m.now = m.name == member;
                                }
                            }
                        }
                        push_log(ctx, format!("Switched {group} to {member}"));
                        push_notice(
                            ctx,
                            NoticeKind::Success,
                            format!("Switched {group} to {member}"),
                        );
                    });
                    inner.refresh_clash_proxies();
                }
                Err(e) => inner.update(false, |ctx| {
                    push_notice(
                        ctx,
                        NoticeKind::Error,
                        format!("Switch failed: {}", short(&e.to_string(), 120)),
                    );
                }),
            }
        });
    }

    // ---- settings -------------------------------------------------------

    fn update_settings(self: &Arc<Self>, new_settings: Settings) {
        let new_settings = sanitize_settings(new_settings);
        let prev = {
            let mut ctx = lock(&self.state);
            let prev = ctx.settings.clone();
            ctx.settings = new_settings.clone();
            self.enqueue_save(&ctx);
            ctx.rebuild();
            prev
        };
        self.wake_now();
        spawn_tracked(self, move |inner| {
            if inner.shutdown.load(Ordering::SeqCst) {
                return;
            }
            // Recompute core availability (filesystem checks only).
            let settings_now = { lock(&inner.state).settings.clone() };
            let cores = engine::core_available(&settings_now);
            let cores_changed = {
                let ctx = lock(&inner.state);
                ctx.cores != cores
            };
            if cores_changed {
                inner.update(false, |ctx| {
                    ctx.cores = cores;
                });
            }
            let (engine_active, active_id) = {
                let ctx = lock(&inner.state);
                (
                    matches!(
                        &ctx.engine,
                        EngineStatus::Running { .. } | EngineStatus::Starting { .. }
                    ),
                    ctx.active_id.clone(),
                )
            };
            let restart_changed = prev.mixed_port != new_settings.mixed_port
                || prev.api_port != new_settings.api_port
                || prev.sing_box_path != new_settings.sing_box_path
                || prev.xray_path != new_settings.xray_path
                || prev.bypass_lan != new_settings.bypass_lan
                || prev.core_map != new_settings.core_map
                || prev.sing_box_template != new_settings.sing_box_template
                || prev.xray_template != new_settings.xray_template
                || prev.mux != new_settings.mux
                || prev.fragment != new_settings.fragment
                || prev.kcp != new_settings.kcp
                || prev.grpc != new_settings.grpc
                || prev.happy_eyeballs != new_settings.happy_eyeballs
                || prev.hysteria != new_settings.hysteria
                || prev.sniffing != new_settings.sniffing
                || prev.default_fingerprint != new_settings.default_fingerprint
                || prev.default_user_agent != new_settings.default_user_agent
                || prev.send_through != new_settings.send_through
                || prev.bind_interface != new_settings.bind_interface
                || prev.cache_file_enabled != new_settings.cache_file_enabled
                || prev.ipv6_enabled != new_settings.ipv6_enabled
                || prev.log != new_settings.log
                || prev.clash.mixin_json != new_settings.clash.mixin_json
                || prev.dns != new_settings.dns
                || prev.tun != new_settings.tun
                || {
                    let mut a = prev.routing.clone();
                    let mut b = new_settings.routing.clone();
                    // Geo timestamp updates are bookkeeping, not a config change.
                    a.last_geo_update = None;
                    b.last_geo_update = None;
                    a != b
                };
            if prev.start_on_boot != new_settings.start_on_boot {
                let exe = crate::autostart::current_executable().unwrap_or_default();
                if let Err(e) =
                    crate::autostart::apply(new_settings.start_on_boot, &exe)
                {
                    inner.update(false, |ctx| {
                        push_notice(
                            ctx,
                            NoticeKind::Warning,
                            format!("Autostart update failed: {}", short(&e, 140)),
                        );
                    });
                }
            }
            if engine_active && restart_changed {
                if let Some(id) = active_id {
                    inner.connect_inner(&id, false);
                }
                return;
            }
            let sp_changed = prev.system_proxy != new_settings.system_proxy
                || prev.system_proxy_settings != new_settings.system_proxy_settings
                || prev.mixed_port != new_settings.mixed_port;
            if sp_changed {
                let running = matches!(
                    &lock(&inner.state).engine,
                    EngineStatus::Running { .. }
                );
                let action = crate::system_proxy::effective_action(
                    &new_settings.system_proxy_settings,
                    true,
                );
                if new_settings.system_proxy && running && action.is_some() {
                    inner.set_system_proxy(&new_settings, true);
                } else {
                    inner.clear_proxy_if_applied();
                }
            }
            if new_settings.auto_update_hours > 0
                || new_settings.routing.geo_update_interval_hours > 0
            {
                start_scheduler(&inner);
            } else {
                notify_scheduler(&inner);
            }
        });
    }

    // ---- custom profiles / policy groups / chains / export --------------

    fn add_custom_profile(
        self: &Arc<Self>,
        remarks: &str,
        config: &str,
        core: Option<CoreChoice>,
    ) -> Option<String> {
        let mut out_id: Option<String> = None;
        self.update(true, |ctx| {
            let mut profile = match profile_from_custom_config(config, remarks, core) {
                Ok(p) => p,
                Err(e) => {
                    push_notice(
                        ctx,
                        NoticeKind::Error,
                        format!("Invalid custom config: {}", short(&e.to_string(), 160)),
                    );
                    return;
                }
            };
            if let Some(existing) = ctx
                .profiles
                .iter()
                .find(|p| p.dedupe_key() == profile.dedupe_key())
            {
                let existing_id = existing.id.clone();
                let name = existing.display_name().to_string();
                out_id = Some(existing_id);
                push_notice(ctx, NoticeKind::Info, format!("{name} is already imported"));
                return;
            }
            let group_name = "Custom";
            let sub_id = match ctx
                .subscriptions
                .iter()
                .find(|s| s.kind == SubKind::Local && s.name == group_name)
            {
                Some(sub) => sub.id.clone(),
                None => {
                    let base = stable_id("s", &format!("local:{group_name}"));
                    let mut id = base.clone();
                    let mut n = 2usize;
                    while ctx.subscriptions.iter().any(|s| s.id == id) {
                        id = format!("{base}-{n}");
                        n += 1;
                    }
                    let sort = ctx
                        .subscriptions
                        .iter()
                        .map(|s| s.sort)
                        .max()
                        .unwrap_or(0)
                        .saturating_add(1);
                    let mut sub = Subscription::local(group_name);
                    sub.id = id.clone();
                    sub.sort = sort;
                    ctx.subscriptions.push(sub);
                    id
                }
            };
            profile.sub_id = Some(sub_id);
            if ctx.profiles.iter().any(|p| p.id == profile.id) {
                let base = profile.id.clone();
                let mut n = 2usize;
                let mut candidate = format!("{base}-{n}");
                while ctx.profiles.iter().any(|p| p.id == candidate) {
                    n += 1;
                    candidate = format!("{base}-{n}");
                }
                profile.id = candidate;
            }
            let name = profile.display_name().to_string();
            out_id = Some(profile.id.clone());
            ctx.profiles.push(profile);
            push_notice(ctx, NoticeKind::Success, format!("Added custom config {name}"));
        });
        out_id
    }

    fn create_policy_group(
        &self,
        name: String,
        kind: PolicyGroupKind,
        members: Vec<String>,
        test_url: Option<String>,
        interval_secs: u32,
    ) -> Option<String> {
        let mut out_id: Option<String> = None;
        self.update(true, |ctx| {
            let name = name.trim();
            if name.is_empty() {
                push_notice(ctx, NoticeKind::Warning, "Policy group name can't be empty");
                return;
            }
            let members: Vec<String> = members
                .into_iter()
                .map(|m| m.trim().to_string())
                .filter(|m| !m.is_empty())
                .collect();
            if members.is_empty() {
                push_notice(
                    ctx,
                    NoticeKind::Warning,
                    "Policy group needs at least one member",
                );
                return;
            }
            let mut group = PolicyGroup::new(name, kind, members);
            group.test_url = test_url
                .map(|u| u.trim().to_string())
                .filter(|u| !u.is_empty());
            group.interval_secs = interval_secs;
            let base = group.compute_id();
            let mut id = base.clone();
            let mut n = 2usize;
            while ctx.policy_groups.iter().any(|g| g.id == id) {
                id = format!("{base}-{n}");
                n += 1;
            }
            group.id = id.clone();
            let label = format!("{} policy group {}", group.kind.label(), group.name);
            ctx.policy_groups.push(group);
            out_id = Some(id);
            push_notice(ctx, NoticeKind::Success, format!("Created {label}"));
        });
        out_id
    }

    fn delete_policy_group(&self, id: &str) {
        self.update(true, |ctx| {
            let before = ctx.policy_groups.len();
            ctx.policy_groups.retain(|g| g.id != id);
            if ctx.policy_groups.len() != before {
                push_notice(ctx, NoticeKind::Info, "Removed policy group");
            }
        });
    }

    fn generate_region_group(
        &self,
        region: &str,
        name: Option<&str>,
        kind: PolicyGroupKind,
    ) -> Option<String> {
        let mut out_id: Option<String> = None;
        self.update(true, |ctx| {
            let Some(mut group) = crate::region::generate_policy_group_for_region(
                &ctx.profiles,
                region,
                name,
                kind,
            ) else {
                push_notice(
                    ctx,
                    NoticeKind::Info,
                    format!("No connections matched region “{}”", region.trim()),
                );
                return;
            };
            if let Some(existing) = ctx
                .policy_groups
                .iter_mut()
                .find(|g| g.name == group.name && g.kind == group.kind)
            {
                existing.members = group.members.clone();
                let existing_id = existing.id.clone();
                let existing_name = existing.name.clone();
                out_id = Some(existing_id);
                push_notice(
                    ctx,
                    NoticeKind::Info,
                    format!("Updated policy group {existing_name}"),
                );
                return;
            }
            let base = group.compute_id();
            let mut id = base.clone();
            let mut n = 2usize;
            while ctx.policy_groups.iter().any(|g| g.id == id) {
                id = format!("{base}-{n}");
                n += 1;
            }
            group.id = id.clone();
            let label = group.name.clone();
            ctx.policy_groups.push(group);
            out_id = Some(id);
            push_notice(ctx, NoticeKind::Success, format!("Created policy group {label}"));
        });
        out_id
    }

    fn generate_region_groups(
        &self,
        kind: PolicyGroupKind,
        test_url: Option<String>,
    ) -> usize {
        let mut added = 0usize;
        self.update(true, |ctx| {
            let generated =
                crate::region::generate_region_policy_groups(&ctx.profiles, kind);
            if generated.is_empty() {
                push_notice(
                    ctx,
                    NoticeKind::Info,
                    "No regional profiles detected in connection names",
                );
                return;
            }
            for mut group in generated {
                if let Some(url) = test_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    group.test_url = Some(url.to_string());
                }
                if let Some(existing) = ctx
                    .policy_groups
                    .iter_mut()
                    .find(|g| g.name == group.name && g.kind == group.kind)
                {
                    if existing.members != group.members {
                        existing.members = group.members.clone();
                        added += 1;
                    }
                    continue;
                }
                let base = group.compute_id();
                let mut id = base.clone();
                let mut n = 2usize;
                while ctx.policy_groups.iter().any(|g| g.id == id) {
                    id = format!("{base}-{n}");
                    n += 1;
                }
                group.id = id;
                ctx.policy_groups.push(group);
                added += 1;
            }
            let total = ctx.policy_groups.len();
            push_notice(
                ctx,
                if added > 0 {
                    NoticeKind::Success
                } else {
                    NoticeKind::Info
                },
                if added > 0 {
                    format!("Generated {added} region policy groups ({total} total)")
                } else {
                    "Region policy groups are already up to date".to_string()
                },
            );
        });
        added
    }

    fn set_profile_chain(&self, id: &str, target: Option<&str>) -> bool {
        let mut ok = false;
        self.update(true, |ctx| {
            let Some(idx) = ctx.profiles.iter().position(|p| p.id == id) else {
                return;
            };
            let target_clean = target
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            if let Some(target) = target_clean.as_deref() {
                let is_self = ctx.profiles[idx].id == target
                    || ctx.profiles[idx].remarks.eq_ignore_ascii_case(target);
                if is_self {
                    push_notice(ctx, NoticeKind::Warning, "A profile can't detour through itself");
                    return;
                }
                let exists = ctx.profiles.iter().any(|p| {
                    p.id == target || p.remarks.eq_ignore_ascii_case(target)
                });
                if !exists {
                    push_notice(ctx, NoticeKind::Warning, "Chain target not found");
                    return;
                }
            }
            let profile = &mut ctx.profiles[idx];
            profile.detour = target_clean.clone();
            profile.previous_proxy = None;
            profile.next_proxy = None;
            let name = profile.display_name().to_string();
            ok = true;
            match &target_clean {
                Some(target) => push_notice(
                    ctx,
                    NoticeKind::Info,
                    format!("Chained {name} through {target}"),
                ),
                None => push_notice(ctx, NoticeKind::Info, format!("Cleared chain for {name}")),
            }
        });
        ok
    }

    fn set_profile_transport(&self, id: &str, transport: Option<TransportOverrides>) -> bool {
        let mut ok = false;
        self.update(true, |ctx| {
            let Some(profile) = ctx.profiles.iter_mut().find(|p| p.id == id) else {
                return;
            };
            profile.transport = transport;
            let name = profile.display_name().to_string();
            ok = true;
            push_notice(
                ctx,
                NoticeKind::Info,
                if ctx
                    .profiles
                    .iter()
                    .find(|p| p.id == id)
                    .and_then(|p| p.transport.as_ref())
                    .is_some()
                {
                    format!("Updated transport tuning for {name}")
                } else {
                    format!("Cleared transport tuning for {name}")
                },
            );
        });
        ok
    }

    fn build_full_config(&self, id: &str) -> Result<String, String> {
        let (profile, settings, all_profiles, groups) = {
            let ctx = lock(&self.state);
            let profile = ctx
                .profiles
                .iter()
                .find(|p| p.id == id)
                .cloned()
                .ok_or_else(|| "Connection not found".to_string())?;
            (
                profile,
                ctx.settings.clone(),
                ctx.profiles.clone(),
                ctx.policy_groups.clone(),
            )
        };
        let choice = resolve_profile_core(&profile, &settings)?;
        let mixed_port = settings.mixed_port;
        let template = match choice {
            CoreChoice::Xray => settings.xray_template.as_deref(),
            _ => settings.sing_box_template.as_deref(),
        };
        let value = if profile.protocol == Protocol::Custom {
            build_custom_runtime_config(&profile, choice, mixed_port, template)
                .map_err(|e| e.to_string())?
        } else {
            match choice {
                CoreChoice::Xray => build_xray_config_with_settings(
                    &profile,
                    &all_profiles,
                    &groups,
                    &SingleOptions { mixed_port },
                    template,
                    &settings,
                )
                .map_err(|e| e.to_string())?,
                _ => {
                    let has_chain = profile
                        .detour
                        .as_deref()
                        .or(profile.previous_proxy.as_deref())
                        .or(profile.next_proxy.as_deref())
                        .map(str::trim)
                        .is_some_and(|s| !s.is_empty());
                    if has_chain {
                        let sing_profiles: Vec<Profile> = all_profiles
                            .iter()
                            .filter(|p| p.protocol != Protocol::Custom)
                            .filter(|p| {
                                matches!(
                                    resolve_profile_core(p, &settings),
                                    Ok(CoreChoice::SingBox)
                                )
                            })
                            .filter(|p| sing_box_supported(p).is_ok())
                            .cloned()
                            .collect();
                        let opts = PoolOptions {
                            mixed_port,
                            api_port: settings.api_port,
                            active_tag: Some(&profile.id),
                            bypass_lan: settings.bypass_lan,
                        };
                        build_singbox_pool_with_settings(
                            &sing_profiles,
                            &groups,
                            &opts,
                            template,
                            &settings,
                        )
                        .map_err(|e| e.to_string())?
                    } else {
                        build_singbox_single_with_settings(
                            &profile,
                            &SingleOptions { mixed_port },
                            template,
                            &settings,
                        )
                        .map_err(|e| e.to_string())?
                    }
                }
            }
        };
        serde_json::to_string_pretty(&value).map_err(|e| e.to_string())
    }

    fn full_config(&self, id: &str) -> Result<String, String> {
        self.build_full_config(id)
    }

    fn export_full_config_to_file(&self, id: &str, path: &Path) -> Result<(), String> {
        let text = self.build_full_config(id)?;
        crate::backup::write_private_file(path, &format!("{text}\n"))?;
        Ok(())
    }

    // ---- routing rules / geo sources ------------------------------------

    fn update_routing(self: &Arc<Self>, routing: RoutingSettings) {
        let mut settings = { lock(&self.state).settings.clone() };
        settings.routing = routing;
        self.update_settings(settings);
    }

    fn update_dns(self: &Arc<Self>, dns: crate::model::DnsSettings) {
        let mut settings = { lock(&self.state).settings.clone() };
        settings.dns = dns;
        self.update_settings(settings);
    }

    fn import_rules_text(self: &Arc<Self>, text: &str, replace: bool) -> Result<usize, String> {
        let parsed = parse_rules_text(text)?;
        let count = parsed.len();
        let mut settings = { lock(&self.state).settings.clone() };
        if replace {
            settings.routing.rules = parsed;
        } else {
            settings.routing.rules.extend(parsed);
        }
        self.update_settings(settings);
        Ok(count)
    }

    fn import_rules_file(self: &Arc<Self>, path: &Path, replace: bool) -> Result<usize, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("could not read {}: {e}", path.display()))?;
        self.import_rules_text(&text, replace)
    }

    fn import_rules_url(self: &Arc<Self>, url: String, replace: bool) {
        if url.trim().is_empty() {
            return;
        }
        self.update(false, |ctx| {
            push_notice(ctx, NoticeKind::Info, "Fetching routing rules…");
        });
        spawn_tracked(self, move |inner| {
            if inner.shutdown.load(Ordering::SeqCst) {
                return;
            }
            let url = url.trim().to_string();
            if url::Url::parse(&url)
                .ok()
                .is_none_or(|u| !matches!(u.scheme(), "http" | "https"))
            {
                inner.update(false, |ctx| {
                    push_notice(ctx, NoticeKind::Error, "Routing rule URL must be http(s)");
                });
                return;
            }
            let client = match reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(20))
                .build()
            {
                Ok(c) => c,
                Err(e) => {
                    inner.update(false, |ctx| {
                        push_notice(
                            ctx,
                            NoticeKind::Error,
                            format!("Rules request failed: {}", short(&e.to_string(), 120)),
                        );
                    });
                    return;
                }
            };
            let response = match client.get(&url).send() {
                Ok(r) => r,
                Err(e) => {
                    inner.update(false, |ctx| {
                        push_notice(
                            ctx,
                            NoticeKind::Error,
                            format!("Rules download failed: {}", short(&e.without_url().to_string(), 120)),
                        );
                    });
                    return;
                }
            };
            if !response.status().is_success() {
                let status = response.status();
                inner.update(false, |ctx| {
                    push_notice(
                        ctx,
                        NoticeKind::Error,
                        format!("Rules download failed: HTTP {status}"),
                    );
                });
                return;
            }
            let text = match crate::bounded_body(response, 8 * 1024 * 1024) {
                Ok(t) => String::from_utf8_lossy(&t).into_owned(),
                Err(e) => {
                    inner.update(false, |ctx| {
                        push_notice(
                            ctx,
                            NoticeKind::Error,
                            format!("Rules download failed: {}", short(&e.to_string(), 120)),
                        );
                    });
                    return;
                }
            };
            match inner.import_rules_text(&text, replace) {
                Ok(n) => inner.update(false, |ctx| {
                    push_notice(
                        ctx,
                        NoticeKind::Success,
                        format!("Imported {n} routing rules from URL"),
                    );
                }),
                Err(e) => inner.update(false, |ctx| {
                    push_notice(
                        ctx,
                        NoticeKind::Error,
                        format!("Invalid routing rules: {}", short(&e, 140)),
                    );
                }),
            }
        });
    }

    fn update_geo_sources(self: &Arc<Self>) {
        spawn_tracked(self, move |inner| {
            if inner.shutdown.load(Ordering::SeqCst) {
                return;
            }
            let routing = { lock(&inner.state).settings.routing.clone() };
            let geo_dir = inner.dir.join("geo");
            if let Err(e) = std::fs::create_dir_all(&geo_dir) {
                inner.update(false, |ctx| {
                    push_notice(
                        ctx,
                        NoticeKind::Error,
                        format!("Could not create geo folder: {e}"),
                    );
                });
                return;
            }
            let client = match reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(30))
                .build()
            {
                Ok(c) => c,
                Err(e) => {
                    inner.update(false, |ctx| {
                        push_notice(
                            ctx,
                            NoticeKind::Error,
                            format!("Geo update failed: {}", short(&e.to_string(), 120)),
                        );
                    });
                    return;
                }
            };
            let mut fetched: Vec<String> = Vec::new();
            let mut errors: Vec<String> = Vec::new();
            let geo_base = {
                let u = routing.geo_source_url.trim();
                if u.is_empty() {
                    "https://github.com/v2fly/geoip/releases/latest/download/"
                } else {
                    u
                }
            };
            let geo_base = geo_base.trim_end_matches('/');
            let mut targets: Vec<(String, String)> = Vec::new();
            if routing.geo_source_url.trim().ends_with(".dat") {
                let name = if routing.geo_source_url.contains("geosite") {
                    "geosite.dat"
                } else {
                    "geoip.dat"
                };
                targets.push((routing.geo_source_url.trim().to_string(), name.to_string()));
            } else {
                targets.push((format!("{geo_base}/geoip.dat"), "geoip.dat".to_string()));
                targets.push((format!("{geo_base}/geosite.dat"), "geosite.dat".to_string()));
            }
            for (url, name) in targets {
                match download_to_file(&client, &url, &geo_dir.join(&name)) {
                    Ok(()) => fetched.push(name),
                    Err(e) => errors.push(format!("{name}: {e}")),
                }
            }
            // Download referenced sing-box .srs rule sets next to the geo files.
            let srs_base = {
                let u = routing.srs_source_url.trim();
                if u.is_empty() {
                    "https://github.com/SagerNet/sing-geosite/raw/rule-set/"
                } else {
                    u
                }
            };
            let srs_base = srs_base.trim_end_matches('/');
            let mut wanted: Vec<(String, String)> = Vec::new();
            for rule in &routing.rules {
                for name in &rule.geosite {
                    let name = name.trim().trim_start_matches("geosite:").to_ascii_lowercase();
                    if !name.is_empty()
                        && !name.starts_with("custom:")
                        && !wanted.iter().any(|(k, _)| k == &format!("geosite-{name}"))
                    {
                        wanted.push((
                            format!("geosite-{name}"),
                            format!("{srs_base}/geosite-{name}.srs"),
                        ));
                    }
                }
                for name in &rule.geoip {
                    let name = name.trim().trim_start_matches("geoip:").to_ascii_lowercase();
                    if !name.is_empty() && !wanted.iter().any(|(k, _)| k == &format!("geoip-{name}")) {
                        let base = if srs_base.contains("sing-geosite") {
                            srs_base.replace("sing-geosite", "sing-geoip")
                        } else {
                            srs_base.to_string()
                        };
                        wanted.push((format!("geoip-{name}"), format!("{base}/geoip-{name}.srs")));
                    }
                }
            }
            for (name, url) in wanted.into_iter().take(64) {
                if !name.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.@!".contains(&c)) {
                    errors.push("Invalid rule-set name".into());
                    continue;
                }
                match download_to_file(&client, &url, &geo_dir.join(format!("{name}.srs"))) {
                    Ok(()) => fetched.push(format!("{name}.srs")),
                    Err(e) => errors.push(format!("{name}.srs: {e}")),
                }
            }
            if !routing.route_rules_template_source_url.trim().is_empty() {
                let url = routing.route_rules_template_source_url.trim().to_string();
                match download_to_file(&client, &url, &geo_dir.join("route-rules-template.json")) {
                    Ok(()) => fetched.push("route-rules-template.json".to_string()),
                    Err(e) => errors.push(format!("route-rules-template.json: {e}")),
                }
            }
            let ok = !fetched.is_empty();
            if ok {
                inner.update(true, |ctx| ctx.settings.routing.last_geo_update = Some(now_unix()));
            }
            inner.update(false, |ctx| {
                if ok {
                    push_notice(
                        ctx,
                        NoticeKind::Success,
                        format!(
                            "Geo sources updated ({} files{})",
                            fetched.len(),
                            if errors.is_empty() {
                                String::new()
                            } else {
                                format!("; {} failed", errors.len())
                            }
                        ),
                    );
                } else {
                    push_notice(
                        ctx,
                        NoticeKind::Error,
                        format!(
                            "Geo update failed: {}",
                            short(&errors.join("; "), 160)
                        ),
                    );
                }
            });
        });
    }

    // ---- v2rayN import --------------------------------------------------

    fn import_v2rayn(self: &Arc<Self>, db_path: Option<PathBuf>) {
        self.update(false, |ctx| {
            if ctx.busy_importing > 0 {
                push_notice(ctx, NoticeKind::Info, "A v2rayN import is already running");
                return;
            }
            ctx.busy_importing += 1;
        });
        if lock(&self.state).busy_importing == 0 {
            return;
        }
        spawn_tracked(self, move |inner| {
            let path = db_path.or_else(crate::v2rayn::v2rayn_default_path);
            let Some(path) = path else {
                inner.update(false, |ctx| {
                    ctx.busy_importing = ctx.busy_importing.saturating_sub(1);
                    push_notice(
                        ctx,
                        NoticeKind::Error,
                        "v2rayN database not found — is v2rayN installed?",
                    );
                });
                return;
            };
            let result = {
                let mut ctx = lock(&inner.state);
                let mut pstate = ctx.persisted();
                let res = import_to_state(&mut pstate, &path);
                match res {
                    Ok(summary) => {
                        ctx.subscriptions = pstate.subscriptions;
                        ctx.profiles = pstate.profiles;
                        // Keep runtime active/selected consistent with imported ids.
                        if let Some(a) = ctx.active_id.clone()
                            && !ctx.profiles.iter().any(|p| p.id == a)
                        {
                            ctx.active_id = None;
                        }
                        if let Some(s) = ctx.selected_id.clone()
                            && !ctx.profiles.iter().any(|p| p.id == s)
                        {
                            ctx.selected_id = None;
                        }
                        ctx.busy_importing = ctx.busy_importing.saturating_sub(1);
                        inner.enqueue_save(&ctx);
                        push_notice(
                            &mut ctx,
                            NoticeKind::Success,
                            format!(
                                "Imported {} connections and {} subscriptions from v2rayN ({} skipped)",
                                summary.profiles_added,
                                summary.subscriptions_added,
                                summary.profiles_skipped
                            ),
                        );
                        Ok(())
                    }
                    Err(e) => {
                        ctx.busy_importing = ctx.busy_importing.saturating_sub(1);
                        push_notice(
                            &mut ctx,
                            NoticeKind::Error,
                            format!(
                                "v2rayN import failed: {} — check the database path",
                                short(&e.to_string(), 140)
                            ),
                        );
                        Err(())
                    }
                }
            };
            let _ = result;
            inner.update(false, |ctx| {
                let _ = ctx;
            });
        });
    }

    // ---- shutdown -------------------------------------------------------

    fn shutdown(&self) {
        if self.shutdown.swap(true, Ordering::SeqCst) {
            return;
        }
        // Scheduler first.
        notify_scheduler(self);
        let handle = lock(&self.sched_handle).take();
        if let Some(h) = handle {
            let _ = h.join();
        }
        // Engine child + monitor.
        {
            let mut eng = lock(&self.engine);
            eng.stop();
        }
        // System proxy.
        if self.system_proxy_applied.swap(false, Ordering::SeqCst) {
            let settings = lock(&self.state).settings.clone();
            let mut detailed = settings.system_proxy_settings.clone();
            detailed.mode = "clear".to_string();
            let _ = crate::system_proxy::apply_settings(&detailed, settings.mixed_port, false);
        }
        // Give workers a brief chance to finish, then flush persistence.
        let deadline = Instant::now() + Duration::from_millis(2000);
        let mut count = lock(&self.active_workers);
        while *count > 0 {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let (guard, _) = self
                .workers_cv
                .wait_timeout(count, deadline - now)
                .unwrap_or_else(|e| e.into_inner());
            count = guard;
        }
        drop(count);
        {
            let mut ctx = lock(&self.state);
            if ctx.stats_dirty {
                let persisted = ctx.persisted();
                ctx.stats_dirty = false;
                self.saver.enqueue(persisted);
            }
        }
        self.saver.shutdown();
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.shutdown();
    }
}

// ---------------------------------------------------------------------------
// Backend

#[derive(Clone)]
pub struct Backend {
    inner: Arc<Inner>,
}

impl Backend {
    /// Load persisted state from `dir` (may not exist). Performs no network
    /// or process I/O; discovers core binaries for availability and starts the
    /// auto-update scheduler only when enabled in settings.
    pub fn load(dir: PathBuf, wake: Wake) -> Backend {
        let mut persisted = load_state(&dir);
        persisted.settings = sanitize_settings(persisted.settings);
        let cores = engine::core_available(&persisted.settings);
        let engine = Engine::new(dir.join("run"), dir.join("logs/core.log"));
        let saver = Saver::new(dir.clone());
        let ctx = Ctx::new(persisted, cores);
        let inner = Arc::new(Inner {
            dir: dir.clone(),
            wake,
            state: Mutex::new(ctx),
            engine: Mutex::new(engine),
            run_dir: dir.join("run"),
            saver,
            shutdown: AtomicBool::new(false),
            system_proxy_applied: AtomicBool::new(false),
            proxy_warned: AtomicBool::new(false),
            sched_lock: Mutex::new(()),
            sched_cv: Condvar::new(),
            sched_running: AtomicBool::new(false),
            sched_handle: Mutex::new(None),
            active_workers: Mutex::new(0),
            workers_cv: Condvar::new(),
            last_stats_save: Mutex::new(Instant::now() - Duration::from_secs(10)),
        });
        let auto_hours = lock(&inner.state).settings.auto_update_hours;
        let geo_hours = lock(&inner.state).settings.routing.geo_update_interval_hours;
        if auto_hours > 0 || geo_hours > 0 {
            start_scheduler(&inner);
        }
        Backend { inner }
    }

    pub fn snapshot(&self) -> Snapshot {
        lock(&self.inner.state).snapshot.clone()
    }

    pub fn revision(&self) -> u64 {
        lock(&self.inner.state).revision
    }

    pub fn config_dir(&self) -> &Path {
        &self.inner.dir
    }

    pub fn add_subscription(&self, url: String, name: Option<String>) {
        self.inner.add_subscription(url, name);
    }

    pub fn refresh_subscription(&self, id: &str) {
        self.inner.refresh_subscription(id);
    }

    /// Refresh one subscription, optionally forcing the running local proxy.
    pub fn refresh_subscription_with_proxy(&self, id: &str, use_proxy: bool) {
        self.inner.refresh_subscription_with(id, Some(use_proxy));
    }

    pub fn refresh_all(&self) {
        self.inner
            .refresh_all(SubscriptionRefreshOptions::default());
    }

    /// Refresh subscriptions with explicit workflow options.
    pub fn refresh_all_with(&self, options: SubscriptionRefreshOptions) {
        self.inner.refresh_all(options);
    }

    pub fn remove_subscription(&self, id: &str) {
        self.inner.remove_subscription(id);
    }

    pub fn rename_subscription(&self, id: &str, name: &str) {
        self.inner.rename_subscription(id, name);
    }

    /// Validate and save the per-subscription settings editor fields.
    pub fn update_subscription_settings(
        &self,
        id: &str,
        edit: SubscriptionEdit,
    ) -> Result<(), String> {
        self.inner.update_subscription_settings(id, edit)
    }

    /// Reorder subscriptions/groups (sort field) using Up/Down/Top/Bottom.
    pub fn reorder_subscriptions(&self, ids: &[String], action: ReorderAction) -> usize {
        self.inner.reorder_subscriptions(ids, action)
    }

    /// Persist a group's collapsed state in the connections list.
    pub fn set_subscription_collapsed(&self, id: &str, collapsed: bool) {
        self.inner.set_subscription_collapsed(id, collapsed);
    }

    /// Export a group's share links, optionally as a Base64 link list.
    pub fn export_group_links(&self, sub_id: &str, base64: bool) -> String {
        self.inner.export_group_links(sub_id, base64)
    }

    pub fn import_links(&self, text: &str, group_name: Option<&str>) {
        self.inner.import_links(text, group_name);
    }

    pub fn delete_profile(&self, id: &str) {
        self.inner.delete_profile(id);
    }

    /// Add a manually configured server profile. Returns its id or a
    /// user-facing validation error.
    pub fn add_profile(&self, profile: Profile) -> Result<String, String> {
        self.inner.add_profile(profile)
    }

    /// Replace an existing server profile (keeping its id stable).
    pub fn update_profile(&self, profile: Profile) -> Result<String, String> {
        self.inner.update_profile(profile)
    }

    /// Add when the id is missing/unknown, otherwise update.
    pub fn save_profile(&self, profile: Profile) -> Result<String, String> {
        self.inner.save_profile(profile)
    }

    /// Duplicate a profile with a new unique id (remarks suffixed "(copy)").
    pub fn clone_profile(&self, id: &str) -> Option<String> {
        self.inner.clone_profile(id)
    }

    /// Edit only a profile's remarks.
    pub fn rename_profile(&self, id: &str, remarks: &str) -> bool {
        self.inner.rename_profile(id, remarks)
    }

    /// Batch move profiles to a group id (`None` = ungrouped).
    pub fn move_profiles_to_group(&self, ids: &[String], sub_id: Option<&str>) -> usize {
        self.inner.move_profiles_to_group(ids, sub_id)
    }

    /// Batch move profiles up/down/top/bottom within their own group.
    pub fn reorder_profiles(&self, ids: &[String], action: ReorderAction) -> usize {
        self.inner.reorder_profiles(ids, action)
    }

    /// Drag-and-drop helper: place `drag_id` right before `target_id`.
    pub fn move_profile_before(&self, drag_id: &str, target_id: &str) -> bool {
        self.inner.move_profile_before(drag_id, target_id)
    }

    /// Batch delete profiles. Returns the number removed.
    pub fn delete_profiles(&self, ids: &[String]) -> usize {
        self.inner.delete_profiles(ids)
    }

    /// Sort profiles (optionally only one group) by latency test result.
    pub fn sort_profiles_by_delay(&self, sub_id: Option<&str>, ascending: bool) -> usize {
        self.inner.sort_profiles_by_delay(sub_id, ascending)
    }

    /// Remove duplicate profiles honouring `settings.keep_older_on_dedupe`.
    pub fn remove_duplicate_profiles(&self) -> usize {
        self.inner.remove_duplicate_profiles()
    }

    /// Remove profiles marked insecure (`allow_insecure` or missing TLS).
    pub fn remove_insecure_profiles(&self) -> usize {
        self.inner.remove_insecure_profiles()
    }

    /// Remove profiles whose latest latency test failed.
    pub fn remove_failed_profiles(&self) -> usize {
        self.inner.remove_failed_profiles()
    }

    /// Export selected profile share links, one per line.
    pub fn export_profiles_links(&self, ids: &[String]) -> String {
        self.inner.export_profiles_links(ids)
    }

    /// Export selected profile share links, either plain or Base64-encoded.
    pub fn export_profiles_links_with(&self, ids: &[String], base64: bool) -> String {
        let ctx = lock(&self.inner.state);
        let profiles = ids
            .iter()
            .filter_map(|id| ctx.profiles.iter().find(|p| &p.id == id));
        export_profile_links_text(profiles, base64)
    }

    /// Export selected profiles as v2rayN internal `v2rayn://` URIs, one per line.
    pub fn export_profiles_v2rayn_uris(&self, ids: &[String]) -> String {
        let ctx = lock(&self.inner.state);
        let profiles = ids
            .iter()
            .filter_map(|id| ctx.profiles.iter().find(|p| &p.id == id));
        crate::v2rayn_uri::export_inner_uris(profiles)
    }

    /// Serialize the full persisted state as a versioned local backup JSON string.
    pub fn protect_state(&self, enabled: bool) -> Result<(), String> {
        let state = self.inner.backup_state();
        let initial = serde_json::to_string(&state).map_err(|e|e.to_string())?;
        crate::vault::set_protection(self.config_dir(), enabled, &initial)
    }

    pub fn backup_json(&self) -> Result<String, String> {
        self.inner.backup_json()
    }

    /// Write a local backup file (0600 on Unix) and return its size/summary.
    pub fn export_backup_to_file(&self, path: &Path) -> Result<BackupExportInfo, String> {
        self.inner.export_backup_to_file(path)
    }

    /// Validate a backup file without applying it.
    pub fn validate_backup_file(&self, path: &Path) -> Result<crate::backup::BackupSummary, String> {
        crate::backup::validate_backup_file(path).map(|(_, summary)| summary)
    }

    /// Validate backup text (envelope or raw state JSON) without applying it.
    pub fn validate_backup_text(&self, text: &str) -> Result<crate::backup::BackupSummary, String> {
        crate::backup::parse_backup(text).map(|(_, summary)| summary)
    }

    /// Restore backup text using merge (default) or replace semantics.
    pub fn restore_backup_text(
        &self,
        text: &str,
        mode: crate::backup::RestoreMode,
    ) -> Result<crate::backup::RestoreSummary, String> {
        self.inner.restore_backup_text(text, mode)
    }

    /// Read, validate and restore a local backup file.
    pub fn restore_backup_file(
        &self,
        path: &Path,
        mode: crate::backup::RestoreMode,
    ) -> Result<crate::backup::RestoreSummary, String> {
        let text = crate::backup::read_backup_file(path)?;
        self.inner.restore_backup_text(&text, mode)
    }

    /// Reset subscriptions, profiles, policy groups and settings to defaults (stops a running core).
    pub fn reset_configuration(&self) {
        self.inner.reset_configuration();
    }

    /// Test WebDAV credentials/URL by creating the directory and a probe file.
    pub fn webdav_check(&self, settings: &WebDavSettings) -> Result<(), String> {
        crate::webdav::check_connection(settings)
    }

    /// Serialize a backup without the WebDAV account used to upload it.
    pub fn remote_backup_json(&self) -> Result<String, String> {
        self.inner.remote_backup_json()
    }

    /// Upload the current backup JSON to WebDAV.
    pub fn webdav_backup(&self, settings: &WebDavSettings) -> Result<(), String> {
        let text = self.remote_backup_json()?;
        crate::webdav::put_backup(settings, &text)
    }

    /// Download the remote WebDAV backup JSON (not applied).
    pub fn webdav_download(&self, settings: &WebDavSettings) -> Result<String, String> {
        crate::webdav::get_backup(settings)
    }

    /// Clear all per-profile traffic statistics.
    pub fn clear_all_statistics(&self) {
        self.inner.clear_all_statistics();
    }

    /// Explicitly look up the current connection's exit IP / country / ASN.
    pub fn lookup_ip_info(&self, id: Option<&str>) {
        self.inner.lookup_ip_info(id);
    }

    pub fn copy_link(&self, id: &str) -> Option<String> {
        self.inner.copy_link(id)
    }

    /// Add a full-raw-config profile (Xray or sing-box JSON). Returns its id.
    pub fn add_custom_profile(
        &self,
        remarks: &str,
        config: &str,
        core: Option<CoreChoice>,
    ) -> Option<String> {
        self.inner.add_custom_profile(remarks, config, core)
    }

    /// Alias for [`Backend::add_custom_profile`].
    pub fn import_custom_config(
        &self,
        remarks: &str,
        config: &str,
        core: Option<CoreChoice>,
    ) -> Option<String> {
        self.inner.add_custom_profile(remarks, config, core)
    }

    /// Create a policy group referencing profile ids/remarks or other groups.
    pub fn create_policy_group(
        &self,
        name: String,
        kind: PolicyGroupKind,
        members: Vec<String>,
        test_url: Option<String>,
        interval_secs: u32,
    ) -> Option<String> {
        self.inner
            .create_policy_group(name, kind, members, test_url, interval_secs)
    }

    /// Convenience wrapper creating a policy group with default URL-test timings.
    pub fn add_policy_group(
        &self,
        name: String,
        kind: PolicyGroupKind,
        members: Vec<String>,
    ) -> Option<String> {
        self.inner.create_policy_group(name, kind, members, None, 0)
    }

    pub fn delete_policy_group(&self, id: &str) {
        self.inner.delete_policy_group(id);
    }

    /// Generate/update a policy group for one region; returns the group id.
    pub fn generate_region_group(
        &self,
        region: &str,
        name: Option<&str>,
        kind: PolicyGroupKind,
    ) -> Option<String> {
        self.inner.generate_region_group(region, name, kind)
    }

    /// Generate/update one policy group per detected region; returns count changed.
    pub fn generate_region_groups(
        &self,
        kind: PolicyGroupKind,
        test_url: Option<String>,
    ) -> usize {
        self.inner.generate_region_groups(kind, test_url)
    }

    /// Set or clear a profile's proxy-chain detour target (id or remarks).
    pub fn set_profile_chain(&self, id: &str, target: Option<&str>) -> bool {
        self.inner.set_profile_chain(id, target)
    }

    /// Set or clear per-profile transport tuning overrides.
    pub fn set_profile_transport(&self, id: &str, transport: Option<TransportOverrides>) -> bool {
        self.inner.set_profile_transport(id, transport)
    }

    /// Build the full client config JSON for a profile (for clipboard/export).
    pub fn full_config(&self, id: &str) -> Result<String, String> {
        self.inner.full_config(id)
    }

    /// Clipboard helper: returns the full client config JSON string.
    pub fn copy_full_config(&self, id: &str) -> Result<String, String> {
        self.inner.full_config(id)
    }

    /// Write the full client config JSON for a profile to `path` (0600 on Unix).
    pub fn export_full_config_to_file(&self, id: &str, path: &Path) -> Result<(), String> {
        self.inner.export_full_config_to_file(id, path)
    }

    /// Alias for [`Backend::export_full_config_to_file`].
    pub fn export_config_to_file(&self, id: &str, path: &Path) -> Result<(), String> {
        self.inner.export_full_config_to_file(id, path)
    }

    pub fn select_profile(&self, id: Option<&str>) {
        self.inner.select_profile(id);
    }

    pub fn connect(&self, id: &str) {
        self.inner.connect(id);
    }

    pub fn disconnect(&self) {
        self.inner.disconnect();
    }

    pub fn reconnect(&self) {
        self.inner.reconnect();
    }

    pub fn test_tcp(&self, ids: Vec<String>) {
        self.inner.test_tcp(ids);
    }

    pub fn test_real(&self, ids: Vec<String>) {
        self.inner.test_real(ids);
    }

    /// Download speed-test selected profiles through isolated transient cores.
    pub fn test_speed(&self, ids: Vec<String>) {
        self.inner.test_speed(ids);
    }

    /// UDP delay-test selected profiles to `Settings.udp_test_target`.
    pub fn test_udp(&self, ids: Vec<String>) {
        self.inner.test_udp(ids);
    }

    /// Clear failed entries from the runtime latency/speed/UDP result maps.
    pub fn remove_invalid_results(&self) -> usize {
        self.inner.remove_invalid_results()
    }

    /// Alias for [`Backend::remove_invalid_results`].
    pub fn clear_failed_results(&self) -> usize {
        self.inner.remove_invalid_results()
    }

    pub fn test_all(&self, real: bool) {
        self.inner.test_all(real);
    }

    /// Re-read the core log tail into the snapshot (for the log viewer auto-refresh).
    pub fn refresh_core_log(&self) {
        self.inner.refresh_core_log();
    }

    /// Clear app logs and truncate `logs/core.log`.
    pub fn clear_logs(&self) {
        self.inner.clear_logs();
    }

    /// Refresh active connections from the Clash API `/connections`.
    pub fn refresh_clash_connections(&self) {
        self.inner.refresh_clash_connections();
    }

    /// Refresh proxy groups from the Clash API `/proxies`.
    pub fn refresh_clash_proxies(&self) {
        self.inner.refresh_clash_proxies();
    }

    /// Close one active connection via `DELETE /connections/:id`.
    pub fn close_clash_connection(&self, id: &str) {
        self.inner.close_clash_connection(id.to_string());
    }

    /// Close all active connections via `DELETE /connections`.
    pub fn close_all_clash_connections(&self) {
        self.inner.close_all_clash_connections();
    }

    /// Switch a member of a Clash proxy group/selector via `PUT /proxies/:group`.
    pub fn switch_clash_proxy(&self, group: &str, member: &str) {
        self.inner
            .switch_clash_proxy(group.to_string(), member.to_string());
    }

    pub fn update_settings(&self, settings: Settings) {
        self.inner.update_settings(settings);
    }

    /// Spawn an elevated copy of Bifrost (pkexec / UAC / osascript). The UI
    /// should quit after this succeeds.
    pub fn restart_elevated(&self) -> Result<(), String> {
        crate::elevation::restart_elevated()
    }

    /// Run the Windows UWP loopback exemption helper (Windows only).
    pub fn enable_uwp_loopback(&self) -> Result<(), String> {
        crate::elevation::enable_uwp_loopback()
    }

    /// Replace routing settings (rules, final outbound, strategies, ports, geo
    /// sources) while keeping the rest of `Settings` intact.
    pub fn update_routing(&self, routing: RoutingSettings) {
        self.inner.update_routing(routing);
    }

    /// Replace DNS settings while keeping the rest of `Settings` intact.
    pub fn update_dns(&self, dns: crate::model::DnsSettings) {
        self.inner.update_dns(dns);
    }

    /// Import routing rules from text/JSON; append or replace the rule list.
    pub fn import_routing_rules_text(&self, text: &str, replace: bool) -> Result<usize, String> {
        self.inner.import_rules_text(text, replace)
    }

    /// Import routing rules from a local file (text or JSON).
    pub fn import_routing_rules_file(&self, path: &Path, replace: bool) -> Result<usize, String> {
        self.inner.import_rules_file(path, replace)
    }

    /// Fetch and import routing rules from an http(s) URL on a worker thread.
    pub fn import_routing_rules_url(&self, url: String, replace: bool) {
        self.inner.import_rules_url(url, replace)
    }

    /// Download configured geoip.dat/geosite.dat and referenced rule sets into
    /// `<config_dir>/geo` on a worker thread.
    pub fn update_geo_sources(&self) {
        self.inner.update_geo_sources();
    }

    pub fn import_v2rayn(&self, db_path: Option<PathBuf>) {
        self.inner.import_v2rayn(db_path);
    }

    pub fn v2rayn_default_path() -> Option<PathBuf> {
        crate::v2rayn::v2rayn_default_path()
    }

    pub fn dismiss_notice(&self, id: u64) {
        self.inner.dismiss_notice(id);
    }

    pub fn clear_delays(&self) {
        self.inner.clear_delays();
    }

    pub fn core_availability(&self) -> CoreAvailability {
        lock(&self.inner.state).cores.clone()
    }

    /// Stop scheduler, kill engine children, clear an applied system proxy and
    /// flush state. Idempotent; also invoked from `Drop for Inner`.
    pub fn shutdown(&self) {
        self.inner.shutdown();
    }
}

// ---------------------------------------------------------------------------
// Worker implementations

fn engine_callback(inner: &Arc<Inner>) -> Box<dyn Fn(EngineEvent) + Send + Sync> {
    let weak = Arc::downgrade(inner);
    Box::new(move |event| {
        let Some(inner) = weak.upgrade() else {
            return;
        };
        match event {
            EngineEvent::Traffic(t) => {
                inner.update(false, |ctx| {
                    if matches!(&ctx.engine, EngineStatus::Running { .. }) {
                        ctx.traffic = t;
                    }
                });
            }
            EngineEvent::ProfileTraffic(deltas) => {
                let mut stats_changed = false;
                inner.update(false, |ctx| {
                    if !matches!(&ctx.engine, EngineStatus::Running { .. }) {
                        ctx.profile_speeds.clear();
                        return;
                    }
                    let day = now_unix() / 86_400;
                    let mut speeds: HashMap<String, (u64, u64)> = HashMap::new();
                    for (tag, up, down) in deltas {
                        let profile_id = ctx
                            .profiles
                            .iter()
                            .find(|p| p.id == tag || p.remarks.eq_ignore_ascii_case(&tag))
                            .map(|p| p.id.clone());
                        let Some(pid) = profile_id else {
                            continue;
                        };
                        if up > 0 || down > 0 {
                            speeds.insert(pid.clone(), (up, down));
                        }
                        if ctx.settings.stats_enabled && (up > 0 || down > 0) {
                            let entry = ctx.stats.entry(pid).or_default();
                            entry.add(up, down, day);
                            stats_changed = true;
                        }
                    }
                    ctx.profile_speeds = speeds;
                    if stats_changed {
                        ctx.stats_dirty = true;
                    }
                });
                if stats_changed {
                    let mut last = lock(&inner.last_stats_save);
                    if last.elapsed() >= Duration::from_secs(5) {
                        *last = Instant::now();
                        drop(last);
                        let mut ctx = lock(&inner.state);
                        if ctx.stats_dirty {
                            let persisted = ctx.persisted();
                            ctx.stats_dirty = false;
                            inner.saver.enqueue(persisted);
                        }
                    }
                }
            }
            EngineEvent::Connections(records) => {
                inner.update(false, |ctx| {
                    if matches!(&ctx.engine, EngineStatus::Running { .. }) {
                        ctx.clash_connections = records;
                        ctx.clash_error = None;
                    } else {
                        ctx.clash_connections.clear();
                    }
                });
            }
            EngineEvent::Exited { message } => {
                let msg = short(&message, 160);
                inner.update(false, |ctx| {
                    if matches!(
                        &ctx.engine,
                        EngineStatus::Running { .. } | EngineStatus::Starting { .. }
                    ) {
                        ctx.engine = EngineStatus::Failed {
                            message: msg.clone(),
                        };
                        ctx.traffic = Traffic::default();
                        ctx.clash_connections.clear();
                        ctx.clash_proxies.clear();
                        ctx.profile_speeds.clear();
                        ctx.clash_connections.clear();
                        ctx.clash_proxies.clear();
                        ctx.clash_error = None;
                        push_log(ctx, format!("Core exited: {msg}"));
                        push_notice(ctx, NoticeKind::Error, format!("Proxy core exited: {msg}"));
                    }
                });
                inner.clear_proxy_if_applied();
            }
        }
    })
}

fn fail_connect(inner: &Arc<Inner>, profile: &Profile, message: &str) {
    let msg = short(message, 180);
    let display = profile.display_name().to_string();
    let id = profile.id.clone();
    inner.update(false, |ctx| {
        if ctx.active_id.as_deref() == Some(id.as_str()) {
            ctx.engine = EngineStatus::Failed {
                message: msg.clone(),
            };
            ctx.traffic = Traffic::default();
                        ctx.clash_connections.clear();
                        ctx.clash_proxies.clear();
            ctx.profile_speeds.clear();
        }
        push_log(ctx, format!("Connection failed: {msg}"));
        push_notice(
            ctx,
            NoticeKind::Error,
            format!("Could not connect to {display}: {msg}"),
        );
    });
}

fn run_connect(inner: Arc<Inner>, id: String, allow_pool_switch: bool) {
    if inner.shutdown.load(Ordering::SeqCst) {
        return;
    }
    let mut eng = lock(&inner.engine);
    if inner.shutdown.load(Ordering::SeqCst) {
        return;
    }
    let plan = {
        let ctx = lock(&inner.state);
        if ctx.active_id.as_deref() != Some(id.as_str()) {
            return;
        }
        let Some(profile) = ctx.profiles.iter().find(|p| p.id == id).cloned() else {
            return;
        };
        let core = match resolve_profile_core(&profile, &ctx.settings) {
            Ok(CoreChoice::Xray) => CoreKind::Xray,
            Ok(CoreChoice::SingBox) | Ok(CoreChoice::Auto) => CoreKind::SingBox,
            Err(e) => {
                drop(ctx);
                fail_connect(&inner, &profile, &e);
                return;
            }
        };
        let sing_profiles: Vec<Profile> = ctx
            .profiles
            .iter()
            .filter(|p| p.protocol != Protocol::Custom)
            .filter(|p| {
                matches!(resolve_profile_core(p, &ctx.settings), Ok(CoreChoice::SingBox))
            })
            .filter(|p| sing_box_supported(p).is_ok())
            .cloned()
            .collect();
        let all_profiles = ctx.profiles.clone();
        let groups = ctx.policy_groups.clone();
        let settings = ctx.settings.clone();
        (profile, core, sing_profiles, all_profiles, groups, settings)
    };
    let (profile, core, sing_profiles, all_profiles, groups, settings) = plan;
    #[cfg(target_os="linux")]
    let settings = {
        let mut s=settings;
        if s.tun.enabled && s.tun.integration=="linux_helper" && s.tun.auto_route && s.bind_interface.is_empty() {
            match crate::tun_helper::uplink(){
                Ok(name)=>s.bind_interface=name,
                Err(e)=>{fail_connect(&inner,&profile,&e);return;}
            }
        }
        s
    };
    eng.set_log_to_file(settings.log.to_file);

    match core {
        CoreKind::SingBox => {
            let bin = match find_core(CoreKind::SingBox, &settings) {
                Ok(b) => b,
                Err(_) => {
                    eng.stop();
                    inner.clear_proxy_if_applied();
                    fail_connect(
                        &inner,
                        &profile,
                        "sing-box core not found — set its path in Settings",
                    );
                    return;
                }
            };
            if profile.protocol == Protocol::Custom {
                eng.stop();
                inner.clear_proxy_if_applied();
                let opts = SingleOptions {
                    mixed_port: settings.mixed_port,
                };
                match eng.start_custom(
                    &profile,
                    CoreKind::SingBox,
                    &opts,
                    settings.sing_box_template.as_deref(),
                    &bin,
                    Duration::from_millis(5000),
                ) {
                    Ok(()) => {
                        if let Err(e) = ensure_tun_after_start(
                            &inner,
                            &mut eng,
                            core,
                            &profile,
                            &settings,
                            Some(&bin),
                        ) {
                            eng.stop();
                            inner.clear_proxy_if_applied();
                            fail_connect(&inner, &profile, &e);
                            return;
                        }
                        finish_connect(&inner, &mut eng, &profile, core, &settings)
                    }
                    Err(e) => {
                        eng.stop();
                        inner.clear_proxy_if_applied();
                        fail_connect(&inner, &profile, &e.to_string());
                    }
                }
                return;
            }
            let mut started = false;
            let can_switch = allow_pool_switch && eng.current_kind() == Some(CoreKind::SingBox)
                && eng.is_pool()
                && eng.mixed_port() == Some(settings.mixed_port)
                && eng.api_port() == Some(settings.api_port)
                && eng.is_running();
            if can_switch && engine::clash_switch(settings.api_port, &id).is_ok() {
                started = true;
            }
            if !started {
                eng.stop();
                inner.clear_proxy_if_applied();
                let opts = PoolOptions {
                    mixed_port: settings.mixed_port,
                    api_port: settings.api_port,
                    active_tag: Some(&id),
                    bypass_lan: settings.bypass_lan,
                };
                let cb = engine_callback(&inner);
                let pool_res = eng.start_pool_with_groups_settings(
                    &sing_profiles,
                    &groups,
                    &opts,
                    settings.sing_box_template.as_deref(),
                    &settings,
                    &bin,
                    Duration::from_millis(5000),
                    cb,
                );
                match pool_res {
                    Ok(_) => started = true,
                    Err(e) => {
                        let pool_msg = e.to_string();
                        eng.stop();
                        let port_blocked = matches!(&e, engine::EngineError::PortInUse(_));
                        if !port_blocked {
                            // Retry with a single-profile config.
                            match eng.start_singbox_single_with_settings(
                                &profile,
                                &SingleOptions {
                                    mixed_port: settings.mixed_port,
                                },
                                settings.sing_box_template.as_deref(),
                                &settings,
                                &bin,
                                Duration::from_millis(5000),
                            ) {
                                Ok(_) => started = true,
                                Err(_) => {
                                    eng.stop();
                                    inner.clear_proxy_if_applied();
                                    fail_connect(&inner, &profile, &pool_msg);
                                    return;
                                }
                            }
                        } else {
                            inner.clear_proxy_if_applied();
                            fail_connect(&inner, &profile, &pool_msg);
                            return;
                        }
                    }
                }
            }
            if !started {
                fail_connect(&inner, &profile, "sing-box failed to start");
                return;
            }
            if let Err(e) = ensure_tun_after_start(
                &inner,
                &mut eng,
                core,
                &profile,
                &settings,
                Some(&bin),
            ) {
                eng.stop();
                inner.clear_proxy_if_applied();
                fail_connect(&inner, &profile, &e);
                return;
            }
            finish_connect(&inner, &mut eng, &profile, core, &settings);
        }
        CoreKind::Xray => {
            let bin = match find_core(CoreKind::Xray, &settings) {
                Ok(b) => b,
                Err(_) => {
                    eng.stop();
                    inner.clear_proxy_if_applied();
                    fail_connect(
                        &inner,
                        &profile,
                        "xray core not found — set its path in Settings",
                    );
                    return;
                }
            };
            eng.stop();
            inner.clear_proxy_if_applied();
            let opts = SingleOptions {
                mixed_port: settings.mixed_port,
            };
            let result = if profile.protocol == Protocol::Custom {
                eng.start_custom(
                    &profile,
                    CoreKind::Xray,
                    &opts,
                    settings.xray_template.as_deref(),
                    &bin,
                    Duration::from_millis(5000),
                )
            } else {
                eng.start_xray_config_with_settings(
                    &profile,
                    &all_profiles,
                    &groups,
                    &opts,
                    settings.xray_template.as_deref(),
                    &settings,
                    &bin,
                    Duration::from_millis(5000),
                )
            };
            match result {
                Ok(()) => {
                    if let Err(e) = ensure_tun_after_start(
                        &inner,
                        &mut eng,
                        core,
                        &profile,
                        &settings,
                        None,
                    ) {
                        eng.stop();
                        inner.clear_proxy_if_applied();
                        fail_connect(&inner, &profile, &e);
                        return;
                    }
                    finish_connect(&inner, &mut eng, &profile, core, &settings)
                }
                Err(e) => {
                    eng.stop();
                    inner.clear_proxy_if_applied();
                    fail_connect(&inner, &profile, &e.to_string());
                }
            }
        }
    }
}

fn ensure_tun_after_start(
    inner: &Arc<Inner>,
    eng: &mut Engine,
    core: CoreKind,
    profile: &Profile,
    settings: &Settings,
    sing_box_bin: Option<&Path>,
) -> Result<(), String> {
    if !settings.tun.enabled {
        return Ok(());
    }
    #[cfg(target_os="linux")]
    if settings.tun.integration=="linux_helper" {
        return eng.start_helper(settings,engine_callback(inner));
    }
    if settings.tun.route_only_frontend() {
        let bin = match sing_box_bin {
            Some(b) => b.to_path_buf(),
            None => find_core(CoreKind::SingBox, settings).map_err(|_| {
                "TUN route-only mode needs sing-box (install it or set its path in Settings)"
                    .to_string()
            })?,
        };
        eng.start_tun_frontend(
            settings,
            settings.mixed_port,
            &bin,
            Duration::from_millis(1200),
        )
        .map_err(|e| e.to_string())?;
    } else if core == CoreKind::Xray {
        inner.update(false, |ctx| {
            push_notice(
                ctx,
                NoticeKind::Warning,
                "Xray has no native TUN inbound — choose Xray route-only TUN mode to use TUN with Xray profiles",
            );
        });
    } else if profile.protocol == Protocol::Custom {
        inner.update(false, |ctx| {
            push_notice(
                ctx,
                NoticeKind::Warning,
                "Custom full configs keep their own inbounds; use Xray route-only TUN mode for a TUN front-end",
            );
        });
    }
    Ok(())
}

fn finish_connect(
    inner: &Arc<Inner>,
    eng: &mut Engine,
    profile: &Profile,
    core: CoreKind,
    settings: &Settings,
) {
    let id = profile.id.as_str();
    let active_now = { lock(&inner.state).active_id.clone() };
    if active_now.as_deref() != Some(id) {
        if active_now.is_none() {
            eng.stop();
            inner.update(false, |ctx| {
                if ctx.active_id.is_none() {
                    ctx.engine = EngineStatus::Stopped;
                    ctx.traffic = Traffic::default();
                        ctx.clash_connections.clear();
                        ctx.clash_proxies.clear();
                    push_log(ctx, "Disconnected");
                }
            });
        }
        return;
    }
    if settings.system_proxy {
        inner.set_system_proxy(settings, true);
    }
    let display = profile.display_name().to_string();
    let label = core.label();
    inner.update(false, |ctx| {
        if ctx.active_id.as_deref() == Some(id) {
            ctx.engine = EngineStatus::Running {
                core,
                since: now_unix(),
            };
            ctx.traffic = Traffic::default();
                        ctx.clash_connections.clear();
                        ctx.clash_proxies.clear();
            push_log(ctx, format!("Connected to {display} via {label}"));
        }
    });
}

fn spawn_stop_engine_worker(inner: &Arc<Inner>) {
    if inner.shutdown.load(Ordering::SeqCst) {
        return;
    }
    spawn_tracked(inner, move |inner| {
        // If a newer connect reactivated a profile before we ran, skip: its
        // worker will switch/restart the engine under the op mutex.
        let active = { lock(&inner.state).active_id.clone() };
        if active.is_some() {
            return;
        }
        let mut eng = lock(&inner.engine);
        // A newer connection could have completed while we waited for the lock.
        if lock(&inner.state).active_id.is_some() {
            return;
        }
        eng.stop();
        inner.clear_proxy_if_applied();
        drop(eng);
        inner.update(false, |ctx| {
            if ctx.active_id.is_none() {
                push_log(ctx, "Disconnected");
            }
        });
    });
}

fn clear_failed_result_entries(ctx: &mut Ctx) -> usize {
    let before = ctx.delays.len() + ctx.speeds.len() + ctx.udp_delays.len();
    ctx.delays
        .retain(|_, state| !matches!(state, DelayState::Failed { .. }));
    ctx.speeds
        .retain(|_, state| !matches!(state, SpeedState::Failed { .. }));
    ctx.udp_delays
        .retain(|_, state| !matches!(state, UdpState::Failed { .. }));
    let after = ctx.delays.len() + ctx.speeds.len() + ctx.udp_delays.len();
    before.saturating_sub(after)
}

/// Apply autosort / auto-remove-invalid / remove-invalid-results settings after
/// a latency, speed or UDP test batch has finished.
fn apply_post_test_workflow(inner: &Arc<Inner>) {
    let any = {
        let ctx = lock(&inner.state);
        ctx.settings.auto_remove_invalid
            || ctx.settings.auto_sort_after_test
            || ctx.settings.remove_invalid_from_results
    };
    if !any {
        return;
    }
    let mut spawn_stop = false;
    inner.update(true, |ctx| {
        let settings = ctx.settings.clone();
        let mut removed = 0usize;
        let mut sorted = 0usize;
        let mut cleared = 0usize;
        if settings.auto_remove_invalid {
            let ids: HashSet<String> = ctx
                .profiles
                .iter()
                .filter(|p| {
                    matches!(ctx.delays.get(&p.id), Some(DelayState::Failed { .. }))
                        || matches!(ctx.speeds.get(&p.id), Some(SpeedState::Failed { .. }))
                        || matches!(ctx.udp_delays.get(&p.id), Some(UdpState::Failed { .. }))
                })
                .map(|p| p.id.clone())
                .collect();
            if !ids.is_empty() {
                let (n, active_removed) = remove_profiles_from_ctx(ctx, &ids);
                removed = n;
                spawn_stop = active_removed;
            }
        }
        if settings.auto_sort_after_test {
            sorted = sort_profiles_by_delay_in_groups(&mut ctx.profiles, &ctx.delays);
        }
        if settings.remove_invalid_from_results {
            cleared = clear_failed_result_entries(ctx);
        }
        let mut parts = Vec::new();
        if removed > 0 {
            parts.push(format!("removed {removed} invalid"));
        }
        if sorted > 0 {
            parts.push(format!("sorted {sorted} by test result"));
        }
        if cleared > 0 {
            parts.push(format!("cleared {cleared} failed results"));
        }
        if !parts.is_empty() {
            push_notice(
                ctx,
                NoticeKind::Info,
                format!("Auto workflow: {}", parts.join(" · ")),
            );
        }
    });
    if spawn_stop {
        spawn_stop_engine_worker(inner);
    }
}

fn fail_sub_update(inner: &Arc<Inner>, id: &str, msg: &str) {
    let msg = short(msg, 180);
    let mut ctx = lock(&inner.state);
    ctx.busy_refresh.remove(id);
    let mut name = String::new();
    if let Some(sub) = ctx.subscriptions.iter_mut().find(|s| s.id == id) {
        sub.last_error = Some(msg.clone());
        name = sub.name.clone();
    }
    if !name.is_empty() {
        push_notice(
            &mut ctx,
            NoticeKind::Error,
            format!("Failed to update {name}: {msg}"),
        );
    }
    inner.enqueue_save(&ctx);
    ctx.rebuild();
    drop(ctx);
    inner.wake_now();
}

fn fetch_sub_blocking(
    inner: &Arc<Inner>,
    id: &str,
    allow_rename: bool,
    use_proxy_override: Option<bool>,
) {
    if inner.shutdown.load(Ordering::SeqCst) {
        return;
    }
    let (urls, options, pre_resolve, filter, preflight_error) = {
        let mut ctx = lock(&inner.state);
        let Some(sub) = ctx.subscriptions.iter().find(|s| s.id == id) else {
            return;
        };
        if sub.kind != SubKind::Remote {
            return;
        }
        let urls = sub.all_urls();
        let ua = if sub.user_agent.trim().is_empty() {
            ctx.settings.sub_user_agent.clone()
        } else {
            sub.user_agent.trim().to_string()
        };
        let use_proxy = use_proxy_override.unwrap_or(ctx.settings.sub_update_use_proxy);
        let running = matches!(&ctx.engine, EngineStatus::Running { .. });
        let mut preflight_error = None;
        if urls.is_empty() {
            preflight_error = Some("no subscription URL configured".to_string());
        } else if use_proxy && !running {
            preflight_error =
                Some("local proxy is not running — connect first or disable update via proxy".to_string());
        }
        let proxy_url = if use_proxy && preflight_error.is_none() {
            Some(format!("http://127.0.0.1:{}", ctx.settings.mixed_port))
        } else {
            None
        };
        let options = SubFetchOptions {
            user_agent: ua,
            headers_json: sub.headers_json.clone(),
            proxy_url,
            convert_url: ctx.settings.sub_convert_url.clone(),
            convert_target: sub.convert_target.clone(),
        };
        let pre_resolve = sub.effective_pre_resolve(ctx.settings.pre_resolve_domains);
        let filter = sub.filter.trim().to_string();
        if preflight_error.is_none() {
            ctx.busy_refresh.insert(id.to_string());
            ctx.rebuild();
        }
        (urls, options, pre_resolve, filter, preflight_error)
    };
    if let Some(msg) = preflight_error {
        fail_sub_update(inner, id, &msg);
        return;
    }
    inner.wake_now();

    let filter_re = match compile_remarks_filter(&filter) {
        Ok(re) => re,
        Err(_) => None,
    };
    let mut merged = FetchedSubscription::default();
    let mut parsed_profiles: Vec<Profile> = Vec::new();
    let mut skipped = 0usize;
    for url in &urls {
        let fetched = match fetch_subscription_with_options(url, &options) {
            Ok(f) => f,
            Err(e) => {
                let msg = short(&e.to_string(), 140);
                fail_sub_update(inner, id, &msg);
                return;
            }
        };
        if merged.suggested_name.is_none() {
            merged.suggested_name = fetched.suggested_name.clone();
        }
        if merged.usage.is_none() {
            merged.usage = fetched.usage;
        }
        if merged.update_interval_hours.is_none() {
            merged.update_interval_hours = fetched.update_interval_hours;
        }
        for item in parse_subscription_body(&fetched) {
            match item {
                Ok(p) => parsed_profiles.push(p),
                Err(_) => skipped += 1,
            }
        }
    }

    let mut new_profiles = Vec::new();
    let mut seen_keys = HashSet::new();
    for mut p in parsed_profiles {
        if let Some(re) = &filter_re
            && !re.is_match(&p.remarks)
        {
            skipped += 1;
            continue;
        }
        if pre_resolve && pre_resolve_server_domain(&mut p) {
            p.assign_id();
        } else if p.id.trim().is_empty() {
            p.assign_id();
        }
        let key = p.dedupe_key();
        if !seen_keys.insert(key) {
            skipped += 1;
            continue;
        }
        p.sub_id = Some(id.to_string());
        if p.added_at == 0 {
            p.added_at = now_unix();
        }
        new_profiles.push(p);
    }

    let mut need_stop = false;
    let mut updated_profile_ids: Vec<String> = Vec::new();
    {
        let mut ctx = lock(&inner.state);
        ctx.busy_refresh.remove(id);
        let Some(sub_idx) = ctx.subscriptions.iter().position(|s| s.id == id) else {
            inner.enqueue_save(&ctx);
            ctx.rebuild();
            drop(ctx);
            inner.wake_now();
            return;
        };
        if new_profiles.is_empty() {
            let msg = format!("No valid connections ({skipped} skipped)");
            let had_profiles = ctx.profiles.iter().any(|p| p.sub_id.as_deref() == Some(id));
            let name = ctx.subscriptions[sub_idx].name.clone();
            ctx.subscriptions[sub_idx].last_error = Some(msg.clone());
            if merged.usage.is_some() {
                ctx.subscriptions[sub_idx].usage = merged.usage;
            }
            if had_profiles {
                push_notice(
                    &mut ctx,
                    NoticeKind::Warning,
                    format!("{name}: {msg} — keeping previous connections"),
                );
            } else {
                push_notice(&mut ctx, NoticeKind::Error, format!("{name}: {msg}"));
            }
        } else {
            let active_id = ctx.active_id.clone();
            let selected_id = ctx.selected_id.clone();
            let removed: Vec<Profile> = ctx
                .profiles
                .iter()
                .filter(|p| p.sub_id.as_deref() == Some(id))
                .cloned()
                .collect();
            let removed_ids: HashSet<String> = removed.iter().map(|p| p.id.clone()).collect();
            let active_key = active_id
                .as_ref()
                .filter(|aid| removed_ids.contains(*aid))
                .and_then(|aid| {
                    removed
                        .iter()
                        .find(|p| &p.id == aid)
                        .map(|p| p.dedupe_key())
                });
            let selected_was_removed = selected_id
                .as_ref()
                .is_some_and(|sid| removed_ids.contains(sid));
            let selected_key = selected_id
                .as_ref()
                .filter(|sid| removed_ids.contains(*sid))
                .and_then(|sid| {
                    removed
                        .iter()
                        .find(|p| &p.id == sid)
                        .map(|p| p.dedupe_key())
                });
            let mut used_ids: HashSet<String> = ctx
                .profiles
                .iter()
                .filter(|p| p.sub_id.as_deref() != Some(id))
                .map(|p| p.id.clone())
                .collect();
            let mut insert_profiles: Vec<Profile> = Vec::new();
            for mut p in new_profiles {
                let key = p.dedupe_key();
                if let Some(old) = removed.iter().find(|old| old.dedupe_key() == key)
                    && !old.id.trim().is_empty()
                    && !used_ids.contains(&old.id)
                {
                    p.id = old.id.clone();
                }
                if p.id.trim().is_empty() || used_ids.contains(&p.id) {
                    let base = if p.id.trim().is_empty() {
                        p.compute_id()
                    } else {
                        p.id.clone()
                    };
                    let mut candidate = base.clone();
                    let mut n = 2usize;
                    while used_ids.contains(&candidate) {
                        candidate = format!("{base}-{n}");
                        n += 1;
                    }
                    p.id = candidate;
                }
                used_ids.insert(p.id.clone());
                insert_profiles.push(p);
            }
            ctx.profiles.retain(|p| p.sub_id.as_deref() != Some(id));
            ctx.profiles.extend(insert_profiles.iter().cloned());
            let live_ids: HashSet<String> = ctx.profiles.iter().map(|p| p.id.clone()).collect();
            ctx.delays.retain(|k, _| live_ids.contains(k));
            ctx.speeds.retain(|k, _| live_ids.contains(k));
            ctx.udp_delays.retain(|k, _| live_ids.contains(k));
            updated_profile_ids = insert_profiles.iter().map(|p| p.id.clone()).collect();
            if let Some(key) = active_key {
                if let Some(np) = insert_profiles.iter().find(|p| p.dedupe_key() == key) {
                    ctx.active_id = Some(np.id.clone());
                } else {
                    ctx.active_id = None;
                    ctx.engine = EngineStatus::Stopped;
                    ctx.traffic = Traffic::default();
                        ctx.clash_connections.clear();
                        ctx.clash_proxies.clear();
                    need_stop = true;
                }
            }
            if selected_was_removed {
                ctx.selected_id = selected_key.and_then(|key| {
                    insert_profiles
                        .iter()
                        .find(|p| p.dedupe_key() == key)
                        .map(|p| p.id.clone())
                });
            }
            let placeholders_host = host_of(&ctx.subscriptions[sub_idx].url);
            let sub = &mut ctx.subscriptions[sub_idx];
            if allow_rename
                && sub.name == placeholders_host
                && let Some(suggested) = merged
                    .suggested_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            {
                sub.name = suggested.to_string();
            }
            sub.updated_at = Some(now_unix());
            if merged.usage.is_some() {
                sub.usage = merged.usage;
            }
            sub.update_interval_hours = merged.update_interval_hours;
            sub.last_error = None;
            let name = sub.name.clone();
            push_notice(
                &mut ctx,
                NoticeKind::Success,
                format!("Updated {name} — {} connections", insert_profiles.len()),
            );
        }
        inner.enqueue_save(&ctx);
        ctx.rebuild();
    }
    inner.wake_now();
    if need_stop {
        spawn_stop_engine_worker(inner);
    }
    let auto_test = { lock(&inner.state).settings.auto_test_after_update };
    if auto_test
        && !updated_profile_ids.is_empty()
        && !inner.shutdown.load(Ordering::SeqCst)
    {
        inner.test_tcp(updated_profile_ids);
    }
}

// ---------------------------------------------------------------------------
// Auto-update scheduler

fn notify_scheduler(inner: &Inner) {
    let _guard = lock(&inner.sched_lock);
    inner.sched_cv.notify_all();
}

fn start_scheduler(inner: &Arc<Inner>) {
    if inner.shutdown.load(Ordering::SeqCst) {
        return;
    }
    if inner.sched_running.swap(true, Ordering::SeqCst) {
        notify_scheduler(inner);
        return;
    }
    let weak = Arc::downgrade(inner);
    let worker = Arc::downgrade(inner);
    let spawned = thread::Builder::new()
        .name("bifrost-autoupdate".into())
        .spawn(move || scheduler_loop(worker));
    match spawned {
        Ok(handle) => {
            *lock(&inner.sched_handle) = Some(handle);
        }
        Err(_) => {
            inner.sched_running.store(false, Ordering::SeqCst);
        }
    }
    let _ = weak;
}

fn scheduler_loop(weak: Weak<Inner>) {
    let mut last_geo_attempt = 0i64;
    'outer: loop {
        let Some(inner) = weak.upgrade() else {
            return;
        };
        if inner.shutdown.load(Ordering::SeqCst) {
            inner.sched_running.store(false, Ordering::SeqCst);
            return;
        }
        let (hours, geo_interval, last_geo) = {
            let ctx = lock(&inner.state);
            (
                ctx.settings.auto_update_hours,
                ctx.settings.routing.geo_update_interval_hours,
                ctx.settings.routing.last_geo_update,
            )
        };
        let geo_hours = geo_interval;
        if hours == 0 && geo_hours == 0 {
            inner.sched_running.store(false, Ordering::SeqCst);
            return;
        }
        let now = now_unix();
        let due: Vec<String> = if hours == 0 {
            Vec::new()
        } else {
            let ctx = lock(&inner.state);
            let proxy_not_running = ctx.settings.sub_update_use_proxy
                && !matches!(&ctx.engine, EngineStatus::Running { .. });
            if proxy_not_running {
                Vec::new()
            } else {
                let selected = &ctx.settings.sub_update_selected_groups;
                ctx.subscriptions
                    .iter()
                    .filter(|s| {
                        s.kind == SubKind::Remote && s.enabled && !ctx.busy_refresh.contains(&s.id)
                    })
                    .filter(|s| selected.is_empty() || selected.contains(&s.id))
                    .filter(|s| {
                        let interval = match s.update_interval_hours {
                            Some(h) if h > 0 => h.min(hours),
                            _ => hours,
                        };
                        match s.updated_at {
                            None => true,
                            Some(t) => now.saturating_sub(t) >= (interval as i64) * 3600,
                        }
                    })
                    .map(|s| s.id.clone())
                    .collect()
            }
        };
        for id in due {
            if inner.shutdown.load(Ordering::SeqCst) {
                drop(inner);
                break 'outer;
            }
            inner.spawn_fetch(id, false);
        }
        if geo_interval > 0 {
            let reference = last_geo.unwrap_or(0).max(last_geo_attempt);
            if now.saturating_sub(reference) >= (geo_interval as i64) * 3600 {
                last_geo_attempt = now;
                inner.update_geo_sources();
            }
        }
        // Sleep up to 60 s in short chunks so shutdown/settings changes wake
        // the thread promptly.
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            if inner.shutdown.load(Ordering::SeqCst) {
                break;
            }
            let now_i = Instant::now();
            if now_i >= deadline {
                break;
            }
            let (hours_now, geo_now) = {
                let ctx = lock(&inner.state);
                (
                    ctx.settings.auto_update_hours,
                    ctx.settings.routing.geo_update_interval_hours,
                )
            };
            if hours_now == 0 && geo_now == 0 {
                inner.sched_running.store(false, Ordering::SeqCst);
                return;
            }
            let wait = (deadline - now_i).min(Duration::from_millis(200));
            let guard = lock(&inner.sched_lock);
            let _ = inner
                .sched_cv
                .wait_timeout(guard, wait)
                .unwrap_or_else(|e| e.into_inner());
        }
        drop(inner);
    }
}

fn download_to_file(
    client: &reqwest::blocking::Client,
    url: &str,
    path: &Path,
) -> Result<(), String> {
    let response = client
        .get(url)
        .send()
        .map_err(|e| short(&e.without_url().to_string(), 120))?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status()));
    }
    let bytes = crate::bounded_body(response, 128 * 1024 * 1024)?;
    if bytes.is_empty() { return Err("Empty geo file".into()); }
    crate::store::write_private(path, &bytes).map_err(|e| e.to_string())?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Share-link formatting for copy_link

fn enc(s: &str) -> String {
    utf8_percent_encode(s, NON_ALPHANUMERIC).to_string()
}

fn host_port(p: &Profile) -> String {
    let addr = p.address.trim();
    if addr.contains(':') && !addr.starts_with('[') && !addr.ends_with(']') {
        format!("[{addr}]:{}", p.port)
    } else {
        format!("{addr}:{}", p.port)
    }
}

fn push_opt(q: &mut Vec<String>, key: &str, value: Option<&str>) {
    if let Some(v) = value {
        let t = v.trim();
        if !t.is_empty() {
            q.push(format!("{key}={}", enc(t)));
        }
    }
}

fn tls_query_value(p: &Profile) -> &'static str {
    match p.tls {
        TlsMode::None => "none",
        TlsMode::Tls => "tls",
        TlsMode::Reality => "reality",
    }
}

fn push_stream_params(p: &Profile, q: &mut Vec<String>, force_security: bool, flow: bool) {
    let net = p.network.trim();
    let net = if net.is_empty() { "tcp" } else { net };
    if net != "tcp" {
        q.push(format!("type={}", enc(net)));
    }
    if let Some(ht) = p
        .header_type
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none"))
    {
        q.push(format!("headerType={}", enc(ht)));
    }
    push_opt(q, "host", p.host.as_deref());
    push_opt(q, "path", p.path.as_deref());
    push_opt(q, "serviceName", p.service_name.as_deref());
    push_opt(q, "mode", p.mode.as_deref());
    if flow {
        push_opt(q, "flow", p.flow.as_deref());
    }
    if force_security || p.tls != TlsMode::None {
        q.push(format!("security={}", tls_query_value(p)));
    }
    push_opt(q, "sni", p.sni.as_deref());
    if !p.alpn.is_empty() {
        q.push(format!("alpn={}", enc(&p.alpn.join(","))));
    }
    push_opt(q, "fp", p.fingerprint.as_deref());
    if p.allow_insecure {
        q.push("allowInsecure=1".to_string());
    }
    push_opt(q, "pbk", p.public_key.as_deref());
    push_opt(q, "sid", p.short_id.as_deref());
    push_opt(q, "spx", p.spider_x.as_deref());
    push_opt(q, "mldsa65Verify", p.mldsa65_verify.as_deref());
    push_opt(q, "ech", p.ech_config_list.as_deref());
    push_opt(q, "extra", p.xhttp_extra.as_deref());
}

fn query_suffix(q: &[String]) -> String {
    if q.is_empty() {
        String::new()
    } else {
        format!("?{}", q.join("&"))
    }
}

fn fragment(p: &Profile) -> String {
    let remarks = p.remarks.trim();
    if remarks.is_empty() {
        String::new()
    } else {
        format!("#{}", enc(remarks))
    }
}

/// Export share links for an iterator of profiles, optionally Base64-encoded.
pub fn export_profile_links_text<'a>(
    profiles: impl IntoIterator<Item = &'a Profile>,
    base64: bool,
) -> String {
    let mut links = Vec::new();
    for p in profiles {
        if let Some(raw) = p.raw_link.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            links.push(raw.to_string());
        } else if let Some(link) = profile_to_link(p) {
            links.push(link);
        }
    }
    let text = links.join("\n");
    if base64 {
        STANDARD.encode(text.as_bytes())
    } else {
        text
    }
}

/// Best-effort share-link formatting from structured profile fields.
pub fn profile_to_link(p: &Profile) -> Option<String> {
    match p.protocol {
        Protocol::Vless => {
            let uuid = p.uuid.as_deref()?.trim();
            if uuid.is_empty() {
                return None;
            }
            let mut q = Vec::new();
            let encryption = p
                .encryption
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("none");
            q.push(format!("encryption={}", enc(encryption)));
            push_stream_params(p, &mut q, true, true);
            Some(format!(
                "vless://{}@{}{}{}",
                enc(uuid),
                host_port(p),
                query_suffix(&q),
                fragment(p)
            ))
        }
        Protocol::Trojan => {
            let password = p.password.as_deref()?.trim();
            if password.is_empty() {
                return None;
            }
            let mut q = Vec::new();
            push_stream_params(p, &mut q, true, true);
            Some(format!(
                "trojan://{}@{}{}{}",
                enc(password),
                host_port(p),
                query_suffix(&q),
                fragment(p)
            ))
        }
        Protocol::Vmess => {
            let uuid = p.uuid.as_deref()?.trim();
            if uuid.is_empty() {
                return None;
            }
            let net = p.network.trim();
            let net = if net.is_empty() { "tcp" } else { net };
            let tls = match p.tls {
                TlsMode::None => "",
                TlsMode::Tls => "tls",
                TlsMode::Reality => "reality",
            };
            let mut obj = serde_json::Map::new();
            obj.insert("v".into(), serde_json::json!("2"));
            obj.insert("ps".into(), serde_json::json!(p.remarks));
            obj.insert("add".into(), serde_json::json!(p.address.trim()));
            obj.insert("port".into(), serde_json::json!(p.port.to_string()));
            obj.insert("id".into(), serde_json::json!(uuid));
            obj.insert("aid".into(), serde_json::json!(p.alter_id.to_string()));
            obj.insert(
                "scy".into(),
                serde_json::json!(
                    p.encryption
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("auto")
                ),
            );
            obj.insert("net".into(), serde_json::json!(net));
            obj.insert(
                "type".into(),
                serde_json::json!(
                    p.header_type
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("none")
                ),
            );
            obj.insert(
                "host".into(),
                serde_json::json!(p.host.as_deref().unwrap_or("")),
            );
            obj.insert(
                "path".into(),
                serde_json::json!(p.path.as_deref().unwrap_or("")),
            );
            obj.insert("tls".into(), serde_json::json!(tls));
            obj.insert(
                "sni".into(),
                serde_json::json!(p.sni.as_deref().unwrap_or("")),
            );
            if !p.alpn.is_empty() {
                obj.insert("alpn".into(), serde_json::json!(p.alpn.join(",")));
            }
            if let Some(fp) = p.fingerprint.as_deref().filter(|s| !s.trim().is_empty()) {
                obj.insert("fp".into(), serde_json::json!(fp.trim()));
            }
            if p.allow_insecure {
                obj.insert("allowInsecure".into(), serde_json::json!(true));
            }
            if let Some(v) = p.flow.as_deref().filter(|s| !s.trim().is_empty()) {
                obj.insert("flow".into(), serde_json::json!(v.trim()));
            }
            if let Some(v) = p
                .service_name
                .as_deref()
                .or_else(|| (net == "grpc").then_some(p.path.as_deref()).flatten())
                && !v.trim().is_empty()
            {
                obj.insert("serviceName".into(), serde_json::json!(v.trim()));
            }
            if let Some(v) = p.mode.as_deref().filter(|s| !s.trim().is_empty()) {
                obj.insert("mode".into(), serde_json::json!(v.trim()));
            }
            if let Some(v) = p.public_key.as_deref().filter(|s| !s.trim().is_empty()) {
                obj.insert("pbk".into(), serde_json::json!(v.trim()));
            }
            if let Some(v) = p.short_id.as_deref().filter(|s| !s.trim().is_empty()) {
                obj.insert("sid".into(), serde_json::json!(v.trim()));
            }
            if let Some(v) = p.spider_x.as_deref().filter(|s| !s.trim().is_empty()) {
                obj.insert("spx".into(), serde_json::json!(v.trim()));
            }
            if let Some(v) = p.xhttp_extra.as_deref().filter(|s| !s.trim().is_empty()) {
                obj.insert("extra".into(), serde_json::json!(v.trim()));
            }
            let payload = serde_json::Value::Object(obj).to_string();
            Some(format!("vmess://{}", STANDARD.encode(payload.as_bytes())))
        }
        Protocol::Shadowsocks => {
            let method = p.method.as_deref()?.trim();
            let password = p.password.as_deref()?.trim();
            if method.is_empty() || password.is_empty() {
                return None;
            }
            let userinfo = STANDARD.encode(format!("{}:{}", method.to_ascii_lowercase(), password));
            let mut q = Vec::new();
            if let Some(plugin) = p.plugin.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                let combined = match p
                    .plugin_opts
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    Some(opts) => format!("{plugin};{opts}"),
                    None => plugin.to_string(),
                };
                q.push(format!("plugin={}", enc(&combined)));
            }
            Some(format!(
                "ss://{}@{}{}{}",
                userinfo,
                host_port(p),
                query_suffix(&q),
                fragment(p)
            ))
        }
        Protocol::Hysteria2 => {
            let password = p.password.as_deref()?.trim();
            if password.is_empty() {
                return None;
            }
            let mut q = Vec::new();
            push_opt(&mut q, "sni", p.sni.as_deref());
            if p.allow_insecure {
                q.push("insecure=1".to_string());
            }
            if !p.alpn.is_empty() {
                q.push(format!("alpn={}", enc(&p.alpn.join(","))));
            }
            push_opt(&mut q, "fp", p.fingerprint.as_deref());
            push_opt(&mut q, "obfs", p.obfs.as_deref());
            push_opt(&mut q, "obfs-password", p.obfs_password.as_deref());
            if let Some(v) = p.up_mbps {
                q.push(format!("up={v}"));
            }
            if let Some(v) = p.down_mbps {
                q.push(format!("down={v}"));
            }
            push_opt(&mut q, "ports", p.ports.as_deref());
            push_opt(&mut q, "ech", p.ech_config_list.as_deref());
            Some(format!(
                "hysteria2://{}@{}{}{}",
                enc(password),
                host_port(p),
                query_suffix(&q),
                fragment(p)
            ))
        }
        Protocol::Tuic => {
            let uuid = p.uuid.as_deref()?.trim();
            let password = p.password.as_deref()?.trim();
            if uuid.is_empty() || password.is_empty() {
                return None;
            }
            let mut q = Vec::new();
            push_opt(&mut q, "sni", p.sni.as_deref());
            if p.allow_insecure {
                q.push("insecure=1".to_string());
            }
            if !p.alpn.is_empty() {
                q.push(format!("alpn={}", enc(&p.alpn.join(","))));
            }
            push_opt(&mut q, "fp", p.fingerprint.as_deref());
            push_opt(
                &mut q,
                "congestion_control",
                p.congestion_control.as_deref(),
            );
            push_opt(&mut q, "udp_relay_mode", p.udp_relay_mode.as_deref());
            Some(format!(
                "tuic://{}:{}@{}{}{}",
                enc(uuid),
                enc(password),
                host_port(p),
                query_suffix(&q),
                fragment(p)
            ))
        }
        Protocol::AnyTls => {
            let password = p.password.as_deref()?.trim();
            if password.is_empty() {
                return None;
            }
            let mut q = Vec::new();
            push_opt(&mut q, "sni", p.sni.as_deref());
            if p.allow_insecure {
                q.push("insecure=1".to_string());
            }
            if !p.alpn.is_empty() {
                q.push(format!("alpn={}", enc(&p.alpn.join(","))));
            }
            push_opt(&mut q, "fp", p.fingerprint.as_deref());
            Some(format!(
                "anytls://{}@{}{}{}",
                enc(password),
                host_port(p),
                query_suffix(&q),
                fragment(p)
            ))
        }
        Protocol::Socks => {
            let mut userinfo = String::new();
            if let Some(user) = p
                .username
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                userinfo.push_str(&enc(user));
                if let Some(pass) = p
                    .password
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    userinfo.push(':');
                    userinfo.push_str(&enc(pass));
                }
                userinfo.push('@');
            }
            Some(format!(
                "socks5://{}{}{}",
                userinfo,
                host_port(p),
                fragment(p)
            ))
        }
        Protocol::Http => {
            let mut userinfo = String::new();
            let has_creds = p
                .username
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty())
                || p.password
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|s| !s.is_empty());
            if has_creds {
                userinfo.push_str(&enc(p.username.as_deref().unwrap_or("").trim()));
                userinfo.push(':');
                userinfo.push_str(&enc(p.password.as_deref().unwrap_or("").trim()));
                userinfo.push('@');
            }
            let scheme = if p.tls != TlsMode::None {
                "https"
            } else {
                "http"
            };
            let mut q = Vec::new();
            push_opt(&mut q, "sni", p.sni.as_deref());
            Some(format!(
                "{scheme}://{}{}{}{}",
                userinfo,
                host_port(p),
                query_suffix(&q),
                fragment(p)
            ))
        }
        Protocol::Naive => {
            let username = p.username.as_deref()?.trim();
            let password = p.password.as_deref()?.trim();
            if username.is_empty() || password.is_empty() {
                return None;
            }
            let scheme = if p.network.trim().eq_ignore_ascii_case("quic") {
                "naive+quic"
            } else {
                "naive+https"
            };
            let mut q = Vec::new();
            push_opt(&mut q, "sni", p.sni.as_deref());
            if p.allow_insecure {
                q.push("insecure=1".to_string());
            }
            if !p.alpn.is_empty() {
                q.push(format!("alpn={}", enc(&p.alpn.join(","))));
            }
            push_opt(&mut q, "fp", p.fingerprint.as_deref());
            Some(format!(
                "{scheme}://{}:{}@{}{}{}",
                enc(username),
                enc(password),
                host_port(p),
                query_suffix(&q),
                fragment(p)
            ))
        }
        Protocol::Masque => {
            let mut userinfo = String::new();
            if let Some(user) = p
                .username
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                userinfo.push_str(&enc(user));
                if let Some(pass) = p
                    .password
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    userinfo.push(':');
                    userinfo.push_str(&enc(pass));
                }
                userinfo.push('@');
            }
            let mut q = Vec::new();
            push_opt(&mut q, "sni", p.sni.as_deref());
            if p.allow_insecure {
                q.push("insecure=1".to_string());
            }
            if !p.alpn.is_empty() {
                q.push(format!("alpn={}", enc(&p.alpn.join(","))));
            }
            push_opt(&mut q, "fp", p.fingerprint.as_deref());
            if userinfo.is_empty()
                && let Some(pass) = p
                    .password
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            {
                q.push(format!("token={}", enc(pass)));
            }
            Some(format!(
                "masque://{}{}{}{}",
                userinfo,
                host_port(p),
                query_suffix(&q),
                fragment(p)
            ))
        }
        Protocol::WireGuard => {
            let private = p.private_key.as_deref()?.trim();
            let peer_public = p.peer_public_key.as_deref()?.trim();
            if private.is_empty() || peer_public.is_empty() || p.local_address.is_empty() {
                return None;
            }
            let mut q = Vec::new();
            q.push(format!("publickey={}", enc(peer_public)));
            q.push(format!("address={}", enc(&p.local_address.join(","))));
            if let Some(psk) = p
                .preshared_key
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                q.push(format!("presharedkey={}", enc(psk)));
            }
            if !p.reserved.is_empty() {
                let reserved: Vec<String> = p.reserved.iter().map(|b| b.to_string()).collect();
                q.push(format!("reserved={}", reserved.join(",")));
            }
            if let Some(mtu) = p.mtu.filter(|m| *m > 0) {
                q.push(format!("mtu={mtu}"));
            }
            Some(format!(
                "wireguard://{}@{}{}{}",
                enc(private),
                host_port(p),
                query_suffix(&q),
                fragment(p)
            ))
        }
        _ => None,
    }
}
