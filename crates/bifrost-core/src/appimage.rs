//! Self-update the outer Linux AppImage. The running mount stays intact until exit.
use crate::model::{DEFAULT_APP_UPDATE_URL, UpdateSettings};
use crate::updates::{self, DEFAULT_ASSET_MAX_BYTES, ReleaseAsset, ReleaseInfo};
use base64::Engine as _;
use rune_update::{
    model::Checksum,
    trust::{SequenceState, TargetSigningMeta, TrustPolicy},
};
use serde::Deserialize;
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

const ASSET: &str = "bifrost-linux-x86_64.AppImage";

struct UpdateLock(File);

impl UpdateLock {
    fn acquire(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(err)?;
        match file.try_lock() {
            Ok(()) => Ok(Self(file)),
            Err(std::fs::TryLockError::WouldBlock) => {
                Err("Another Bifrost session is using this AppImage".into())
            }
            Err(std::fs::TryLockError::Error(e)) => Err(err(e)),
        }
    }
}

impl Drop for UpdateLock {
    fn drop(&mut self) {
        // A concurrent fork can briefly hold a duplicate descriptor until
        // exec. Closing only our copy would leave the next retry locked out.
        let _ = self.0.unlock();
    }
}

#[derive(Clone, Debug)]
pub struct AppImage {
    path: PathBuf,
    identity: (u64, u64),
}

fn check_header(mut file: &File) -> Result<(), String> {
    let mut header = [0; 20];
    file.read_exact(&mut header)
        .map_err(|_| "Incomplete AppImage header")?;
    if &header[..7] != b"\x7fELF\x02\x01\x01"
        || &header[8..11] != b"AI\x02"
        || header[18..] != [62, 0]
    {
        return Err("Expected an x86-64 type 2 AppImage".into());
    }
    Ok(())
}

fn asset_for_release(
    release: &ReleaseInfo,
    prerelease: bool,
) -> Result<Option<&ReleaseAsset>, String> {
    let version = semver::Version::parse(&release.version).map_err(|_| "Invalid GitHub version")?;
    if release.draft
        || (!prerelease && (release.prerelease || !version.pre.is_empty()))
        || release.tag_name != format!("v{version}")
        || !version.build.is_empty()
    {
        return Err("Release does not match the selected update channel".into());
    }
    if !updates::is_newer_version(&release.version, updates::app_version()) {
        return Ok(None);
    }
    let url = format!(
        "https://github.com/roninlp/bifrost/releases/download/{}/{ASSET}",
        release.tag_name
    );
    let asset = release
        .assets
        .iter()
        .find(|a| a.name == ASSET && a.browser_download_url == url)
        .ok_or("This release has no official Linux x86-64 AppImage")?;
    if !(20..=DEFAULT_ASSET_MAX_BYTES).contains(&asset.size) {
        return Err("Invalid AppImage size".into());
    }
    updates::expected_digest(asset)?;
    Ok(Some(asset))
}

