use super::*;
use crate::state::UpdatesPage;

// Checking a release changes the text and the action, never the number of
// rows. Long notes, filenames and version history have a separate page.
pub(super) fn updates_dialog(state: &State, k: &Kit, layer: &mut Vec<El>) {
    let (title, body) = match state.updates_page {
        UpdatesPage::Overview => match state.updates_focus {
            Some(kind) => (
                format!("{} {}", t("updates.setup"), kind.label()),
                setup(state, k, kind),
            ),
            None => (t("updates.title").into(), overview(state, k)),
        },
        UpdatesPage::Preferences => (t("updates.preferences").into(), preferences(state, k)),
        UpdatesPage::Feeds => (t("updates.feeds").into(), feeds(state, k)),
        UpdatesPage::App => (t("updates.app_details").into(), app_details(state, k)),
        UpdatesPage::Core(kind) => (kind.label().into(), core_details(state, k, kind)),
    };
    let compact = state.updates_focus.is_some() && state.updates_page == UpdatesPage::Overview;
    Dialog::new("dlg-updates", title)
        .content_key("dlg-updates")
        .open(true)
        .width(580.)
        .height((if compact { 315. } else { 418. }) + (k.ty.ui.size - 13.).max(0.) * 6.)
        .body_padded(true)
        .body_scrollable(true)
        .child(body)
        .footer(footer(state, k))
        .on_close(|s: &mut State| s.close_dialog())
        .build(k, layer);
}

fn action(k: &Kit, button: Button, key: impl Into<String>, busy: bool) -> El {
    button
        .control_size(ControlSize::Regular)
        .disabled(busy)
        .build(k)
        .w((k.ty.ui_medium.size * 8.).max(106.))
        .key(key.into())
}

fn row_text(k: &Kit, title: &str, subtitle: &str) -> El {
    col()
        .grow(1.)
        .min_w(0.)
        .gap(3.)
        .child(
            text(title.to_owned())
                .font(theme::sans(13., 570.))
                .color(k.c.text_base)
                .w_full()
                .truncate(),
        )
        .child(
            text(subtitle.to_owned())
                .font(theme::sans(12., 440.))
                .color(k.c.text_muted)
                .w_full()
                .truncate()
                .help(subtitle.to_owned()),
        )
}

fn line(k: &Kit, title: &str, subtitle: &str, button: El) -> El {
    row()
        .w_full()
        .h(62.)
        .items_center()
        .gap(10.)
        .child(row_text(k, title, subtitle))
        .child(button)
}

fn details(k: &Kit, page: UpdatesPage, name: &str, key: &str, busy: bool) -> El {
    let label = format!("{name} · {}", t("updates.details"));
    IconButton::new(&ic::CHEVRON_RIGHT)
        .label(label.clone())
        .help(label)
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Regular)
        .disabled(busy)
        .on_press(move |s: &mut State| s.show_updates_page(page))
        .build(k)
        .key(format!("updates-details-{key}"))
}

fn app_status(s: &State) -> String {
    let current = bifrost_core::app_version();
    if s.restart_needed {
        return s.updates_app_status.clone().unwrap_or_default();
    }
    match &s.updates_app_info {
        Some(info) if info.newer => format!(
            "{current}   ·   {} {}",
            t("updates.update_available"),
            info.latest_version
        ),
        _ if s.updates_app_status.is_some() => {
            format!("{current}   ·   {}", t("updates.no_update"))
        }
        _ => current.into(),
    }
}

