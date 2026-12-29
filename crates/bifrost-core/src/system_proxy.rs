//! System proxy automation backends.
//!
//! Supports GNOME (`gsettings`), KDE (`kwriteconfig6`/`kwriteconfig5`), macOS
//! `networksetup` and the Windows registry (via `reg`). Command planning is
//! pure and unit-tested; execution only happens on the matching platform.
//!
//! All failures are non-fatal for the caller: the backend turns them into a
//! one-time warning notice and keeps the proxy connection running.
//!
//! Set `BIFROST_NO_SYSTEM_PROXY=1` to make every call a no-op (used by tests).

use crate::model::SystemProxySettings;
use std::process::Command;

/// True when `BIFROST_NO_SYSTEM_PROXY=1` disables system proxy automation.
pub fn is_disabled_by_env() -> bool {
    std::env::var("BIFROST_NO_SYSTEM_PROXY")
        .map(|v| is_truthy(&v))
        .unwrap_or(false)
}

fn is_truthy(v: &str) -> bool {
    let t = v.trim().to_ascii_lowercase();
    t == "1" || t == "true" || t == "yes"
}

/// A single external command produced by a backend plan.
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

    fn owned(program: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            program: program.into(),
            args,
        }
    }
}

/// OS backends understood by the planner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyBackend {
    Gnome,
    Kde,
    MacOs,
    Windows,
}

impl ProxyBackend {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "gnome" | "gsettings" => Some(ProxyBackend::Gnome),
            "kde" | "kioslaverc" => Some(ProxyBackend::Kde),
            "macos" | "networksetup" => Some(ProxyBackend::MacOs),
            "windows" | "wininet" | "registry" => Some(ProxyBackend::Windows),
            _ => None,
        }
    }
}

/// Default local / private bypass entries included when `not_proxy_local` is on.
pub fn local_bypass_entries() -> Vec<String> {
    [
        "localhost",
        "127.0.0.1",
        "::1",
        "10.0.0.0/8",
        "172.16.0.0/12",
        "192.168.0.0/16",
        "169.254.0.0/16",
        "fc00::/7",
        "fe80::/10",
    ]
    .into_iter()
    .map(str::to_string)
    .collect()
}

/// Parse the user exception list (comma/semicolon/newline separated).
pub fn parse_exceptions(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for token in text.split(|c: char| c == ',' || c == ';' || c == '\n' || c == '\r') {
        let token = token.trim();
        if token.is_empty() || out.iter().any(|e| e.eq_ignore_ascii_case(token)) {
            continue;
        }
        out.push(token.to_string());
    }
    out
}

/// Full effective exception list: user entries first, then local bypass entries
/// when `not_proxy_local` is enabled (deduplicated case-insensitively).
pub fn effective_exceptions(settings: &SystemProxySettings) -> Vec<String> {
    let mut out = parse_exceptions(&settings.exceptions);
    if settings.not_proxy_local {
        for entry in local_bypass_entries() {
            if !out.iter().any(|e| e.eq_ignore_ascii_case(&entry)) {
                out.push(entry);
            }
        }
    }
    out
}

/// Windows `ProxyOverride` value (`;` separated, with `<local>` first when enabled).
pub fn windows_proxy_override(settings: &SystemProxySettings) -> String {
    let mut parts: Vec<String> = Vec::new();
    if settings.not_proxy_local {
        parts.push("<local>".to_string());
    }
    for entry in effective_exceptions(settings) {
        if !parts.iter().any(|p| p.eq_ignore_ascii_case(&entry)) {
            parts.push(entry);
        }
    }
    parts.join(";")
}

/// GNOME `ignore-hosts` GVariant value, e.g. `['localhost', '10.0.0.0/8']`.
pub fn gnome_ignore_hosts(settings: &SystemProxySettings) -> String {
    let entries = effective_exceptions(settings);
    let quoted: Vec<String> = entries
        .iter()
        .map(|e| format!("'{}'", e.replace('\\', "\\\\").replace('\'', "\\'")))
        .collect();
    format!("[{}]", quoted.join(", "))
}

