use super::*;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum UpdatesPage {
    #[default]
    Overview,
    Preferences,
    Feeds,
    App,
    Core(CoreKind),
}

impl State {
    // ---- Updates & cores --------------------------------------------------

    pub fn open_updates(&mut self) {
        self.dialog = Dialog::Updates;
        self.menu = None;
        self.updates_focus = None;
        self.updates_page = UpdatesPage::Overview;
        self.reset_update_draft();
        self.refresh_installations();
        let cores = &self.snapshot.cores;
        for kind in [CoreKind::SingBox, CoreKind::Xray] {
            let path = match kind {
                CoreKind::SingBox => cores.sing_box.clone(),
                CoreKind::Xray => cores.xray.clone(),
            };
            let entry = self
                .updates_core
                .entry(core_state_key(kind).to_string())
                .or_default();
            if entry.path != path {
                *entry = UpdateCoreState {
                    path,
                    ..Default::default()
                };
            }
        }
        if self.demo {
            self.populate_demo_updates();
        }
    }

    fn reset_update_draft(&mut self) {
        let u = &self.snapshot.settings.updates;
        self.updates_app_url = TextEdit::new(u.app_update_url.clone());
        self.updates_sing_url = TextEdit::new(u.sing_box_update_url.clone());
        self.updates_xray_url = TextEdit::new(u.xray_update_url.clone());
        self.updates_auto = u.auto_check;
        self.updates_prerelease = u.include_prerelease;
        self.updates_use_proxy = u.use_proxy;
    }

    pub fn show_updates_page(&mut self, page: UpdatesPage) {
        // Leaving preferences without saving must not silently apply the
        // edited URLs on the next check or download.
        if self.updates_page == UpdatesPage::Preferences && page == UpdatesPage::Overview {
            self.reset_update_draft();
        }
        self.confirm_remove = None;
        if self.updates_job.is_none() {
            self.updates_status = None;
            self.updates_error = None;
        }
        self.updates_page = page;
    }

    pub fn save_update_preferences(&mut self) {
        if self.updates_job.is_none() && self.save_updates_settings() {
            self.show_updates_page(UpdatesPage::Overview);
            self.updates_status = Some(crate::i18n::t("updates.saved").into());
        }
    }

    pub fn update_entry(&self, kind: CoreKind) -> Option<&UpdateCoreState> {
        self.updates_core.get(core_state_key(kind))
    }

    fn demo_app_update(&mut self) {
        let current = bifrost_core::app_version().to_string();
        let major = env!("CARGO_PKG_VERSION_MAJOR");
        let minor = env!("CARGO_PKG_VERSION_MINOR").parse::<u64>().unwrap();
        let next = format!("{major}.{}.0", minor + 1);
        let info = AppUpdateInfo {
            current_version: current.clone(),
            latest_version: next.clone(),
            newer: true,
            url: "https://github.com/roninlp/bifrost/releases".to_string(),
            notes: "Demo release notes: logging, live Clash views, i18n and shortcut polish."
                .to_string(),
            prerelease: false,
        };
        self.updates_app_status = Some(format!("Update available: {current} → {next} (demo)"));
        self.updates_app_info = Some(info);
    }

    pub(super) fn populate_demo_updates(&mut self) {
        self.demo_app_update();
        if let Some(entry) = self.updates_core.get_mut(core_state_key(CoreKind::SingBox)) {
            entry.current_version = Some("1.13.19".into());
            entry.latest_version = Some("1.13.19".into());
            entry.status = Some("Up to date (demo)".into());
        }
        if let Some(entry) = self.updates_core.get_mut(core_state_key(CoreKind::Xray)) {
            entry.current_version = Some("26.7.28".into());
            entry.latest_version = Some("26.7.28".into());
            entry.status = Some("Up to date (demo)".into());
        }
        self.updates_status = None;
    }

