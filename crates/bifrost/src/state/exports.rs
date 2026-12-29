use super::*;

impl State {
    pub fn open_share_profile(&mut self, id: &str) {
        let Some(p) = self.snapshot.profile(id).cloned() else {
            return;
        };
        let link = if self.demo {
            demo_link_for(&p).unwrap_or_default()
        } else {
            p.raw_link
                .clone()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| bifrost_core::profile_to_link(&p))
                .or_else(|| self.backend.as_ref().and_then(|b| b.copy_link(id)))
                .unwrap_or_default()
        };
        let title = format!("Share “{}”", p.display_name());
        self.set_share(
            title,
            "Connection share link".to_string(),
            link,
            Some(id.to_string()),
            None,
        );
        self.dialog = Dialog::Share;
        self.menu = None;
    }

    /// Open the share modal (QR + link) for a subscription URL.
    pub fn open_share_subscription(&mut self, id: &str) {
        let Some(sub) = self.snapshot.subscriptions.iter().find(|s| s.id == id).cloned() else {
            return;
        };
        let link = if sub.is_remote() {
            sub.all_urls().into_iter().next().unwrap_or_default()
        } else {
            String::new()
        };
        let error = if sub.is_remote() && link.trim().is_empty() {
            Some("This subscription has no URL".to_string())
        } else if !sub.is_remote() {
            Some(
                "Local groups have no subscription URL — share a connection or copy the group links instead."
                    .to_string(),
            )
        } else {
            None
        };
        self.set_share(
            format!("Share “{}”", sub.name),
            if !sub.is_remote() {
                "Local group".to_string()
            } else if sub.all_urls().len() > 1 {
                format!(
                    "Subscription link · {} URLs (showing the first)",
                    sub.all_urls().len()
                )
            } else {
                "Subscription link".to_string()
            },
            link,
            None,
            error,
        );
        self.dialog = Dialog::Share;
        self.menu = None;
    }

    pub fn copy_share_link(&mut self, tx: &mut Tx, base64: bool) {
        let text = if base64 {
            if self.share_link.trim().is_empty() {
                String::new()
            } else {
                bifrost_core::base64_encode_text(&self.share_link)
            }
        } else {
            self.share_link.clone()
        };
        if text.trim().is_empty() {
            self.push_local_toast(NoticeKind::Warning, "No share link to copy");
            return;
        }
        tx.copy(text);
        tx.announce("Share link copied", rune::LiveRegion::Polite);
        self.push_local_toast(
            NoticeKind::Success,
            if base64 {
                "Copied Base64 share link to clipboard"
            } else {
                "Copied share link to clipboard"
            },
        );
    }

    /// Export text for the currently selected format/scope (no clipboard side effects).
    pub fn export_text(&self) -> Result<String, String> {
        let draft = &self.export_draft;
        let profiles: Vec<&Profile> = draft
            .ids
            .iter()
            .filter_map(|id| self.snapshot.profile(id))
            .collect();
        match draft.format_idx {
            0 => Ok(bifrost_core::export_profile_links_text(profiles, false)),
            1 => Ok(bifrost_core::export_profile_links_text(profiles, true)),
            2 => Ok(bifrost_core::export_inner_uris(profiles)),
            _ => {
                let Some(id) = draft.single_profile.as_deref() else {
                    return Err(
                        "Full client config export is available for a single connection"
                            .to_string(),
                    );
                };
                self.build_full_config_text(id)
            }
        }
    }

    pub(super) fn refresh_export_preview(&mut self) {
        match self.export_text() {
            Ok(text) => {
                self.export_draft.preview = text;
                self.export_draft.error = None;
            }
            Err(e) => {
                self.export_draft.preview.clear();
                self.export_draft.error = Some(e);
            }
        }
    }

    pub(super) fn default_export_path(&self, format_idx: usize) -> String {
        let ext = if format_idx == 3 { "json" } else { "txt" };
        let stamp = now_unix();
        self.config_dir
            .join("exports")
            .join(format!("bifrost-export-{stamp}.{ext}"))
            .to_string_lossy()
            .to_string()
    }

    /// Open the export modal for a set of connection ids.
    pub fn open_export(
        &mut self,
        ids: Vec<String>,
        title: impl Into<String>,
        default_format: usize,
    ) {
        let existing: Vec<String> = ids
            .iter()
            .filter(|id| self.snapshot.profile(id).is_some())
            .cloned()
            .collect();
        let single = if existing.len() == 1 {
            Some(existing[0].clone())
        } else {
            None
        };
        let format_idx = default_format.min(3);
        self.export_draft = ExportDraft {
            title: title.into(),
            ids: existing,
            single_profile: single,
            format_idx,
            preview: String::new(),
            path: TextEdit::new(self.default_export_path(format_idx)),
            error: None,
        };
        self.refresh_export_preview();
        self.dialog = Dialog::Export;
        self.menu = None;
    }

    pub fn open_export_profile(&mut self, id: &str) {
        if let Some(p) = self.snapshot.profile(id).cloned() {
            self.open_export(vec![id.to_string()], format!("Export “{}”", p.display_name()), 0);
        }
    }

    pub fn open_export_all(&mut self) {
        let ids: Vec<String> = self
            .snapshot
            .profiles
            .iter()
            .map(|p| p.id.clone())
            .collect();
        self.open_export(ids, "Export all connections", 0);
    }

    pub fn open_export_group(&mut self, sub_id: &str) {
        let name = self
            .snapshot
            .subscriptions
            .iter()
            .find(|s| s.id == sub_id)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "group".to_string());
        let ids: Vec<String> = self
            .snapshot
            .profiles
            .iter()
            .filter(|p| p.sub_id.as_deref() == Some(sub_id))
            .map(|p| p.id.clone())
            .collect();
        self.open_export(ids, format!("Export “{name}”"), 0);
    }

    pub fn open_export_selected(&mut self) {
        let ids = self.batch_ids();
        if ids.is_empty() {
            self.push_local_toast(NoticeKind::Info, "Select at least one connection first");
            return;
        }
        self.open_export(ids, "Export selected connections", 0);
    }

    pub fn set_export_format(&mut self, idx: usize) {
        self.export_draft.format_idx = idx.min(3);
        if self.export_draft.path.text.trim().is_empty() {
            let path = self.default_export_path(self.export_draft.format_idx);
            self.export_draft.path = TextEdit::new(path);
        }
        self.refresh_export_preview();
    }

    pub fn copy_export_text(&mut self, tx: &mut Tx) {
        self.refresh_export_preview();
        if let Some(err) = self.export_draft.error.clone() {
            self.push_local_toast(NoticeKind::Error, err);
            return;
        }
        let text = self.export_draft.preview.clone();
        if text.trim().is_empty() {
            self.push_local_toast(
                NoticeKind::Warning,
                "Nothing exportable for this selection and format",
            );
            return;
        }
        let is_full = self.export_draft.format_idx == 3;
        tx.copy(text);
        tx.announce("Export copied", rune::LiveRegion::Polite);
        self.push_local_toast(
            NoticeKind::Success,
            if is_full {
                "Full client config copied to clipboard".to_string()
            } else {
                "Export copied to clipboard".to_string()
            },
        );
    }

    pub fn export_to_file(&mut self) {
        self.refresh_export_preview();
        if let Some(err) = self.export_draft.error.clone() {
            self.push_local_toast(NoticeKind::Error, err);
            return;
        }
        let raw_path = self.export_draft.path.text.trim().to_owned();
        if raw_path.is_empty() {
            self.export_draft.error = Some("Choose a destination file path.".into());
            return;
        }
        let text = self.export_draft.preview.clone();
        if text.trim().is_empty() {
            self.export_draft.error = Some("Nothing exportable for this selection".into());
            return;
        }
        if self.demo {
            self.export_draft.error = None;
            self.push_local_toast(
                NoticeKind::Success,
                format!("Exported to {raw_path} (demo)"),
            );
            return;
        }
        let path = Path::new(&raw_path);
        let result: Result<(), String> = if self.export_draft.format_idx == 3 {
            if let Some(id) = self.export_draft.single_profile.clone() {
                if let Some(backend) = &self.backend {
                    backend.export_full_config_to_file(&id, path)
                } else {
                    bifrost_core::write_private_file(path, &format!("{text}\n"))
                }
            } else {
                Err("Full client config export needs one connection".to_string())
            }
        } else {
            bifrost_core::write_private_file(path, &format!("{text}\n"))
        };
        match result {
            Ok(()) => {
                self.export_draft.error = None;
                self.push_local_toast(
                    NoticeKind::Success,
                    format!("Exported to {raw_path}"),
                );
            }
            Err(e) => {
                self.export_draft.error = Some(e.clone());
                self.push_local_toast(NoticeKind::Error, e);
            }
        }
    }

    pub fn pick_export_file(&mut self, tx: &mut Tx) {
        if self.demo {
            self.push_local_toast(NoticeKind::Info, "Choose a path and press Export to file");
            return;
        }
        let current = self.export_draft.path.text.trim().to_owned();
        let file_name = Path::new(&current)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| {
                if self.export_draft.format_idx == 3 {
                    "bifrost-config.json".to_string()
                } else {
                    "bifrost-export.txt".to_string()
                }
            });
        let options = rune::FileDialogOptions {
            title: "Export to file".into(),
            file_name: Some(file_name),
            ..Default::default()
        }
        .filter(
            if self.export_draft.format_idx == 3 {
                "JSON"
            } else {
                "Text"
            },
            &[if self.export_draft.format_idx == 3 {
                "json"
            } else {
                "txt"
            }],
        );
        tx.save_file(options, |s: &mut State, result, _tx| match result {
            Ok(Some(path)) => {
                s.export_draft.path =
                    TextEdit::new(path.to_string_lossy().to_string());
                s.export_to_file();
            }
            Ok(None) => {}
            Err(e) => s.push_local_toast(
                NoticeKind::Warning,
                format!("Could not open save dialog: {e}"),
            ),
        });
    }
}
