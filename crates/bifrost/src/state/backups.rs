use super::*;

impl State {
    pub(super) fn webdav_from_draft(&self) -> WebDavSettings {
        WebDavSettings {
            url: self.webdav_url.text.trim().to_string(),
            username: self.webdav_user.text.trim().to_string(),
            password: self.webdav_pass.text.clone(),
            directory: self.webdav_dir.text.trim().to_string(),
        }
    }

    pub(super) fn init_backup_draft(&mut self) {
        let wd = self.snapshot.settings.webdav.clone();
        self.webdav_url = TextEdit::new(wd.url);
        self.webdav_user = TextEdit::new(wd.username);
        self.webdav_pass = TextEdit::new(wd.password);
        self.webdav_dir = TextEdit::new(if wd.directory.trim().is_empty() {
            bifrost_core::DEFAULT_WEBDAV_DIR.to_string()
        } else {
            wd.directory
        });
        self.backup_path = TextEdit::new(
            bifrost_core::default_backup_path(&self.config_dir)
                .to_string_lossy()
                .to_string(),
        );
        self.restore_path = TextEdit::new("");
        self.backup_mode_idx = 0;
        self.clear_backup_feedback();
        self.restore_pending = None;
        self.restore_error = None;
        self.backup_pass = TextEdit::new("");
    }

    pub fn open_backup_dialog(&mut self) {
        self.init_backup_draft();
        self.form_page = 0;
        self.backup_remote = false;
        self.dialog = Dialog::Backup;
        self.menu = None;
    }

    pub fn clear_backup_feedback(&mut self) {
        self.backup_error = None;
        self.backup_status = None;
        self.webdav_error = None;
        self.webdav_status = None;
    }

    pub fn set_backup_mode(&mut self, idx: usize) {
        self.backup_mode_idx = idx.min(1);
    }

    pub fn save_webdav_settings(&mut self) -> bool {
        let mut wd = self.webdav_from_draft();
        if let Err(e) = bifrost_core::validate_webdav_settings_for_save(&wd) {
            self.webdav_error = Some(e);
            return false;
        }
        if let Ok(dir) = bifrost_core::normalize_webdav_directory(&wd.directory) {
            wd.directory = dir;
        }
        let mut settings = self.snapshot.settings.clone();
        settings.webdav = wd;
        if self.demo {
            self.snapshot.settings = settings;
            self.bump_demo();
        } else if let Some(b) = &self.backend {
            b.update_settings(settings);
        } else {
            self.webdav_error = Some("Backend unavailable".into());
            return false;
        }
        self.webdav_error = None;
        self.webdav_status = Some("WebDAV settings saved".into());
        self.push_local_toast(NoticeKind::Success, "WebDAV settings saved");
        true
    }

