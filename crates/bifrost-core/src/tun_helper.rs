//! Linux polkit client and the only request accepted by bifrost-tun.
//! A private pipe doubles as the lease. Closing it tears down the TUN.
use crate::{
    engine::EngineEvent,
    model::{Settings, TunSettings},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::fs::MetadataExt,
    path::Path,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

pub const HELPER: &str = "/usr/libexec/bifrost-tun";
pub const SYSTEM_CORE: &str = "/usr/bin/sing-box";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub tun: TunSettings,
    pub port: u16,
}

pub fn trusted(path: &str) -> Result<(), String> {
    let p = Path::new(path);
    for item in p.ancestors() {
        let m = fs::symlink_metadata(item)
            .map_err(|_| format!("Install the system file {path} first."))?;
        if m.uid() != 0
            || m.mode() & 0o022 != 0
            || m.is_symlink()
            || (item == p && (!m.is_file() || m.mode() & 0o111 == 0))
        {
            return Err(format!("Unsafe system path {}", item.display()));
        }
    }
    Ok(())
}

impl Request {
    pub fn config(&self) -> Result<serde_json::Value, String> {
        let t = &self.tun;
        crate::tun::validate_tun(t)?;
        let name = &t.interface_name;
        if !t.enabled
            || t.integration != "linux_helper"
            || self.port < 1024
            || !name.starts_with("bifrost")
            || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
            || t.platform_http_proxy
        {
            return Err("Use a bifrost-prefixed interface, a nonprivileged mixed port and no platform proxy bridge.".into());
        }
        let settings = Settings {
            tun: t.clone(),
            ..Default::default()
        };
        let mut cfg = crate::config::build_singbox_tun_frontend_config(&settings, self.port)
            .map_err(|e| e.to_string())?;
        // Never accept raw config, remote addresses, executable paths, shell
        // snippets or output paths from an unprivileged process.
        if crate::tun::wants_hijack_dns(t) {
            cfg["dns"] = serde_json::json!({"servers":[{"type":"tcp","tag":"tunnel","server":"1.1.1.1","detour":"proxy"}]});
            cfg["route"]["rules"] = serde_json::json!([{"port":53,"action":"hijack-dns"}]);
        }
        Ok(cfg)
    }
}

/// Select the pre-tunnel egress interface for the unprivileged outbound core.
pub fn uplink() -> Result<String, String> {
    let out = Command::new("/usr/bin/ip")
        .args(["-j", "-4", "route", "show", "default"])
        .output()
        .map_err(|e| e.to_string())?;
    let route: serde_json::Value =
        serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    route
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["dev"].as_str())
        .find(|n| !n.is_empty() && *n != "lo" && !n.starts_with("bifrost"))
        .map(String::from)
        .ok_or("Select an outbound interface in Settings before enabling the TUN helper.".into())
}

pub struct Lease {
    stop: mpsc::Sender<()>,
    thread: Option<thread::JoinHandle<()>>,
}
impl Drop for Lease {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.thread.take() {
            let _ = worker.join();
        }
    }
}

pub fn start(
    settings: &Settings,
    core: Arc<Mutex<Option<Child>>>,
    notify: Box<dyn Fn(EngineEvent) + Send + Sync>,
) -> Result<Lease, String> {
    trusted(HELPER)?;
    trusted(SYSTEM_CORE)?;
    let req = Request {
        tun: settings.tun.clone(),
        port: settings.mixed_port,
    };
    req.config()?;
    let mut child = Command::new("/usr/bin/pkexec")
        .args(["--disable-internal-agent", HELPER])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Cannot start polkit: {e}"))?;
    let mut pipe = child.stdin.take().unwrap();
    writeln!(
        pipe,
        "{}",
        serde_json::to_string(&req).map_err(|e| e.to_string())?
    )
    .map_err(|e| e.to_string())?;
    let output = child.stdout.take().unwrap();
    let (ready, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(output).take(512).read_line(&mut line);
        let _ = ready.send(line);
    });
    let reply = rx.recv_timeout(Duration::from_secs(60)).unwrap_or_default();
    if reply.trim() != "READY" {
        drop(pipe);
        thread::spawn(move || {
            let _ = child.wait();
        });
        return Err(if reply.trim().is_empty() {
            "TUN authorization cancelled, unavailable or timed out.".into()
        } else {
            reply.trim().to_owned()
        });
    }
    let (stop, rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        while let Err(mpsc::RecvTimeoutError::Timeout) = rx.recv_timeout(Duration::from_millis(250))
        {
            let alive = core
                .lock()
                .ok()
                .is_some_and(|mut c| c.as_mut().is_some_and(|p| matches!(p.try_wait(), Ok(None))));
            if !alive || !matches!(child.try_wait(), Ok(None)) {
                if let Ok(mut c) = core.lock()
                    && let Some(proc) = c.as_mut()
                {
                    let _ = proc.kill();
                }
                notify(EngineEvent::Exited {
                    message: "TUN session ended".into(),
                });
                break;
            }
        }
        drop(pipe);
        let _ = child.wait();
    });
    Ok(Lease {
        stop,
        thread: Some(worker),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn privileged_config_is_constrained() {
        let mut r = Request {
            tun: TunSettings {
                enabled: true,
                integration: "linux_helper".into(),
                ..Default::default()
            },
            port: 20808,
        };
        let cfg = r.config().unwrap();
        assert_eq!(cfg["outbounds"][0]["server"], "127.0.0.1");
        assert_eq!(cfg["inbounds"][0]["type"], "tun");
        if let Ok(bin) =
            crate::engine::find_core(crate::engine::CoreKind::SingBox, &Default::default())
        {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("helper.json");
            fs::write(&path, cfg.to_string()).unwrap();
            let output = Command::new(bin)
                .args(["check", "-c"])
                .arg(path)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        assert!(cfg.get("experimental").is_none());
        r.tun.interface_name = "eth0".into();
        assert!(r.config().is_err());
        r.tun.interface_name = "bifrost/../x".into();
        assert!(r.config().is_err());
        r.tun.interface_name = "bifrost0".into();
        r.port = 22;
        assert!(r.config().is_err());
        assert!(
            serde_json::from_str::<Request>(r#"{"tun":{},"port":20808,"binary":"evil"}"#).is_err()
        );
    }
}
