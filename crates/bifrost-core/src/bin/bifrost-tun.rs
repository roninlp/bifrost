//! System-installed Linux polkit endpoint. No UI, state loading or updater.
#[cfg(target_os = "linux")]
fn main() {
    if let Err(e) = linux::run() {
        println!("TUN helper: {e}");
        std::process::exit(1);
    }
}
#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("The polkit helper is Linux-only.");
    std::process::exit(1);
}

#[cfg(target_os = "linux")]
mod linux {
    use bifrost_core::{
        tun,
        tun_helper::{Request, SYSTEM_CORE, trusted},
    };
    use std::{
        io::{self, BufRead, Read, Write},
        os::unix::process::CommandExt,
        path::Path,
        process::{Child, Command, Stdio},
        sync::mpsc,
        thread,
        time::Duration,
    };
    fn err(e: impl std::fmt::Display) -> String {
        e.to_string()
    }
    fn dns(op: &str, iface: &str, ip: Option<String>) -> Result<(), String> {
        let status = Command::new("/usr/bin/resolvectl")
            .env_clear()
            .args([op, iface])
            .args(ip)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .status()
            .map_err(err)?;
        if status.success() {
            Ok(())
        } else {
            Err("System DNS change failed".into())
        }
    }
    struct Session {
        child: Child,
        dns: Option<String>,
    }
    impl Drop for Session {
        fn drop(&mut self) {
            if let Some(name) = &self.dns {
                let _ = dns("revert", name, None);
            }
            if matches!(self.child.try_wait(), Ok(None)) {
                // Child is still ours and unreaped, so its PID cannot be reused.
                unsafe {
                    libc::kill(self.child.id() as i32, libc::SIGTERM);
                }
                for _ in 0..40 {
                    if !matches!(self.child.try_wait(), Ok(None)) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(50));
                }
                let _ = self.child.kill();
                let _ = self.child.wait();
            }
        }
    }

    pub fn run() -> Result<(), String> {
        if unsafe { libc::geteuid() } != 0
            || std::env::var("PKEXEC_UID")
                .ok()
                .and_then(|s| s.parse::<u32>().ok())
                .is_none_or(|id| id == 0)
            || std::env::args_os().len() != 1
        {
            return Err("Use Bifrost to request polkit authorization.".into());
        }
        trusted(SYSTEM_CORE)?;
        let mut line = String::new();
        io::stdin()
            .lock()
            .take(16384)
            .read_line(&mut line)
            .map_err(err)?;
        if !line.ends_with('\n') {
            return Err("Incomplete request".into());
        }
        let request: Request = serde_json::from_str(&line).map_err(err)?;
        let config = request.config()?;
        let name = &request.tun.interface_name;
        let iface = Path::new("/sys/class/net").join(name);
        if iface.try_exists().map_err(err)? {
            return Err("Interface name already in use".into());
        }
        let mut command = Command::new(SYSTEM_CORE);
        let supervisor = std::process::id();
        // A killed helper cannot run Session::drop. Ask the kernel to tell
        // sing-box to restore its routes even if the helper disappears.
        // SAFETY: only async-signal-safe syscalls run between fork and exec.
        unsafe {
            command.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM, 0, 0, 0) != 0 {
                    return Err(io::Error::last_os_error());
                }
                // Close the race if our parent exited before prctl.
                if libc::getppid() as u32 != supervisor {
                    return Err(io::Error::from_raw_os_error(libc::ECANCELED));
                }
                Ok(())
            });
        }
        let child = command
            .env_clear()
            .env("PATH", "/usr/bin")
            .current_dir("/")
            .args(["run", "-c", "stdin"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(err)?;
        let mut session = Session { child, dns: None };
        session
            .child
            .stdin
            .take()
            .unwrap()
            .write_all(config.to_string().as_bytes())
            .map_err(err)?;
        let (stop, rx) = mpsc::channel();
        thread::spawn(move || {
            let _ = io::stdin().read(&mut [0u8]);
            let _ = stop.send(());
        });
        let mut ready = false;
        for i in 0.. {
            if session.child.try_wait().map_err(err)?.is_some() {
                return Err("System sing-box stopped".into());
            }
            if !ready && iface.join("tun_flags").is_file() {
                if request.tun.auto_system_dns && request.tun.dns_mode == "gateway" {
                    session.dns = Some(name.clone());
                    dns("dns", name, tun::gateway_address(&request.tun))?;
                }
                writeln!(io::stdout(), "READY").map_err(err)?;
                ready = true;
            }
            if !ready && i >= 100 {
                return Err("TUN device did not appear".into());
            }
            if rx.recv_timeout(Duration::from_millis(100)).is_ok() {
                return Ok(());
            }
        }
        Ok(())
    }
}