    pub(super) fn start_remote_job(
        &mut self,
        kind: RemoteBackupKind,
        wd: WebDavSettings,
        backup_text: Option<String>,
    ) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.remote_job = Some(RemoteBackupJob { kind, rx });
        let password = self.backup_pass.text.clone();
        std::thread::spawn(move || {
            let result = match kind {
                RemoteBackupKind::Check => {
                    bifrost_core::webdav_check_connection(&wd).map(|_| RemoteBackupPayload::Unit)
                }
                RemoteBackupKind::Upload => bifrost_core::vault::encode_portable(
                    &backup_text.unwrap_or_default(),
                    &password,
                )
                .and_then(|text| bifrost_core::webdav_put_backup(&wd, &text))
                .map(|_| RemoteBackupPayload::Unit),
                RemoteBackupKind::Download => bifrost_core::webdav_get_backup(&wd)
                    .and_then(|text| bifrost_core::vault::decode_portable(text, &password))
                    .map(RemoteBackupPayload::BackupText),
            };
            let _ = tx.send(result);
        });
    }

    pub fn webdav_check(&mut self) {
        if self.local_backup_busy || self.remote_job.is_some() {
            self.push_local_toast(NoticeKind::Info, "A WebDAV operation is already running");
            return;
        }
        if !self.save_webdav_settings() {
            return;
        }
        if self.demo {
            self.webdav_error = None;
            self.webdav_status = Some("Connection OK (demo)".into());
            self.push_local_toast(NoticeKind::Success, "WebDAV connection OK (demo)");
            return;
        }
        let wd = self.webdav_from_draft();
        self.webdav_error = None;
        self.webdav_status = Some("Checking connection…".into());
        self.start_remote_job(RemoteBackupKind::Check, wd, None);
    }

    pub fn webdav_upload_backup(&mut self) {
        if self.local_backup_busy || self.remote_job.is_some() {
            self.push_local_toast(NoticeKind::Info, "A WebDAV operation is already running");
            return;
        }
        if !self.save_webdav_settings() {
            return;
        }
        if self.demo {
            self.webdav_error = None;
            self.webdav_status = Some("Backup uploaded to WebDAV (demo)".into());
            self.push_local_toast(NoticeKind::Success, "Backup uploaded to WebDAV (demo)");
            return;
        }
        let backup_text = match self.backend.as_ref().map(|b| b.remote_backup_json()) {
            Some(Ok(text)) => text,
            Some(Err(e)) => {
                self.webdav_error = Some(e.clone());
                self.push_local_toast(NoticeKind::Error, e);
                return;
            }
            None => {
                self.webdav_error = Some("Backend unavailable".into());
                return;
            }
        };
        let wd = self.webdav_from_draft();
        self.webdav_error = None;
        self.webdav_status = Some("Uploading backup to WebDAV…".into());
        self.start_remote_job(RemoteBackupKind::Upload, wd, Some(backup_text));
    }

    pub fn webdav_download_restore(&mut self) {
        if self.local_backup_busy || self.remote_job.is_some() {
            self.push_local_toast(NoticeKind::Info, "A WebDAV operation is already running");
            return;
        }
        if !self.save_webdav_settings() {
            return;
        }
        if self.demo {
            self.webdav_error = None;
            self.webdav_status = Some("Downloaded remote backup for review (demo)".into());
            self.push_local_toast(NoticeKind::Info, "Remote backup ready to restore (demo)");
            return;
        }
        let wd = self.webdav_from_draft();
        self.webdav_error = None;
        self.webdav_status = Some("Downloading remote backup…".into());
        self.start_remote_job(RemoteBackupKind::Download, wd, None);
    }

    pub(super) fn handle_remote_result(
        &mut self,
        kind: RemoteBackupKind,
        result: Result<RemoteBackupPayload, String>,
    ) {
        match kind {
            RemoteBackupKind::Check => match result {
                Ok(_) => {
                    self.webdav_error = None;
                    self.webdav_status = Some("Connection OK".into());
                    self.push_local_toast(NoticeKind::Success, "WebDAV connection OK");
                }
                Err(e) => {
                    self.webdav_status = None;
                    self.webdav_error = Some(e.clone());
                    self.push_local_toast(NoticeKind::Error, format!("WebDAV check failed: {e}"));
                }
            },
            RemoteBackupKind::Upload => match result {
                Ok(_) => {
                    self.webdav_error = None;
                    self.webdav_status = Some("Backup uploaded".into());
                    self.push_local_toast(
                        NoticeKind::Success,
                        format!("Backup uploaded to {}", bifrost_core::WEBDAV_FILE_NAME),
                    );
                }
                Err(e) => {
                    self.webdav_status = None;
                    self.webdav_error = Some(e.clone());
                    self.push_local_toast(NoticeKind::Error, format!("WebDAV upload failed: {e}"));
                }
            },
            RemoteBackupKind::Download => match result {
                Ok(RemoteBackupPayload::BackupText(text)) => {
                    match bifrost_core::parse_backup(&text) {
                        Ok((_state, summary)) => {
                            self.webdav_error = None;
                            self.webdav_status =
                                Some(format!("Validated remote backup: {}", summary.describe()));
                            self.prepare_pending_restore(
                                text,
                                "WebDAV remote backup".to_string(),
                                summary,
                            );
                        }
                        Err(e) => {
                            self.webdav_status = None;
                            self.webdav_error = Some(format!("Remote backup is invalid: {e}"));
                            self.push_local_toast(
                                NoticeKind::Error,
                                format!("Remote backup is invalid: {e}"),
                            );
                        }
                    }
                }
                Ok(RemoteBackupPayload::Unit) => {}
                Err(e) => {
                    self.webdav_status = None;
                    self.webdav_error = Some(e.clone());
                    self.push_local_toast(
                        NoticeKind::Error,
                        format!("WebDAV download failed: {e}"),
                    );
                }
            },
        }
    }

    pub(super) fn prepare_pending_restore(
        &mut self,
        text: String,
        source: String,
        summary: bifrost_core::BackupSummary,
    ) {
        let mode = if self.backup_mode_idx == 1 {
            bifrost_core::RestoreMode::Replace
        } else {
            bifrost_core::RestoreMode::Merge
        };
        self.restore_pending = Some(PendingRestore {
            text,
            source,
            mode,
            summary,
        });
        self.restore_error = None;
        self.dialog = Dialog::ConfirmRestore;
    }

    pub fn local_backup_to_path(&mut self, path_str: Option<&str>) {
        let raw = path_str
            .map(str::to_string)
            .unwrap_or_else(|| self.backup_path.text.trim().to_string());
        let raw = raw.trim().to_string();
        if raw.is_empty() {
            self.backup_error = Some("Choose a backup file path first.".into());
            return;
        }
        if self.demo {
            let summary = format!(
                "{} profiles · {} subscriptions",
                self.snapshot.profiles.len(),
                self.snapshot.subscriptions.len()
            );
            self.backup_error = None;
            self.backup_status = Some(format!("Saved backup to {raw} (demo) · {summary}"));
            self.push_local_toast(
                NoticeKind::Success,
                "Backup saved (demo — nothing written to disk)",
            );
            return;
        }
        let Some(backend) = &self.backend else {
            self.backup_error = Some("Backend unavailable".into());
            return;
        };
        let backend = backend.clone();
        let password = self.backup_pass.text.clone();
        self.local_job(move || {
            let data = bifrost_core::vault::encode_portable(&backend.backup_json()?, &password)?;
            bifrost_core::backup::write_private_file(Path::new(&raw), &data)?;
            Ok(BackupResult::Saved(format!("Backup saved to {raw}")))
        });
    }

    pub fn set_protection(&mut self) {
        let enabled = !self.state_protected;
        if self.demo {
            self.state_protected = enabled;
            return;
        }
        let Some(backend) = self.backend.clone() else {
            return;
        };
        self.local_job(move || {
            backend.protect_state(enabled)?;
            Ok(BackupResult::Protected(enabled))
        });
    }

    fn local_job(&mut self, work: impl FnOnce() -> Result<BackupResult, String> + Send + 'static) {
        if self.local_backup_busy || self.remote_job.is_some() {
            return;
        }
        let Some(handle) = self.app_handle.clone() else {
            return;
        };
        self.local_backup_busy = true;
        self.backup_error = None;
        self.backup_status = Some("Working…".to_string());
        std::thread::spawn(move || {
            let result = work();
            handle.update(move |s, _| {
                s.local_backup_busy = false;
                s.backup_status = None;
                let message = match result {
                    Ok(BackupResult::Saved(message)) => message,
                    Ok(BackupResult::Protected(enabled)) => {
                        s.state_protected = enabled;
                        if enabled {
                            "Saved data encrypted with your system keyring"
                        } else {
                            "Saved data encryption disabled"
                        }
                        .to_owned()
                    }
                    Ok(BackupResult::Review(text, source, summary)) => {
                        if s.dialog == Dialog::Backup {
                            s.prepare_pending_restore(text, source, summary);
                        }
                        return;
                    }
                    Err(e) => {
                        s.backup_error = Some(e.clone());
                        s.push_local_toast(NoticeKind::Error, e);
                        return;
                    }
                };
                s.backup_status = Some(message.clone());
                s.push_local_toast(NoticeKind::Success, message);
            });
        });
    }

    pub fn pick_backup_save_file(&mut self, tx: &mut Tx) {
        if self.demo {
            self.push_local_toast(
                NoticeKind::Info,
                "Enter a path and press Save backup (demo)",
            );
            return;
        }
        let options = rune::FileDialogOptions {
            title: "Save Bifrost backup".into(),
            file_name: Some("bifrost-backup.json".into()),
            ..Default::default()
        }
        .filter("Bifrost backup", &["json"]);
        tx.save_file(options, |s: &mut State, result, _tx| match result {
            Ok(Some(path)) => {
                s.backup_path = TextEdit::new(path.to_string_lossy().to_string());
                s.backup_error = None;
                s.backup_status = None;
            }
            Ok(None) => {}
            Err(e) => s.push_local_toast(
                NoticeKind::Warning,
                format!("Could not open save dialog: {e}"),
            ),
        });
    }

    pub fn load_restore_from_path(&mut self) -> bool {
        let raw = self.restore_path.text.trim().to_string();
        if raw.is_empty() {
            self.backup_error = Some("Choose a backup file path first.".into());
            return false;
        }
        let password = self.backup_pass.text.clone();
        let read = move || {
            let file = bifrost_core::read_backup_file(Path::new(&raw))?;
            let text = bifrost_core::vault::decode_portable(file, &password)?;
            let (_, summary) = bifrost_core::parse_backup(&text)?;
            Ok(BackupResult::Review(text, raw, summary))
        };
        if self.demo {
            return match read() {
                Ok(BackupResult::Review(text, source, summary)) => {
                    self.prepare_pending_restore(text, source, summary);
                    true
                }
                Err(e) => {
                    self.backup_error = Some(e);
                    false
                }
                _ => false,
            };
        }
        self.local_job(read);
        true
    }

    pub fn pick_restore_file(&mut self, tx: &mut Tx) {
        if self.demo {
            self.push_local_toast(
                NoticeKind::Info,
                "Enter a backup path and press Review restore (demo)",
            );
            return;
        }
        let options = rune::FileDialogOptions {
            title: "Restore from backup".into(),
            confirm_label: Some("Open".into()),
            ..Default::default()
        }
        .filter("Bifrost backup", &["json"]);
        tx.open_file(options, |s: &mut State, result, _tx| match result {
            Ok(Some(path)) => {
                s.restore_path = TextEdit::new(path.to_string_lossy().to_string());
                s.backup_error = None;
                s.backup_status = None;
            }
            Ok(None) => {}
            Err(e) => s.push_local_toast(
                NoticeKind::Warning,
                format!("Could not open file picker: {e}"),
            ),
        });
    }

    pub fn confirm_restore(&mut self) {
        let Some(pending) = self.restore_pending.take() else {
            self.end_dialog();
            return;
        };
        self.end_dialog();
        if self.demo {
            match bifrost_core::parse_backup(&pending.text) {
                Ok((incoming, _)) => {
                    let mut current = bifrost_core::PersistedState {
                        version: 1,
                        subscriptions: self.snapshot.subscriptions.clone(),
                        profiles: self.snapshot.profiles.clone(),
                        settings: self.snapshot.settings.clone(),
                        active_id: self.snapshot.active_id.clone(),
                        selected_id: self.snapshot.selected_id.clone(),
                        policy_groups: self.snapshot.policy_groups.clone(),
                        stats: self.snapshot.stats.clone(),
                    };
                    let summary = bifrost_core::apply_restore(&mut current, incoming, pending.mode);
                    self.snapshot.subscriptions = current.subscriptions;
                    self.snapshot.profiles = current.profiles;
                    self.snapshot.settings = current.settings;
                    self.snapshot.policy_groups = current.policy_groups;
                    self.snapshot.stats = current.stats;
                    self.snapshot.active_id = current.active_id;
                    self.snapshot.selected_id = current.selected_id;
                    if pending.mode == bifrost_core::RestoreMode::Replace {
                        self.snapshot.engine = EngineStatus::Stopped;
                        self.snapshot.traffic = Traffic::default();
                        self.snapshot.delays.clear();
                        self.snapshot.speeds.clear();
                        self.snapshot.udp_delays.clear();
                        self.snapshot.profile_speeds.clear();
                        self.snapshot.ip_info.clear();
                    }
                    self.bump_demo();
                    self.restore_error = None;
                    self.backup_status = Some(summary.message());
                    self.push_local_toast(NoticeKind::Success, summary.message());
                }
                Err(e) => {
                    self.restore_error = Some(e.clone());
                    self.push_local_toast(NoticeKind::Error, e);
                }
            }
        } else if let Some(b) = &self.backend {
            match b.restore_backup_text(&pending.text, pending.mode) {
                Ok(summary) => {
                    self.restore_error = None;
                    self.backup_status = Some(summary.message());
                    self.push_local_toast(NoticeKind::Success, summary.message());
                }
                Err(e) => {
                    self.restore_error = Some(e.clone());
                    self.push_local_toast(NoticeKind::Error, format!("Restore failed: {e}"));
                }
            }
        }
    }

    pub fn cancel_restore(&mut self) {
        self.restore_pending = None;
        self.restore_error = None;
        self.end_dialog();
    }

    pub fn open_confirm_reset(&mut self) {
        self.dialog = Dialog::ConfirmReset;
        self.menu = None;
    }

    pub fn confirm_reset(&mut self) {
        self.end_dialog();
        if self.demo {
            let cores = self.snapshot.cores.clone();
            self.snapshot.subscriptions.clear();
            self.snapshot.profiles.clear();
            self.snapshot.policy_groups.clear();
            self.snapshot.settings = Settings::default();
            self.snapshot.active_id = None;
            self.snapshot.selected_id = None;
            self.snapshot.engine = EngineStatus::Stopped;
            self.snapshot.traffic = Traffic::default();
            self.snapshot.delays.clear();
            self.snapshot.speeds.clear();
            self.snapshot.udp_delays.clear();
            self.snapshot.stats.clear();
            self.snapshot.profile_speeds.clear();
            self.snapshot.ip_info.clear();
            self.snapshot.cores = cores;
            self.multi_selected.clear();
            self.batch_mode = false;
            self.group = GroupFilter::All;
            self.page = Page::Connections;
            self.bump_demo();
            self.push_local_toast(NoticeKind::Success, "Configuration reset to defaults");
        } else if let Some(b) = &self.backend {
            b.reset_configuration();
            self.multi_selected.clear();
            self.batch_mode = false;
            self.group = GroupFilter::All;
            self.page = Page::Connections;
            self.push_local_toast(NoticeKind::Success, "Configuration reset to defaults");
        }
    }
}

enum BackupResult {
    Saved(String),
    Protected(bool),
    Review(String, String, bifrost_core::BackupSummary),
}