impl AppImage {
    /// Gate self-update on the Rune AppDir layout as well as the runtime environment.
    pub fn running() -> Option<Self> {
        let dir = PathBuf::from(std::env::var_os("APPDIR")?);
        let path = PathBuf::from(std::env::var_os("APPIMAGE")?);
        if !dir.is_absolute()
            || !path.is_absolute()
            || std::env::current_exe().ok()? != dir.join("usr/bin/bifrost").canonicalize().ok()?
        {
            return None;
        }
        let meta = path.symlink_metadata().ok()?;
        if !meta.is_file() || meta.mode() & 0o111 == 0 {
            return None;
        }
        check_header(&File::open(&path).ok()?).ok()?;
        Some(Self {
            path,
            identity: (meta.dev(), meta.ino()),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Always re-fetch official metadata. Never install from an editable feed or cached UI result.
    pub fn update(
        &self,
        settings: &UpdateSettings,
        proxy: Option<&str>,
        requested: Option<&str>,
        progress: &updates::Transfer,
    ) -> Result<Option<String>, String> {
        if settings.app_update_url.trim() != DEFAULT_APP_UPDATE_URL {
            return Err("Self-updates require the official Bifrost GitHub feed".into());
        }
        let proxy = updates::update_proxy(settings, proxy)?;
        let release =
            updates::fetch_release(DEFAULT_APP_UPDATE_URL, settings.include_prerelease, proxy)?;
        if requested.is_some_and(|v| v != release.version) {
            return Err("Release changed. Check for updates again.".into());
        }
        let Some(asset) = asset_for_release(&release, settings.include_prerelease)? else {
            return Ok(None);
        };
        let base = format!(
            "https://github.com/roninlp/bifrost/releases/download/{}/latest.json",
            release.tag_name
        );
        let manifest = release
            .assets
            .iter()
            .find(|a| a.name == "latest.json" && a.browser_download_url == base)
            .ok_or("Missing signed Rune release manifest")?;
        let cache = self.cache();
        fs::create_dir_all(&cache).map_err(err)?;
        let signed = updates::download_verified(manifest, proxy, &cache, 256 * 1024)?;
        let bytes = fs::read(signed.path()).map_err(err)?;
        let verified = verify(&bytes, settings.include_prerelease, &public_key()?)?;
        if verified.asset != *asset || verified.version != release.version {
            return Err("The release does not match the signed manifest".into());
        }
        let _staging = UpdateLock::acquire(&cache)?;
        if let Some(previous) = read_sequence(&cache)?
            && verified.sequence.last_sequence <= previous.last_sequence
        {
            return Err("This update was already attempted or superseded".into());
        }
        // Keep the working launcher in place until the next start. It supervises
        // the first launch, even if the new executable cannot start at all.
        let staged =
            updates::download_tracked(asset, proxy, &cache, DEFAULT_ASSET_MAX_BYTES, progress)?;
        check_header(staged.as_file())?;
        staged.as_file().sync_all().map_err(err)?;
        staged.persist(cache.join("candidate")).map_err(err)?;
        crate::store::write_private(&cache.join("pending.json"), &bytes).map_err(err)?;
        Ok(Some(release.version))
    }

    fn cache(&self) -> PathBuf {
        let id = updates::sha256_hex(self.path.as_os_str().as_encoded_bytes());
        crate::store::default_config_dir().join("updates").join(id)
    }

    pub fn activate_pending(&self, prefs: &UpdateSettings) -> Result<bool, String> {
        if std::env::var_os(READY).is_some() {
            return Ok(false);
        }
        let cache = self.cache();
        let pending = cache.join("pending.json");
        if !pending.try_exists().map_err(err)? {
            return Ok(false);
        }
        let _staging = UpdateLock::acquire(&cache)?;
        let bytes = crate::bounded_body(File::open(&pending).map_err(err)?, 256 * 1024)?;
        let v = verify(&bytes, prefs.include_prerelease, &public_key()?)?;
        if !updates::is_newer_version(&v.version, updates::app_version()) {
            fs::remove_file(pending).map_err(err)?;
            return Ok(false);
        }
        if read_sequence(&cache)?.is_some_and(|s| s.last_sequence >= v.sequence.last_sequence) {
            return Err("Refusing repeated or older signed release".into());
        }
        let candidate = cache.join("candidate");
        // Prepare rollback before swapping. Do not execute a pre-existing .bak.
        let mut original =
            tempfile::NamedTempFile::new_in(self.path.parent().unwrap()).map_err(err)?;
        let mut old = File::open(&self.path).map_err(err)?;
        let permissions = old.metadata().map_err(err)?.permissions();
        std::io::copy(&mut old, &mut original).map_err(err)?;
        original
            .as_file()
            .set_permissions(permissions)
            .map_err(err)?;
        original.as_file().sync_all().map_err(err)?;
        let dir = tempfile::tempdir().map_err(err)?;
        let socket = dir.path().join("ready");
        let listener = UnixListener::bind(&socket).map_err(err)?;
        listener.set_nonblocking(true).map_err(err)?;
        let installed = self.install(|dir| {
            let staged = updates::stage_verified(
                File::open(&candidate).map_err(err)?,
                &v.asset,
                dir,
                DEFAULT_ASSET_MAX_BYTES,
            )?;
            Ok(staged)
        })?;
        let result = (|| {
            crate::store::write_private(
                &cache.join("sequence.json"),
                &serde_json::to_vec(&v.sequence).map_err(err)?,
            )
            .map_err(err)?;
            fs::remove_file(&pending).map_err(err)?;
            let _ = fs::remove_file(candidate);
            let mut cmd = Command::new(&self.path);
            if std::env::var_os("APPDIR")
                .is_some_and(|v| v.to_string_lossy().contains("appimage_extracted_"))
            {
                cmd.arg("--appimage-extract-and-run");
            }
            cmd.args(std::env::args_os().skip(1))
                .env_remove("APPIMAGE")
                .env_remove("APPDIR")
                .env_remove("ARGV0")
                .env(READY, socket);
            supervise(&mut cmd, &listener, Duration::from_secs(45))
        })();
        finish_launch(original, &self.path, installed, result)
    }

    fn install(
        &self,
        stage: impl FnOnce(&Path) -> Result<tempfile::NamedTempFile, String>,
    ) -> Result<(u64, u64), String> {
        let current = UpdateLock::acquire(&self.path)?;
        let meta = current.0.metadata().map_err(err)?;
        if (meta.dev(), meta.ino()) != self.identity || meta.mode() & 0o6000 != 0 {
            return Err("AppImage changed. Restart Bifrost before updating.".into());
        }
        let dir = self.path.parent().ok_or("Missing AppImage folder")?;
        let staged = stage(dir)?;
        check_header(staged.as_file())?;
        let now = self.path.symlink_metadata().map_err(|e| e.to_string())?;
        if (now.dev(), now.ino()) != self.identity
            || now.len() != meta.len()
            || now.mtime_nsec() != meta.mtime_nsec()
            || now.mtime() != meta.mtime()
        {
            return Err("AppImage changed during download. Restart Bifrost.".into());
        }
        let installed = staged.as_file().metadata().map_err(err)?;
        updates::replace_binary(staged, &self.path, meta.mode() & 0o777)?;
        Ok((installed.dev(), installed.ino()))
    }
}

const READY: &str = "BIFROST_UPDATE_READY_SOCKET";
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub fn acknowledge_launch() {
    if let Some(socket) = std::env::var_os(READY) {
        let _ = UnixStream::connect(socket);
    }
}

fn supervise(cmd: &mut Command, listener: &UnixListener, timeout: Duration) -> Result<(), String> {
    // Extract-and-run may leave the runtime waiting for the actual GUI.
    let mut child = cmd.process_group(0).spawn().map_err(err)?;
    let start = Instant::now();
    loop {
        if listener.accept().is_ok() {
            return Ok(());
        }
        if let Some(status) = child.try_wait().map_err(err)? {
            return Err(format!(
                "Updated application exited before ready ({status})"
            ));
        }
        if start.elapsed() >= timeout {
            // The unreaped child leads its own group, so this cannot target
            // the old launcher or a recycled PID.
            unsafe {
                libc::killpg(child.id() as i32, libc::SIGKILL);
            }
            let _ = child.kill();
            let _ = child.wait();
            return Err("Timed out waiting for the updated window".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn finish_launch(
    original: tempfile::NamedTempFile,
    path: &Path,
    installed: (u64, u64),
    result: Result<(), String>,
) -> Result<bool, String> {
    if let Err(e) = result {
        if !path
            .symlink_metadata()
            .is_ok_and(|m| (m.dev(), m.ino()) == installed)
        {
            return Err(format!(
                "AppImage changed during launch. Restore the .bak manually. {e}"
            ));
        }
        original
            .persist(path)
            .map_err(|failure| format!("Rollback failed: {failure}. Restore the .bak manually."))?;
        return Err(format!("Update rolled back: {e}"));
    }
    Ok(true)
}

fn read_sequence(cache: &Path) -> Result<Option<SequenceState>, String> {
    let file = cache.join("sequence.json");
    if !file.try_exists().map_err(err)? {
        return Ok(None);
    }
    serde_json::from_slice(&crate::bounded_body(File::open(file).map_err(err)?, 4096)?)
        .map(Some)
        .map_err(err)
}
fn public_key() -> Result<[u8; 32], String> {
    base64::engine::general_purpose::STANDARD
        .decode(include_str!("../release.pub").trim())
        .map_err(err)?
        .try_into()
        .map_err(|_| "Invalid public key".into())
}

#[derive(Deserialize)]
struct Manifest {
    schema: u64,
    app: String,
    artifact: String,
    channel: String,
    sequence: u64,
    release: SignedRelease,
}
#[derive(Deserialize)]
struct SignedRelease {
    version: String,
    targets: std::collections::BTreeMap<String, Target>,
}
#[derive(Deserialize)]
struct Target {
    size: u64,
    sha256: String,
    signature: String,
    url: String,
}
struct Verified {
    version: String,
    sequence: SequenceState,
    asset: ReleaseAsset,
}

fn verify(bytes: &[u8], beta: bool, key: &[u8; 32]) -> Result<Verified, String> {
    let doc: Manifest = serde_json::from_slice(bytes).map_err(err)?;
    let version = semver::Version::parse(&doc.release.version).map_err(err)?;
    let channel = if version.pre.is_empty() {
        "stable"
    } else {
        "beta"
    };
    if doc.schema != 1
        || doc.app != "bifrost"
        || doc.artifact != "desktop"
        || doc.channel != channel
        || (!beta && channel != "stable")
        || doc.sequence == 0
        || !version.build.is_empty()
    {
        return Err("Wrong application, schema or release channel".into());
    }
    let target_key = "linux-x86_64";
    let target = doc
        .release
        .targets
        .get(target_key)
        .ok_or("Missing signed Linux target")?;
    let url = format!("https://github.com/roninlp/bifrost/releases/download/v{version}/{ASSET}");
    if target.url != url || !(20..=DEFAULT_ASSET_MAX_BYTES).contains(&target.size) {
        return Err("Invalid signed target".into());
    }
    let checksum = Checksum::from_hex_sha256(&target.sha256).map_err(err)?;
    let policy = TrustPolicy {
        ed25519_public_keys: vec![*key],
        enforce_monotonic_sequence: true,
        ..Default::default()
    };
    let sequence = policy
        .verify_target(
            TargetSigningMeta {
                app: &doc.app,
                artifact: &doc.artifact,
                channel,
                sequence: doc.sequence,
                version: &doc.release.version,
                target_key,
                size: target.size,
                checksum,
            },
            Some(&target.signature),
            None,
        )
        .map_err(err)?
        .ok_or("Missing sequence")?;
    Ok(Verified {
        version: doc.release.version,
        sequence,
        asset: ReleaseAsset {
            name: ASSET.into(),
            browser_download_url: url,
            size: target.size,
            digest: Some(format!("sha256:{}", target.sha256)),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const IMAGE: &[u8] = b"\x7fELF\x02\x01\x01\0AI\x02\0\0\0\0\0\x03\0\x3e\0new";

    #[test]
    fn rune_manifest_is_bound_to_release_and_public_key() {
        // Fixture made with rune-update-sign and a disposable key.
        let key: [u8; 32] = base64::engine::general_purpose::STANDARD
            .decode("HIpsv++uaihTuQfDx9Y6iXbT+tcZ96H5TRoAug+yM04=")
            .unwrap()
            .try_into()
            .unwrap();
        let data = r#"{"schema":1,"app":"bifrost","artifact":"desktop","channel":"stable","sequence":35,"release":{"version":"1.0.0","targets":{"linux-x86_64":{"url":"https://github.com/roninlp/bifrost/releases/download/v1.0.0/bifrost-linux-x86_64.AppImage","size":27,"sha256":"43d1bb005b472e68e1ee7e7e66767967aff15f86a3b77826438f229e6e3def0a","signature":"0nRxsbuzRFP85iBboI/riPpEEX+o2lZPhKadlO08nnSYHJNDZ+h7NkgHB8JIWefcwcJtfPnE2RzkNwyPrJxOAg=="}}}}"#;
        assert_eq!(
            verify(data.as_bytes(), false, &key)
                .unwrap()
                .sequence
                .last_sequence,
            35
        );
        assert!(verify(data.as_bytes(), false, &public_key().unwrap()).is_err());
        for changed in [
            data.replace(":27", ":28"),
            data.replace(":35", ":45"),
            data.replace("1.0.0", "1.0.1"),
            data.replace("github.com", "example.org"),
        ] {
            assert!(verify(changed.as_bytes(), false, &key).is_err());
        }
    }

    #[test]
    fn rollback_restores_original_when_candidate_exits_or_hangs() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app");
        let sock = UnixListener::bind(dir.path().join("ready")).unwrap();
        sock.set_nonblocking(true).unwrap();
        for (command, arg) in [("/usr/bin/false", ""), ("/usr/bin/sleep", "3")] {
            let mut original = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
            original.write_all(b"old").unwrap();
            fs::write(&path, b"broken").unwrap();
            let result = supervise(
                Command::new(command).arg(arg),
                &sock,
                Duration::from_millis(180),
            );
            let m = path.metadata().unwrap();
            assert!(finish_launch(original, &path, (m.dev(), m.ino()), result).is_err());
            assert_eq!(fs::read(&path).unwrap(), b"old");
        }
    }

    #[test]
    fn rollback_preserves_an_external_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let original = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
        let installed = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
        let meta = installed.as_file().metadata().unwrap();
        let path = dir.path().join("app");
        fs::write(&path, b"external").unwrap();
        let error = finish_launch(
            original,
            &path,
            (meta.dev(), meta.ino()),
            Err("failed".into()),
        )
        .unwrap_err();
        assert!(error.contains("changed"));
        assert_eq!(fs::read(path).unwrap(), b"external");
    }

    fn release() -> ReleaseInfo {
        ReleaseInfo {
            version: "9.0.0".into(),
            tag_name: "v9.0.0".into(),
            assets: vec![ReleaseAsset {
                name: ASSET.into(),
                size: IMAGE.len() as u64,
                browser_download_url: format!(
                    "https://github.com/roninlp/bifrost/releases/download/v9.0.0/{ASSET}"
                ),
                digest: Some(format!("sha256:{}", updates::sha256_hex(IMAGE))),
            }],
            ..ReleaseInfo::default()
        }
    }

    #[test]
    fn only_new_official_assets_with_digests_are_eligible() {
        let mut r = release();
        assert!(asset_for_release(&r, false).unwrap().is_some());
        r.assets[0].digest = None;
        assert!(asset_for_release(&r, false).is_err());
        r = release();
        r.assets[0].browser_download_url.push_str("?other");
        assert!(asset_for_release(&r, false).is_err());
        r = release();
        r.prerelease = true;
        assert!(asset_for_release(&r, false).is_err());
        r = release();
        r.version = "0.0.1".into();
        r.tag_name = "v0.0.1".into();
        assert!(asset_for_release(&r, false).unwrap().is_none());
    }

    #[test]
    fn lock_releases_on_retry_even_with_a_duplicated_descriptor() {
        let dir = tempfile::tempdir().unwrap();
        let lock = UpdateLock::acquire(dir.path()).unwrap();
        let _duplicate = lock.0.try_clone().unwrap();
        assert!(UpdateLock::acquire(dir.path()).is_err());
        drop(lock);
        let _retry = UpdateLock::acquire(dir.path()).unwrap();
    }

    #[test]
    fn failed_updates_leave_original_and_success_keeps_executable_backup() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Renamed app.AppImage");
        fs::write(&path, b"old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o750)).unwrap();
        let meta = path.metadata().unwrap();
        let image = AppImage {
            path: path.clone(),
            identity: (meta.dev(), meta.ino()),
        };
        let asset = &release().assets[0];
        let install = |bytes: &[u8], asset: &ReleaseAsset| {
            image.install(|dir| updates::stage_verified(bytes, asset, dir, 1024))
        };
        assert!(install(b"bad", asset).is_err());
        let mut invalid = asset.clone();
        invalid.digest = Some(format!("sha256:{}", updates::sha256_hex(&[0; IMAGE.len()])));
        assert!(install(&[0; IMAGE.len()], &invalid).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"old");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        install(IMAGE, asset).unwrap();
        assert_eq!(fs::read(&path).unwrap(), IMAGE);
        assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o750);
        assert_eq!(fs::read(path.with_added_extension("bak")).unwrap(), b"old");
        assert!(install(IMAGE, asset).is_err());
    }
}
