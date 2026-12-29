//! Bifrost core: share-link and subscription parsing, profile model,
//! sing-box/Xray config generation, v2rayN import and persistence.
//! No Rune dependency lives here so the core is testable on its own.

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub mod appimage;
pub mod autostart;
pub mod backup;
pub mod backend;
pub mod config;
pub mod cores;
pub mod dns;
pub mod elevation;
pub mod engine;
pub mod hotkeys;
pub mod ipinfo;
pub mod link;
pub mod measure;
pub mod model;
pub mod profiles;
pub mod qr;
pub mod region;
pub mod routing;
pub mod storage;
pub mod store;
pub mod subscription;
pub mod system_proxy;
pub mod tun;
#[cfg(target_os="linux")]
pub mod tun_helper;
pub mod tun_platform;
pub mod updates;
pub mod vault;
pub mod v2rayn;
pub mod v2rayn_uri;
pub mod webdav;

pub use backend::{
    Backend, BackupExportInfo, Busy, DelayState, EngineStatus, Snapshot, SpeedState,
    SubscriptionRefreshOptions, UdpState, Wake, export_profile_links_text, profile_to_link,
};
pub use config::{
    ConfigError, PoolOptions, SingleOptions, apply_config_template, build_custom_runtime_config,
    build_singbox_pool, build_singbox_pool_with_groups, build_singbox_pool_with_settings,
    build_singbox_pool_with_template, build_singbox_single, build_singbox_single_with_settings,
    build_singbox_single_with_template, build_xray_config, build_xray_config_with_settings,
    build_singbox_tun_frontend_config, build_xray_single, build_xray_single_with_settings,
    build_xray_single_with_template, custom_config_core, default_singbox_dns_json, default_xray_dns_json,
    detect_config_core_value, is_connectable, is_connectable_with, merge_template_json,
    parse_custom_config_value, pre_resolve_server_domain, profile_from_custom_config,
    resolve_profile_core, sing_box_supported, validate_custom_config, validate_profile_basic,
    xray_required, xray_supported,
};
pub use engine::{
    ConnectionRecord, ConnectionTotals, CoreAvailability, CoreKind, Engine, EngineError,
    EngineEvent, PoolHandleInfo, RealTestOptions, Traffic, core_available, diff_chain_traffic,
    find_core, parse_connections_body, parse_proxies_body, speed_test, udp_test,
    close_connection, close_all_connections, read_proxies, switch_proxy, read_log_tail,
    clear_log_file, filter_log_lines, ProxyGroup, ProxyMember,
};
pub use ipinfo::{fetch_ip_info, parse_ip_info_response};
pub use link::{LinkError, parse_link, parse_links};
pub use measure::{
    SpeedSample, UdpProbeKind, UdpTarget, direct_udp_probe, measure_download_speed,
    page_size_bytes_from_kb, parse_udp_target, socks5_udp_probe,
};
pub use backup::{
    BACKUP_FORMAT, BACKUP_VERSION, BackupEnvelope, BackupSummary, MAX_BACKUP_BYTES, RestoreMode,
    RestoreSummary, apply_restore, default_backup_path, encode_backup, encode_backup_at,
    merge_into, parse_backup, read_backup_file, validate_backup_file, validate_state,
    write_private_file,
};
pub use qr::{QrMatrix, decode_image_bytes as decode_qr_image_bytes, decode_rgba as decode_qr_rgba, encode_text as encode_qr_text};
pub use storage::{open_folder, open_folder_plan};
pub use v2rayn_uri::{export_inner_uris, inner_uri_for_profile, parse_inner_uri, profile_item_json};
pub use webdav::{
    DEFAULT_WEBDAV_DIR, WEBDAV_FILE_NAME, check_connection as webdav_check_connection,
    get_backup as webdav_get_backup, normalize_directory as normalize_webdav_directory,
    put_backup as webdav_put_backup, remote_url as webdav_remote_url,
    validate_settings as validate_webdav_settings,
    validate_settings_for_save as validate_webdav_settings_for_save,
};
pub use model::{
    ACCENT_PRESETS, ClashSettings, CoreChoice, DEFAULT_APP_UPDATE_URL, DEFAULT_SING_BOX_UPDATE_URL,
    DEFAULT_XRAY_UPDATE_URL, DnsSettings, FONT_FAMILIES, FragmentSettings, GrpcSettings,
    HappyEyeballsSettings, HotkeySettings, HysteriaSettings, IpInfo, KcpSettings, LANGUAGES,
    ListOrientation, LogSettings, MuxSettings, Notice, NoticeKind, PersistedState, PolicyGroup,
    PolicyGroupKind, Profile, ProfileStats, Protocol, RowHeight, RoutingPreset, RoutingRule,
    RoutingSettings, RuleType, Settings, SniffingSettings, SubKind, SubUsage, Subscription,
    SubscriptionEdit, SystemProxySettings, ThemePref, TlsMode, TransportOverrides, TraySettings,
    TunSettings, UiSettings, UpdateSettings, ViewSettings, WebDavSettings, fnv1a64, now_unix,
    parse_subscription_url_list, stable_id,
};
pub use hotkeys::{
    HOTKEY_ACTIONS, HotkeyAction, HotkeyChord, HotkeyInput, action_by_id, conflicting_actions,
    default_binding, display_binding, effective_binding, match_action, matches_binding,
    normalize_binding, parse_binding, sanitize_hotkeys,
};
pub use updates::{
    AppUpdateInfo, CoreUpdateInfo, DownloadedCore, ReleaseAsset, ReleaseInfo, app_version,
    check_app_update, check_core_update, core_update_url, core_version, download_core_asset,
    feed_url, install_core_binary, is_newer_version, parse_core_version_output,
    parse_release_feed, parse_release_object, prepare_core_binary, release_asset_for_core,
    sha256_hex, updates_dir,
};
pub use profiles::{
    DedupeOutcome, ReorderAction, compile_literal_filter, compile_remarks_filter, dedupe_profiles,
    move_profile_before, prepare_manual_profile, profile_is_insecure, reorder_profiles,
    sort_profiles_by_delay, sort_profiles_by_delay_in_groups, sort_profiles_by_remarks,
};
pub use tun::{
    canonical_dns_mode, canonical_icmp_policy, canonical_integration, canonical_stack,
    gateway_address, parse_cidr_list, sanitize_tun, singbox_tun_inbound, validate_cidr_list,
    validate_tun, wants_hijack_dns,
};
pub use routing::{
    canonical_singbox_optional_strategy, canonical_singbox_strategy,
    canonical_xray_freedom_strategy, canonical_xray_routing_strategy, export_rules_json,
    export_rules_text, normalize_inbound_tag, normalize_network, normalize_port_token,
    parse_rules_text, preset_rules, sanitize_routing, sanitize_rule, sanitize_rules,
    unique_rule_id,
};
pub use dns::{
    DEFAULT_BOOTSTRAP_DNS, DEFAULT_DIRECT_DNS, DEFAULT_FAKEIP_IPV4_RANGE,
    DEFAULT_FAKEIP_IPV6_RANGE, DEFAULT_REMOTE_DNS, ExpectedIps, canonical_dns_strategy,
    common_hosts, effective_hosts, fakeip_pool_size, geosite_matches_region,
    normalize_expected_ips, parse_cidr, parse_expected_ips, parse_hosts_table, sanitize_dns,
    singbox_strategy_for_dns, split_dns_addresses, validate_cidr_family,
    validate_expected_ips, validate_fakeip_ranges, validate_hosts_table,
};
pub use region::{
    REGION_PRESETS, RegionPreset, detect_region, detect_region_from_text, generate_policy_group_for_region,
    generate_region_policy_groups, group_profiles_by_region,
};
pub use store::{default_config_dir, load_state, save_state, state_path};
pub use subscription::{
    CONVERT_TARGETS, FetchedSubscription, SubError, SubFetchOptions, SubHeaderInfo,
    build_convert_url, fetch_subscription, fetch_subscription_with_options,
    normalize_convert_target, parse_and_validate_urls, parse_content_disposition,
    parse_extra_headers_json, parse_profile_title, parse_subscription_body,
    parse_subscription_headers, parse_subscription_text, parse_subscription_userinfo,
    parse_update_interval, validate_convert_service_url, validate_subscription_url,
};
pub use v2rayn::{
    ImportResult, ImportSummary, V2rayNError, import_to_state, read_v2rayn, v2rayn_default_path,
};

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Base64-encode UTF-8 text (standard alphabet, padded) for share-link list exports.
pub fn base64_encode_text(text: &str) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(text.as_bytes())
}

/// Decode standard/URL-safe Base64 text back to UTF-8 (tolerant of missing padding).
pub fn base64_decode_text(text: &str) -> Result<String, String> {
    use base64::Engine as _;
    let trimmed: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(trimmed.as_bytes())
        .or_else(|_| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(trimmed.trim_end_matches('=').as_bytes()))
        .map_err(|e| format!("Invalid Base64: {e}"))?;
    String::from_utf8(bytes).map_err(|_| "Base64 payload is not valid UTF-8".to_string())
}

/// Stop reading at the limit even when a server omits or misstates Content-Length.
fn bounded_body(reader: impl std::io::Read, max: usize) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    reader
        .take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Failed to read response".to_string())?;
    if bytes.len() > max {
        return Err(format!("Response exceeds the {max} byte limit"));
    }
    Ok(bytes)
}