fn overview(s: &State, k: &Kit) -> El {
    let busy = s.updates_job.is_some();
    let newer = s.updates_app_info.as_ref().is_some_and(|i| i.newer);
    let (button, key) = if newer
        && s.can_self_update()
        && s.updates_app_url.text.trim() == bifrost_core::DEFAULT_APP_UPDATE_URL
    {
        (
            Button::new(t("updates.update"))
                .variant(ButtonVariant::Submit)
                .help(t("updates.install_app"))
                .on_press(|s: &mut State| s.install_appimage_now()),
            "updates-install-app",
        )
    } else if newer {
        (
            Button::new(t("updates.release"))
                .on_press(|s: &mut State| s.show_updates_page(UpdatesPage::App)),
            "updates-release-app",
        )
    } else {
        (
            Button::new(t("updates.check"))
                .help(t("updates.check_app"))
                .on_press(|s: &mut State| s.check_app_update_now()),
            "updates-check-app",
        )
    };
    let app = line(
        k,
        "Bifrost",
        &app_status(s),
        action(k, button, key, busy || s.restart_needed),
    )
    .child(details(k, UpdatesPage::App, "Bifrost", "app", busy))
    .key("updates-app");
    let mut list = col().w_full().child(app);
    for kind in [CoreKind::SingBox, CoreKind::Xray] {
        let entry = s.update_entry(kind).cloned().unwrap_or_default();
        let key = core_key(kind);
        let core = line(
            k,
            kind.label(),
            &core_status(&entry),
            core_action(s, k, kind, &entry),
        )
        .child(details(k, UpdatesPage::Core(kind), kind.label(), key, busy))
        .key(format!("updates-core-{key}"));
        list = list.child(widgets::hairline(k)).child(core);
    }
    let routing = &s.snapshot.settings.routing;
    let last = routing
        .last_geo_update
        .map(|ts| theme::fmt_relative(ts, bifrost_core::now_unix()))
        .unwrap_or_else(|| t("updates.never").into());
    let subtitle = format!("{} · {last}", t("updates.geo_last"));
    let schedule = format!(
        "{} · {} h",
        t("updates.geo_now"),
        routing.geo_update_interval_hours
    );
    let geo = action(
        k,
        Button::new(t("updates.update"))
            .help(schedule)
            .on_press(|s: &mut State| s.update_geo_now()),
        "updates-geo-now",
        busy,
    );
    list.child(widgets::hairline(k)).child(
        line(k, t("updates.geo_section"), &subtitle, geo)
            .child(
                IconButton::new(&ic::CHEVRON_RIGHT)
                    .variant(IconButtonVariant::Ghost)
                    .control_size(ControlSize::Regular)
                    .label(t("updates.routing"))
                    .help(t("updates.routing"))
                    .disabled(busy)
                    .on_press(|s: &mut State| s.open_routing())
                    .build(k)
                    .key("updates-routing"),
            )
            .key("updates-geo"),
    )
}

fn core_key(kind: CoreKind) -> &'static str {
    match kind {
        CoreKind::SingBox => "sing-box",
        CoreKind::Xray => "xray",
    }
}

fn core_status(entry: &UpdateCoreState) -> String {
    let installed = entry.current_version.as_deref().unwrap_or_else(|| {
        if entry.path.is_some() {
            t("updates.installed")
        } else {
            t("updates.not_detected")
        }
    });
    if let Some(latest) = &entry.latest_version {
        if entry.downloaded.is_some() {
            return format!("{latest}   ·   {}", t("updates.downloaded"));
        }
        if let Some(asset) = &entry.asset {
            return format!(
                "{installed} → {latest}   ·   {:.1} MiB",
                asset.size as f64 / 1048576.
            );
        }
        if entry.newer {
            return format!("{latest}   ·   {}", t("updates.manual"));
        }
        return format!("{installed}   ·   {}", t("updates.no_update"));
    }
    installed.into()
}

