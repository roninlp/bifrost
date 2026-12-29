//! Only directories created and receipted by the installer can be managed.
//! System and explicitly located binaries may be used, never removed.
use crate::{
    config::{self, SingleOptions},
    engine::CoreKind,
    model::{Profile, Protocol},
    updates::{self, DownloadedCore, binary_name},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

const RECEIPT: &str = ".bifrost-core.json";
#[derive(Clone, Debug)]
pub struct Installation {
    pub path: PathBuf,
    pub version: String,
}
#[derive(Serialize, Deserialize)]
struct Receipt {
    kind: String,
    version: String,
    files: std::collections::BTreeMap<String, String>,
}
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub fn probe(kind: CoreKind, path: &Path) -> Result<Installation, String> {
    if !path.is_absolute() || !path.is_file() {
        return Err("Select an executable file using an absolute path".into());
    }
    let path = path.canonicalize().map_err(err)?;
    let version = updates::core_version(kind, &path)?;
    let server = Profile {
        protocol: Protocol::Socks,
        address: "127.0.0.1".into(),
        port: 9,
        id: "check".into(),
        ..Profile::default()
    };
    let opts = SingleOptions { mixed_port: 20808 };
    let config = match kind {
        CoreKind::SingBox => config::build_singbox_single(&server, &opts),
        CoreKind::Xray => config::build_xray_single(&server, &opts),
    }
    .map_err(err)?;
    let dir = tempfile::tempdir().map_err(err)?;
    let file = dir.path().join("probe.json");
    crate::store::write_private(&file, &serde_json::to_vec(&config).map_err(err)?).map_err(err)?;
    let file = file.to_str().ok_or("Invalid probe path")?;
    match kind {
        CoreKind::SingBox => updates::run_probe(&path, &["check", "-c", file])?,
        CoreKind::Xray => updates::run_probe(&path, &["run", "-test", "-c", file])?,
    };
    Ok(Installation { path, version })
}

fn files(dir: &Path) -> Result<std::collections::BTreeMap<String, String>, String> {
    let mut hashes = std::collections::BTreeMap::new();
    for entry in fs::read_dir(dir).map_err(err)? {
        let entry = entry.map_err(err)?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "Unexpected installation filename")?;
        if !entry.file_type().map_err(err)?.is_file() {
            return Err("Unexpected link or directory".into());
        }
        if name == RECEIPT {
            continue;
        }
        let mut f = fs::File::open(entry.path()).map_err(err)?;
        if f.metadata().map_err(err)?.len() > updates::DEFAULT_ASSET_MAX_BYTES {
            return Err("Unexpected file size".into());
        }
        let mut h = ring::digest::Context::new(&ring::digest::SHA256);
        let mut b = [0; 65536];
        loop {
            let n = std::io::Read::read(&mut f, &mut b).map_err(err)?;
            if n == 0 {
                break;
            }
            h.update(&b[..n]);
        }
        hashes.insert(
            name,
            h.finish()
                .as_ref()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
        );
    }
    Ok(hashes)
}

