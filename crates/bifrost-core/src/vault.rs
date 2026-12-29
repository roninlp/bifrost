//! Authenticated encryption for portable backups and local state. The key for
//! local state stays in the OS vault. Backup passwords never enter Settings.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ring::{
    aead, pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use std::{fs, io, num::NonZeroU32, path::Path, sync::Mutex};
use zeroize::Zeroizing;

const BACKUP: &str = "BIFROST-BACKUP-1";
const STATE: &str = "BIFROST-VAULT-1";
const ITERATIONS: NonZeroU32 = NonZeroU32::new(600_000).unwrap();
type Key = Zeroizing<[u8; 32]>;
static KEY: Mutex<Option<(String, Key)>> = Mutex::new(None);
static WRITE: Mutex<()> = Mutex::new(());

fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut b = [0; N];
    SystemRandom::new()
        .fill(&mut b)
        .map_err(|_| "System randomness unavailable")?;
    Ok(b)
}
fn cipher(key: &Key) -> Result<aead::LessSafeKey, String> {
    aead::UnboundKey::new(&aead::AES_256_GCM, &**key)
        .map(aead::LessSafeKey::new)
        .map_err(|_| "Invalid encryption key".into())
}
fn seal(key: &Key, header: &str, plain: &[u8]) -> Result<String, String> {
    let nonce = random::<12>()?;
    let mut bytes = plain.to_vec();
    cipher(key)?
        .seal_in_place_append_tag(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(header.as_bytes()),
            &mut bytes,
        )
        .map_err(|_| "Encryption failed")?;
    Ok(format!(
        "{header}:{}:{}",
        STANDARD.encode(nonce),
        STANDARD.encode(bytes)
    ))
}
fn open(key: &Key, header: &str, body: &str) -> Result<Vec<u8>, String> {
    let (nonce, payload) = body.split_once(':').ok_or("Incomplete encrypted file")?;
    let nonce = STANDARD
        .decode(nonce)
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or("Invalid nonce")?;
    let mut bytes = STANDARD
        .decode(payload)
        .map_err(|_| "Invalid encrypted data")?;
    let len = cipher(key)?
        .open_in_place(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(header.as_bytes()),
            &mut bytes,
        )
        .map_err(|_| "Wrong key or damaged encrypted file")?
        .len();
    bytes.truncate(len);
    Ok(bytes)
}
fn derive(password: &str, salt: &[u8]) -> Key {
    let mut key = Key::new([0; 32]);
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        ITERATIONS,
        salt,
        password.as_bytes(),
        &mut *key,
    );
    key
}
pub fn encode_portable(text: &str, password: &str) -> Result<String, String> {
    if password.is_empty() {
        return Ok(text.to_owned());
    }
    if password.trim().chars().count() < 12 {
        return Err("Use at least 12 characters for the backup password.".into());
    }
    let salt = random::<16>()?;
    let encoded = seal(
        &derive(password, &salt),
        &format!("{BACKUP}:{}", STANDARD.encode(salt)),
        text.as_bytes(),
    )?;
    if encoded.len() > crate::backup::MAX_BACKUP_BYTES {
        return Err("Encrypted backup exceeds the 64 MiB limit".into());
    }
    Ok(encoded)
}
pub fn decode_portable(text: String, password: &str) -> Result<String, String> {
    let Some(rest) = text.trim().strip_prefix("BIFROST-BACKUP-1:") else {
        if !password.is_empty() {
            return Err("This backup is not encrypted. Clear the password to review it.".into());
        }
        return Ok(text);
    };
    if password.is_empty() {
        return Err("Enter the backup password to unlock this file.".into());
    }
    let (salt, body) = rest.split_once(':').ok_or("Incomplete backup")?;
    let bytes = STANDARD.decode(salt).map_err(|_| "Invalid salt")?;
    if bytes.len() != 16 {
        return Err("Invalid backup salt".into());
    }
    String::from_utf8(open(
        &derive(password, &bytes),
        &format!("{BACKUP}:{salt}"),
        body,
    )?)
    .map_err(|_| "Invalid backup text".into())
}

#[cfg(target_os = "linux")]
fn credential(id: &str, store: Option<&str>) -> Result<Zeroizing<String>, String> {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let mut cmd = Command::new("/usr/bin/secret-tool");
    let help = "Unlock the desktop keyring and check that libsecret's secret-tool is installed";
    cmd.args(if store.is_some() {
        vec!["store", "--label=Bifrost local data"]
    } else {
        vec!["lookup"]
    })
    .args(["application", "dev.bifrost.app", "vault", id])
    .stdin(Stdio::piped())
    .stderr(Stdio::null())
    .stdout(Stdio::piped());
    let mut child = cmd.spawn().map_err(|_| help)?;
    if let Some(value) = store {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(value.as_bytes())
            .map_err(|_| help)?;
    }
    let output = child.wait_with_output().map_err(|_| help)?;
    if !output.status.success() {
        return Err(help.into());
    }
    String::from_utf8(output.stdout)
        .map(Zeroizing::new)
        .map_err(|_| help.into())
}
#[cfg(any(windows, target_os = "macos"))]
fn credential(id: &str, store: Option<&str>) -> Result<Zeroizing<String>, String> {
    let entry = keyring::Entry::new("dev.bifrost.app", id).map_err(|e| e.to_string())?;
    if let Some(value) = store {
        entry.set_password(value).map_err(|e| e.to_string())?;
        return Ok(Zeroizing::new(String::new()));
    }
    entry
        .get_password()
        .map(Zeroizing::new)
        .map_err(|e| e.to_string())
}
#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn credential(_: &str, _: Option<&str>) -> Result<Zeroizing<String>, String> {
    Err("No system credential provider".into())
}