fn core_action(s: &State, k: &Kit, kind: CoreKind, entry: &UpdateCoreState) -> El {
    let (button, step) = if entry.downloaded.is_some() {
        (
            Button::new(t("updates.install"))
                .variant(ButtonVariant::Submit)
                .on_press(move |s: &mut State| s.install_core_update_now(kind)),
            "install",
        )
    } else if entry.asset.is_some() {
        (
            Button::new(t("updates.download"))
                .variant(ButtonVariant::Submit)
                .on_press(move |s: &mut State| s.download_core_update_now(kind)),
            "download",
        )
    } else if entry.newer && !entry.url.is_empty() {
        (
            Button::new(t("updates.release"))
                .on_press(move |s: &mut State| s.show_updates_page(UpdatesPage::Core(kind))),
            "release",
        )
    } else {
        let missing = entry.path.is_none();
        (
            Button::new(if missing {
                t("updates.find")
            } else {
                t("updates.check")
            })
            .variant(if missing {
                ButtonVariant::Submit
            } else {
                ButtonVariant::Neutral
            })
            .help(format!("{} · {}", kind.label(), t("updates.check_core")))
            .on_press(move |s: &mut State| s.check_core_update_now(kind)),
            "check",
        )
    };
    action(
        k,
        button,
        format!("updates-{step}-{}", core_key(kind)),
        s.updates_job.is_some(),
    )
}

fn local_choice(s: &State, k: &Kit, kind: CoreKind) -> El {
    line(
        k,
        t("updates.local"),
        t("updates.trusted"),
        action(
            k,
            Button::new(t("updates.choose"))
                .on_press(move |s: &mut State, tx: &mut Tx| s.choose_core(kind, tx)),
            format!("locate-{}", core_key(kind)),
            s.updates_job.is_some(),
        ),
    )
}

fn setup(s: &State, k: &Kit, kind: CoreKind) -> El {
    let entry = s.update_entry(kind).cloned().unwrap_or_default();
    let subtitle = if entry.path.is_none() && entry.latest_version.is_none() {
        t("updates.core_hint").into()
    } else {
        core_status(&entry)
    };
    col()
        .w_full()
        .child(
            text(t("updates.setup_hint"))
                .font(theme::sans(12., 450.))
                .color(k.c.text_muted)
                .wrap()
                .w_full(),
        )
        .child(line(
            k,
            t("updates.official"),
            &subtitle,
            core_action(s, k, kind, &entry),
        ))
        .child(widgets::hairline(k))
        .child(local_choice(s, k, kind))
}

fn preferences(s: &State, k: &Kit) -> El {
    let mut page = col().w_full();
    if (s.can_self_update() || s.demo)
        && s.updates_app_url.text.trim() == bifrost_core::DEFAULT_APP_UPDATE_URL
    {
        page = page
            .child(line(
                k,
                t("updates.auto"),
                t("updates.auto_hint"),
                Switch::new(s.updates_auto)
                    .label(t("updates.auto"))
                    .hide_label()
                    .on_toggle(|s: &mut State| s.updates_auto = !s.updates_auto)
                    .build(k)
                    .key("updates-auto"),
            ))
            .child(widgets::hairline(k));
    }
    page.child(line(
        k,
        t("updates.prerelease"),
        t("updates.prerelease_hint"),
        Switch::new(s.updates_prerelease)
            .label(t("updates.prerelease"))
            .hide_label()
            .on_toggle(|s: &mut State| s.updates_prerelease = !s.updates_prerelease)
            .build(k)
            .key("updates-prerelease"),
    ))
    .child(widgets::hairline(k))
    .child(line(
        k,
        t("updates.use_proxy"),
        t("updates.proxy_hint"),
        Switch::new(s.updates_use_proxy)
            .label(t("updates.use_proxy"))
            .hide_label()
            .on_toggle(|s: &mut State| s.updates_use_proxy = !s.updates_use_proxy)
            .build(k)
            .key("updates-use-proxy"),
    ))
    .child(widgets::hairline(k))
    .child(line(
        k,
        t("updates.feeds"),
        t("updates.offline_hint"),
        Button::new(t("updates.edit"))
            .on_press(|s: &mut State| s.show_updates_page(UpdatesPage::Feeds))
            .build(k)
            .key("updates-advanced"),
    ))
}

