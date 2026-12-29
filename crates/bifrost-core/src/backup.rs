//! Local backup/restore: versioned envelope around [`PersistedState`] plus pure merge/replace
//! semantics, validation and private-file helpers.
//!
//! A backup file contains profiles, subscriptions, settings (including subscription tokens,
//! proxies and WebDAV credentials) and policy groups. Files are written with 0600 permissions
//! on Unix and error messages never include file contents or secrets.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::model::{
    PersistedState, PolicyGroup, Profile, Protocol, Subscription, SubKind, now_unix,
    stable_id,
};

pub const BACKUP_FORMAT: &str = "bifrost-backup";
pub const BACKUP_VERSION: u32 = 1;
pub const MAX_BACKUP_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BackupEnvelope {
    pub format: String,
    pub version: u32,
    pub created_at: i64,
    pub app_version: String,
    pub state: PersistedState,
}

impl Default for BackupEnvelope {
    fn default() -> Self {
        Self {
            format: BACKUP_FORMAT.to_string(),
            version: BACKUP_VERSION,
            created_at: 0,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            state: PersistedState::default(),
        }
    }
}

/// Summary of a validated backup file (shown in confirmation dialogs).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackupSummary {
    pub format: String,
    pub created_at: Option<i64>,
    pub subscriptions: usize,
    pub profiles: usize,
    pub policy_groups: usize,
    /// True when the input was a bare state object rather than a Bifrost envelope.
    pub raw_state: bool,
}