    pub fn save_updates_settings(&mut self) -> bool {
        let validate = |raw: &str, label: &str| -> Result<String, String> {
            let t = raw.trim();
            if t.is_empty() || theme::validate_sub_url(t).is_ok() {
                Ok(t.to_string())
            } else {
                Err(format!(
                    "{label}: enter a valid http(s) URL or leave empty."
                ))
            }
        };
        let app_url = match validate(&self.updates_app_url.text, "Bifrost feed") {
            Ok(v) => v,
            Err(e) => {
                self.updates_error = Some(e);
                return false;
            }
        };
        let sing_url = match validate(&self.updates_sing_url.text, "sing-box feed") {
            Ok(v) => v,
            Err(e) => {
                self.updates_error = Some(e);
                return false;
            }
        };
        let xray_url = match validate(&self.updates_xray_url.text, "Xray feed") {
            Ok(v) => v,
            Err(e) => {
                self.updates_error = Some(e);
                return false;
            }
        };
        self.updates_error = None;
        let mut settings = self.snapshot.settings.clone();
        settings.updates = UpdateSettings {
            app_update_url: app_url,
            sing_box_update_url: sing_url,
            xray_update_url: xray_url,
            include_prerelease: self.updates_prerelease,
            use_proxy: self.updates_use_proxy,
            auto_check: self.updates_auto
                && self.updates_app_url.text.trim() == bifrost_core::DEFAULT_APP_UPDATE_URL,
        };
        if settings.updates != self.snapshot.settings.updates {
            self.updates_app_info = None;
            if !self.restart_needed {
                self.updates_app_status = None;
            }
            for entry in self.updates_core.values_mut() {
                *entry = UpdateCoreState {
                    path: entry.path.take(),
                    ..Default::default()
                };
            }
            self.apply_settings_change(settings, "", false);
        }
        true
    }

    pub fn schedule_appimage_update(&mut self) {
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        if !self.demo && self.backend.is_some() {
            self.appimage = bifrost_core::appimage::AppImage::running();
            let prefs = &self.snapshot.settings.updates;
            self.auto_update_pending = self.appimage.is_some()
                && prefs.auto_check
                && prefs.app_update_url == bifrost_core::DEFAULT_APP_UPDATE_URL;
        }
    }

