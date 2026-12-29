use super::*;

// ---------------------------------------------------------------------------
// Backup & restore (local + WebDAV)
// ---------------------------------------------------------------------------

pub(super) fn backup_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let mode_labels = ["Merge (keep current)", "Replace"];
    let busy = state.remote_job.is_some() || state.local_backup_busy;
    let mut body = col().w_full().gap(14.0);

    body=body.child(section(k,"Data protection",vec![
        Button::new(if state.state_protected {"Disable local encryption"} else {"Encrypt saved data with system keyring"})
            .control_size(ControlSize::Small).disabled(busy)
            .on_press(|s:&mut State|s.set_protection()).build(k).key("backup-vault"),
        text(if state.state_protected {"Saved profiles, subscriptions and settings are encrypted. Make a portable backup before changing computers."}
            else {"Saved data is unencrypted. Use your system keyring to protect it on this device."})
            .font(theme::sans(11.5,440.0)).color(k.c.text_muted).w_full().wrap(),
        form_field_wide(k,"Password for local and WebDAV backups", None,
            TextInput::new(&state.backup_pass).width(None).secure()
                .placeholder("Optional · at least 12 characters").label("Backup password")
                .on_edit(|s:&mut State| &mut s.backup_pass).build(k).key("backup-password")),
        text(if state.backup_pass.text.is_empty() {"Without a password, backups contain readable credentials."}
            else {"Use this password again to restore. A lost password cannot be recovered."})
            .font(theme::sans(11.5,440.0)).color(k.c.text_muted).w_full().wrap(),
    ]));

    // ---- Local backup & restore -----------------------------------------
    let mut local = vec![
        text("LOCAL BACKUP FILE")
            .font(theme::caps(10.0))
            .color(k.c.text_faint),
        text("Local backups include profiles, subscriptions, settings and passwords. Keep your backup private.")
            .font(theme::sans(11.5, 440.0))
            .color(k.c.text_muted)
            .w_full()
            .wrap(),
        form_field_wide(
            k,
            "Backup file path",
            None,
            TextInput::new(&state.backup_path)
                .width(None)
                .placeholder("Path to a .json backup file")
                .label("Backup file path")
                .on_edit(|s: &mut State| &mut s.backup_path)
                .build(k)
                .key("backup-path"),
        ),
        row()
            .w_full()
            .gap(6.0)
            .items_center()
            .flex_wrap()
            .child(
                Button::new("Choose save file…").disabled(busy)
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut State, tx: &mut Tx| s.pick_backup_save_file(tx))
                    .build(k)
                    .key("backup-choose-save"),
            )
            .child(
                Button::new("Save backup").disabled(busy)
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .leading_with(|c| icon(&ic::DOWNLOAD, 11.5).color(c))
                    .on_press(|s: &mut State| s.local_backup_to_path(None))
                    .build(k)
                    .key("backup-save-local"),
            )
            .child(
                Button::new("Choose restore file…").disabled(busy)
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut State, tx: &mut Tx| s.pick_restore_file(tx))
                    .build(k)
                    .key("backup-choose-restore"),
            )
            .child(
                Button::new("Review restore").disabled(busy)
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut State| {
                        s.load_restore_from_path();
                    })
                    .build(k)
                    .key("backup-review-restore"),
            ),
        form_field(
            k,
            "Restore mode",
            None,
            col()
                .gap(4.0)
                .child(
                    SegmentedControl::new(&mode_labels, Some(state.backup_mode_idx))
                        .key("backup-mode")
                        .width(Some(440.0))
                        .on_pick(|s: &mut State, i: usize, _tx: &mut Tx| s.set_backup_mode(i))
                        .build(k),
                )
                .child(
                    text("Merge adds missing entries and keeps your settings. Replace restores the backup while keeping your core paths, update preferences and WebDAV account.")
                        .font(theme::sans(11.0, 440.0))
                        .color(k.c.text_muted)
                        .w_full()
                        .wrap(),
                ),
        ),
    ];
    if let Some(err) = &state.backup_error {
        local.push(error_line(k, err));
    }
    if let Some(status) = &state.backup_status {
        local.push(
            text(status.clone())
                .font(theme::sans(11.5, 450.0))
                .color(k.c.success.fg)
                .w_full()
                .wrap()
                .key("backup-status"),
        );
    }
    body = body.child(section(k, "Local backup & restore", local));
    body = body.child(settings_section_divider(k));

    // ---- WebDAV ----------------------------------------------------------
    let mut webdav_children = vec![
        text("REMOTE BACKUP · WEBDAV")
            .font(theme::caps(10.0))
            .color(k.c.text_faint),
        text("Use an HTTPS address without redirects. The remote backup includes profile and subscription secrets but excludes your WebDAV account.")
            .font(theme::sans(11.5, 440.0))
            .color(k.c.text_muted)
            .w_full()
            .wrap(),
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
        row().w_full().gap(10.0).items_start()
            .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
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
            )))
            .child(el().grow(1.0).min_w(0.0).child(form_field_wide(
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
            ))),
        form_field(
            k,
            "Directory",
            state.webdav_error.clone(),
            TextInput::new(&state.webdav_dir)
                .width(Some(280.0))
                .placeholder("bifrost_backup")
                .label("WebDAV directory")
                .invalid(state.webdav_error.is_some())
                .on_edit(|s: &mut State| &mut s.webdav_dir)
                .build(k)
                .key("webdav-dir"),
        ),
        row().w_full().gap(6.0).items_center().flex_wrap()
            .child(
                Button::new("Save WebDAV")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .disabled(busy)
                    .on_press(|s: &mut State| {
                        s.save_webdav_settings();
                    })
                    .build(k)
                    .key("webdav-save"),
            )
            .child(
                Button::new("Check connection")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .disabled(busy)
                    .on_press(|s: &mut State| s.webdav_check())
                    .build(k)
                    .key("webdav-check"),
            )
            .child(
                Button::new("Upload backup")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .leading_with(|c| icon(&ic::ARROW_UP, 11.5).color(c))
                    .disabled(busy)
                    .help(format!("PUT {}", bifrost_core::WEBDAV_FILE_NAME))
                    .on_press(|s: &mut State| s.webdav_upload_backup())
                    .build(k)
                    .key("webdav-upload"),
            )
            .child(
                Button::new("Download & restore")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .leading_with(|c| icon(&ic::ARROW_DOWN, 11.5).color(c))
                    .disabled(busy)
                    .help("Download the remote backup, validate it and ask before restoring")
                    .on_press(|s: &mut State| s.webdav_download_restore())
                    .build(k)
                    .key("webdav-download"),
            ),
    ];
    if busy {
        webdav_children.push(
            text("Working…")
                .font(theme::sans(11.5, 450.0))
                .color(k.c.text_muted)
                .key("webdav-busy"),
        );
    }
    if let Some(err) = &state.webdav_error {
        webdav_children.push(error_line(k, err));
    }
    if let Some(status) = &state.webdav_status {
        webdav_children.push(
            text(status.clone())
                .font(theme::sans(11.5, 450.0))
                .color(k.c.success.fg)
                .w_full()
                .wrap()
                .key("webdav-status"),
        );
    }
    body = body.child(section(k, "WebDAV remote backup", webdav_children));

    let footer = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(
            text("Restore always validates the file and asks for confirmation first.")
                .font(theme::sans(11.0, 440.0))
                .color(k.c.text_faint)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            primary_button(k, "Close")
                .key("backup-close")
                .on_press(|s: &mut State| s.close_dialog()),
        );

    Dialog::new("dlg-backup", "Backup & restore")
        .content_key("dlg-backup")
        .open(true)
        .fit()
        .width(620.0)
        .body_padded(true)
        .body_scrollable(true)
        .description("Local backup files and WebDAV remote backup/restore.")
        .child(body)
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
