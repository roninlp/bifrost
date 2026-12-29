//! Platform helpers for revealing the Bifrost storage/config folder.

use std::path::Path;

/// Build the platform command used to open `path` in the default file manager.
/// Pure so it can be unit tested on any host.
pub fn open_folder_plan(path: &Path, os: &str) -> (String, Vec<String>) {
    let p = path.to_string_lossy().to_string();
    match os {
        "windows" => (
            "explorer".to_string(),
            vec![p],
        ),
        "macos" => ("open".to_string(), vec![p]),
        _ => ("xdg-open".to_string(), vec![p]),
    }
}

/// Open `path` in the platform file manager (creating it when missing).
///
/// The UI uses Rune's `Tx::open_path` portal integration in live windows; this helper is
/// available for headless/background callers and is cfg-gated per target OS.
pub fn open_folder(path: &Path) -> Result<(), String> {
    std::fs::create_dir_all(path).map_err(|e| format!("Could not create folder: {e}"))?;
    let os = if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    };
    let (program, args) = open_folder_plan(path, os);
    let mut cmd = std::process::Command::new(&program);
    cmd.args(&args);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    if cfg!(any(target_os = "ios", target_os = "android", target_arch = "wasm32")) {
        return Err("Opening folders is not supported on this platform".to_string());
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not open folder with {program}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn plan_uses_platform_launcher() {
        let p = PathBuf::from("/tmp/bifrost config");
        let (cmd, args) = open_folder_plan(&p, "linux");
        assert_eq!(cmd, "xdg-open");
        assert_eq!(args, vec!["/tmp/bifrost config".to_string()]);
        let (cmd, args) = open_folder_plan(&p, "macos");
        assert_eq!(cmd, "open");
        assert_eq!(args.len(), 1);
        let (cmd, args) = open_folder_plan(&p, "windows");
        assert_eq!(cmd, "explorer");
        assert_eq!(args.len(), 1);
    }
}