    pub fn can_self_update(&self) -> bool {
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            self.appimage.is_some() && !self.demo
        }
        #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
        {
            false
        }
    }

    pub fn install_appimage_now(&mut self) {
        if !self.can_self_update() || self.restart_needed || self.updates_job.is_some() {
            return;
        }
        if !self.save_updates_settings() {
            return;
        }
        if let Some(info) = &self.updates_app_info
            && info.newer
        {
            self.run_appimage_update(Some(info.latest_version.clone()));
        } else {
            self.updates_error =
                Some("Check for updates after changing the feed or channel.".into());
        }
    }

    pub(super) fn run_appimage_update(&mut self, _requested: Option<String>) {
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        if let Some(image) = self.appimage.clone() {
            let settings = &self.snapshot.settings;
            let proxy = self.update_proxy_url(settings);
            let prefs = settings.updates.clone();
            self.updates_error = None;
            self.updates_status = Some("Updating AppImage from GitHub…".into());
            self.spawn_transfer(move |progress| {
                UpdateJobResult::AppImage(image.update(
                    &prefs,
                    proxy.as_deref(),
                    _requested.as_deref(),
                    &progress,
                ))
            });
        }
    }

    pub(super) fn update_proxy_url(&self, settings: &Settings) -> Option<String> {
        if settings.updates.use_proxy && self.snapshot.connected() {
            Some(format!("http://127.0.0.1:{}", settings.mixed_port))
        } else {
            None
        }
    }

    fn spawn_update_job<F>(&mut self, f: F)
    where
        F: FnOnce() -> UpdateJobResult + Send + 'static,
    {
        if self.updates_job.is_some() {
            self.updates_status = Some("An update task is already running…".into());
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        self.updates_job = Some(UpdateJob { rx, transfer: None });
    }

    fn spawn_transfer(
        &mut self,
        work: impl FnOnce(Arc<bifrost_core::updates::Transfer>) -> UpdateJobResult + Send + 'static,
    ) {
        if self.updates_job.is_some() {
            return;
        }
        let transfer = Arc::new(bifrost_core::updates::Transfer::default());
        let progress = transfer.clone();
        self.spawn_update_job(move || work(progress));
        if let Some(job) = self.updates_job.as_mut() {
            job.transfer = Some(transfer);
        }
    }

    pub fn cancel_download(&mut self) {
        if let Some(progress) = self.updates_job.as_ref().and_then(|j| j.transfer.as_ref()) {
            progress.cancel();
            self.updates_status = Some("Cancelling download…".into());
        }
    }

    fn refresh_installations(&mut self) {
        self.confirm_remove = None;
        if self.demo {
            return;
        }
        let root = self.core_install_dir();
        for kind in [CoreKind::SingBox, CoreKind::Xray] {
            self.managed_cores
                .insert(kind, bifrost_core::cores::list(&root, kind));
        }
    }

    pub fn choose_core(&mut self, kind: CoreKind, tx: &mut Tx) {
        if self.demo {
            self.push_local_toast(
                NoticeKind::Info,
                "Choose a trusted executable in the live app",
            );
            return;
        }
        let options = rune::FileDialogOptions {
            title: format!("Choose trusted {} executable", kind.label()),
            ..Default::default()
        };
        tx.open_file(options, move |s: &mut State, result, _| match result {
            Ok(Some(path)) => s.activate_core(kind, path, false),
            Err(e) => s.updates_error = Some(e.to_string()),
            _ => {}
        });
    }

    pub fn activate_core(&mut self, kind: CoreKind, path: PathBuf, managed: bool) {
        let root = self.core_install_dir();
        self.updates_error = None;
        self.updates_status = Some(format!(
            "Testing {} with a local configuration…",
            kind.label()
        ));
        self.spawn_update_job(move || {
            UpdateJobResult::Installed(
                kind,
                if managed {
                    bifrost_core::cores::select(&root, kind, &path)
                } else {
                    bifrost_core::cores::probe(kind, &path)
                },
            )
        });
    }

    pub fn remove_core(&mut self, kind: CoreKind, path: PathBuf) {
        if self.confirm_remove.as_ref() != Some(&path) {
            self.confirm_remove = Some(path);
            return;
        }
        self.confirm_remove = None;
        if !matches!(
            self.snapshot.engine,
            EngineStatus::Stopped | EngineStatus::Failed { .. }
        ) {
            self.updates_error = Some("Disconnect before removing a core.".into());
            return;
        }
        let root = self.core_install_dir();
        let cores = &self.snapshot.cores;
        let mut active: Vec<_> = [cores.xray.clone(), cores.sing_box.clone()]
            .into_iter()
            .flatten()
            .collect();
        let settings = &self.snapshot.settings;
        active.extend([
            PathBuf::from(&settings.xray_path),
            PathBuf::from(&settings.sing_box_path),
        ]);
        self.updates_error = None;
        self.updates_status = Some(format!("Removing {}…", kind.label()));
        self.spawn_update_job(move || {
            UpdateJobResult::Removed(bifrost_core::cores::remove(&root, kind, &path, &active))
        });
    }

    pub fn check_app_update_now(&mut self) {
        if self.demo {
            self.demo_app_update();
            self.updates_status = None;
            self.updates_error = None;
            return;
        }
        if !self.save_updates_settings() {
            return;
        }
        let settings = self.snapshot.settings.clone();
        let proxy = self.update_proxy_url(&settings);
        self.updates_status = Some("Checking Bifrost…".into());
        self.spawn_update_job(move || {
            UpdateJobResult::App(bifrost_core::check_app_update(
                &settings.updates,
                proxy.as_deref(),
            ))
        });
    }

    pub fn check_core_update_now(&mut self, kind: CoreKind) {
        if self.demo {
            if let Some(entry) = self.updates_core.get_mut(core_state_key(kind)) {
                let latest = match kind {
                    CoreKind::SingBox => "1.14.0",
                    CoreKind::Xray => "26.8.1",
                };
                entry.latest_version = Some(latest.to_string());
                entry.newer = true;
                entry.status = Some(format!("Update available: {latest} (demo)"));
                entry.asset = Some(ReleaseAsset {
                    name: match kind {
                        CoreKind::SingBox => "sing-box-1.14.0-linux-amd64.tar.gz",
                        CoreKind::Xray => "Xray-linux-64.zip",
                    }
                    .to_string(),
                    browser_download_url: "https://example.test/demo-asset".into(),
                    size: 12_345_678,
                    digest: Some(format!("sha256:{}", "0".repeat(64))),
                });
            }
            self.updates_status = None;
            self.updates_error = None;
            return;
        }
        if !self.save_updates_settings() {
            return;
        }
        let settings = self.snapshot.settings.clone();
        let proxy = self.update_proxy_url(&settings);
        self.updates_status = Some(format!("Checking {}…", kind.label()));
        self.spawn_update_job(move || {
            let current = bifrost_core::find_core(kind, &settings)
                .ok()
                .and_then(|bin| bifrost_core::core_version(kind, &bin).ok());
            let result = bifrost_core::check_core_update(
                &settings.updates,
                kind,
                current.as_deref(),
                proxy.as_deref(),
            );
            UpdateJobResult::Core(result)
        });
    }

    pub fn download_core_update_now(&mut self, kind: CoreKind) {
        if self.demo {
            if let Some(entry) = self.updates_core.get_mut(core_state_key(kind)) {
                let asset = entry.asset.clone();
                if let Some(asset) = asset {
                    let path = self.config_dir.join("updates").join(&asset.name);
                    let dl = DownloadedCore {
                        path,
                        asset_name: asset.name.clone(),
                        bytes: asset.size,
                        sha256: "demo".to_string(),
                    };
                    entry.status = Some(format!(
                        "Downloaded {} ({} bytes, demo)",
                        dl.asset_name, dl.bytes
                    ));
                    entry.downloaded = Some(dl);
                }
            }
            self.updates_status = None;
            self.updates_error = None;
            return;
        }
        if !self.save_updates_settings() {
            return;
        }
        let Some(entry) = self.updates_core.get(core_state_key(kind)).cloned() else {
            self.updates_error = Some("Open the updater first.".into());
            return;
        };
        let Some(asset) = entry.asset else {
            self.updates_error =
                Some("Check for an update first — no matching asset selected.".into());
            return;
        };
        let settings = self.snapshot.settings.clone();
        let proxy = self.update_proxy_url(&settings);
        if settings.updates.use_proxy && proxy.is_none() {
            self.updates_error =
                Some("Connect to the local proxy first or turn off proxy updates.".into());
            return;
        }
        let dir = bifrost_core::updates_dir(&self.config_dir);
        self.updates_error = None;
        self.updates_status = Some(format!("Downloading {}…", kind.label()));
        self.spawn_transfer(move |progress| {
            let result = bifrost_core::updates::download_core_tracked(
                &asset,
                proxy.as_deref(),
                &dir,
                bifrost_core::updates::DEFAULT_ASSET_MAX_BYTES,
                &progress,
            )
            .map(|dl| (kind, dl));
            UpdateJobResult::Downloaded(result)
        });
    }

    pub fn core_install_dir(&self) -> PathBuf {
        self.config_dir.join("bin")
    }

    pub fn install_core_update_now(&mut self, kind: CoreKind) {
        let target = self.core_install_dir();
        if self.demo {
            if let Some(entry) = self.updates_core.get_mut(core_state_key(kind)) {
                if entry.downloaded.is_none() {
                    entry.status = Some("Download an asset first (demo).".into());
                    return;
                }
                entry.status = Some(format!("Selected {} (demo)", display_path(&target)));
                entry.path = Some(target);
                entry.current_version = entry.latest_version.clone();
                entry.downloaded = None;
                entry.asset = None;
                entry.newer = false;
            }
            self.updates_status = None;
            self.updates_error = None;
            return;
        }
        let Some(entry) = self.updates_core.get(core_state_key(kind)).cloned() else {
            self.updates_error = Some("Open the updater first.".into());
            return;
        };
        let Some(downloaded) = entry.downloaded else {
            self.updates_error = Some("Download the update asset before installing.".into());
            return;
        };
        self.updates_error = None;
        self.updates_status = Some(format!("Installing {}…", kind.label()));
        let expected = entry.latest_version.unwrap_or_default();
        self.spawn_update_job(move || {
            let result = bifrost_core::cores::install(&downloaded, kind, &target, &expected);
            UpdateJobResult::Installed(kind, result)
        });
    }

    pub fn update_geo_now(&mut self) {
        if self.demo {
            let mut routing = self.snapshot.settings.routing.clone();
            routing.last_geo_update = Some(now_unix());
            self.snapshot.settings.routing = routing;
            self.bump_demo();
            self.push_local_toast(NoticeKind::Info, "Geo update simulated in demo mode");
        } else if let Some(b) = &self.backend {
            b.update_geo_sources();
            self.push_local_toast(NoticeKind::Info, "Geo update started in background");
        }
        self.updates_error = None;
        self.updates_status = None;
    }

    pub(super) fn handle_update_result(&mut self, result: UpdateJobResult) {
        match result {
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            UpdateJobResult::AppImage(result) => {
                self.updates_status = None;
                match result {
                    Ok(Some(version)) => {
                        self.restart_needed = true;
                        self.updates_app_info = None;
                        let msg =
                            format!("Bifrost {version} verified. Quit and reopen to install it.");
                        self.updates_app_status = Some(msg.clone());
                        self.push_local_toast(NoticeKind::Success, msg);
                    }
                    Ok(None) => self.updates_app_status = Some("Bifrost is up to date.".into()),
                    Err(e) => {
                        self.updates_error = Some(e.clone());
                        if self.dialog != Dialog::Updates {
                            self.push_local_toast(
                                NoticeKind::Warning,
                                format!("AppImage update failed: {e}"),
                            );
                        }
                    }
                }
            }
            UpdateJobResult::App(Ok(info)) => {
                let status = if info.newer {
                    format!(
                        "Update available: {} → {}",
                        info.current_version, info.latest_version
                    )
                } else {
                    format!(
                        "You are up to date ({}; latest {})",
                        info.current_version, info.latest_version
                    )
                };
                self.updates_app_status = Some(status);
                self.updates_status = None;
                self.updates_app_info = Some(info);
                self.updates_error = None;
            }
            UpdateJobResult::App(Err(e)) => {
                self.updates_error = Some(e);
                self.updates_status = None;
            }
            UpdateJobResult::Core(Ok(info)) => {
                let entry = self
                    .updates_core
                    .entry(core_state_key(info.kind).to_string())
                    .or_default();
                entry.current_version = info.current_version.clone();
                entry.latest_version = Some(info.latest_version.clone());
                entry.newer = info.newer;
                entry.notes = info.notes.clone();
                entry.url = info.url.clone();
                entry.prerelease = info.prerelease;
                entry.asset = info.asset.clone().filter(|_| info.newer);
                entry.status = Some(match (&info.current_version, info.newer) {
                    (Some(cur), true) => {
                        format!("Update available: {cur} → {}", info.latest_version)
                    }
                    (Some(cur), false) => {
                        format!("Up to date ({cur}; latest {})", info.latest_version)
                    }
                    (None, _) => format!("Latest release: {}", info.latest_version),
                });
                if info.newer && info.asset.is_none() {
                    entry.status = Some(format!(
                        "{} — no verified official download for this platform",
                        entry.status.clone().unwrap_or_default()
                    ));
                }
                self.updates_error = None;
                entry.downloaded = None;
                self.updates_status = None;
            }
            UpdateJobResult::Core(Err(e)) => {
                self.updates_error = Some(e);
                self.updates_status = None;
            }
            UpdateJobResult::Downloaded(Ok((kind, dl))) => {
                let entry = self
                    .updates_core
                    .entry(core_state_key(kind).to_string())
                    .or_default();
                let msg = format!(
                    "Downloaded {} ({:.1} MB, sha256 {})",
                    dl.asset_name,
                    dl.bytes as f64 / 1_048_576.0,
                    &dl.sha256[..dl.sha256.len().min(12)]
                );
                entry.status = Some(msg.clone());
                entry.downloaded = Some(dl);
                self.updates_status = None;
                self.updates_error = None;
            }
            UpdateJobResult::Downloaded(Err(e)) => {
                self.updates_error = Some(e);
                self.updates_status = None;
            }
            UpdateJobResult::Removed(result) => {
                self.updates_error = result.err();
                self.updates_status = self
                    .updates_error
                    .is_none()
                    .then(|| "Removed inactive version".into());
                self.refresh_installations();
            }
            UpdateJobResult::Installed(kind, Ok(checked)) => {
                self.refresh_installations();
                let path = checked.path;
                let text = path.to_string_lossy().to_string();
                if let Some(entry) = self.updates_core.get_mut(core_state_key(kind)) {
                    *entry = UpdateCoreState {
                        path: Some(path.clone()),
                        current_version: Some(checked.version),
                        status: Some(format!("Selected {}", display_path(&path))),
                        ..Default::default()
                    };
                }
                let mut settings = self.snapshot.settings.clone();
                match kind {
                    CoreKind::SingBox => settings.sing_box_path = text.clone(),
                    CoreKind::Xray => settings.xray_path = text.clone(),
                }
                self.apply_settings_change(settings, &format!("{} selected", kind.label()), true);
                self.updates_status = Some(format!("{} selected", kind.label()));
                self.updates_error = None;
            }
            UpdateJobResult::Installed(_kind, Err(e)) => {
                self.updates_error = Some(e);
                self.updates_status = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn demo() -> State {
        let mut state = State::new();
        state.demo = true;
        state.load_demo_data(true);
        state.open_updates();
        state
    }

    #[test]
    fn leaving_preferences_discards_edits_but_leaving_the_feed_editor_keeps_the_draft() {
        let mut s = demo();
        let original = s.snapshot.settings.updates.clone();
        s.show_updates_page(UpdatesPage::Preferences);
        s.updates_use_proxy = !original.use_proxy;
        s.show_updates_page(UpdatesPage::Feeds);
        s.updates_app_url = TextEdit::new("https://example.test/bifrost");
        s.show_updates_page(UpdatesPage::Preferences);
        assert_eq!(s.updates_app_url.text, "https://example.test/bifrost");
        s.show_updates_page(UpdatesPage::Overview);
        assert_eq!(s.updates_app_url.text, original.app_update_url);
        assert_eq!(s.updates_use_proxy, original.use_proxy);
        assert_eq!(s.snapshot.settings.updates, original);
        s.show_updates_page(UpdatesPage::Preferences);
        s.updates_use_proxy = !original.use_proxy;
        s.save_update_preferences();
        assert!(s.updates_page == UpdatesPage::Overview);
        assert_ne!(s.snapshot.settings.updates.use_proxy, original.use_proxy);
    }

    #[test]
    fn selecting_a_different_core_clears_the_previous_download_and_release() {
        let mut s = demo();
        let kind = CoreKind::SingBox;
        s.check_core_update_now(kind);
        s.download_core_update_now(kind);
        assert!(s.update_entry(kind).unwrap().downloaded.is_some());
        s.handle_update_result(UpdateJobResult::Installed(
            kind,
            Ok(bifrost_core::cores::Installation {
                path: "/test/sing-box".into(),
                version: "1.13.21".into(),
            }),
        ));
        let selected = s.update_entry(kind).unwrap();
        assert_eq!(selected.current_version.as_deref(), Some("1.13.21"));
        assert!(selected.asset.is_none() && selected.downloaded.is_none());
        assert!(selected.latest_version.is_none() && !selected.newer);
    }
}