fn feeds(s: &State, k: &Kit) -> El {
    let mut body = col().w_full().gap(14.).child(
        text(t("updates.offline_hint"))
            .font(theme::sans(12., 450.))
            .color(k.c.text_muted)
            .wrap()
            .w_full(),
    );
    for (name, key, field, default, kind) in [
        (
            "Bifrost",
            "updates-app-url",
            &s.updates_app_url,
            bifrost_core::DEFAULT_APP_UPDATE_URL,
            None,
        ),
        (
            "sing-box",
            "updates-sing-url",
            &s.updates_sing_url,
            bifrost_core::DEFAULT_SING_BOX_UPDATE_URL,
            Some(CoreKind::SingBox),
        ),
        (
            "Xray",
            "updates-xray-url",
            &s.updates_xray_url,
            bifrost_core::DEFAULT_XRAY_UPDATE_URL,
            Some(CoreKind::Xray),
        ),
    ] {
        body = body.child(form_field_wide(
            k,
            name,
            None,
            TextInput::new(field)
                .width(None)
                .placeholder(default)
                .label(format!("{name} {}", t("updates.feed_url")))
                .on_edit(move |s: &mut State| match kind {
                    Some(CoreKind::SingBox) => &mut s.updates_sing_url,
                    Some(CoreKind::Xray) => &mut s.updates_xray_url,
                    None => &mut s.updates_app_url,
                })
                .build(k)
                .key(key),
        ));
    }
    body
}

fn data(k: &Kit, label: &str, value: String) -> El {
    col()
        .w_full()
        .gap(4.)
        .child(
            text(label.to_owned())
                .font(theme::sans(12., 550.))
                .color(k.c.text_base),
        )
        .child(
            text(value)
                .font(theme::mono(11.5, 440.))
                .color(k.c.text_muted)
                .w_full()
                .wrap()
                .wrap_anywhere()
                .selectable(true),
        )
}

fn add_release(mut body: El, k: &Kit, url: &str, notes: &str) -> El {
    if !url.is_empty() {
        // Custom feeds may report arbitrary URLs. Only offer a browser action
        // for the official GitHub release pages, and display other URLs as text.
        if ["roninlp/bifrost", "SagerNet/sing-box", "XTLS/Xray-core"]
            .iter()
            .any(|repo| url.starts_with(&format!("https://github.com/{repo}/releases/")))
        {
            let url = url.to_owned();
            body = body.child(
                row().w_full().child(
                    Button::new(t("updates.github"))
                        .leading_with(|c| icon(&ic::LINK, 14.).color(c))
                        .help(url.clone())
                        .on_press(move |s: &mut State, tx: &mut Tx| {
                            if !s.demo
                                && let Err(e) = tx.open_url_redacted(&url)
                            {
                                s.updates_error = Some(e.to_string());
                            }
                        })
                        .build(k)
                        .key("updates-app-url-result"),
                ),
            );
        } else {
            body = body
                .child(data(k, t("updates.release"), url.to_owned()).key("updates-app-url-result"));
        }
    }
    if !notes.is_empty() {
        body = body.child(
            text(notes.to_owned())
                .font(theme::sans(12., 450.))
                .color(k.c.text_muted)
                .w_full()
                .wrap()
                .wrap_anywhere()
                .selectable(true),
        );
    }
    body
}

fn app_details(s: &State, k: &Kit) -> El {
    let mut body = col().w_full().gap(12.).child(line(
        k,
        "Bifrost",
        &app_status(s),
        action(
            k,
            Button::new(t("updates.check")).on_press(|s: &mut State| {
                s.show_updates_page(UpdatesPage::Overview);
                s.check_app_update_now()
            }),
            "updates-recheck-app",
            s.updates_job.is_some() || s.restart_needed,
        ),
    ));
    if let Some(info) = &s.updates_app_info {
        body = add_release(body, k, &info.url, &info.notes);
    } else if !s.restart_needed {
        body = body.child(detail_line(k, t("updates.check_hint")));
    }
    body
}

