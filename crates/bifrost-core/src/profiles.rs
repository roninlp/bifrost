//! Server/profile management helpers shared by the backend and UI:
//! manual profile normalization/validation, deduplication, insecure/invalid
//! cleanup, move/reorder/sort operations and remarks regex filtering.

use crate::backend::DelayState;
use crate::config::{profile_from_custom_config, validate_profile_basic};
use crate::model::{
    PersistedState, Profile, ProfileStats, Protocol, TlsMode, now_unix,
};
use regex::{Regex, RegexBuilder};
use std::collections::{BTreeMap, HashMap, HashSet};

fn nonempty_opt(v: &mut Option<String>) {
    if let Some(s) = v.as_mut() {
        let trimmed = s.trim().to_string();
        if trimmed.is_empty() {
            *v = None;
        } else {
            *s = trimmed;
        }
    }
}

fn canonical_network(network: &str) -> String {
    match network.trim().to_ascii_lowercase().as_str() {
        "" | "raw" | "tcp" => "tcp".to_string(),
        "h2" => "http".to_string(),
        "splithttp" => "xhttp".to_string(),
        other => other.to_string(),
    }
}

/// Normalize, validate and assign an id to a manually added/edited profile.
///
/// `existing_id` keeps an edited profile's id stable so active/selected state,
/// chains and policy groups referencing it survive edits. New profiles get the
/// deterministic `compute_id()` hash of their connection fields.
pub fn prepare_manual_profile(
    mut profile: Profile,
    existing_id: Option<&str>,
) -> Result<Profile, String> {
    profile.remarks = profile.remarks.trim().to_string();
    profile.address = profile.address.trim().to_string();
    profile.network = canonical_network(&profile.network);
    for field in [
        &mut profile.uuid,
        &mut profile.password,
        &mut profile.username,
        &mut profile.method,
        &mut profile.flow,
        &mut profile.encryption,
        &mut profile.header_type,
        &mut profile.host,
        &mut profile.path,
        &mut profile.service_name,
        &mut profile.mode,
        &mut profile.sni,
        &mut profile.fingerprint,
        &mut profile.public_key,
        &mut profile.short_id,
        &mut profile.spider_x,
        &mut profile.mldsa65_verify,
        &mut profile.ech_config_list,
        &mut profile.xhttp_extra,
        &mut profile.plugin,
        &mut profile.plugin_opts,
        &mut profile.ssr_protocol,
        &mut profile.ssr_protocol_param,
        &mut profile.ssr_obfs,
        &mut profile.ssr_obfs_param,
        &mut profile.obfs,
        &mut profile.obfs_password,
        &mut profile.ports,
        &mut profile.congestion_control,
        &mut profile.udp_relay_mode,
        &mut profile.private_key,
        &mut profile.peer_public_key,
        &mut profile.preshared_key,
        &mut profile.raw_config,
        &mut profile.raw_link,
        &mut profile.detour,
        &mut profile.previous_proxy,
        &mut profile.next_proxy,
        &mut profile.region,
        &mut profile.user_agent,
    ] {
        nonempty_opt(field);
    }
    profile.alpn = profile
        .alpn
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    profile.local_address = profile
        .local_address
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    profile.dns = profile
        .dns
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if profile.dns.is_empty() && profile.protocol == Protocol::WireGuard {
        // keep empty for compatibility
    }

    // Custom full-config profiles derive their endpoint and validation from JSON.
    if profile.protocol == Protocol::Custom {
        let raw = profile
            .raw_config
            .as_deref()
            .ok_or_else(|| "Custom profile requires a full JSON config".to_string())?;
        let mut built = profile_from_custom_config(raw, &profile.remarks, profile.core_choice)
            .map_err(|e| e.to_string())?;
        built.sub_id = profile.sub_id.clone();
        built.added_at = if profile.added_at > 0 {
            profile.added_at
        } else {
            now_unix()
        };
        built.detour = profile.detour.clone();
        built.previous_proxy = profile.previous_proxy.clone();
        built.next_proxy = profile.next_proxy.clone();
        built.transport = profile.transport.clone();
        built.region = profile.region.clone();
        built.dns = profile.dns.clone();
        built.user_agent = profile.user_agent.clone();
        built.raw_link = None;
        if let Some(id) = existing_id.map(str::trim).filter(|s| !s.is_empty()) {
            built.id = id.to_string();
        } else {
            built.assign_id();
        }
        return Ok(built);
    }

    // Protocols that always run over TLS even when older state omitted the flag.
    if matches!(
        profile.protocol,
        Protocol::Hysteria2
            | Protocol::Tuic
            | Protocol::AnyTls
            | Protocol::Naive
            | Protocol::Masque
    ) && profile.tls == TlsMode::None
    {
        profile.tls = TlsMode::Tls;
    }
    if profile.protocol == Protocol::Masque {
        profile.network = "quic".to_string();
    }
    if profile.protocol == Protocol::WireGuard
        && (profile.network.is_empty() || profile.network == "tcp")
    {
        profile.network = "udp".to_string();
    }

    if let Some(extra) = profile.xhttp_extra.as_deref() {
        let value: serde_json::Value = serde_json::from_str(extra)
            .map_err(|e| format!("XHTTP extra must be valid JSON: {e}"))?;
        if !value.is_object() {
            return Err("XHTTP extra must be a JSON object".to_string());
        }
    }

    validate_profile_basic(&profile)?;

    profile.raw_link = None;
    if profile.added_at <= 0 {
        profile.added_at = now_unix();
    }
    if let Some(id) = existing_id.map(str::trim).filter(|s| !s.is_empty()) {
        profile.id = id.to_string();
    } else {
        profile.assign_id();
    }
    Ok(profile)
}

