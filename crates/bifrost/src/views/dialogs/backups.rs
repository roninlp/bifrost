use super::*;

// ---------------------------------------------------------------------------
// Backup & restore (local + WebDAV)
// ---------------------------------------------------------------------------

pub(super) fn backup_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let busy = state.remote_job.is_some() || state.local_backup_busy;
    let restoring = state.form_page == 1;
    let remote = state.backup_remote;
    let mut body = col().w_full().gap(16.0);
    let mut footer = row().w_full().gap(10.0).items_center();
    let (error, status) = if state.form_page == 2 || (remote && state.form_page < 2) {
        (&state.webdav_error, &state.webdav_status)
    } else {
        (&state.backup_error, &state.backup_status)
    };
    let message = if busy {
        detail_line(k, "Working…")
    } else if let Some(e) = error {
        error_line(k, e)
    } else if let Some(message) = status {
        text(message.clone())
            .font(theme::sans(12.0, 480.0))
            .color(k.c.success.fg)
            .w_full()
            .wrap()
            .wrap_anywhere()
            .max_lines(2)
            .help(message.clone())
            .key("backup-status")
    } else {
        el()
    };
    footer = footer.child(el().grow(1.0).min_w(0.0).child(message));
    if state.form_page == 2 {
        body = body
            .child(detail_line(
                k,
                "Use HTTPS without redirects. Remote backups exclude your WebDAV account.",
            ))
            .children(vec![
                form_field_wide(
                    k,
                    "WebDAV URL",
                    None,
                    TextInput::new(&state.webdav_url)
                        .width(None)
                        .placeholder("https://dav.example.net/remote.php/dav/files/user")
                        .label("WebDAV URL")
                        .leading_icon(&ic::GLOBE)
                        .on_edit(|s: &mut State| &mut s.webdav_url)
                        .build(k)
                        .key("webdav-url"),
                ),
                row()
                    .w_full()
                    .gap(10.0)
                    .items_start()
                    .child(
                        el().grow(1.0).min_w(0.0).child(form_field_wide(
                            k,
                            "Username",
                            None,
                            TextInput::new(&state.webdav_user)
                                .width(None)
                                .placeholder("Optional (anonymous)")
                                .label("WebDAV username")
                                .on_edit(|s: &mut State| &mut s.webdav_user)
                                .build(k)
                                .key("webdav-user"),
                        )),
                    )
                    .child(
                        el().grow(1.0).min_w(0.0).child(form_field_wide(
                            k,
                            "Password",
                            None,
                            TextInput::new(&state.webdav_pass)
                                .width(None)
                                .secure()
                                .placeholder("Never shown in logs")
                                .label("WebDAV password")
                                .on_edit(|s: &mut State| &mut s.webdav_pass)
                                .build(k)
                                .key("webdav-pass"),
                        )),
                    ),
                form_field_wide(
                    k,
                    "Directory",
                    None,
                    TextInput::new(&state.webdav_dir)
                        .width(None)
                        .placeholder("bifrost_backup")
                        .label("WebDAV directory")
                        .invalid(state.webdav_error.is_some())
                        .on_edit(|s: &mut State| &mut s.webdav_dir)
                        .build(k)
                        .key("webdav-dir"),
                ),
            ]);
        footer = footer
            .child(
                Button::new("Test connection")
                    .disabled(busy)
                    .on_press(|s: &mut State| s.webdav_check())
                    .build(k)
                    .key("webdav-check"),
            )
            .child(
                Button::new("Save WebDAV")
                    .variant(ButtonVariant::Submit)
                    .disabled(busy)
                    .on_press(|s: &mut State| {
                        s.save_webdav_settings();
                    })
                    .build(k)
                    .key("webdav-save"),
            );
    } else if state.form_page == 3 {
        body = body.child(section(k,"On this device",vec![
            detail_line(k, if state.state_protected {
                "Your profiles, subscriptions and settings are encrypted with the system keyring. Make a portable backup before moving computers or resetting the keyring."
            } else {
                "Your saved profiles, subscriptions and settings are readable on disk. Encrypt them using this device’s system keyring."
            }),
        ])).child(settings_section_divider(k))
            .child(section(k,"Portable backups",vec![detail_line(k,"Local encryption does not protect exported files. Enter a password when backing up to encrypt a file or WebDAV backup.")]));
        footer = footer.child(
            Button::new(if state.state_protected {
                "Disable local encryption"
            } else {
                "Encrypt saved data"
            })
            .variant(ButtonVariant::Submit)
            .disabled(busy)
            .on_press(|s: &mut State| s.set_protection())
            .build(k)
            .key("backup-vault"),
        );
    } else {
        body = body.child(
            row()
                .w_full()
                .gap(12.0)
                .items_center()
                .child(
                    text(if restoring { "Restore from" } else { "Save to" })
                        .font(theme::sans(13., 540.))
                        .color(k.c.text_base)
                        .grow(1.0),
                )
                .child(
                    SegmentedControl::new(&["Local file", "WebDAV"], Some(usize::from(remote)))
                        .key("backup-location")
                        .width(Some(230.0))
                        .aria_disabled(busy)
                        .on_pick(|s: &mut State, i, _: &mut Tx| {
                            s.clear_backup_feedback();
                            s.backup_remote = i == 1;
                        })
                        .build(k),
                ),
        );
        if remote {
            let has_server = !state.webdav_url.text.trim().is_empty();
            body = body.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .items_center()
                    .child(
                        text(if has_server {
                            theme::url_host(&state.webdav_url.text)
                        } else {
                            "No WebDAV server configured".to_string()
                        })
                        .font(theme::sans(12.0, 480.))
                        .color(k.c.text_muted)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                    )
                    .child(
                        Button::new("Configure…")
                            .disabled(busy)
                            .on_press(|s: &mut State| {
                                s.clear_backup_feedback();
                                s.form_page = 2;
                            })
                            .build(k)
                            .key("backup-webdav-config"),
                    ),
            );
        } else {
            body = body.child(
                row()
                    .w_full()
                    .gap(10.0)
                    .items_center()
                    .child(
                        el().grow(1.0).min_w(0.0).child(
                            TextInput::new(if restoring {
                                &state.restore_path
                            } else {
                                &state.backup_path
                            })
                            .width(None)
                            .label("Backup file path")
                            .placeholder(if restoring {
                                "Choose a backup to restore"
                            } else {
                                "Backup file path"
                            })
                            .on_edit(move |s: &mut State| {
                                if restoring {
                                    &mut s.restore_path
                                } else {
                                    &mut s.backup_path
                                }
                            })
                            .build(k)
                            .key(if restoring {
                                "restore-path"
                            } else {
                                "backup-path"
                            }),
                        ),
                    )
                    .child(
                        Button::new("Browse…")
                            .disabled(busy)
                            .on_press(move |s: &mut State, tx: &mut Tx| {
                                if restoring {
                                    s.pick_restore_file(tx)
                                } else {
                                    s.pick_backup_save_file(tx)
                                }
                            })
                            .build(k)
                            .key(if restoring {
                                "backup-choose-restore"
                            } else {
                                "backup-choose-save"
                            }),
                    ),
            );
        }
        body = body.child(form_field_wide(
            k,
            "Backup password",
            None,
            TextInput::new(&state.backup_pass)
                .width(None)
                .secure()
                .placeholder(if restoring {
                    "Only for encrypted backups"
                } else {
                    "Optional · at least 12 characters"
                })
                .label("Backup password")
                .on_edit(|s: &mut State| &mut s.backup_pass)
                .build(k)
                .key("backup-password"),
        ));
        if restoring {
            body = body.child(form_field_wide(k,"Restore mode", None,
                SegmentedControl::new(&["Merge","Replace"],Some(state.backup_mode_idx))
                    .key("backup-mode").width(None)
                    .on_pick(|s:&mut State,i,_:&mut Tx| s.set_backup_mode(i)).build(k)))
                .child(detail_line(k, if state.backup_mode_idx==0 {
                    "Add missing entries and keep your settings. You’ll review changes before restoring."
                } else {
                    "Replace profiles and settings. Local core paths, proxy script, updates and WebDAV settings stay unchanged."
                }));
        } else {
            body = body.child(detail_line(k,if remote {
                "Includes profiles, subscriptions and settings. Your WebDAV account stays on this device."
            } else {"Includes profiles, subscriptions, settings and saved credentials."}))
            .child(detail_line(k,if state.backup_pass.text.is_empty() {
                "Without a password, anyone with the backup can read your credentials."
            } else {"Keep this password safe. You’ll need it to restore the backup."}));
        }
        let (label, key) = match (restoring, remote) {
            (false, false) => ("Save backup", "backup-save-local"),
            (true, false) => ("Review restore", "backup-review-restore"),
            (false, true) => ("Upload backup", "webdav-upload"),
            (true, true) => ("Review restore", "webdav-download"),
        };
        footer = footer.child(
            Button::new(label)
                .variant(ButtonVariant::Submit)
                .disabled(
                    busy || (remote && state.webdav_url.text.trim().is_empty())
                        || (!remote && restoring && state.restore_path.text.trim().is_empty()),
                )
                .on_press(move |s: &mut State| match (restoring, remote) {
                    (false, false) => s.local_backup_to_path(None),
                    (true, false) => {
                        s.load_restore_from_path();
                    }
                    (false, true) => s.webdav_upload_backup(),
                    (true, true) => s.webdav_download_restore(),
                })
                .build(k)
                .key(key),
        );
    }
    Dialog::new("dlg-backup", "Backup & restore")
        .content_key("dlg-backup")
        .open(true)
        .width(600.)
        .height(502.)
        .body_padded(true)
        .body_scrollable(false)
        .child(form_pages(
            state,
            k,
            "backup-pages",
            &["Back up", "Restore", "WebDAV", "Encryption"],
            body,
        ))
        .footer(footer)
        .on_close(|s: &mut State| s.close_dialog())
        .build(k, layer);
}