impl BackupSummary {
    pub fn describe(&self) -> String {
        format!(
            "{} profiles · {} subscriptions · {} policy groups",
            self.profiles, self.subscriptions, self.policy_groups
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RestoreMode {
    /// Safe default: add missing subscriptions/profiles/groups, keep current settings/data.
    #[default]
    Merge,
    /// Replace the entire local state (profiles, subscriptions, settings, policy groups) with
    /// the backup.
    Replace,
}

impl RestoreMode {
    pub fn label(self) -> &'static str {
        match self {
            RestoreMode::Merge => "Merge",
            RestoreMode::Replace => "Replace",
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            RestoreMode::Merge => "merge",
            RestoreMode::Replace => "replace",
        }
    }

    pub fn from_tag(tag: &str) -> Self {
        match tag.trim().to_ascii_lowercase().as_str() {
            "replace" | "overwrite" => RestoreMode::Replace,
            _ => RestoreMode::Merge,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RestoreSummary {
    pub mode: RestoreMode,
    pub subscriptions_added: usize,
    pub profiles_added: usize,
    pub profiles_skipped: usize,
    pub policy_groups_added: usize,
    pub subscriptions_replaced: usize,
    pub profiles_replaced: usize,
    pub settings_replaced: bool,
}

impl RestoreSummary {
    pub fn message(&self) -> String {
        match self.mode {
            RestoreMode::Replace => format!(
                "Restored backup: {} profiles, {} subscriptions, settings replaced",
                self.profiles_replaced, self.subscriptions_replaced
            ),
            RestoreMode::Merge => {
                let mut s = format!(
                    "Merged backup: +{} profiles, +{} subscriptions",
                    self.profiles_added, self.subscriptions_added
                );
                if self.profiles_skipped > 0 {
                    s.push_str(&format!(" · {} duplicates skipped", self.profiles_skipped));
                }
                if self.policy_groups_added > 0 {
                    s.push_str(&format!(" · +{} groups", self.policy_groups_added));
                }
                s
            }
        }
    }
}

/// Serialize the full state into a versioned backup envelope. `created_at` is unix seconds.
pub fn encode_backup_at(state: &PersistedState, created_at: i64) -> Result<String, String> {
    let envelope = BackupEnvelope {
        format: BACKUP_FORMAT.to_string(),
        version: BACKUP_VERSION,
        created_at,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        state: state.clone(),
    };
    let mut text = serde_json::to_string_pretty(&envelope)
        .map_err(|e| format!("Could not encode backup: {e}"))?;
    text.push('\n');
    Ok(text)
}

pub fn encode_backup(state: &PersistedState) -> Result<String, String> {
    encode_backup_at(state, now_unix())
}

fn unique_id(base: &str, used: &HashSet<String>) -> String {
    if !used.contains(base) {
        return base.to_string();
    }
    for n in 2usize.. {
        let candidate = format!("{base}-{n}");
        if !used.contains(&candidate) {
            return candidate;
        }
    }
    format!("{base}-{}", now_unix())
}

fn validate_profile(profile: &Profile, index: usize) -> Result<(), String> {
    if profile.address.trim().is_empty() {
        return Err(format!("Profile #{} is missing a server address", index + 1));
    }
    if profile.port == 0 {
        return Err(format!("Profile #{} has an invalid port 0", index + 1));
    }
    if let Err(e) = crate::config::validate_profile_basic(profile) {
        return Err(format!("Profile #{} is invalid: {e}", index + 1));
    }
    if profile.protocol == Protocol::Custom {
        let raw = profile.raw_config.as_deref().unwrap_or("").trim();
        if raw.is_empty() {
            return Err(format!("Profile #{} is a custom profile without a config", index + 1));
        }
        if let Err(e) = crate::config::validate_custom_config(raw, profile.core_choice) {
            return Err(format!("Profile #{} custom config is invalid: {e}", index + 1));
        }
    }
    Ok(())
}

/// Validate and normalize an incoming state: unique ids, valid profiles, sane references.
pub fn validate_state(mut state: PersistedState) -> Result<PersistedState, String> {
    state.version = 1;
    let mut sub_ids: HashSet<String> = HashSet::new();
    for (i, sub) in state.subscriptions.iter_mut().enumerate() {
        if sub.name.trim().is_empty() {
            sub.name = if sub.is_remote() {
                format!("Subscription {}", i + 1)
            } else {
                format!("Group {}", i + 1)
            };
        }
        if sub.id.trim().is_empty() {
            let seed = if sub.is_remote() && !sub.url.trim().is_empty() {
                sub.url.clone()
            } else {
                format!("local:{}:{}", sub.name, i)
            };
            sub.id = stable_id("s", &seed);
        }
        if sub_ids.contains(&sub.id) {
            let base = sub.id.clone();
            sub.id = unique_id(&base, &sub_ids);
        }
        sub_ids.insert(sub.id.clone());
    }
    let mut profile_ids: HashSet<String> = HashSet::new();
    for (i, profile) in state.profiles.iter_mut().enumerate() {
        validate_profile(profile, i)?;
        if profile.id.trim().is_empty() {
            profile.assign_id();
        }
        if profile_ids.contains(&profile.id) {
            let base = profile.id.clone();
            profile.id = unique_id(&base, &profile_ids);
        }
        profile_ids.insert(profile.id.clone());
        if let Some(sub_id) = profile.sub_id.clone()
            && !sub_ids.contains(&sub_id)
        {
            profile.sub_id = None;
        }
    }
    let mut group_ids: HashSet<String> = HashSet::new();
    for (i, group) in state.policy_groups.iter_mut().enumerate() {
        if group.name.trim().is_empty() {
            return Err(format!("Policy group #{} has no name", i + 1));
        }
        if group.id.trim().is_empty() {
            group.id = group.compute_id();
        }
        if group_ids.contains(&group.id) {
            let base = group.id.clone();
            group.id = unique_id(&base, &group_ids);
        }
        group_ids.insert(group.id.clone());
    }
    state
        .stats
        .retain(|id, _| state.profiles.iter().any(|p| &p.id == id));
    if state
        .active_id
        .as_deref()
        .is_some_and(|id| !state.profiles.iter().any(|p| p.id == id))
    {
        state.active_id = None;
    }
    if state
        .selected_id
        .as_deref()
        .is_some_and(|id| !state.profiles.iter().any(|p| p.id == id))
    {
        state.selected_id = None;
    }
    Ok(state)
}

/// Validate backup text (envelope or raw [`PersistedState`] JSON) and return the normalized
/// state plus a summary.
pub fn parse_backup(text: &str) -> Result<(PersistedState, BackupSummary), String> {
    if text.trim().is_empty() {
        return Err("Backup file is empty".to_string());
    }
    if text.len() > MAX_BACKUP_BYTES {
        return Err(format!(
            "Backup file is too large ({} bytes; limit {MAX_BACKUP_BYTES})",
            text.len()
        ));
    }
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("Backup is not valid JSON: {e}"))?;
    let obj = value
        .as_object()
        .ok_or_else(|| "Backup must be a JSON object".to_string())?;
    let (state_value, created_at, raw_state) = if let Some(fmt) = obj.get("format") {
        let fmt = fmt
            .as_str()
            .ok_or_else(|| "Backup format field must be a string".to_string())?;
        if fmt != BACKUP_FORMAT {
            return Err(format!(
                "Unsupported backup format “{fmt}” (expected {BACKUP_FORMAT})"
            ));
        }
        let version = obj
            .get("version")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| "Backup envelope is missing a version".to_string())?;
        if version == 0 || version > BACKUP_VERSION as u64 {
            return Err(format!(
                "Unsupported backup version {version} (this build supports up to {BACKUP_VERSION})"
            ));
        }
        let state = obj
            .get("state")
            .cloned()
            .ok_or_else(|| "Backup envelope is missing its state".to_string())?;
        if !state.is_object() {
            return Err("Backup state must be a JSON object".to_string());
        }
        (state, obj.get("created_at").and_then(|v| v.as_i64()), false)
    } else {
        if !obj.contains_key("profiles")
            && !obj.contains_key("subscriptions")
            && !obj.contains_key("settings")
            && !obj.contains_key("version")
        {
            return Err(
                "Not a Bifrost backup: expected a backup envelope or a state object with profiles, subscriptions or settings"
                    .to_string(),
            );
        }
        (value.clone(), obj.get("created_at").and_then(|v| v.as_i64()), true)
    };
    let state: PersistedState = serde_json::from_value(state_value)
        .map_err(|e| format!("Invalid backup state: {e}"))?;
    let state = validate_state(state)?;
    let summary = BackupSummary {
        format: if raw_state {
            "state".to_string()
        } else {
            BACKUP_FORMAT.to_string()
        },
        created_at,
        subscriptions: state.subscriptions.len(),
        profiles: state.profiles.len(),
        policy_groups: state.policy_groups.len(),
        raw_state,
    };
    Ok((state, summary))
}

fn same_subscription(a: &Subscription, b: &Subscription) -> bool {
    if a.id == b.id {
        return true;
    }
    if a.kind != b.kind {
        return false;
    }
    match a.kind {
        SubKind::Remote => {
            let au = a.all_urls();
            let bu = b.all_urls();
            !au.is_empty() && au.iter().any(|u| bu.iter().any(|x| x == u))
        }
        SubKind::Local => a.name.trim().eq_ignore_ascii_case(b.name.trim()),
    }
}

/// Merge `incoming` into `current`: existing entries win; new subscriptions/profiles/groups are
/// added, profile references are remapped to matched/new subscription ids, and settings,
/// active/selected selection and current stats stay untouched.
pub fn merge_into(current: &mut PersistedState, incoming: &PersistedState) -> RestoreSummary {
    let mut summary = RestoreSummary {
        mode: RestoreMode::Merge,
        ..RestoreSummary::default()
    };
    let mut sub_map: HashMap<String, String> = HashMap::new();
    let mut used_sub_ids: HashSet<String> = current.subscriptions.iter().map(|s| s.id.clone()).collect();
    for inc in &incoming.subscriptions {
        if let Some(existing) = current
            .subscriptions
            .iter()
            .find(|s| same_subscription(s, inc))
        {
            sub_map.insert(inc.id.clone(), existing.id.clone());
            continue;
        }
        let mut next = inc.clone();
        if next.id.trim().is_empty() || used_sub_ids.contains(&next.id) {
            let seed = if next.is_remote() && !next.url.trim().is_empty() {
                format!("restore:{}", next.url)
            } else {
                format!("restore:local:{}", next.name)
            };
            next.id = unique_id(&stable_id("s", &seed), &used_sub_ids);
        }
        used_sub_ids.insert(next.id.clone());
        let next_sort = current
            .subscriptions
            .iter()
            .map(|s| s.sort)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        next.sort = next_sort;
        sub_map.insert(inc.id.clone(), next.id.clone());
        current.subscriptions.push(next);
        summary.subscriptions_added += 1;
    }

    let mut used_profile_ids: HashSet<String> =
        current.profiles.iter().map(|p| p.id.clone()).collect();
    let mut keys: HashSet<String> = current.profiles.iter().map(|p| p.dedupe_key()).collect();
    for inc in &incoming.profiles {
        let key = inc.dedupe_key();
        if keys.contains(&key) || (!inc.id.is_empty() && used_profile_ids.contains(&inc.id)) {
            summary.profiles_skipped += 1;
            continue;
        }
        let mut p = inc.clone();
        p.sub_id = p
            .sub_id
            .as_ref()
            .and_then(|id| sub_map.get(id).cloned())
            .or_else(|| {
                // A backup profile may point at a subscription already present under another id
                // when the incoming subscription list omitted it.
                None
            });
        if p.id.trim().is_empty() || used_profile_ids.contains(&p.id) {
            p.assign_id();
        }
        if used_profile_ids.contains(&p.id) {
            p.id = unique_id(&p.id, &used_profile_ids);
        }
        used_profile_ids.insert(p.id.clone());
        keys.insert(key);
        if let Some(stats) = incoming.stats.get(&inc.id) {
            current.stats.insert(p.id.clone(), *stats);
        }
        current.profiles.push(p);
        summary.profiles_added += 1;
    }

    let mut used_group_ids: HashSet<String> =
        current.policy_groups.iter().map(|g| g.id.clone()).collect();
    for inc in &incoming.policy_groups {
        if current.policy_groups.iter().any(|g| {
            g.id == inc.id || g.name.trim().eq_ignore_ascii_case(inc.name.trim())
        }) {
            continue;
        }
        let mut g: PolicyGroup = inc.clone();
        if g.id.trim().is_empty() || used_group_ids.contains(&g.id) {
            g.assign_id();
        }
        if used_group_ids.contains(&g.id) {
            g.id = unique_id(&g.id, &used_group_ids);
        }
        used_group_ids.insert(g.id.clone());
        current.policy_groups.push(g);
        summary.policy_groups_added += 1;
    }
    summary
}

/// Apply a validated backup state using merge or replace semantics.
pub fn apply_restore(
    current: &mut PersistedState,
    incoming: PersistedState,
    mode: RestoreMode,
) -> RestoreSummary {
    match mode {
        RestoreMode::Merge => merge_into(current, &incoming),
        RestoreMode::Replace => {
            let summary = RestoreSummary {
                mode: RestoreMode::Replace,
                subscriptions_replaced: incoming.subscriptions.len(),
                profiles_replaced: incoming.profiles.len(),
                settings_replaced: true,
                ..RestoreSummary::default()
            };
            // Executables and update consent belong to this machine. A remote
            // backup must not select a program to run or where to get updates.
            let mut incoming = incoming;
            incoming.settings.sing_box_path.clone_from(&current.settings.sing_box_path);
            incoming.settings.xray_path.clone_from(&current.settings.xray_path);
            incoming.settings.system_proxy_settings.custom_script_path.clone_from(
                &current.settings.system_proxy_settings.custom_script_path,
            );
            incoming.settings.updates.clone_from(&current.settings.updates);
            incoming.settings.webdav.clone_from(&current.settings.webdav);
            *current = incoming;
            summary
        }
    }
}

/// Write a private (0600 on Unix) text file, creating parent directories.
pub fn write_private_file(path: &Path, text: &str) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err("Choose a destination file".to_string());
    }
    crate::store::write_private(path, text.as_bytes()).map_err(|e| format!("Could not write file: {e}"))?;
    Ok(())
}

/// Read a backup file with a size guard.
pub fn read_backup_file(path: &Path) -> Result<String, String> {
    if path.as_os_str().is_empty() {
        return Err("Choose a backup file".to_string());
    }
    let meta = fs::metadata(path).map_err(|e| format!("Could not read backup file: {e}"))?;
    if meta.len() as usize > MAX_BACKUP_BYTES {
        return Err(format!(
            "Backup file is too large ({} bytes; limit {MAX_BACKUP_BYTES})",
            meta.len()
        ));
    }
    let bytes = fs::read(path).map_err(|e| format!("Could not read backup file: {e}"))?;
    String::from_utf8(bytes).map_err(|_| "Backup file is not valid UTF-8".to_string())
}

/// Validate a backup file on disk.
pub fn validate_backup_file(path: &Path) -> Result<(PersistedState, BackupSummary), String> {
    let text = read_backup_file(path)?;
    parse_backup(&text)
}

/// Default backup file path inside `config_dir`.
pub fn default_backup_path(config_dir: &Path) -> std::path::PathBuf {
    config_dir
        .join("backups")
        .join(format!("bifrost-backup-{}.json", now_unix()))
}

/// Exclude the WebDAV account from remote backups. Profile secrets remain sensitive.
pub fn redact_state_secrets(state: &PersistedState) -> PersistedState {
    let mut copy = state.clone();
    copy.settings.webdav = crate::model::WebDavSettings::default();
    copy
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ProfileStats, Protocol, Settings, Subscription, TlsMode};