fn core_details(s: &State, k: &Kit, kind: CoreKind) -> El {
    let entry = s.update_entry(kind).cloned().unwrap_or_default();
    let busy = s.updates_job.is_some();
    let mut body = col().w_full().gap(12.).child(local_choice(s, k, kind));
    if let Some(path) = &entry.path {
        body = body.child(data(k, t("updates.active"), display_path(path)));
    }
    if let Some(versions) = s.managed_cores.get(&kind) {
        for item in versions {
            if Some(&item.path) == entry.path.as_ref() {
                continue;
            }
            let path = item.path.clone();
            let remove = path.clone();
            let confirming = s.confirm_remove.as_ref() == Some(&path);
            let line = row()
                .w_full()
                .gap(8.)
                .items_center()
                .child(row_text(k, &item.version, &display_path(&path)))
                .child(
                    Button::new(t("updates.use"))
                        .control_size(ControlSize::Small)
                        .disabled(busy)
                        .on_press(move |s: &mut State| s.activate_core(kind, path.clone(), true))
                        .build(k)
                        .key(format!("select-{}", item.path.display())),
                )
                .child(
                    Button::new(if confirming {
                        t("updates.confirm")
                    } else {
                        t("updates.remove")
                    })
                    .control_size(ControlSize::Small)
                    .disabled(busy)
                    .on_press(move |s: &mut State| s.remove_core(kind, remove.clone()))
                    .build(k)
                    .key(format!("remove-{}", item.path.display())),
                );
            body = body.child(line);
        }
    }
    body = body.child(data(
        k,
        t("updates.target"),
        display_path(&s.core_install_dir()),
    ));
    if let Some(asset) = &entry.asset {
        body = body.child(data(k, t("updates.download"), asset.name.clone()));
        if let Some(digest) = &asset.digest {
            body = body.child(data(
                k,
                "SHA-256",
                digest.trim_start_matches("sha256:").into(),
            ));
        }
    }
    if let Some(dl) = &entry.downloaded {
        body = body.child(data(k, t("updates.downloaded"), display_path(&dl.path)));
    }
    body = add_release(body, k, &entry.url, &entry.notes);
    body.child(
        row()
            .w_full()
            .gap(8.)
            .items_center()
            .child(
                Button::new(t("updates.locate"))
                    .variant(ButtonVariant::GhostMuted)
                    .disabled(busy)
                    .on_press(|s: &mut State| {
                        s.open_settings();
                        s.preferences_page = 1;
                    })
                    .build(k)
                    .key("updates-locate"),
            )
            .child(el().grow(1.))
            .child(
                Button::new(t("updates.check_core"))
                    .disabled(busy)
                    .on_press(move |s: &mut State| {
                        s.show_updates_page(UpdatesPage::Overview);
                        s.check_core_update_now(kind)
                    })
                    .build(k)
                    .key("updates-recheck-core"),
            ),
    )
}