/// KDE `NoProxyFor` value (comma separated).
pub fn kde_no_proxy(settings: &SystemProxySettings) -> String {
    effective_exceptions(settings).join(",")
}

/// Resolve a PAC URL/path to a URL usable by the OS backend: scheme URLs are
/// kept verbatim, local paths become `file://` URLs.
pub fn pac_url_for_system(raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty() {
        return String::new();
    }
    if t.contains("://") {
        return t.to_string();
    }
    let path = std::path::Path::new(t);
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    format!("file://{}", abs.to_string_lossy())
}

pub fn canonical_mode(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "clear" | "unset" | "off" => "clear".to_string(),
        "leave" | "leave_unchanged" | "unchanged" | "keep" => "leave".to_string(),
        _ => "set".to_string(),
    }
}

pub fn canonical_proxy_type(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "pac" | "auto" | "auto_config" => "pac".to_string(),
        _ => "manual".to_string(),
    }
}

pub fn canonical_protocol(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "http" => "http".to_string(),
        "socks" | "socks5" => "socks".to_string(),
        _ => "auto".to_string(),
    }
}

pub fn canonical_backend(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "gnome" | "gsettings" => "gnome".to_string(),
        "kde" | "kioslaverc" => "kde".to_string(),
        "macos" | "networksetup" => "macos".to_string(),
        "windows" | "wininet" | "registry" => "windows".to_string(),
        "none" | "off" | "disabled" => "none".to_string(),
        _ => "auto".to_string(),
    }
}

/// Sanitize persisted system proxy settings.
pub fn sanitize_settings(s: &mut SystemProxySettings) {
    s.mode = canonical_mode(&s.mode);
    s.proxy_type = canonical_proxy_type(&s.proxy_type);
    s.protocol = canonical_protocol(&s.protocol);
    s.backend = canonical_backend(&s.backend);
    s.pac_url = s.pac_url.trim().to_string();
    s.custom_script_path = s.custom_script_path.trim().to_string();
    s.exceptions = parse_exceptions(&s.exceptions).join(", ");
}

/// Action to apply: `Some(true)` set, `Some(false)` clear, `None` leave unchanged.
pub fn effective_action(settings: &SystemProxySettings, active: bool) -> Option<bool> {
    match canonical_mode(&settings.mode).as_str() {
        "leave" => None,
        "clear" => Some(false),
        _ => Some(active),
    }
}

fn custom_script_commands(settings: &SystemProxySettings, port: u16, set: bool) -> Vec<CommandSpec> {
    let script = settings.custom_script_path.trim();
    if script.is_empty() {
        return Vec::new();
    }
    if set {
        vec![CommandSpec::owned(
            script,
            vec!["set".into(), "127.0.0.1".into(), port.to_string()],
        )]
    } else {
        vec![CommandSpec::owned(script, vec!["clear".into()])]
    }
}