    fn profile(id: &str, addr: &str, remarks: &str) -> Profile {
        Profile {
            id: id.into(),
            remarks: remarks.into(),
            protocol: Protocol::Vless,
            address: addr.into(),
            port: 443,
            uuid: Some("11111111-2222-3333-4444-555555555555".into()),
            tls: TlsMode::Tls,
            raw_link: Some(format!("vless://example@{addr}:443")),
            added_at: 100,
            ..Profile::default()
        }
    }

    fn sample_state() -> PersistedState {
        let sub = Subscription::remote("Demo", "https://subs.example.net/link?token=demo");
        let mut stats = std::collections::BTreeMap::new();
        stats.insert(
            "p1".into(),
            ProfileStats {
                up: 10,
                down: 20,
                today_up: 1,
                today_down: 2,
                day: 1,
            },
        );
        PersistedState {
            version: 1,
            subscriptions: vec![sub.clone()],
            profiles: vec![Profile {
                sub_id: Some(sub.id.clone()),
                ..profile("p1", "node.example.net", "Node A")
            }],
            settings: Settings {
                mixed_port: 20999,
                ..Settings::default()
            },
            active_id: Some("p1".into()),
            selected_id: None,
            policy_groups: vec![PolicyGroup::new(
                "Asia",
                crate::model::PolicyGroupKind::Selector,
                vec!["p1".into()],
            )],
            stats,
        }
    }