/// What the dedupe pass removed and how removed ids map to their kept entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DedupeOutcome {
    pub removed: Vec<String>,
    pub remap: HashMap<String, String>,
}

/// Remove duplicate profiles by `dedupe_key()`.
///
/// * `keep_older == true` (default) keeps the oldest (`added_at`, then earliest
///   position) entry — matching historic import behaviour where the existing
///   entry wins over an incoming duplicate.
/// * `keep_older == false` keeps the newest (`added_at`, then latest position).
/// * `protected_id` (usually the active profile) is always kept when present in
///   a duplicate group so a live connection is never torn down by cleanup.
///
/// Traffic stats of removed entries are merged into the kept entry.
pub fn dedupe_profiles(
    profiles: &mut Vec<Profile>,
    stats: &mut BTreeMap<String, ProfileStats>,
    keep_older: bool,
    protected_id: Option<&str>,
) -> DedupeOutcome {
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for (idx, p) in profiles.iter().enumerate() {
        let key = p.dedupe_key();
        if !groups.contains_key(&key) {
            order.push(key.clone());
        }
        groups.entry(key).or_default().push(idx);
    }
    let mut keep_idx: HashSet<usize> = HashSet::new();
    let mut outcome = DedupeOutcome::default();
    for key in order {
        let Some(indices) = groups.get(&key) else {
            continue;
        };
        let protected = protected_id.and_then(|id| {
            indices
                .iter()
                .copied()
                .find(|&i| profiles[i].id == id)
        });
        let chosen = protected.unwrap_or_else(|| {
            if keep_older {
                *indices
                    .iter()
                    .min_by_key(|&&i| (profiles[i].added_at, i))
                    .unwrap()
            } else {
                *indices
                    .iter()
                    .max_by_key(|&&i| (profiles[i].added_at, i))
                    .unwrap()
            }
        });
        keep_idx.insert(chosen);
        let kept_id = profiles[chosen].id.clone();
        for &idx in indices {
            if idx == chosen {
                continue;
            }
            let removed_id = profiles[idx].id.clone();
            if !removed_id.is_empty() {
                outcome.removed.push(removed_id.clone());
                outcome.remap.insert(removed_id.clone(), kept_id.clone());
                if let Some(s) = stats.remove(&removed_id) {
                    let kept = stats.entry(kept_id.clone()).or_default();
                    kept.up = kept.up.saturating_add(s.up);
                    kept.down = kept.down.saturating_add(s.down);
                    if kept.day == s.day {
                        kept.today_up = kept.today_up.saturating_add(s.today_up);
                        kept.today_down = kept.today_down.saturating_add(s.today_down);
                    } else if kept.day == 0 {
                        kept.day = s.day;
                        kept.today_up = s.today_up;
                        kept.today_down = s.today_down;
                    }
                }
            }
        }
    }
    let mut kept_profiles = Vec::with_capacity(profiles.len());
    for (idx, p) in profiles.drain(..).enumerate() {
        if keep_idx.contains(&idx) {
            kept_profiles.push(p);
        }
    }
    *profiles = kept_profiles;
    outcome
}