pub fn install(
    download: &DownloadedCore,
    kind: CoreKind,
    root: &Path,
    expected: &str,
) -> Result<Installation, String> {
    let path = updates::install_downloaded_core(download, kind, root)?;
    let dir = path.parent().ok_or("Missing installation folder")?;
    let result = (|| {
        let checked = probe(kind, &path)?;
        if checked.version.trim_start_matches('v') != expected.trim_start_matches('v') {
            return Err(format!(
                "Core reported {} instead of {expected}",
                checked.version
            ));
        }
        let receipt = Receipt {
            kind: kind.label().into(),
            version: checked.version.clone(),
            files: files(dir)?,
        };
        crate::store::write_private(
            &dir.join(RECEIPT),
            &serde_json::to_vec(&receipt).map_err(err)?,
        )
        .map_err(err)?;
        Ok(checked)
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(dir);
    }
    result
}

fn receipt(root: &Path, kind: CoreKind, path: &Path) -> Result<Receipt, String> {
    let dir = path.parent().ok_or("Missing folder")?;
    if dir.parent() != Some(root)
        || path.file_name() != Some(binary_name(kind).as_ref())
        || !dir.file_name().is_some_and(|s| {
            s.to_string_lossy()
                .starts_with(&format!("{}-", kind.label()))
        })
        || !dir.symlink_metadata().map_err(err)?.is_dir()
        || !path.symlink_metadata().map_err(err)?.is_file()
    {
        return Err("Not a managed installation".into());
    }
    let marker = dir.join(RECEIPT);
    if !marker.symlink_metadata().map_err(err)?.is_file() {
        return Err("Invalid installation receipt".into());
    }
    let receipt: Receipt = serde_json::from_slice(&crate::bounded_body(
        fs::File::open(marker).map_err(err)?,
        8192,
    )?)
    .map_err(err)?;
    if receipt.kind != kind.label() || !receipt.files.contains_key(binary_name(kind)) {
        return Err("Receipt mismatch".into());
    }
    Ok(receipt)
}

pub fn list(root: &Path, kind: CoreKind) -> Vec<Installation> {
    let Ok(root) = root.canonicalize() else {
        return vec![];
    };
    let Ok(entries) = fs::read_dir(&root) else {
        return vec![];
    };
    let mut items: Vec<_> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path().join(binary_name(kind));
            let r = receipt(&root, kind, &path).ok()?;
            Some(Installation {
                path,
                version: r.version,
            })
        })
        .collect();
    items.sort_by(|a, b| b.version.cmp(&a.version).then(a.path.cmp(&b.path)));
    items
}

fn validate(root: &Path, kind: CoreKind, path: &Path) -> Result<(), String> {
    let r = receipt(&root.canonicalize().map_err(err)?, kind, path)?;
    if files(path.parent().unwrap())? != r.files {
        return Err("Installation has been modified. Reinstall this core.".into());
    }
    Ok(())
}
pub fn select(root: &Path, kind: CoreKind, path: &Path) -> Result<Installation, String> {
    validate(root, kind, path)?;
    probe(kind, path)
}
pub fn remove(root: &Path, kind: CoreKind, path: &Path, active: &[PathBuf]) -> Result<(), String> {
    validate(root, kind, path)?;
    let dir = path.parent().unwrap();
    if active
        .iter()
        .any(|a| a.canonicalize().is_ok_and(|p| p.starts_with(dir)))
    {
        return Err("Cannot remove the selected installation".into());
    }
    fs::remove_dir_all(dir).map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn removal_refuses_unmanaged_active_or_modified_directories() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let kind = CoreKind::SingBox;
        let dir = root.join("sing-box-fixture");
        fs::create_dir(&dir).unwrap();
        let path = dir.join(binary_name(kind));
        fs::write(&path, "core").unwrap();
        assert!(remove(&root, kind, &path, &[]).is_err());
        let r = Receipt {
            kind: kind.label().into(),
            version: "1".into(),
            files: files(&dir).unwrap(),
        };
        fs::write(dir.join(RECEIPT), serde_json::to_vec(&r).unwrap()).unwrap();
        assert_eq!(list(&root, kind).len(), 1);
        assert!(remove(&root, kind, &path, std::slice::from_ref(&path)).is_err());
        fs::write(dir.join("notes"), "mine").unwrap();
        assert!(remove(&root, kind, &path, &[]).is_err());
        fs::remove_file(dir.join("notes")).unwrap();
        remove(&root, kind, &path, &[]).unwrap();
        assert!(!dir.exists());
    }
    #[test]
    fn available_cores_accept_the_pre_activation_probe() {
        for kind in [CoreKind::SingBox, CoreKind::Xray] {
            if let Ok(path) = crate::engine::find_core(kind, &Default::default()) {
                probe(kind, &path).unwrap();
            }
        }
    }
}