/// GNOME commands using `org.gnome.system.proxy` gsettings schemas.
pub fn plan_gnome(
    settings: &SystemProxySettings,
    port: u16,
    active: bool,
) -> Result<Vec<CommandSpec>, String> {
    let Some(set) = effective_action(settings, active) else {
        return Ok(Vec::new());
    };
    if !settings.custom_script_path.trim().is_empty() {
        return Ok(custom_script_commands(settings, port, set));
    }
    let mut cmds = Vec::new();
    if !set {
        cmds.push(CommandSpec::new(
            "gsettings",
            &["set", "org.gnome.system.proxy", "mode", "none"],
        ));
        return Ok(cmds);
    }
    if port == 0 {
        return Err("invalid proxy port 0".to_string());
    }
    let port_s = port.to_string();
    let ignore = gnome_ignore_hosts(settings);
    if canonical_proxy_type(&settings.proxy_type) == "pac" {
        let url = pac_url_for_system(&settings.pac_url);
        if url.is_empty() {
            return Err("PAC mode requires a PAC URL or file path".to_string());
        }
        cmds.push(CommandSpec::new(
            "gsettings",
            &["set", "org.gnome.system.proxy", "mode", "auto"],
        ));
        cmds.push(CommandSpec::owned(
            "gsettings",
            vec![
                "set".into(),
                "org.gnome.system.proxy".into(),
                "autoconfig-url".into(),
                url,
            ],
        ));
        cmds.push(CommandSpec::owned(
            "gsettings",
            vec![
                "set".into(),
                "org.gnome.system.proxy".into(),
                "ignore-hosts".into(),
                ignore,
            ],
        ));
        return Ok(cmds);
    }
    cmds.push(CommandSpec::new(
        "gsettings",
        &["set", "org.gnome.system.proxy", "mode", "manual"],
    ));
    cmds.push(CommandSpec::owned(
        "gsettings",
        vec![
            "set".into(),
            "org.gnome.system.proxy".into(),
            "ignore-hosts".into(),
            ignore,
        ],
    ));
    let protocol = canonical_protocol(&settings.protocol);
    let want_http = protocol == "http" || protocol == "auto";
    let want_socks = protocol == "socks" || protocol == "auto";
    if want_http {
        for schema in [
            "org.gnome.system.proxy.http",
            "org.gnome.system.proxy.https",
        ] {
            cmds.push(CommandSpec::new(
                "gsettings",
                &["set", schema, "host", "127.0.0.1"],
            ));
            cmds.push(CommandSpec::owned(
                "gsettings",
                vec!["set".into(), schema.into(), "port".into(), port_s.clone()],
            ));
        }
    }
    if want_socks {
        cmds.push(CommandSpec::new(
            "gsettings",
            &["set", "org.gnome.system.proxy.socks", "host", "127.0.0.1"],
        ));
        cmds.push(CommandSpec::owned(
            "gsettings",
            vec![
                "set".into(),
                "org.gnome.system.proxy.socks".into(),
                "port".into(),
                port_s,
            ],
        ));
    }
    Ok(cmds)
}

/// KDE `kioslaverc` commands. `program` is `kwriteconfig6`/`kwriteconfig5`/`kwriteconfig`.
pub fn plan_kde_with(
    settings: &SystemProxySettings,
    port: u16,
    active: bool,
    program: &str,
) -> Result<Vec<CommandSpec>, String> {
    let Some(set) = effective_action(settings, active) else {
        return Ok(Vec::new());
    };
    if !settings.custom_script_path.trim().is_empty() {
        return Ok(custom_script_commands(settings, port, set));
    }
    let mut cmds = Vec::new();
    let kset = |cmds: &mut Vec<CommandSpec>, key: &str, value: &str| {
        cmds.push(CommandSpec::owned(
            program,
            vec![
                "--file".into(),
                "kioslaverc".into(),
                "--group".into(),
                "Proxy Settings".into(),
                "--key".into(),
                key.into(),
                value.into(),
            ],
        ));
    };
    if !set {
        kset(&mut cmds, "ProxyType", "0");
        return Ok(cmds);
    }
    if port == 0 {
        return Err("invalid proxy port 0".to_string());
    }
    let no_proxy = kde_no_proxy(settings);
    kset(&mut cmds, "NoProxyFor", &no_proxy);
    if canonical_proxy_type(&settings.proxy_type) == "pac" {
        let url = pac_url_for_system(&settings.pac_url);
        if url.is_empty() {
            return Err("PAC mode requires a PAC URL or file path".to_string());
        }
        kset(&mut cmds, "ProxyType", "2");
        kset(&mut cmds, "Proxy Config Script", &url);
        return Ok(cmds);
    }
    let protocol = canonical_protocol(&settings.protocol);
    let want_http = protocol == "http" || protocol == "auto";
    let want_socks = protocol == "socks" || protocol == "auto";
    kset(&mut cmds, "ProxyType", "1");
    if want_http {
        let url = format!("http://127.0.0.1:{port}");
        kset(&mut cmds, "httpProxy", &url);
        kset(&mut cmds, "httpsProxy", &url);
    }
    if want_socks {
        kset(&mut cmds, "socksProxy", &format!("socks://127.0.0.1:{port}"));
    }
    Ok(cmds)
}

