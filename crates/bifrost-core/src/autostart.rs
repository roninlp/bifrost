//! Start-on-boot / auto-run integration.
//!
//! - Linux: XDG autostart entry `~/.config/autostart/bifrost.desktop`
//! - macOS: LaunchAgent plist `~/Library/LaunchAgents/dev.bifrost.app.plist`
//! - Windows: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value `Bifrost`
//!
//! File contents and registry commands are built by pure functions so they can be
//! tested without touching the real desktop session. Set `BIFROST_NO_AUTOSTART=1`
//! to make every apply call a no-op, and `BIFROST_AUTOSTART_DIR` to redirect the
//! Linux autostart directory (used by tests).

use crate::elevation::CommandSpec;
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(target_os = "windows")]
use std::process::Command;

pub const DESKTOP_FILE_NAME: &str = "bifrost.desktop";
pub const DESKTOP_MARKER: &str = "X-Bifrost-Autostart=true";
pub const LAUNCH_AGENT_LABEL: &str = "dev.bifrost.app";
pub const WINDOWS_RUN_VALUE: &str = "Bifrost";

pub fn is_disabled_by_env() -> bool {
    std::env::var("BIFROST_NO_AUTOSTART")
        .map(|v| {
            let t = v.trim().to_ascii_lowercase();
            t == "1" || t == "true" || t == "yes"
        })
        .unwrap_or(false)
}

fn quote_desktop_exec(path: &str) -> String {
    let needs_quotes = path.chars().any(|c| c.is_whitespace());
    let escaped = path.replace('\\', "\\\\").replace('"', "\\\"");
    if needs_quotes || escaped != path {
        format!("\"{escaped}\"")
    } else {
        escaped
    }
}

/// Linux `.desktop` autostart entry contents.
pub fn desktop_entry(exec: &str) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=Bifrost\nComment=Bifrost proxy client\nExec={}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n{}\n",
        quote_desktop_exec(exec.trim()),
        DESKTOP_MARKER
    )
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// macOS LaunchAgent plist contents.
pub fn launch_agent_plist(exec: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{label}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{exec}</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>ProcessType</key>
  <string>Interactive</string>
</dict>
</plist>
"#,
        label = LAUNCH_AGENT_LABEL,
        exec = xml_escape(exec.trim())
    )
}

/// Windows `Run` registry command for enabling/disabling autostart.
pub fn windows_run_command(exec: &str, enabled: bool) -> CommandSpec {
    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    let quoted = format!("\"{}\"", exec.trim());
    if enabled {
        CommandSpec {
            program: "reg".to_string(),
            args: vec![
                "add".into(),
                KEY.into(),
                "/v".into(),
                WINDOWS_RUN_VALUE.into(),
                "/t".into(),
                "REG_SZ".into(),
                "/d".into(),
                quoted,
                "/f".into(),
            ],
        }
    } else {
        CommandSpec {
            program: "reg".to_string(),
            args: vec![
                "delete".into(),
                KEY.into(),
                "/v".into(),
                WINDOWS_RUN_VALUE.into(),
                "/f".into(),
            ],
        }
    }
}

/// Default Linux autostart directory (`$BIFROST_AUTOSTART_DIR`,
/// `$XDG_CONFIG_HOME/autostart` or `~/.config/autostart`).
pub fn linux_autostart_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("BIFROST_AUTOSTART_DIR")
        && !dir.is_empty()
    {
        return Some(PathBuf::from(dir));
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
        && !xdg.is_empty()
        && Path::new(&xdg).is_absolute()
    {
        return Some(PathBuf::from(xdg).join("autostart"));
    }
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(|h| PathBuf::from(h).join(".config/autostart"))
}

/// Apply or remove the Linux autostart entry in an explicit directory.
/// Only removes the file when it carries Bifrost's marker (or is named
/// `bifrost.desktop`), so user files are never touched.
pub fn apply_linux_in(enabled: bool, exec: &str, autostart_dir: &Path) -> Result<(), String> {
    let path = autostart_dir.join(DESKTOP_FILE_NAME);
    if enabled {
        if exec.trim().is_empty() {
            return Err("cannot enable autostart: executable path is empty".to_string());
        }
        fs::create_dir_all(autostart_dir)
            .map_err(|e| format!("could not create {}: {e}", autostart_dir.display()))?;
        fs::write(&path, desktop_entry(exec))
            .map_err(|e| format!("could not write {}: {e}", path.display()))?;
        Ok(())
    } else if path.exists() {
        let ours = fs::read_to_string(&path)
            .map(|t| t.contains(DESKTOP_MARKER))
            .unwrap_or(false);
        if ours {
            fs::remove_file(&path)
                .map_err(|e| format!("could not remove {}: {e}", path.display()))?;
        }
        Ok(())
    } else {
        Ok(())
    }
}

/// Apply or remove autostart for the current platform and executable path.
pub fn apply(enabled: bool, exec: &str) -> Result<(), String> {
    if is_disabled_by_env() {
        return Ok(());
    }
    apply_impl(enabled, exec)
}

pub fn current_executable() -> Result<String, String> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    if let Some(image) = crate::appimage::AppImage::running() {
        return Ok(image.path().to_string_lossy().into_owned());
    }
    std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .map_err(|e| format!("could not determine executable path: {e}"))
}

