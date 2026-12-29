//! Restart-with-elevated-privileges and Windows UWP loopback helpers.
//!
//! Linux uses `pkexec`, Windows uses PowerShell `Start-Process -Verb RunAs`
//! (UAC), macOS uses `osascript ... with administrator privileges`.
//! Command specs are pure and unit-tested; spawning is cfg-gated.

use std::process::Command;

/// A single external command produced by a platform helper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
}

impl CommandSpec {
    fn new(program: impl Into<String>, args: &[&str]) -> Self {
        Self {
            program: program.into(),
            args: args.iter().map(|s| s.to_string()).collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElevationOs {
    Linux,
    Windows,
    MacOs,
}

pub fn is_disabled_by_env() -> bool {
    std::env::var("BIFROST_NO_ELEVATION")
        .map(|v| {
            let t = v.trim().to_ascii_lowercase();
            t == "1" || t == "true" || t == "yes"
        })
        .unwrap_or(false)
}

fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Build the elevated relaunch command for a target OS.
pub fn elevated_command(os: ElevationOs, exe: &str, args: &[String]) -> CommandSpec {
    match os {
        ElevationOs::Linux => {
            let mut av = vec![exe.to_string()];
            av.extend(args.iter().cloned());
            CommandSpec {
                program: "pkexec".to_string(),
                args: av,
            }
        }
        ElevationOs::Windows => {
            let arg_list = if args.is_empty() {
                String::new()
            } else {
                format!(" -ArgumentList {}", ps_quote(&args.join(" ")))
            };
            let script = format!(
                "Start-Process -Verb RunAs -FilePath {}{}",
                ps_quote(exe),
                arg_list
            );
            CommandSpec {
                program: "powershell".to_string(),
                args: vec![
                    "-NoProfile".to_string(),
                    "-Command".to_string(),
                    script,
                ],
            }
        }
        ElevationOs::MacOs => {
            let mut cmd = shell_quote(exe);
            for a in args {
                cmd.push(' ');
                cmd.push_str(&shell_quote(a));
            }
            let escaped = cmd.replace('\\', "\\\\").replace('"', "\\\"");
            CommandSpec {
                program: "osascript".to_string(),
                args: vec![
                    "-e".to_string(),
                    format!("do shell script \"{escaped}\" with administrator privileges"),
                ],
            }
        }
    }
}

fn current_os() -> ElevationOs {
    if cfg!(target_os = "windows") {
        ElevationOs::Windows
    } else if cfg!(target_os = "macos") {
        ElevationOs::MacOs
    } else {
        ElevationOs::Linux
    }
}

/// Spawn an elevated copy of Bifrost with the current arguments. The caller
/// should quit after this succeeds so only one instance remains.
pub fn restart_elevated() -> Result<(), String> {
    if is_disabled_by_env() {
        return Ok(());
    }
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .map_err(|e| format!("could not determine executable path: {e}"))?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let spec = elevated_command(current_os(), &exe, &args);
    Command::new(&spec.program)
        .args(&spec.args)
        .spawn()
        .map(|_| ())
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                format!("{} is not installed", spec.program)
            } else {
                format!("could not start elevated instance: {e}")
            }
        })
}

/// PowerShell command that exempts every installed UWP package from loopback
/// restrictions with `CheckNetIsolation.exe LoopbackExempt -a -n=<PFN>`.
pub fn uwp_loopback_command() -> CommandSpec {
    CommandSpec::new(
        "powershell",
        &[
            "-NoProfile",
            "-Command",
            "Get-AppxPackage | ForEach-Object { CheckNetIsolation.exe LoopbackExempt -a -n=$_.PackageFamilyName }",
        ],
    )
}

/// Run the UWP loopback helper (Windows only; needs administrator rights).
#[cfg(target_os = "windows")]
pub fn enable_uwp_loopback() -> Result<(), String> {
    let spec = uwp_loopback_command();
    let output = Command::new(&spec.program)
        .args(&spec.args)
        .output()
        .map_err(|e| format!("could not run {}: {e}", spec.program))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let msg = stderr.trim();
        if msg.is_empty() {
            Err("UWP loopback helper failed (run Bifrost as administrator?)".to_string())
        } else {
            Err(msg.to_string())
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn enable_uwp_loopback() -> Result<(), String> {
    Err("UWP loopback exemption is only available on Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_pkexec_command() {
        let spec = elevated_command(
            ElevationOs::Linux,
            "/usr/bin/bifrost",
            &["--theme".into(), "dark".into()],
        );
        assert_eq!(spec.program, "pkexec");
        assert_eq!(
            spec.args,
            vec!["/usr/bin/bifrost", "--theme", "dark"]
        );
    }

    #[test]
    fn windows_uac_command() {
        let spec = elevated_command(
            ElevationOs::Windows,
            r"C:\Bifrost\bifrost.exe",
            &["--flag".into()],
        );
        assert_eq!(spec.program, "powershell");
        assert_eq!(spec.args[0], "-NoProfile");
        assert!(spec.args[2].contains("Start-Process -Verb RunAs"));
        assert!(spec.args[2].contains(r"'C:\Bifrost\bifrost.exe'"));
        assert!(spec.args[2].contains("--flag"));
    }

    #[test]
    fn macos_osascript_command() {
        let spec = elevated_command(
            ElevationOs::MacOs,
            "/Applications/Bifrost.app/Contents/MacOS/bifrost",
            &[],
        );
        assert_eq!(spec.program, "osascript");
        assert!(spec.args[1].contains("with administrator privileges"));
        assert!(spec.args[1].contains("/Applications/Bifrost.app/Contents/MacOS/bifrost"));
    }

    #[test]
    fn uwp_command_uses_checknetisolation() {
        let spec = uwp_loopback_command();
        assert_eq!(spec.program, "powershell");
        let script = spec.args.join(" ");
        assert!(script.contains("CheckNetIsolation.exe LoopbackExempt -a"));
        assert!(script.contains("PackageFamilyName"));
    }
}