fn footer(s: &State, k: &Kit) -> El {
    let busy = s.updates_job.is_some();
    let prefs = matches!(
        s.updates_page,
        UpdatesPage::Preferences | UpdatesPage::Feeds
    );
    let left = match s.updates_page {
        UpdatesPage::Overview if s.updates_focus.is_some() => Button::new(t("updates.all_options"))
            .variant(ButtonVariant::GhostMuted)
            .on_press(|s: &mut State| s.updates_focus = None)
            .build(k)
            .key("updates-all"),
        UpdatesPage::Overview => Button::new(t("updates.preferences"))
            .variant(ButtonVariant::GhostMuted)
            .leading_with(|c| icon(&ic::SETTINGS, 15.).color(c))
            .disabled(busy)
            .on_press(|s: &mut State| s.show_updates_page(UpdatesPage::Preferences))
            .build(k)
            .key("updates-preferences"),
        _ => Button::new(t("updates.back"))
            .variant(ButtonVariant::GhostMuted)
            .on_press(|s: &mut State| {
                s.show_updates_page(if s.updates_page == UpdatesPage::Feeds {
                    UpdatesPage::Preferences
                } else {
                    UpdatesPage::Overview
                })
            })
            .build(k)
            .key("updates-back"),
    };
    let mut footer = row().w_full().h(30.).gap(10.).items_center().child(left);
    let transfer = s.updates_job.as_ref().and_then(|job| job.transfer.as_ref());
    let mut message = s
        .updates_error
        .as_ref()
        .or(s.updates_status.as_ref())
        .cloned()
        .unwrap_or_default();
    if let Some(progress) = transfer
        && !progress.cancelled()
    {
        let (bytes, total) = progress.progress();
        if let Some(percent) = (bytes * 100).checked_div(total) {
            message = format!(
                "{percent}%   ·   {:.1} / {:.1} MiB",
                bytes as f64 / 1048576.,
                total as f64 / 1048576.
            );
        }
    }
    let color = if s.updates_error.is_some() {
        k.c.danger.fg
    } else {
        k.c.text_muted
    };
    footer = footer.child(
        text(message.clone())
            .font(theme::sans(12., 460.))
            .color(color)
            .min_w(0.)
            .grow(1.)
            .truncate()
            .help(message)
            .key("updates-status"),
    );
    if let Some(progress) = transfer {
        footer = footer.child(
            Button::new(t("common.cancel"))
                .disabled(progress.cancelled())
                .on_press(|s: &mut State| s.cancel_download())
                .build(k)
                .key("updates-cancel"),
        );
    } else if prefs {
        footer = footer.child(
            primary_button(k, t("common.save"))
                .on_press(|s: &mut State| s.save_update_preferences())
                .key("updates-save-feeds"),
        );
    }
    footer
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Cx, Env, Runtime};

    fn view(s: &State, _: &mut Cx<State>) -> El {
        let k = theme::kit_for(true, "");
        let mut layer = vec![];
        updates_dialog(s, &k, &mut layer);
        rune_kit::root(col().w_full().h_full(), layer)
    }

    fn positions(rt: &mut Runtime<State>, action: &str) -> [[f32; 4]; 6] {
        rt.frame(0.);
        rt.settle_all();
        rt.frame(1. / 60.);
        [
            "dlg-updates",
            "updates-app",
            action,
            "updates-check-xray",
            "updates-geo-now",
            "updates-preferences",
        ]
        .map(|key| {
            rt.presented(key)
                .unwrap_or_else(|| panic!("missing {key}"))
                .0
        })
    }

    #[test]
    fn checks_and_downloads_keep_update_controls_in_place() {
        let mut s = State::new();
        s.demo = true;
        s.load_demo_data(true);
        s.open_updates();
        let mut rt = Runtime::new(s, view, (980., 640.), Env::new(true, 1.));
        let check = "updates-check-sing-box";
        let download = "updates-download-sing-box";
        let install = "updates-install-sing-box";
        let baseline = positions(&mut rt, check);
        rt.click(check);
        assert_eq!(positions(&mut rt, download), baseline);
        rt.update(|s, _| {
            s.updates_job = Some(crate::state::UpdateJob {
                rx: std::sync::mpsc::channel().1,
                transfer: Some(Default::default()),
            });
            s.updates_status = Some("Downloading…".into());
        });
        assert_eq!(positions(&mut rt, download), baseline);
        assert!(rt.presented("updates-cancel").is_some());
        rt.update(|s, _| {
            s.updates_job = None;
            s.updates_error = Some("Long error message ".repeat(20));
        });
        assert_eq!(positions(&mut rt, download), baseline);
        rt.click(download);
        assert_eq!(positions(&mut rt, install), baseline);
        rt.click(install);
        assert_eq!(positions(&mut rt, check), baseline);
    }
}
