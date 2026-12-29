use super::*;

// ---------------------------------------------------------------------------
// 3.10 Updates & cores
// ---------------------------------------------------------------------------

pub(super) fn updates_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let busy = state.updates_job.is_some();
    let mut body = col().w_full().gap(14.0);
    if let Some(transfer) = state
        .updates_job
        .as_ref()
        .and_then(|job| job.transfer.as_ref())
    {
        let (bytes, size) = transfer.progress();
        let label = if size == 0 {
            "Preparing download…".into()
        } else {
            format!(
                "{}%   ·   {:.1} / {:.1} MiB",
                bytes * 100 / size,
                bytes as f64 / 1048576.,
                size as f64 / 1048576.
            )
        };
        body = body.child(
            row()
                .w_full()
                .items_center()
                .child(
                    text(label)
                        .font(theme::mono(12., 500.))
                        .color(k.c.text_base)
                        .grow(1.)
                        .key("updates-busy"),
                )
                .child(
                    Button::new("Cancel download")
                        .control_size(ControlSize::Small)
                        .disabled(transfer.cancelled())
                        .on_press(|s: &mut State| s.cancel_download())
                        .build(k)
                        .key("updates-cancel"),
                ),
        );
    }
    if let Some(err) = &state.updates_error {
        body = body.child(error_line(k, err));
    }
    if let Some(status) = &state.updates_status {
        body = body.child(
            text(status.clone())
                .font(theme::sans(11.5, 460.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap()
                .key("updates-status"),
        );
    }

    // ---- Feeds + Bifrost ------------------------------------------------
    let official = state.updates_app_url.text.trim() == bifrost_core::DEFAULT_APP_UPDATE_URL;
    let mut app_children = vec![];
    if (state.can_self_update() || state.demo) && official {
        app_children.push(
            Switch::new(state.updates_auto)
                .label(t("updates.auto"))
                .description(t("updates.auto_hint"))
                .on_toggle(|s: &mut State| s.updates_auto = !s.updates_auto)
                .build(k)
                .key("updates-auto"),
        );
    }
    if state.advanced_feeds {
        app_children.push(form_field_wide(
            k,
            t("updates.feed_url"),
            None,
            TextInput::new(&state.updates_app_url)
                .width(None)
                .placeholder(bifrost_core::DEFAULT_APP_UPDATE_URL)
                .label("Bifrost release feed URL")
                .leading_icon(&ic::GLOBE)
                .on_edit(|s: &mut State| &mut s.updates_app_url)
                .build(k)
                .key("updates-app-url"),
        ));
    }
    app_children.extend([
        col()
            .w_full()
            .gap(8.0)
            .child(
                Switch::new(state.updates_prerelease)
                    .label(t("updates.prerelease"))
                    .description("May include unstable builds.")
                    .on_toggle(|s: &mut State| s.updates_prerelease = !s.updates_prerelease)
                    .build(k)
                    .key("updates-prerelease"),
            )
            .child(
                Switch::new(state.updates_use_proxy)
                    .label(t("updates.use_proxy"))
                    .description("Requires an active connection.")
                    .on_toggle(|s: &mut State| s.updates_use_proxy = !s.updates_use_proxy)
                    .build(k)
                    .key("updates-use-proxy"),
            ),
        row()
            .w_full()
            .gap(8.0)
            .items_center()
            .flex_wrap()
            .child(
                Button::new(t("updates.check_app"))
                    .variant(ButtonVariant::Submit)
                    .control_size(ControlSize::Small)
                    .disabled(busy || state.restart_needed)
                    .on_press(|s: &mut State| s.check_app_update_now())
                    .build(k)
                    .key("updates-check-app"),
            )
            .child(
                Button::new(t("common.save"))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .disabled(busy)
                    .on_press(|s: &mut State| {
                        if s.save_updates_settings() {
                            s.push_local_toast(NoticeKind::Info, "Update feeds saved");
                        }
                    })
                    .build(k)
                    .key("updates-save-feeds"),
            )
            .child(
                text(format!(
                    "{}: {}",
                    t("updates.current_version"),
                    bifrost_core::app_version()
                ))
                .font(theme::mono(11.0, 450.0))
                .color(k.c.text_faint),
            ),
    ]);
    if let Some(status) = &state.updates_app_status {
        app_children.push(
            text(status.clone())
                .font(theme::sans(12.0, 500.0))
                .color(k.c.text_base)
                .w_full()
                .wrap()
                .key("updates-app-status"),
        );
    }
    if let Some(info) = &state.updates_app_info
        && info.newer
    {
        if state.can_self_update() && official {
            app_children.push(
                Button::new(t("updates.install_app"))
                    .variant(ButtonVariant::Submit)
                    .control_size(ControlSize::Small)
                    .disabled(busy || state.restart_needed)
                    .on_press(|s: &mut State| s.install_appimage_now())
                    .build(k)
                    .key("updates-install-app"),
            );
        }
        if !info.url.is_empty() {
            app_children.push(
                text(info.url.clone())
                    .font(theme::mono(10.5, 450.0))
                    .color(k.c.text_muted)
                    .w_full()
                    .wrap()
                    .key("updates-app-url-result"),
            );
        }
        if !info.notes.is_empty() {
            app_children.push(
                text(info.notes.clone())
                    .font(theme::sans(11.0, 440.0))
                    .color(k.c.text_muted)
                    .w_full()
                    .wrap(),
            );
        }
    }
    if state.updates_focus.is_none() {
        body = body.child(section(k, t("updates.app_section"), app_children));
        body = body.child(settings_section_divider(k));
    }

    // ---- Cores ----------------------------------------------------------
    let mut core_children = vec![
        text(t("updates.core_hint"))
            .font(theme::sans(11.0, 440.0))
            .color(k.c.text_faint)
            .w_full()
            .wrap(),
    ];
    for (kind, url_field, url_key) in [
        (
            CoreKind::SingBox,
            &state.updates_sing_url,
            "updates-sing-url",
        ),
        (CoreKind::Xray, &state.updates_xray_url, "updates-xray-url"),
    ] {
        if state.updates_focus.is_some_and(|wanted| wanted != kind) {
            continue;
        }
        let key = match kind {
            CoreKind::SingBox => "sing-box",
            CoreKind::Xray => "xray",
        };
        let entry: UpdateCoreState = state.updates_core.get(key).cloned().unwrap_or_default();
        let target = state.core_install_dir();
        let target_label = display_path(&target);
        let mut c = col()
            .w_full()
            .gap(5.0)
            .padding(10.0)
            .radius(8.0)
            .fill(k.c.layer_01)
            .border(1.0, k.c.border_weak)
            .key(format!("updates-core-{key}"))
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .items_center()
                    .child(
                        text(kind.label().to_owned())
                            .font(theme::sans(13.0, 580.0))
                            .color(k.c.text_base),
                    )
                    .child(
                        text(match (&entry.current_version, &entry.latest_version) {
                            (Some(cur), Some(latest)) => format!("{cur} → {latest}"),
                            (Some(cur), None) => format!("current {cur}"),
                            (None, Some(latest)) => format!("latest {latest}"),
                            (None, None) if entry.path.is_some() => "Detected".to_string(),
                            (None, None) => t("updates.not_detected").to_string(),
                        })
                        .font(theme::mono(11.0, 450.0))
                        .color(k.c.text_muted),
                    )
                    .child(el().grow(1.0))
                    .child(
                        Button::new(if entry.path.is_none() {
                            t("updates.find")
                        } else {
                            t("updates.check_core")
                        })
                        .variant(if entry.path.is_none() && entry.asset.is_none() {
                            ButtonVariant::Submit
                        } else {
                            ButtonVariant::Neutral
                        })
                        .control_size(ControlSize::Small)
                        .disabled(busy)
                        .on_press(move |s: &mut State| s.check_core_update_now(kind))
                        .build(k)
                        .key(format!("updates-check-{key}")),
                    )
                    .child(
                        Button::new(t("updates.download"))
                            .variant(if entry.asset.is_some() && entry.downloaded.is_none() {
                                ButtonVariant::Submit
                            } else {
                                ButtonVariant::Neutral
                            })
                            .control_size(ControlSize::Small)
                            .disabled(busy || entry.asset.is_none() || entry.downloaded.is_some())
                            .help(
                                entry
                                    .asset
                                    .as_ref()
                                    .map(|a| a.name.clone())
                                    .unwrap_or_else(|| "Check for an update first".into()),
                            )
                            .on_press(move |s: &mut State| s.download_core_update_now(kind))
                            .build(k)
                            .key(format!("updates-download-{key}")),
                    )
                    .child(
                        Button::new(t("updates.install"))
                            .variant(if entry.downloaded.is_some() {
                                ButtonVariant::Submit
                            } else {
                                ButtonVariant::Neutral
                            })
                            .control_size(ControlSize::Small)
                            .disabled(busy || entry.downloaded.is_none())
                            .help(format!("Install explicitly to {target_label}"))
                            .on_press(move |s: &mut State| s.install_core_update_now(kind))
                            .build(k)
                            .key(format!("updates-install-{key}")),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .items_center()
                    .child(
                        text(format!(
                            "Detected: {}",
                            entry
                                .path
                                .as_ref()
                                .map(|p| display_path(p))
                                .unwrap_or_else(|| "none".to_string())
                        ))
                        .font(theme::mono(10.5, 450.0))
                        .color(k.c.text_faint)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                    )
                    .child(
                        text(format!("{}: {target_label}", t("updates.target")))
                            .font(theme::mono(10.5, 450.0))
                            .color(k.c.text_faint)
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    ),
            );
        if let Some(asset) = &entry.asset {
            let digest = asset
                .digest
                .as_deref()
                .map(|d| format!(" · {d}"))
                .unwrap_or_default();
            c = c.child(
                text(format!(
                    "{}: {} ({:.1} MB){digest}",
                    t("updates.download"),
                    asset.name,
                    asset.size as f64 / 1_048_576.0
                ))
                .font(theme::mono(10.5, 450.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
            );
        }
        if let Some(dl) = &entry.downloaded {
            c = c.child(
                text(format!(
                    "{}: {} · sha256 {}",
                    t("updates.downloaded"),
                    display_path(&dl.path),
                    &dl.sha256[..dl.sha256.len().min(16)]
                ))
                .font(theme::mono(10.5, 450.0))
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
            );
        }
        if let Some(status) = &entry.status {
            c = c.child(
                text(status.clone())
                    .font(theme::sans(11.5, 460.0))
                    .color(k.c.text_muted)
                    .w_full()
                    .wrap(),
            );
        }
        if !entry.notes.is_empty() && state.updates_focus.is_none() {
            c = c.child(
                text(entry.notes.clone())
                    .font(theme::sans(10.5, 440.0))
                    .color(k.c.text_faint)
                    .w_full()
                    .wrap(),
            );
        }
        if let Some(versions) = state.managed_cores.get(&kind) {
            for item in versions {
                let active = entry.path.as_ref() == Some(&item.path);
                let path = item.path.clone();
                let remove = path.clone();
                let confirming = state.confirm_remove.as_ref() == Some(&path);
                let mut line = row().w_full().gap(6.).items_center().child(
                    text(format!(
                        "{}  ·  {}",
                        item.version,
                        if active { "Selected" } else { "Saved version" }
                    ))
                    .font(theme::sans(12., 500.))
                    .color(k.c.text_base)
                    .grow(1.),
                );
                if !active {
                    line = line
                        .child(
                            Button::new("Use this version")
                                .control_size(ControlSize::Small)
                                .disabled(busy)
                                .on_press(move |s: &mut State| {
                                    s.activate_core(kind, path.clone(), true)
                                })
                                .build(k)
                                .key(format!("select-{}", item.path.display())),
                        )
                        .child(
                            Button::new(if confirming {
                                "Confirm removal"
                            } else {
                                "Remove"
                            })
                            .control_size(ControlSize::Small)
                            .disabled(busy)
                            .on_press(move |s: &mut State| s.remove_core(kind, remove.clone()))
                            .build(k)
                            .key(format!("remove-{}", item.path.display())),
                        );
                }
                c = c.child(line);
            }
        }
        c = c.child(
            row()
                .w_full()
                .gap(6.)
                .items_center()
                .child(
                    Button::new("Choose executable…")
                        .control_size(ControlSize::Small)
                        .disabled(busy)
                        .on_press(move |s: &mut State, tx: &mut Tx| s.choose_core(kind, tx))
                        .build(k)
                        .key(format!("locate-{key}")),
                )
                .child(
                    text("Only choose a trusted file. It will run for validation.")
                        .font(theme::sans(11., 440.))
                        .color(k.c.text_muted)
                        .grow(1.)
                        .min_w(0.)
                        .wrap(),
                ),
        );
        if state.advanced_feeds {
            c = c.child(form_field_wide(
                k,
                t("updates.feed_url"),
                None,
                TextInput::new(url_field)
                    .width(None)
                    .placeholder(match kind {
                        CoreKind::SingBox => bifrost_core::DEFAULT_SING_BOX_UPDATE_URL,
                        CoreKind::Xray => bifrost_core::DEFAULT_XRAY_UPDATE_URL,
                    })
                    .label(format!("{} release feed URL", kind.label()))
                    .leading_icon(&ic::GLOBE)
                    .on_edit(move |s: &mut State| match kind {
                        CoreKind::SingBox => &mut s.updates_sing_url,
                        CoreKind::Xray => &mut s.updates_xray_url,
                    })
                    .build(k)
                    .key(url_key),
            ));
        }
        core_children.push(c);
    }
    if state.updates_focus.is_some() {
        core_children.push(
            row()
                .gap(8.0)
                .items_center()
                .child(
                    Button::new(t("updates.locate"))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.open_settings())
                        .build(k)
                        .key("updates-locate"),
                )
                .child(
                    Button::new(t("updates.all_options"))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.updates_focus = None)
                        .build(k)
                        .key("updates-all"),
                ),
        );
    }
    body = body.child(section(k, t("updates.core_section"), core_children));
    if state.updates_focus.is_none() {
        body = body.child(settings_section_divider(k));

        // ---- Geo sources (reuse 3.3 update) ---------------------------------
        let routing = &state.snapshot.settings.routing;
        let last_geo = routing
            .last_geo_update
            .map(|ts| {
                format!(
                    "{} ({})",
                    theme::fmt_relative(ts, bifrost_core::now_unix()),
                    ts
                )
            })
            .unwrap_or_else(|| t("updates.never").to_string());
        body = body.child(section(
            k,
            t("updates.geo_section"),
            vec![
                row()
                    .w_full()
                    .gap(10.0)
                    .items_center()
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(1.0)
                            .child(
                                text(format!("{}: {last_geo}", t("updates.geo_last")))
                                    .font(theme::sans(12.0, 500.0))
                                    .color(k.c.text_base)
                                    .w_full()
                                    .truncate(),
                            )
                            .child(
                                text(format!(
                                    "Auto-update every {} h · geoip.dat / geosite.dat and referenced .srs rule sets",
                                    routing.geo_update_interval_hours
                                ))
                                .font(theme::sans(11.0, 440.0))
                                .color(k.c.text_muted)
                                .w_full()
                                .truncate(),
                            ),
                    )
                    .child(
                        Button::new(t("updates.geo_now"))
                            .variant(ButtonVariant::Neutral)
                            .control_size(ControlSize::Small)
                            .on_press(|s: &mut State| s.update_geo_now())
                            .build(k)
                            .key("updates-geo-now"),
                    ),
            ],
        ));
    }
    let footer = row()
        .child(
            Button::new(if state.advanced_feeds {
                "Hide feeds"
            } else {
                "Advanced feeds"
            })
            .control_size(ControlSize::Small)
            .on_press(|s: &mut State| s.advanced_feeds = !s.advanced_feeds)
            .build(k)
            .key("updates-advanced"),
        )
        .w_full()
        .gap(6.0)
        .items_center()
        .child(
            text(t("updates.offline_hint").to_owned())
                .font(theme::sans(11.0, 440.0))
                .color(k.c.text_faint)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            primary_button(k, t("common.close"))
                .key("updates-close")
                .on_press(|s: &mut State| s.close_dialog()),
        );

    let title = state
        .updates_focus
        .map(|kind| format!("{} {}", t("updates.setup"), kind.label()))
        .unwrap_or_else(|| t("updates.title").to_owned());
    Dialog::new("dlg-updates", title)
        .content_key("dlg-updates")
        .open(true)
        .width(720.0)
        .height(if state.updates_focus.is_some() {
            480.0
        } else {
            580.0
        })
        .body_padded(true)
        .body_scrollable(true)
        .description(if state.updates_focus.is_some() {
            t("updates.setup_hint")
        } else {
            t("updates.description")
        })
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| s.close_dialog())
        .build(k, layer);
}