pub(super) fn confirm_restore_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let Some(pending) = &state.restore_pending else {
        return;
    };
    let replace = pending.mode == bifrost_core::RestoreMode::Replace;
    let question = if replace {
        "Replace local profiles and settings with this backup?"
    } else {
        "Merge this backup into the current configuration?"
    };
    let caption = if replace {
        format!(
            "Source: {}. This backup contains {}. The proxy stops before restore. Your local core paths, update preferences and WebDAV account stay in place.",
            pending.source,
            pending.summary.describe()
        )
    } else {
        format!(
            "Source: {}. The backup contains {}. Missing entries are added; existing profiles, subscriptions, groups and settings are kept.",
            pending.source,
            pending.summary.describe()
        )
    };
    let mut body = col()
        .w_full()
        .gap(8.0)
        .child(
            text(question)
                .font(theme::sans(13.5, 560.0))
                .color(k.c.text_base)
                .w_full()
                .wrap(),
        )
        .child(
            text(caption)
                .font(theme::sans(12.0, 440.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
        )
        .child(
            text(format!("Mode: {}", pending.mode.label()))
                .font(theme::mono(11.0, 500.0))
                .color(k.c.text_muted),
        );
    if let Some(err) = &state.restore_error {
        body = body.child(error_line(k, err));
    }
    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(el().grow(1.0).min_w(0.0))
        .child(
            Button::new("Cancel")
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Regular)
                .on_press(|s: &mut State| s.cancel_restore())
                .build(k)
                .key("confirm-restore-cancel"),
        )
        .child(
            Button::new(if replace {
                "Replace configuration"
            } else {
                "Merge backup"
            })
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Regular)
            .on_press(|s: &mut State| s.confirm_restore())
            .build(k)
            .key("confirm-restore"),
        );

    Dialog::alert("dlg-confirm-restore", "Confirm restore")
        .content_key("dlg-confirm-restore")
        .open(true)
        .fit()
        .width(470.0)
        .body_padded(true)
        .click_outside(false)
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| s.cancel_restore())
        .build(k, layer);
}

pub(super) fn confirm_reset_dialog(_state: &State, k: &Kit, layer: &mut Vec<El>) {
    confirm_shell(
        k,
        layer,
        "Reset configuration?",
        "Remove every subscription, connection, policy group and setting?".to_string(),
        "This resets Bifrost to a fresh configuration and stops the running proxy. Local backup files and logs are kept; export a backup first if you may want the data back.".to_string(),
        "Reset configuration",
        "confirm-reset",
        |s| s.confirm_reset(),
    );
}