/// Windows registry commands (`reg add`/`reg delete`) for WinINET proxy
/// settings under `HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings`.
pub fn plan_windows(
    settings: &SystemProxySettings,
    port: u16,
    active: bool,
) -> Result<Vec<CommandSpec>, String> {
    let Some(set) = effective_action(settings, active) else {
        return Ok(Vec::new());
    };
    if !settings.custom_script_path.trim().is_empty() {
        return Ok(custom_script_commands(settings, port, set));
    }
    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings";
    let mut cmds = Vec::new();
    let reg_add = |cmds: &mut Vec<CommandSpec>, name: &str, ty: &str, value: &str| {
        cmds.push(CommandSpec::new(
            "reg",
            &["add", KEY, "/v", name, "/t", ty, "/d", value, "/f"],
        ));
    };
    let reg_delete = |cmds: &mut Vec<CommandSpec>, name: &str| {
        cmds.push(CommandSpec::new("reg", &["delete", KEY, "/v", name, "/f"]));
    };
    if !set {
        reg_add(&mut cmds, "ProxyEnable", "REG_DWORD", "0");
        reg_delete(&mut cmds, "ProxyServer");
        reg_delete(&mut cmds, "AutoConfigURL");
        reg_delete(&mut cmds, "ProxyOverride");
        return Ok(cmds);
    }
    if port == 0 {
        return Err("invalid proxy port 0".to_string());
    }
    if canonical_proxy_type(&settings.proxy_type) == "pac" {
        let url = pac_url_for_system(&settings.pac_url);
        if url.is_empty() {
            return Err("PAC mode requires a PAC URL or file path".to_string());
        }
        reg_add(&mut cmds, "AutoConfigURL", "REG_SZ", &url);
        reg_add(&mut cmds, "ProxyEnable", "REG_DWORD", "0");
        reg_delete(&mut cmds, "ProxyServer");
    } else {
        let protocol = canonical_protocol(&settings.protocol);
        let port_s = port.to_string();
        let server = match protocol.as_str() {
            "http" => format!("http=127.0.0.1:{port_s};https=127.0.0.1:{port_s}"),
            "socks" => format!("socks=127.0.0.1:{port_s}"),
            _ => format!(
                "http=127.0.0.1:{port_s};https=127.0.0.1:{port_s};socks=127.0.0.1:{port_s}"
            ),
        };
        reg_add(&mut cmds, "ProxyServer", "REG_SZ", &server);
        reg_add(&mut cmds, "ProxyEnable", "REG_DWORD", "1");
        reg_delete(&mut cmds, "AutoConfigURL");
    }
    let overrides = windows_proxy_override(settings);
    if overrides.is_empty() {
        reg_delete(&mut cmds, "ProxyOverride");
    } else {
        reg_add(&mut cmds, "ProxyOverride", "REG_SZ", &overrides);
    }
    Ok(cmds)
}

