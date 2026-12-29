//! Persistence for `PersistedState` with atomic writes and private permissions.

use crate::model::PersistedState;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::atomic::Ordering;

const STATE_FILE: &str = "state.json";

/// Resolve the config directory:
/// `$BIFROST_CONFIG_DIR` else `$XDG_CONFIG_HOME/bifrost` else `~/.config/bifrost`.
pub fn default_config_dir() -> PathBuf {
    let bifrost = std::env::var("BIFROST_CONFIG_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let xdg = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let home = std::env::var("HOME").ok().filter(|s| !s.trim().is_empty());
    config_dir_from(bifrost.as_deref(), xdg.as_deref(), home.as_deref())
}

fn config_dir_from(
    bifrost_config_dir: Option<&str>,
    xdg_config_home: Option<&str>,
    home: Option<&str>,
) -> PathBuf {
    if let Some(dir) = bifrost_config_dir {
        return PathBuf::from(dir);
    }
    if let Some(xdg) = xdg_config_home {
        return PathBuf::from(xdg).join("bifrost");
    }
    if let Some(home) = home {
        return PathBuf::from(home).join(".config").join("bifrost");
    }
    PathBuf::from(".config").join("bifrost")
}

/// Path of `state.json` inside a config directory.
pub fn state_path(dir: &Path) -> PathBuf {
    dir.join(STATE_FILE)
}

/// Load state from `dir`. A missing file yields defaults. A corrupt file is
/// moved to `state.json.bak` (best effort) and defaults are returned.
pub fn load_state(dir: &Path) -> PersistedState {
    let path = state_path(dir);
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(_) => return PersistedState::default(),
    };
    let protected = bytes.starts_with(b"BIFROST-");
    let Ok(bytes) = crate::vault::decode_state(bytes) else {
        return PersistedState::default();
    };
    match serde_json::from_slice::<PersistedState>(&bytes) {
        Ok(mut state) => {
            if state.version == 0 {
                state.version = 1;
            }
            state
        }
        Err(_) => {
            if !protected {
                backup_corrupt(dir, &path);
            }
            PersistedState::default()
        }
    }
}

fn backup_corrupt(dir: &Path, path: &Path) {
    let bak = dir.join("state.json.bak");
    if fs::rename(path, &bak).is_ok() {
        return;
    }
    if fs::copy(path, &bak).is_ok() {
        let _ = fs::remove_file(path);
    }
}

/// Atomically persist state: write a private temp file in the same directory
/// and rename it over `state.json`. Creates the directory if necessary.
pub fn save_state(dir: &Path, state: &PersistedState) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    set_private_dir(dir);
    let mut bytes = serde_json::to_vec_pretty(state).map_err(io::Error::other)?;
    bytes.push(b'\n');

    crate::vault::save(&state_path(dir), &bytes)
}

/// A fresh, private file avoids following stale symlinks or exposing partial credentials.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}

#[cfg(unix)]
fn set_private_dir(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
}