/// Whether a profile is "insecure": explicitly allows invalid certificates or
/// omits TLS on a protocol that normally requires it.
pub fn profile_is_insecure(p: &Profile) -> bool {
    if p.allow_insecure {
        return true;
    }
    let tls_expected = matches!(
        p.protocol,
        Protocol::Vless
            | Protocol::Vmess
            | Protocol::Trojan
            | Protocol::Hysteria
            | Protocol::Hysteria2
            | Protocol::Tuic
            | Protocol::AnyTls
            | Protocol::Naive
            | Protocol::Masque
    );
    tls_expected && p.tls == TlsMode::None
}

/// Direction for profile list move operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReorderAction {
    Up,
    Down,
    Top,
    Bottom,
}

fn same_group(a: &Profile, b: &Profile) -> bool {
    match (&a.sub_id, &b.sub_id) {
        (Some(x), Some(y)) => x == y,
        (None, None) => true,
        _ => false,
    }
}

/// Reorder selected profile ids within their own group (`sub_id`), preserving
/// other groups' positions. Returns the number of selected profiles found.
pub fn reorder_profiles(profiles: &mut Vec<Profile>, ids: &[String], action: ReorderAction) -> usize {
    let selected: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let found = profiles
        .iter()
        .filter(|p| selected.contains(p.id.as_str()))
        .count();
    if found == 0 {
        return 0;
    }
    match action {
        ReorderAction::Up => {
            let mut moves: Vec<usize> = profiles
                .iter()
                .enumerate()
                .filter(|(_, p)| selected.contains(p.id.as_str()))
                .map(|(i, _)| i)
                .collect();
            moves.sort_unstable();
            for idx in moves {
                if let Some(prev) = (0..idx)
                    .rev()
                    .find(|&j| same_group(&profiles[idx], &profiles[j]) && !selected.contains(profiles[j].id.as_str()))
                {
                    profiles.swap(prev, idx);
                }
            }
        }
        ReorderAction::Down => {
            let mut moves: Vec<usize> = profiles
                .iter()
                .enumerate()
                .filter(|(_, p)| selected.contains(p.id.as_str()))
                .map(|(i, _)| i)
                .collect();
            moves.sort_unstable();
            for idx in moves.into_iter().rev() {
                if let Some(next) = (idx + 1..profiles.len())
                    .find(|&j| same_group(&profiles[idx], &profiles[j]) && !selected.contains(profiles[j].id.as_str()))
                {
                    profiles.swap(idx, next);
                }
            }
        }
        ReorderAction::Top | ReorderAction::Bottom => {
            let mut groups: Vec<Option<String>> = Vec::new();
            for p in profiles.iter().filter(|p| selected.contains(p.id.as_str())) {
                if !groups.contains(&p.sub_id) {
                    groups.push(p.sub_id.clone());
                }
            }
            for group in groups {
                let mut slots: Vec<usize> = profiles
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.sub_id == group)
                    .map(|(i, _)| i)
                    .collect();
                let mut members: Vec<Profile> = slots.iter().map(|&i| profiles[i].clone()).collect();
                let (mut picked, mut rest): (Vec<Profile>, Vec<Profile>) = members
                    .drain(..)
                    .partition(|p| selected.contains(p.id.as_str()));
                let ordered = if action == ReorderAction::Top {
                    picked.append(&mut rest);
                    picked
                } else {
                    rest.append(&mut picked);
                    rest
                };
                for (slot, profile) in slots.drain(..).zip(ordered) {
                    profiles[slot] = profile;
                }
            }
        }
    }
    found
}