/// macOS `networksetup` commands for one network service.
pub fn plan_macos_service(
    settings: &SystemProxySettings,
    port: u16,
    active: bool,
    service: &str,
) -> Result<Vec<CommandSpec>, String> {
    let Some(set) = effective_action(settings, active) else {
        return Ok(Vec::new());
    };
    if !settings.custom_script_path.trim().is_empty() {
        return Ok(custom_script_commands(settings, port, set));
    }
    let mut cmds = Vec::new();
    if !set {
        for flag in [
            "-setwebproxystate",
            "-setsecurewebproxystate",
            "-setsocksfirewallproxystate",
            "-setautoproxystate",
        ] {
            cmds.push(CommandSpec::new(
                "networksetup",
                &[flag, service, "off"],
            ));
        }
        return Ok(cmds);
    }
    if port == 0 {
        return Err("invalid proxy port 0".to_string());
    }
    let port_s = port.to_string();
    if canonical_proxy_type(&settings.proxy_type) == "pac" {
        let url = pac_url_for_system(&settings.pac_url);
        if url.is_empty() {
            return Err("PAC mode requires a PAC URL or file path".to_string());
        }
        cmds.push(CommandSpec::new(
            "networksetup",
            &["-setautoproxyurl", service, &url],
        ));
        cmds.push(CommandSpec::new(
            "networksetup",
            &["-setautoproxystate", service, "on"],
        ));
    } else {
        let protocol = canonical_protocol(&settings.protocol);
        if protocol == "http" || protocol == "auto" {
            cmds.push(CommandSpec::new(
                "networksetup",
                &["-setwebproxy", service, "127.0.0.1", &port_s],
            ));
            cmds.push(CommandSpec::new(
                "networksetup",
                &["-setsecurewebproxy", service, "127.0.0.1", &port_s],
            ));
        }
        if protocol == "socks" || protocol == "auto" {
            cmds.push(CommandSpec::new(
                "networksetup",
                &["-setsocksfirewallproxy", service, "127.0.0.1", &port_s],
            ));
        }
    }
    let exceptions = effective_exceptions(settings);
    if !exceptions.is_empty() {
        let mut args = vec![
            "-setproxybypassdomains".to_string(),
            service.to_string(),
        ];
        args.extend(exceptions);
        cmds.push(CommandSpec::owned("networksetup", args));
    }
    Ok(cmds)
}

/// Execute a command plan, converting failures into readable errors.
fn execute_plan(plan: &[CommandSpec]) -> Result<(), String> {
    for spec in plan {
        let output = Command::new(&spec.program)
            .args(&spec.args)
            .output()
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    format!("{} is not installed", spec.program)
                } else {
                    format!("{} failed: {e}", spec.program)
                }
            })?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let msg = stderr.trim();
            let detail = if msg.is_empty() {
                format!("{} failed", spec.program)
            } else {
                msg.to_string()
            };
            // `networksetup` exits non-zero on unknown service names; keep going is
            // not useful here, so surface the first failure.
            return Err(detail);
        }
    }
    Ok(())
}

fn selected_linux_backend(settings: &SystemProxySettings) -> ProxyBackend {
    if let Some(b) = ProxyBackend::parse(&settings.backend) {
        return b;
    }
    let desktop = std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .to_ascii_lowercase();
    if desktop.contains("kde") || std::env::var_os("KDE_FULL_SESSION").is_some() {
        ProxyBackend::Kde
    } else {
        ProxyBackend::Gnome
    }
}

fn command_exists(name: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths).any(|dir| {
                let p = dir.join(name);
                p.is_file()
            })
        })
        .unwrap_or(false)
}

fn apply_impl(settings: &SystemProxySettings, port: u16, active: bool) -> Result<(), String> {
    let action = effective_action(settings, active);
    if action.is_none() {
        return Ok(());
    }
    // Custom script works on every platform and needs no built-in backend.
    if !settings.custom_script_path.trim().is_empty() {
        let cmds = custom_script_commands(settings, port, action.unwrap_or(false));
        return execute_plan(&cmds);
    }
    if canonical_backend(&settings.backend) == "none" {
        return Ok(());
    }

    #[cfg(target_os = "linux")]
    {
        match selected_linux_backend(settings) {
            ProxyBackend::Kde => {
                let program = ["kwriteconfig6", "kwriteconfig5", "kwriteconfig"]
                    .into_iter()
                    .find(|p| command_exists(p))
                    .ok_or_else(|| "kwriteconfig (KDE) is not installed".to_string())?;
                let plan = plan_kde_with(settings, port, active, program)?;
                execute_plan(&plan)
            }
            ProxyBackend::Gnome => execute_plan(&plan_gnome(settings, port, active)?),
            other => Err(format!(
                "system proxy backend {other:?} is not available on Linux"
            )),
        }
    }
    #[cfg(target_os = "macos")]
    {
        let requested = ProxyBackend::parse(&settings.backend);
        if matches!(requested, Some(b) if b != ProxyBackend::MacOs) {
            return Err("system proxy backend is not available on macOS".to_string());
        }
        let services = macos_services()?;
        if services.is_empty() {
            return Err("no macOS network services found".to_string());
        }
        for service in services {
            let plan = plan_macos_service(settings, port, active, &service)?;
            execute_plan(&plan)?;
        }
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        let requested = ProxyBackend::parse(&settings.backend);
        if matches!(requested, Some(b) if b != ProxyBackend::Windows) {
            return Err("system proxy backend is not available on Windows".to_string());
        }
        let plan = plan_windows(settings, port, active)?;
        execute_plan(&plan)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = (port, active);
        Err("system proxy automation is not implemented on this platform".to_string())
    }
}