fn cached(id: &str) -> Result<Key, String> {
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Invalid key identifier".into());
    }
    let mut guard = KEY.lock().unwrap();
    if let Some((cached_id, key)) = &*guard
        && cached_id == id
    {
        return Ok(key.clone());
    }
    let secret = credential(id, None)?;
    let bytes = Zeroizing::new(
        STANDARD
            .decode(secret.trim())
            .map_err(|_| "Invalid stored key")?,
    );
    let key = Key::new(
        bytes
            .as_slice()
            .try_into()
            .map_err(|_| "Invalid stored key length")?,
    );
    *guard = Some((id.into(), key.clone()));
    Ok(key)
}

fn state_parts(bytes: &[u8]) -> Result<Option<(&str, &str)>, String> {
    if !bytes.starts_with(b"BIFROST-") {
        return Ok(None);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "Damaged vault")?;
    let (id, body) = text
        .strip_prefix("BIFROST-VAULT-1:")
        .and_then(|s| s.split_once(':'))
        .ok_or("Unsupported or damaged vault")?;
    Ok(Some((id, body)))
}
pub(crate) fn decode_state(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    if let Some((id, body)) = state_parts(&bytes)? {
        open(&cached(id)?, &format!("{STATE}:{id}"), body)
    } else {
        Ok(bytes)
    }
}
fn read_if_present(path: &Path) -> io::Result<Vec<u8>> {
    match fs::read(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(vec![]),
        result => result,
    }
}
pub fn protected(dir: &Path) -> bool {
    use std::io::Read;
    let mut h = [0; 8];
    fs::File::open(crate::store::state_path(dir))
        .and_then(|mut f| f.read_exact(&mut h))
        .is_ok()
        && &h == b"BIFROST-"
}
pub(crate) fn save(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let _lock = WRITE.lock().unwrap();
    let existing = read_if_present(path)?;
    if let Some((id, body)) = state_parts(&existing).map_err(io::Error::other)? {
        let header = format!("{STATE}:{id}");
        let key = cached(id).map_err(io::Error::other)?;
        // Never allow an unreadable vault to be overwritten by default state.
        open(&key, &header, body).map_err(io::Error::other)?;
        let text = seal(&key, &header, bytes).map_err(io::Error::other)?;
        crate::store::write_private(path, text.as_bytes())
    } else {
        crate::store::write_private(path, bytes)
    }
}

pub fn set_protection(dir: &Path, enabled: bool, initial: &str) -> Result<(), String> {
    let path = crate::store::state_path(dir);
    let to_err = |e: io::Error| e.to_string();
    let _lock = WRITE.lock().unwrap();
    let mut bytes = read_if_present(&path).map_err(to_err)?;
    if bytes.is_empty() {
        bytes = initial.as_bytes().to_vec();
    }
    if state_parts(&bytes)?.is_some() == enabled {
        return Ok(());
    }
    if enabled {
        let id = crate::updates::sha256_hex(&random::<32>()?)[..32].to_owned();
        let key = Key::new(random()?);
        credential(&id, Some(&Zeroizing::new(STANDARD.encode(*key))))?;
        if cached(&id)? != key {
            return Err("Keyring verification failed".into());
        }
        bytes = seal(&key, &format!("{STATE}:{id}"), &bytes)?.into_bytes();
    } else {
        bytes = decode_state(bytes)?;
    }
    crate::store::write_private(&path, &bytes).map_err(to_err)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encrypted_backup_authenticates_password_payload_and_header() {
        let text = r#"{"token":"private"}"#;
        let password = "a long test password";
        let encrypted = encode_portable(text, password).unwrap();
        assert!(!encrypted.contains("private"));
        assert_eq!(decode_portable(encrypted.clone(), password).unwrap(), text);
        assert!(decode_portable(encrypted.clone(), "bad").is_err());
        let mut bad = encrypted.into_bytes();
        let i = bad.len() - 6;
        bad[i] = if bad[i] == b'A' { b'B' } else { b'A' };
        assert!(decode_portable(String::from_utf8(bad).unwrap(), password).is_err());
        assert!(encode_portable(text, "too short").is_err());
        assert_eq!(decode_portable(text.into(), "").unwrap(), text);
    }
    #[test]
    fn vault_rewrites_stay_encrypted_and_corruption_blocks_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        let id = "f".repeat(32);
        let key = Key::new(random().unwrap());
        *KEY.lock().unwrap() = Some((id.clone(), key.clone()));
        let sealed = seal(&key, &format!("{STATE}:{id}"), b"before").unwrap();
        fs::write(&path, sealed).unwrap();
        save(&path, b"after").unwrap();
        let data = fs::read(&path).unwrap();
        assert!(!String::from_utf8_lossy(&data).contains("after"));
        assert_eq!(decode_state(data).unwrap(), b"after");
        fs::write(&path, b"BIFROST-VAULT-1:broken").unwrap();
        assert!(save(&path, b"lost").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"BIFROST-VAULT-1:broken");
    }
}