/// Move `drag_id` immediately before `target_id` in the profile list. Used by
/// drag-and-drop sorting. Returns true when both profiles exist and moved.
pub fn move_profile_before(profiles: &mut Vec<Profile>, drag_id: &str, target_id: &str) -> bool {
    if drag_id == target_id {
        return false;
    }
    let Some(from) = profiles.iter().position(|p| p.id == drag_id) else {
        return false;
    };
    if !profiles.iter().any(|p| p.id == target_id) {
        return false;
    }
    let moved = profiles.remove(from);
    let Some(to) = profiles.iter().position(|p| p.id == target_id) else {
        profiles.insert(from.min(profiles.len()), moved);
        return false;
    };
    profiles.insert(to, moved);
    true
}

fn delay_sort_key(delay: Option<&DelayState>, ascending: bool) -> (u8, u32) {
    match delay {
        Some(DelayState::Ok { ms, .. }) => {
            (0, if ascending { *ms } else { u32::MAX.saturating_sub(*ms) })
        }
        Some(DelayState::Failed { .. }) => (1, 0),
        Some(DelayState::Testing) | None => (2, 0),
    }
}

/// Stable-sort profiles within `sub_id` (`None` = whole list) by latency test
/// result. Reachable results come first (fastest-first when `ascending`,
/// slowest-first otherwise), then failures, then untested entries.
pub fn sort_profiles_by_delay(
    profiles: &mut Vec<Profile>,
    delays: &HashMap<String, DelayState>,
    sub_id: Option<&str>,
    ascending: bool,
) -> usize {
    let slots: Vec<usize> = profiles
        .iter()
        .enumerate()
        .filter(|(_, p)| sub_id.is_none_or(|g| p.sub_id.as_deref() == Some(g)))
        .map(|(i, _)| i)
        .collect();
    if slots.is_empty() {
        return 0;
    }
    let mut sorted: Vec<Profile> = slots.iter().map(|&i| profiles[i].clone()).collect();
    sorted.sort_by(|a, b| {
        delay_sort_key(delays.get(&a.id), ascending)
            .cmp(&delay_sort_key(delays.get(&b.id), ascending))
            .then_with(|| a.remarks.to_lowercase().cmp(&b.remarks.to_lowercase()))
    });
    let count = sorted.len();
    for (slot, profile) in slots.into_iter().zip(sorted) {
        profiles[slot] = profile;
    }
    count
}

/// Stable-sort every group independently by latency test result. Used by the
/// post-test auto-sort workflow so group sections keep their relative order.
pub fn sort_profiles_by_delay_in_groups(
    profiles: &mut Vec<Profile>,
    delays: &HashMap<String, DelayState>,
) -> usize {
    let mut groups: Vec<Option<String>> = Vec::new();
    for p in profiles.iter() {
        if !groups.contains(&p.sub_id) {
            groups.push(p.sub_id.clone());
        }
    }
    let mut total = 0usize;
    for group in groups {
        total += sort_profiles_by_delay(profiles, delays, group.as_deref(), true);
    }
    total
}

/// Sort profiles alphabetically by remarks within a group.
pub fn sort_profiles_by_remarks(
    profiles: &mut Vec<Profile>,
    sub_id: Option<&str>,
    ascending: bool,
) -> usize {
    let slots: Vec<usize> = profiles
        .iter()
        .enumerate()
        .filter(|(_, p)| sub_id.is_none_or(|g| p.sub_id.as_deref() == Some(g)))
        .map(|(i, _)| i)
        .collect();
    let mut sorted: Vec<Profile> = slots.iter().map(|&i| profiles[i].clone()).collect();
    sorted.sort_by(|a, b| {
        let ord = a.remarks.to_lowercase().cmp(&b.remarks.to_lowercase());
        if ascending { ord } else { ord.reverse() }
    });
    let count = sorted.len();
    for (slot, profile) in slots.into_iter().zip(sorted) {
        profiles[slot] = profile;
    }
    count
}