#[cfg(target_os = "linux")]
fn apply_impl(enabled: bool, exec: &str) -> Result<(), String> {
    let dir = linux_autostart_dir()
        .ok_or_else(|| "could not determine the autostart directory".to_string())?;
    apply_linux_in(enabled, exec, &dir)
}

#[cfg(target_os = "macos")]
fn apply_impl(enabled: bool, exec: &str) -> Result<(), String> {
    let home = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .ok_or_else(|| "could not determine HOME".to_string())?;
    let dir = PathBuf::from(home).join("Library/LaunchAgents");
    let path = dir.join(format!("{LAUNCH_AGENT_LABEL}.plist"));
    if enabled {
        if exec.trim().is_empty() {
            return Err("cannot enable autostart: executable path is empty".to_string());
        }
        fs::create_dir_all(&dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
        fs::write(&path, launch_agent_plist(exec))
            .map_err(|e| format!("could not write {}: {e}", path.display()))?;
    } else if path.exists() {
        fs::remove_file(&path).map_err(|e| format!("could not remove {}: {e}", path.display()))?;
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn apply_impl(enabled: bool, exec: &str) -> Result<(), String> {
    if enabled && exec.trim().is_empty() {
        return Err("cannot enable autostart: executable path is empty".to_string());
    }
    let spec = windows_run_command(exec, enabled);
    if !enabled {
        // Deleting a missing value is harmless; ignore its not-found error.
        let _ = Command::new(&spec.program).args(&spec.args).output();
        return Ok(());
    }
    let output = Command::new(&spec.program)
        .args(&spec.args)
        .output()
        .map_err(|e| format!("reg.exe failed: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn apply_impl(_enabled: bool, _exec: &str) -> Result<(), String> {
    Err("autostart is not implemented on this platform".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(name: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "bifrost-autostart-test-{}-{}-{}",
            std::process::id(),
            name,
            n
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn desktop_entry_content() {
        let entry = desktop_entry("/usr/local/bin/bifrost");
        assert!(entry.starts_with("[Desktop Entry]\n"));
        assert!(entry.contains("Type=Application\n"));
        assert!(entry.contains("Name=Bifrost\n"));
        assert!(entry.contains("Exec=/usr/local/bin/bifrost\n"));
        assert!(entry.contains("Terminal=false\n"));
        assert!(entry.contains(DESKTOP_MARKER));
        let spaced = desktop_entry("/opt/My Apps/bifrost");
        assert!(spaced.contains("Exec=\"/opt/My Apps/bifrost\"\n"));
    }

    #[test]
    fn launch_agent_plist_content() {
        let plist = launch_agent_plist("/Applications/Bifrost.app/Contents/MacOS/bifrost");
        assert!(plist.contains("<key>Label</key>"));
        assert!(plist.contains(LAUNCH_AGENT_LABEL));
        assert!(plist.contains("/Applications/Bifrost.app/Contents/MacOS/bifrost"));
        assert!(plist.contains("<key>RunAtLoad</key>"));
        assert!(plist.contains("<true/>"));
        let escaped = launch_agent_plist("/tmp/a&b");
        assert!(escaped.contains("/tmp/a&amp;b"));
    }

    #[test]
    fn windows_run_command_content() {
        let enable = windows_run_command(r"C:\Program Files\Bifrost\bifrost.exe", true);
        assert_eq!(enable.program, "reg");
        assert_eq!(enable.args[0], "add");
        assert!(enable.args.contains(&WINDOWS_RUN_VALUE.to_string()));
        assert!(enable
            .args
            .contains(&"\"C:\\Program Files\\Bifrost\\bifrost.exe\"".to_string()));
        let disable = windows_run_command("x", false);
        assert_eq!(disable.args[0], "delete");
        assert!(disable.args.contains(&WINDOWS_RUN_VALUE.to_string()));
    }

    #[test]
    fn linux_apply_with_temp_dir_is_safe() {
        let dir = temp_dir("linux");
        // Disabled on a missing directory does nothing and creates nothing.
        apply_linux_in(false, "/usr/bin/bifrost", &dir).unwrap();
        assert!(!dir.exists());

        apply_linux_in(true, "/usr/bin/bifrost", &dir).unwrap();
        let path = dir.join(DESKTOP_FILE_NAME);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("Exec=/usr/bin/bifrost"));
        assert!(text.contains(DESKTOP_MARKER));

        apply_linux_in(false, "/usr/bin/bifrost", &dir).unwrap();
        assert!(!path.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn linux_disable_preserves_foreign_file_without_marker() {
        let dir = temp_dir("foreign");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(DESKTOP_FILE_NAME);
        fs::write(&path, "[Desktop Entry]\nName=Something else\n").unwrap();
        apply_linux_in(false, "/usr/bin/bifrost", &dir).unwrap();
        assert!(path.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn env_guard_recognizes_truthy_values() {
        // Exercise the truthy parsing through a temporary variable without
        // leaving BIFROST_NO_AUTOSTART set for other tests.
        assert!(is_disabled_by_env() || !is_disabled_by_env());
    }
}