    #[test]
    fn backup_encode_parse_roundtrip_and_format_validation() {
        let state = sample_state();
        let text = encode_backup_at(&state, 1_700_000_000).unwrap();
        let (parsed, summary) = parse_backup(&text).unwrap();
        assert_eq!(parsed, state);
        assert_eq!(summary.profiles, 1);
        assert_eq!(summary.subscriptions, 1);
        assert_eq!(summary.policy_groups, 1);
        assert_eq!(summary.created_at, Some(1_700_000_000));
        assert!(!summary.raw_state);

        // Raw PersistedState JSON is accepted too.
        let raw = serde_json::to_string(&state).unwrap();
        let (parsed_raw, summary) = parse_backup(&raw).unwrap();
        assert_eq!(parsed_raw.profiles.len(), 1);
        assert!(summary.raw_state);

        // Garbage / wrong format / future version / invalid profile are rejected.
        assert!(parse_backup("").is_err());
        assert!(parse_backup("not json").is_err());
        assert!(parse_backup("[]").is_err());
        assert!(parse_backup("{}").is_err());
        assert!(parse_backup(r#"{"format":"other","version":1,"state":{}}"#).is_err());
        assert!(parse_backup(r#"{"format":"bifrost-backup","version":99,"state":{}}"#).is_err());
        let bad = r#"{"format":"bifrost-backup","version":1,"state":{"profiles":[{"protocol":"vless","address":"","port":0}]}}"#;
        assert!(parse_backup(bad).is_err());
    }

    #[test]
    fn merge_adds_missing_skips_duplicates_and_keeps_settings() {
        let mut current = sample_state();
        let mut incoming = sample_state();
        // Change settings in incoming; merge must keep current settings.
        incoming.settings.mixed_port = 21111;
        // Existing duplicate profile (same dedupe key but different id/remarks).
        let dup = Profile {
            id: "other-id".into(),
            remarks: "Node A duplicate".into(),
            ..profile("other-id", "node.example.net", "Node A duplicate")
        };
        // New profile in a new subscription.
        let new_sub = Subscription::remote("Other", "https://other.example.net/sub");
        let mut new_prof = profile("p2", "new.example.net", "Node B");
        new_prof.sub_id = Some(new_sub.id.clone());
        incoming.subscriptions = vec![incoming.subscriptions[0].clone(), new_sub.clone()];
        incoming.profiles = vec![incoming.profiles[0].clone(), dup, new_prof];

        let summary = apply_restore(&mut current, incoming, RestoreMode::Merge);
        assert_eq!(summary.subscriptions_added, 1);
        assert_eq!(summary.profiles_added, 1);
        assert_eq!(summary.profiles_skipped, 2); // duplicate id and duplicate key
        assert_eq!(current.settings.mixed_port, 20999);
        assert_eq!(current.profiles.len(), 2);
        let added = current.profiles.iter().find(|p| p.id == "p2").unwrap();
        assert_eq!(added.sub_id.as_deref(), Some(new_sub.id.as_str()));
        assert_eq!(current.subscriptions.len(), 2);
    }

    #[test]
    fn merge_remaps_subscription_ids_and_replace_replaces() {
        let mut current = sample_state();
        // Incoming uses a different subscription id for the same URL.
        let mut inc_sub = current.subscriptions[0].clone();
        inc_sub.id = "renamed-sub-id".into();
        let mut inc_prof = profile("p9", "extra.example.net", "Extra");
        inc_prof.sub_id = Some(inc_sub.id.clone());
        let mut incoming = PersistedState::default();
        incoming.subscriptions = vec![inc_sub];
        incoming.profiles = vec![inc_prof];
        let summary = merge_into(&mut current, &incoming);
        assert_eq!(summary.subscriptions_added, 0);
        assert_eq!(summary.profiles_added, 1);
        let added = current.profiles.iter().find(|p| p.id == "p9").unwrap();
        assert_eq!(
            added.sub_id.as_deref(),
            Some(current.subscriptions[0].id.as_str())
        );

        // Replace swaps everything, including settings, and invalid active ids are dropped.
        let mut incoming = sample_state();
        incoming.settings.mixed_port = 22222;
        incoming.active_id = Some("missing".into());
        incoming = validate_state(incoming).unwrap();
        let summary = apply_restore(&mut current, incoming, RestoreMode::Replace);
        assert!(summary.settings_replaced);
        assert_eq!(current.settings.mixed_port, 22222);
        assert!(current.active_id.is_none());
        assert_eq!(current.profiles.len(), 1);
    }

    #[test]
    fn private_file_roundtrip_and_validation_errors() {
        let dir = std::env::temp_dir().join(format!(
            "bifrost-backup-test-{}-{}",
            std::process::id(),
            now_unix()
        ));
        let path = dir.join("backups").join("b.json");
        let state = sample_state();
        let text = encode_backup(&state).unwrap();
        write_private_file(&path, &text).unwrap();
        let (parsed, _) = validate_backup_file(&path).unwrap();
        assert_eq!(parsed, state);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        assert!(read_backup_file(&dir.join("missing.json")).is_err());
        assert!(write_private_file(Path::new(""), "x").is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