#[cfg(target_os = "macos")]
fn macos_services() -> Result<Vec<String>, String> {
    let output = Command::new("networksetup")
        .arg("-listallnetworkservices")
        .output()
        .map_err(|e| format!("networksetup failed: {e}"))?;
    if !output.status.success() {
        return Err("networksetup -listallnetworkservices failed".to_string());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(text
        .lines()
        .skip(1)
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('*'))
        .map(str::to_string)
        .collect())
}

/// Apply or clear the system proxy according to detailed settings.
/// `active` is whether the local proxy is currently connected.
pub fn apply_settings(
    settings: &SystemProxySettings,
    port: u16,
    active: bool,
) -> Result<(), String> {
    if is_disabled_by_env() {
        return Ok(());
    }
    apply_impl(settings, port, active)
}

/// Legacy entry point: manual proxy pointing at `127.0.0.1:<port>` (or clear).
pub fn apply(enabled: bool, port: u16) -> Result<(), String> {
    if is_disabled_by_env() {
        return Ok(());
    }
    let mut settings = SystemProxySettings::default();
    settings.mode = if enabled { "set" } else { "clear" }.to_string();
    apply_impl(&settings, port, enabled)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> SystemProxySettings {
        SystemProxySettings {
            mode: "set".into(),
            proxy_type: "manual".into(),
            pac_url: String::new(),
            custom_script_path: String::new(),
            exceptions: "*.example.test, intranet.local; *.example.test".into(),
            not_proxy_local: true,
            protocol: "auto".into(),
            backend: "auto".into(),
        }
    }

    #[test]
    fn env_flag_truthy_spellings() {
        for v in ["1", "true", " YES "] {
            assert!(is_truthy(v));
        }
        for v in ["0", "false", "", "no"] {
            assert!(!is_truthy(v));
        }
    }

    #[test]
    fn exception_formatting() {
        let s = sample();
        let ex = effective_exceptions(&s);
        assert_eq!(ex[0], "*.example.test");
        assert_eq!(ex[1], "intranet.local");
        assert!(ex.contains(&"localhost".to_string()));
        assert!(ex.contains(&"192.168.0.0/16".to_string()));
        let gn = gnome_ignore_hosts(&s);
        assert!(gn.starts_with("['*.example.test', 'intranet.local'"));
        assert!(gn.ends_with(']'));
        assert!(gn.contains("'localhost'"));
        assert_eq!(
            kde_no_proxy(&s),
            ex.join(",")
        );
        let win = windows_proxy_override(&s);
        assert!(win.starts_with("<local>;*.example.test;intranet.local"));
        // Disabling local bypass drops local defaults.
        let mut s2 = s.clone();
        s2.not_proxy_local = false;
        let ex2 = effective_exceptions(&s2);
        assert_eq!(ex2, vec!["*.example.test", "intranet.local"]);
        assert!(!windows_proxy_override(&s2).contains("<local>"));
    }

    #[test]
    fn mode_semantics() {
        let mut s = sample();
        assert_eq!(effective_action(&s, true), Some(true));
        assert_eq!(effective_action(&s, false), Some(false));
        s.mode = "clear".into();
        assert_eq!(effective_action(&s, true), Some(false));
        s.mode = "unchanged".into();
        assert_eq!(effective_action(&s, true), None);
        assert_eq!(effective_action(&s, false), None);
    }

    #[test]
    fn pac_paths_become_file_urls() {
        assert_eq!(
            pac_url_for_system("https://pac.example.test/proxy.pac"),
            "https://pac.example.test/proxy.pac"
        );
        assert!(pac_url_for_system("/tmp/proxy.pac").starts_with("file:///tmp/proxy.pac"));
        assert!(pac_url_for_system("proxy.pac").starts_with("file://"));
    }

    #[test]
    fn gnome_manual_and_pac_commands() {
        let s = sample();
        let plan = plan_gnome(&s, 20808, true).unwrap();
        assert_eq!(plan[0].program, "gsettings");
        assert_eq!(plan[0].args, vec!["set", "org.gnome.system.proxy", "mode", "manual"]);
        assert!(plan.iter().any(|c| c.args
            == vec![
                "set",
                "org.gnome.system.proxy.http",
                "port",
                "20808"
            ]));
        assert!(plan.iter().any(|c| c.args
            == vec![
                "set",
                "org.gnome.system.proxy.socks",
                "port",
                "20808"
            ]));
        assert!(plan.iter().any(|c| {
            c.args.len() >= 4
                && c.args[1] == "org.gnome.system.proxy"
                && c.args[2] == "ignore-hosts"
        }));

        let mut http_only = s.clone();
        http_only.protocol = "http".into();
        let plan = plan_gnome(&http_only, 20808, true).unwrap();
        assert!(!plan.iter().any(|c| c.args.iter().any(|a| a.ends_with(".socks"))));

        let mut pac = s.clone();
        pac.proxy_type = "pac".into();
        pac.pac_url = "/tmp/bifrost.pac".into();
        let plan = plan_gnome(&pac, 20808, true).unwrap();
        assert_eq!(plan[0].args[3], "auto");
        let url_cmd = plan
            .iter()
            .find(|c| c.args[2] == "autoconfig-url")
            .unwrap();
        assert_eq!(url_cmd.args[3], "file:///tmp/bifrost.pac");

        let clear = plan_gnome(&s, 20808, false).unwrap();
        assert_eq!(clear.len(), 1);
        assert_eq!(clear[0].args[3], "none");

        let mut leave = s.clone();
        leave.mode = "leave".into();
        assert!(plan_gnome(&leave, 20808, true).unwrap().is_empty());
    }

    #[test]
    fn kde_commands() {
        let s = sample();
        let plan = plan_kde_with(&s, 20808, true, "kwriteconfig6").unwrap();
        assert!(plan.iter().all(|c| c.program == "kwriteconfig6"));
        assert!(plan.iter().any(|c| c.args
            == vec![
                "--file",
                "kioslaverc",
                "--group",
                "Proxy Settings",
                "--key",
                "ProxyType",
                "1"
            ]));
        assert!(plan.iter().any(|c| c.args
            == vec![
                "--file",
                "kioslaverc",
                "--group",
                "Proxy Settings",
                "--key",
                "httpProxy",
                "http://127.0.0.1:20808"
            ]));
        let mut pac = s.clone();
        pac.proxy_type = "pac".into();
        pac.pac_url = "https://pac.example.test/p.pac".into();
        let plan = plan_kde_with(&pac, 20808, true, "kwriteconfig5").unwrap();
        assert!(plan.iter().any(|c| c.args[5] == "Proxy Config Script"
            && c.args[6] == "https://pac.example.test/p.pac"));
        assert!(plan.iter().any(|c| c.args[5] == "ProxyType" && c.args[6] == "2"));
    }

    #[test]
    fn windows_registry_commands() {
        let s = sample();
        let plan = plan_windows(&s, 20808, true).unwrap();
        assert!(plan.iter().all(|c| c.program == "reg"));
        assert!(plan.iter().any(|c| c.args.contains(&"ProxyServer".to_string()) && c.args[0] == "add"
            && c.args.contains(&"http=127.0.0.1:20808;https=127.0.0.1:20808;socks=127.0.0.1:20808".to_string())));
        let override_cmd = plan.iter().find(|c| c.args.contains(&"ProxyOverride".to_string())).unwrap();
        let override_val = override_cmd
            .args
            .iter()
            .position(|a| a == "/d")
            .map(|i| override_cmd.args[i + 1].clone())
            .unwrap();
        assert!(override_val.starts_with("<local>;*.example.test;intranet.local"));
        assert!(plan.iter().any(|c| c.args.contains(&"ProxyEnable".to_string())
            && c.args.contains(&"1".to_string())));

        let mut pac = s.clone();
        pac.proxy_type = "pac".into();
        pac.pac_url = "https://pac.example.test/p.pac".into();
        let plan = plan_windows(&pac, 20808, true).unwrap();
        assert!(plan.iter().any(|c| c.args.contains(&"AutoConfigURL".to_string())
            && c.args.contains(&"https://pac.example.test/p.pac".to_string())));
        assert!(plan.iter().any(|c| c.args.contains(&"ProxyEnable".to_string())
            && c.args.contains(&"0".to_string())));

        let clear = plan_windows(&s, 20808, false).unwrap();
        assert!(clear.iter().any(|c| c.args.contains(&"ProxyEnable".to_string())
            && c.args.contains(&"0".to_string())));
        assert!(clear.iter().any(|c| c.args[0] == "delete"));
    }

    #[test]
    fn macos_networksetup_commands() {
        let s = sample();
        let plan = plan_macos_service(&s, 20808, true, "Wi-Fi").unwrap();
        assert!(plan.iter().all(|c| c.program == "networksetup"));
        assert!(plan.iter().any(|c| c.args
            == vec!["-setwebproxy", "Wi-Fi", "127.0.0.1", "20808"]));
        assert!(plan.iter().any(|c| c.args
            == vec!["-setsecurewebproxy", "Wi-Fi", "127.0.0.1", "20808"]));
        assert!(plan.iter().any(|c| c.args
            == vec!["-setsocksfirewallproxy", "Wi-Fi", "127.0.0.1", "20808"]));
        let bypass = plan.iter().find(|c| c.args[0] == "-setproxybypassdomains").unwrap();
        assert_eq!(&bypass.args[1..3], &["Wi-Fi".to_string(), "*.example.test".to_string()]);

        let mut pac = s.clone();
        pac.proxy_type = "pac".into();
        pac.pac_url = "/tmp/pac.js".into();
        let plan = plan_macos_service(&pac, 20808, true, "Wi-Fi").unwrap();
        assert!(plan.iter().any(|c| c.args[0] == "-setautoproxyurl"));
        assert!(plan.iter().any(|c| c.args
            == vec!["-setautoproxystate", "Wi-Fi", "on"]));

        let clear = plan_macos_service(&s, 20808, false, "Wi-Fi").unwrap();
        assert!(clear.iter().any(|c| c.args
            == vec!["-setwebproxystate", "Wi-Fi", "off"]));
        assert!(clear.iter().any(|c| c.args
            == vec!["-setautoproxystate", "Wi-Fi", "off"]));
    }

    #[test]
    fn custom_script_takes_precedence() {
        let mut s = sample();
        s.custom_script_path = "/tmp/my-proxy-script".into();
        let plan = plan_gnome(&s, 20808, true).unwrap();
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].program, "/tmp/my-proxy-script");
        assert_eq!(plan[0].args, vec!["set", "127.0.0.1", "20808"]);
        let clear = plan_gnome(&s, 20808, false).unwrap();
        assert_eq!(clear[0].args, vec!["clear"]);
    }
}