/// Compile a remarks regular-expression filter (case-insensitive).
pub fn compile_remarks_filter(pattern: &str) -> Result<Option<Regex>, String> {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    RegexBuilder::new(trimmed)
        .case_insensitive(true)
        .build()
        .map(Some)
        .map_err(|e| e.to_string())
}

/// Fallback for an invalid regex: case-insensitive literal substring match.
pub fn compile_literal_filter(pattern: &str) -> Option<Regex> {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return None;
    }
    RegexBuilder::new(&regex::escape(trimmed))
        .case_insensitive(true)
        .build()
        .ok()
}

/// Export selected profiles as share links (one per line), preferring the
/// original raw link when it is still present.
pub fn export_profile_links<'a>(
    profiles: impl IntoIterator<Item = &'a Profile>,
) -> String {
    profiles
        .into_iter()
        .filter_map(crate::backend::profile_to_link)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Convenience used by tests/UI to read stats after dedupe; re-exported state
/// shape helper.
pub fn stats_for_day(state: &PersistedState, id: &str, day: i64) -> Option<(u64, u64, u64, u64)> {
    state.stats.get(id).map(|s| {
        let (tu, td) = s.today_on(day);
        (tu, td, s.up, s.down)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CoreChoice, TlsMode};

    fn vless(remarks: &str, host: &str, port: u16, added_at: i64) -> Profile {
        let mut p = Profile {
            protocol: Protocol::Vless,
            remarks: remarks.into(),
            address: host.into(),
            port,
            uuid: Some("11111111-2222-3333-4444-555555555555".into()),
            tls: TlsMode::Tls,
            network: "ws".into(),
            path: Some("/ws".into()),
            added_at,
            ..Profile::default()
        };
        p.assign_id();
        p
    }

    #[test]
    fn manual_profile_normalizes_and_validates() {
        let mut p = Profile {
            protocol: Protocol::Vless,
            remarks: "  Manual  ".into(),
            address: " 203.0.113.5 ".into(),
            port: 443,
            uuid: Some(" 11111111-2222-3333-4444-555555555555 ".into()),
            network: "raw".into(),
            tls: TlsMode::Tls,
            alpn: vec!["h2".into(), " ".into(), "http/1.1".into()],
            ..Profile::default()
        };
        p.raw_link = Some("vless://old".into());
        let prepared = prepare_manual_profile(p, None).unwrap();
        assert_eq!(prepared.remarks, "Manual");
        assert_eq!(prepared.address, "203.0.113.5");
        assert_eq!(prepared.network, "tcp");
        assert_eq!(prepared.alpn, vec!["h2", "http/1.1"]);
        assert!(prepared.raw_link.is_none());
        assert!(prepared.id.starts_with('p'));
        assert_eq!(prepared.id, prepared.compute_id());
        assert!(prepared.added_at > 0);

        let mut bad = Profile::default();
        bad.protocol = Protocol::Vless;
        bad.address = "".into();
        bad.port = 443;
        bad.uuid = Some("x".into());
        assert!(prepare_manual_profile(bad, None).is_err());

        let mut bad_port = vless("Bad", "203.0.113.5", 0, 1);
        bad_port.port = 0;
        assert!(prepare_manual_profile(bad_port, None).is_err());

        // MASQUE is stored (TLS/QUIC implied) even though bundled cores cannot run it.
        let masque = Profile {
            protocol: Protocol::Masque,
            address: "203.0.113.9".into(),
            port: 443,
            remarks: "M".into(),
            ..Profile::default()
        };
        let prepared = prepare_manual_profile(masque, None).unwrap();
        assert_eq!(prepared.tls, TlsMode::Tls);
        assert_eq!(prepared.network, "quic");

        // WireGuard requires keys + interface address.
        let mut wg = Profile {
            protocol: Protocol::WireGuard,
            address: "wg.example.net".into(),
            port: 51820,
            private_key: Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into()),
            peer_public_key: Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into()),
            local_address: vec!["172.16.0.2/32".into()],
            ..Profile::default()
        };
        assert!(prepare_manual_profile(wg.clone(), Some("custom-id")).is_ok());
        let prepared = prepare_manual_profile(wg.clone(), Some("custom-id")).unwrap();
        assert_eq!(prepared.id, "custom-id");
        assert_eq!(prepared.network, "udp");
        wg.local_address.clear();
        assert!(prepare_manual_profile(wg, None).is_err());

        // Custom config validates JSON and derives endpoint.
        let custom = Profile {
            protocol: Protocol::Custom,
            remarks: "My custom".into(),
            raw_config: Some(
                r#"{"outbounds":[{"type":"direct","tag":"direct"}],"inbounds":[{"type":"mixed","tag":"in","listen":"127.0.0.1","listen_port":20808}]}"#
                    .into(),
            ),
            core_choice: Some(CoreChoice::SingBox),
            ..Profile::default()
        };
        let prepared = prepare_manual_profile(custom, Some("keep-id")).unwrap();
        assert_eq!(prepared.protocol, Protocol::Custom);
        assert_eq!(prepared.id, "keep-id");
        assert!(prepared.raw_config.unwrap().contains("outbounds"));

        let bad_custom = Profile {
            protocol: Protocol::Custom,
            raw_config: Some("not json".into()),
            ..Profile::default()
        };
        assert!(prepare_manual_profile(bad_custom, None).is_err());
    }

    #[test]
    fn dedupe_respects_keep_older_and_merges_stats() {
        let older = vless("Older", "203.0.113.1", 443, 100);
        let mut newer = vless("Newer", "203.0.113.1", 443, 200);
        newer.id = "newer-id".into();
        let other = vless("Other", "203.0.113.2", 443, 150);
        let profiles = vec![older.clone(), newer.clone(), other.clone()];
        let mut stats = BTreeMap::new();
        stats.insert(older.id.clone(), ProfileStats { up: 10, down: 20, today_up: 3, today_down: 4, day: 1 });
        stats.insert(newer.id.clone(), ProfileStats { up: 5, down: 6, today_up: 1, today_down: 2, day: 1 });
        let mut p1 = profiles.clone();
        let mut st1 = stats.clone();
        let out = dedupe_profiles(&mut p1, &mut st1, true, None);
        assert_eq!(p1.len(), 2);
        assert!(p1.iter().any(|p| p.id == older.id));
        assert!(!p1.iter().any(|p| p.id == "newer-id"));
        assert!(p1.iter().any(|p| p.remarks == "Older"));
        assert_eq!(out.removed, vec!["newer-id".to_string()]);
        assert_eq!(out.remap.get("newer-id"), Some(&older.id));
        assert_eq!(st1[&older.id].up, 15);
        assert_eq!(st1[&older.id].today_down, 6);

        // Keep newer (when older/newer share id because dedupe keys differ only remarks,
        // they actually have the same deterministic id; keep this test with distinct ids).
        let mut older_distinct = older.clone();
        older_distinct.id = "old-id".into();
        let mut newer_distinct = newer.clone();
        newer_distinct.id = "new-id".into();
        let mut p2 = vec![older_distinct.clone(), newer_distinct.clone()];
        let mut st2 = BTreeMap::new();
        let out = dedupe_profiles(&mut p2, &mut st2, false, None);
        assert_eq!(p2.len(), 1);
        assert_eq!(p2[0].id, "new-id");
        assert_eq!(out.remap.get("old-id"), Some(&"new-id".to_string()));

        // Active profile is protected even when keep_older chooses another entry.
        let mut p3 = vec![older_distinct.clone(), newer_distinct.clone()];
        let mut st3 = BTreeMap::new();
        let out = dedupe_profiles(&mut p3, &mut st3, true, Some("new-id"));
        assert_eq!(p3.len(), 1);
        assert_eq!(p3[0].id, "new-id");
        assert_eq!(out.removed, vec!["old-id".to_string()]);
    }

    #[test]
    fn insecure_and_reorder_and_sort_helpers() {
        let mut insecure = Profile {
            protocol: Protocol::Trojan,
            address: "203.0.113.1".into(),
            port: 443,
            password: Some("pw".into()),
            tls: TlsMode::None,
            ..Profile::default()
        };
        assert!(profile_is_insecure(&insecure));
        insecure.tls = TlsMode::Tls;
        assert!(!profile_is_insecure(&insecure));
        insecure.allow_insecure = true;
        assert!(profile_is_insecure(&insecure));
        let socks = Profile {
            protocol: Protocol::Socks,
            address: "127.0.0.1".into(),
            port: 1080,
            ..Profile::default()
        };
        assert!(!profile_is_insecure(&socks));

        let a = vless("A", "203.0.113.1", 443, 1);
        let b = vless("B", "203.0.113.2", 443, 2);
        let c = vless("C", "203.0.113.3", 443, 3);
        let mut list = vec![a.clone(), b.clone(), c.clone()];
        assert_eq!(reorder_profiles(&mut list, &[c.id.clone()], ReorderAction::Up), 1);
        assert_eq!(list.iter().map(|p| p.remarks.as_str()).collect::<Vec<_>>(), vec!["A", "C", "B"]);
        reorder_profiles(&mut list, &[c.id.clone()], ReorderAction::Top);
        assert_eq!(list[0].id, c.id);
        reorder_profiles(&mut list, &[c.id.clone()], ReorderAction::Bottom);
        assert_eq!(list[2].id, c.id);
        reorder_profiles(&mut list, &[c.id.clone(), b.id.clone()], ReorderAction::Top);
        assert_eq!(list[0].id, b.id);
        assert_eq!(list[1].id, c.id);

        // Move before (drag-drop).
        let mut list = vec![a.clone(), b.clone(), c.clone()];
        assert!(move_profile_before(&mut list, &c.id, &a.id));
        assert_eq!(list[0].id, c.id);

        // Sort by delay: OK fastest, then failed, then untested.
        let mut delays = HashMap::new();
        delays.insert(a.id.clone(), DelayState::Ok { ms: 120, real: false });
        delays.insert(b.id.clone(), DelayState::Failed { message: "x".into(), real: false });
        let mut list = vec![c.clone(), b.clone(), a.clone()];
        let n = sort_profiles_by_delay(&mut list, &delays, None, true);
        assert_eq!(n, 3);
        assert_eq!(list[0].id, a.id);
        assert_eq!(list[1].id, b.id);
        assert_eq!(list[2].id, c.id);
    }

    #[test]
    fn sort_in_groups_preserves_group_slots_and_sorts_each_group() {
        let mut a = vless("A", "203.0.113.1", 443, 1);
        a.sub_id = Some("g1".into());
        let mut b = vless("B", "203.0.113.2", 443, 2);
        b.sub_id = Some("g1".into());
        let mut c = vless("C", "203.0.113.3", 443, 3);
        c.sub_id = Some("g2".into());
        let mut d = vless("D", "203.0.113.4", 443, 4);
        d.sub_id = Some("g2".into());
        let mut delays = HashMap::new();
        delays.insert(a.id.clone(), DelayState::Failed { message: "x".into(), real: false });
        delays.insert(b.id.clone(), DelayState::Ok { ms: 50, real: false });
        delays.insert(c.id.clone(), DelayState::Failed { message: "x".into(), real: false });
        delays.insert(d.id.clone(), DelayState::Ok { ms: 20, real: false });
        let mut list = vec![a.clone(), b.clone(), c.clone(), d.clone()];
        let n = sort_profiles_by_delay_in_groups(&mut list, &delays);
        assert_eq!(n, 4);
        assert_eq!(list[0].id, b.id, "g1 fastest first");
        assert_eq!(list[1].id, a.id);
        assert_eq!(list[2].id, d.id, "g2 fastest first");
        assert_eq!(list[3].id, c.id);
    }

    #[test]
    fn remarks_regex_compile_and_fallback() {
        let re = compile_remarks_filter("tokyo|osaka").unwrap().unwrap();
        assert!(re.is_match("Tokyo · Edge 01"));
        assert!(!re.is_match("Frankfurt"));
        assert!(compile_remarks_filter("([").is_err());
        let lit = compile_literal_filter("([").unwrap();
        assert!(lit.is_match("weird ([ name"));
        assert!(compile_remarks_filter("   ").unwrap().is_none());
    }
}