#[cfg(not(unix))]
fn set_private_dir(_dir: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Profile, Protocol, Settings, Subscription, TlsMode};
    use std::sync::atomic::AtomicU64;

    static TEST_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn test_dir(name: &str) -> PathBuf {
        let n = TEST_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "bifrost-store-test-{}-{}-{}",
            std::process::id(),
            name,
            n
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn sample_state() -> PersistedState {
        let mut sub = Subscription::remote("Demo", "https://example.com/sub.txt");
        sub.sort = 3;
        sub.updated_at = Some(1_700_000_000);
        sub.usage = Some(crate::model::SubUsage {
            upload: 10,
            download: 20,
            total: 100,
            expire: Some(1_800_000_000),
        });
        let profile = Profile {
            id: "p0123456789abcdef".into(),
            sub_id: Some(sub.id.clone()),
            remarks: "Node".into(),
            protocol: Protocol::Vless,
            address: "node.example.net".into(),
            port: 443,
            uuid: Some("11111111-2222-3333-4444-555555555555".into()),
            network: "ws".into(),
            tls: TlsMode::Tls,
            raw_link: Some("vless://example".into()),
            added_at: 1_700_000_000,
            ..Profile::default()
        };
        PersistedState {
            version: 1,
            subscriptions: vec![sub],
            profiles: vec![profile],
            settings: Settings {
                mixed_port: 12345,
                ..Settings::default()
            },
            active_id: Some("p0123456789abcdef".into()),
            selected_id: None,
            policy_groups: Vec::new(),
            stats: Default::default(),
        }
    }

    #[test]
    fn config_dir_precedence() {
        assert_eq!(
            config_dir_from(Some("/x"), Some("/y"), Some("/home/u")),
            PathBuf::from("/x")
        );
        assert_eq!(
            config_dir_from(None, Some("/y"), Some("/home/u")),
            PathBuf::from("/y/bifrost")
        );
        assert_eq!(
            config_dir_from(None, None, Some("/home/u")),
            PathBuf::from("/home/u/.config/bifrost")
        );
        assert_eq!(
            config_dir_from(None, None, None),
            PathBuf::from(".config/bifrost")
        );
        assert!(!default_config_dir().as_os_str().is_empty());
    }

    #[test]
    fn missing_file_returns_default_and_state_path() {
        let dir = test_dir("missing");
        assert_eq!(state_path(&dir), dir.join("state.json"));
        let state = load_state(&dir);
        assert_eq!(state, PersistedState::default());
        assert_eq!(state.settings.mixed_port, 20808);
        assert_eq!(state.version, 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_load_roundtrip_and_permissions() {
        let dir = test_dir("roundtrip").join("nested");
        let state = sample_state();
        save_state(&dir, &state).unwrap();
        assert!(state_path(&dir).exists());
        let loaded = load_state(&dir);
        assert_eq!(loaded, state);

        // No temp files left behind.
        let names: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["state.json".to_string()]);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir_mode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
            let file_mode = fs::metadata(state_path(&dir)).unwrap().permissions().mode() & 0o777;
            assert_eq!(dir_mode, 0o700, "config dir must be 0700");
            assert_eq!(file_mode, 0o600, "state file must be 0600");
        }
        let _ = fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn overwrite_existing_state_atomically() {
        let dir = test_dir("overwrite");
        let mut state = sample_state();
        save_state(&dir, &state).unwrap();
        state.settings.mixed_port = 29999;
        state.profiles.clear();
        save_state(&dir, &state).unwrap();
        let loaded = load_state(&dir);
        assert_eq!(loaded, state);
        assert_eq!(loaded.settings.mixed_port, 29999);
        assert!(loaded.profiles.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_file_is_backed_up_not_panicking() {
        let dir = test_dir("corrupt");
        fs::create_dir_all(&dir).unwrap();
        let path = state_path(&dir);
        fs::write(&path, b"{ this is not json ").unwrap();
        let state = load_state(&dir);
        assert_eq!(state, PersistedState::default());
        let bak = dir.join("state.json.bak");
        assert!(bak.exists(), "corrupt state must be backed up");
        assert_eq!(fs::read(&bak).unwrap(), b"{ this is not json ");
        assert!(!path.exists());
        // Saving afterwards works and yields a fresh valid file.
        save_state(&dir, &state).unwrap();
        assert_eq!(load_state(&dir), PersistedState::default());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn partial_json_uses_defaults() {
        let dir = test_dir("partial");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            state_path(&dir),
            br#"{"settings":{"mixed_port":21000},"subscriptions":[{"id":"s1","name":"Legacy"}]}"#,
        )
        .unwrap();
        let state = load_state(&dir);
        assert_eq!(state.version, 1);
        assert_eq!(state.settings.mixed_port, 21000);
        assert_eq!(state.settings.api_port, 20809);
        assert_eq!(
            state.settings.test_url,
            "https://www.gstatic.com/generate_204"
        );
        assert_eq!(state.subscriptions.len(), 1);
        assert!(state.subscriptions[0].enabled);
        assert_eq!(state.subscriptions[0].kind, crate::model::SubKind::Remote);
        let _ = fs::remove_dir_all(&dir);
    }
}

/// Unlock before creating a backend so a locked keyring cannot open an empty session.
pub fn unlock(dir: &Path) -> Result<(), String> {
    if crate::vault::protected(dir) {
        let bytes =
            crate::vault::decode_state(fs::read(state_path(dir)).map_err(|e| e.to_string())?)?;
        serde_json::from_slice::<PersistedState>(&bytes)
            .map_err(|_| "The protected state is invalid")?;
    }
    Ok(())
}
