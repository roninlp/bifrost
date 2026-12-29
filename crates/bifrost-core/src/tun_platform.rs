//! Best-effort platform hook for TUN "auto system DNS to gateway".
//!
//! Only used when TUN is active with `dns_mode = "gateway"` and
//! `auto_system_dns = true`. Pure command plans are unit-tested; execution is
//! cfg-gated and guarded by `BIFROST_NO_TUN_PLATFORM=1` for tests.

use crate::elevation::CommandSpec;
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TunDnsOs {
    Linux,
    Windows,
}

pub fn is_disabled_by_env() -> bool {
    std::env::var("BIFROST_NO_TUN_PLATFORM")
        .map(|v| {
            let t = v.trim().to_ascii_lowercase();
            t == "1" || t == "true" || t == "yes"
        })
        .unwrap_or(false)
}

/// Build the system-DNS command plan for an interface.
pub fn plan_system_dns(
    os: TunDnsOs,
    iface: &str,
    gateway: &str,
    enable: bool,
) -> Vec<CommandSpec> {
    let iface = iface.trim();
    match os {
        TunDnsOs::Linux => {
            if enable {
                vec![CommandSpec {
                    program: "resolvectl".to_string(),
                    args: vec![
                        "dns".to_string(),
                        iface.to_string(),
                        gateway.trim().to_string(),
                    ],
                }]
            } else {
                vec![CommandSpec {
                    program: "resolvectl".to_string(),
                    args: vec!["revert".to_string(), iface.to_string()],
                }]
            }
        }
        TunDnsOs::Windows => {
            if enable {
                let gw = gateway.trim();
                let mut out = Vec::new();
                if gw.contains(':') {
                    out.push(CommandSpec {
                        program: "netsh".to_string(),
                        args: vec![
                            "interface".into(),
                            "ipv6".into(),
                            "set".into(),
                            "dns".into(),
                            format!("name={iface}"),
                            "static".into(),
                            gw.to_string(),
                            "validate=no".into(),
                        ],
                    });
                } else {
                    out.push(CommandSpec {
                        program: "netsh".to_string(),
                        args: vec![
                            "interface".into(),
                            "ipv4".into(),
                            "set".into(),
                            "dns".into(),
                            format!("name={iface}"),
                            "static".into(),
                            gw.to_string(),
                            "validate=no".into(),
                        ],
                    });
                }
                out
            } else {
                vec![
                    CommandSpec {
                        program: "netsh".to_string(),
                        args: vec![
                            "interface".into(),
                            "ipv4".into(),
                            "set".into(),
                            "dns".into(),
                            format!("name={iface}"),
                            "dhcp".into(),
                        ],
                    },
                    CommandSpec {
                        program: "netsh".to_string(),
                        args: vec![
                            "interface".into(),
                            "ipv4".into(),
                            "delete".into(),
                            "dns".into(),
                            format!("name={iface}"),
                        ],
                    },
                ]
            }
        }
    }
}

fn run_plan(plan: &[CommandSpec]) -> Result<(), String> {
    for spec in plan {
        let output = Command::new(&spec.program)
            .args(&spec.args)
            .output()
            .map_err(|e| format!("{} failed: {e}", spec.program))?;
        if !output.status.success() {
            let msg = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(if msg.is_empty() {
                format!("{} failed", spec.program)
            } else {
                msg
            });
        }
    }
    Ok(())
}

pub fn apply_system_dns(iface: &str, gateway: &str, enable: bool) -> Result<(), String> {
    if is_disabled_by_env() {
        return Ok(());
    }
    if iface.trim().is_empty() {
        return Err("missing TUN interface name".to_string());
    }
    #[cfg(target_os = "linux")]
    {
        run_plan(&plan_system_dns(TunDnsOs::Linux, iface, gateway, enable))
    }
    #[cfg(target_os = "windows")]
    {
        run_plan(&plan_system_dns(TunDnsOs::Windows, iface, gateway, enable))
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = (gateway, enable);
        Err("auto system DNS to TUN gateway is not implemented on this platform".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_resolvectl_plan() {
        let set = plan_system_dns(TunDnsOs::Linux, "bifrost0", "172.19.0.1", true);
        assert_eq!(set.len(), 1);
        assert_eq!(set[0].program, "resolvectl");
        assert_eq!(set[0].args, vec!["dns", "bifrost0", "172.19.0.1"]);
        let revert = plan_system_dns(TunDnsOs::Linux, "bifrost0", "", false);
        assert_eq!(revert[0].args, vec!["revert", "bifrost0"]);
    }

    #[test]
    fn windows_netsh_plan() {
        let set = plan_system_dns(TunDnsOs::Windows, "bifrost0", "172.19.0.1", true);
        assert_eq!(set.len(), 1);
        assert_eq!(set[0].program, "netsh");
        assert!(set[0].args.contains(&"name=bifrost0".to_string()));
        assert!(set[0].args.contains(&"static".to_string()));
        assert!(set[0].args.contains(&"172.19.0.1".to_string()));

        let v6 = plan_system_dns(TunDnsOs::Windows, "bifrost0", "fd00::1", true);
        assert!(v6[0].args.contains(&"ipv6".to_string()));

        let clear = plan_system_dns(TunDnsOs::Windows, "bifrost0", "", false);
        assert!(clear.iter().any(|c| c.args.contains(&"dhcp".to_string())));
        assert!(clear.iter().any(|c| c.args.contains(&"delete".to_string())));
    }
}
