use super::*;

impl State {
    pub fn open_routing(&mut self) {
        self.preferences_page = 0;
        self.dialog = Dialog::Routing;
        self.menu = None;
        self.routing_draft = RoutingDraft::from_settings(&self.snapshot.settings);
    }

    pub(super) fn routing_apply_rule(&mut self) -> bool {
        let mut rule = self.routing_draft.build_rule();
        self.routing_draft.error = None;
        if self.routing_draft.editing_new || self.routing_draft.selected.is_none() {
            let seed = serde_json::to_string(&rule).unwrap_or_else(|_| rule.compute_id());
            rule.id = unique_rule_id(&seed, &self.routing_draft.rules);
            self.routing_draft.rules.push(rule.clone());
            let idx = self.routing_draft.rules.len() - 1;
            self.routing_draft.selected = Some(idx);
            self.routing_draft.editing_new = false;
            self.routing_draft.status = Some(format!("Added rule {}", idx + 1));
        } else if let Some(idx) = self.routing_draft.selected {
            if idx >= self.routing_draft.rules.len() {
                self.routing_draft.error = Some("Select a rule first.".into());
                return false;
            }
            let existing_id = self.routing_draft.rules[idx].id.clone();
            rule.id = if existing_id.is_empty() {
                rule.id
            } else {
                existing_id
            };
            self.routing_draft.rules[idx] = rule.clone();
            self.routing_draft.status = Some(format!("Updated rule {}", idx + 1));
        } else {
            return false;
        }
        self.routing_draft.load_rule(&rule);
        true
    }

    pub fn routing_select(&mut self, idx: usize) {
        let Some(rule) = self.routing_draft.rules.get(idx).cloned() else {
            return;
        };
        self.routing_draft.selected = Some(idx);
        self.routing_draft.editing_new = false;
        self.routing_draft.error = None;
        self.routing_draft.load_rule(&rule);
    }

    pub fn routing_new_rule(&mut self) {
        self.routing_draft.selected = None;
        self.routing_draft.editing_new = true;
        self.routing_draft.error = None;
        self.routing_draft.status = Some("Editing new rule".into());
        self.routing_draft.clear_rule_fields();
    }

    pub fn routing_apply(&mut self) {
        self.routing_apply_rule();
    }

    pub fn routing_delete_selected(&mut self) {
        let Some(idx) = self.routing_draft.selected else {
            self.routing_draft.error = Some("Select a rule to delete.".into());
            return;
        };
        if idx >= self.routing_draft.rules.len() {
            self.routing_draft.error = Some("Select a rule to delete.".into());
            return;
        }
        self.routing_draft.rules.remove(idx);
        self.routing_draft.editing_new = false;
        self.routing_draft.error = None;
        if self.routing_draft.rules.is_empty() {
            self.routing_draft.selected = None;
            self.routing_draft.clear_rule_fields();
            self.routing_draft.status = Some("Rule deleted".into());
        } else {
            let next = idx.min(self.routing_draft.rules.len() - 1);
            let rule = self.routing_draft.rules[next].clone();
            self.routing_draft.selected = Some(next);
            self.routing_draft.load_rule(&rule);
            self.routing_draft.status = Some(format!("Rule deleted · {} remain", self.routing_draft.rules.len()));
        }
    }

    pub fn routing_move_selected(&mut self, up: bool) {
        let Some(idx) = self.routing_draft.selected else {
            return;
        };
        let other = if up {
            if idx == 0 {
                return;
            }
            idx - 1
        } else {
            if idx + 1 >= self.routing_draft.rules.len() {
                return;
            }
            idx + 1
        };
        self.routing_draft.rules.swap(idx, other);
        self.routing_draft.selected = Some(other);
        self.routing_draft.status = Some(format!("Moved rule to position {}", other + 1));
    }

    pub fn routing_toggle_rule(&mut self, idx: usize) {
        let Some(rule) = self.routing_draft.rules.get_mut(idx) else {
            return;
        };
        rule.enabled = !rule.enabled;
        let enabled = rule.enabled;
        if self.routing_draft.selected == Some(idx) {
            self.routing_draft.enabled = enabled;
        }
    }

    pub fn routing_apply_preset(&mut self) {
        let preset = RoutingPreset::ALL
            .get(self.routing_draft.preset_idx)
            .copied()
            .unwrap_or(RoutingPreset::Default);
        let rules = preset_rules(preset);
        let count = rules.len();
        self.routing_draft.rules = rules;
        self.routing_draft.editing_new = false;
        self.routing_draft.error = None;
        if let Some(first) = self.routing_draft.rules.first().cloned() {
            self.routing_draft.selected = Some(0);
            self.routing_draft.load_rule(&first);
        } else {
            self.routing_draft.selected = None;
            self.routing_draft.clear_rule_fields();
        }
        self.routing_draft.status = Some(format!(
            "Applied {} preset ({count} rules). Press Save to keep.",
            preset.label()
        ));
    }

    pub fn routing_import_rules(&mut self, replace: bool) {
        let text = self.routing_draft.import_text.text.clone();
        match parse_rules_text(&text) {
            Ok(parsed) => {
                let count = parsed.len();
                let mut rules = if replace {
                    parsed
                } else {
                    let mut combined = self.routing_draft.rules.clone();
                    combined.extend(parsed);
                    combined
                };
                rules = sanitize_rules(rules);
                self.routing_draft.rules = rules;
                self.routing_draft.editing_new = false;
                self.routing_draft.error = None;
                if let Some(first) = self.routing_draft.rules.first().cloned() {
                    self.routing_draft.selected = Some(0);
                    self.routing_draft.load_rule(&first);
                } else {
                    self.routing_draft.selected = None;
                    self.routing_draft.clear_rule_fields();
                }
                self.routing_draft.status = Some(format!("Imported {count} rules"));
            }
            Err(e) => {
                self.routing_draft.error = Some(e);
                self.routing_draft.status = None;
            }
        }
    }

    pub fn routing_load_import_file(&mut self) {
        let path = self.routing_draft.import_path.text.trim().to_string();
        if path.is_empty() {
            self.routing_draft.error = Some("Enter a file path to import.".into());
            return;
        }
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                self.routing_draft.import_text = TextEdit::new(text);
                self.routing_import_rules(false);
            }
            Err(e) => {
                self.routing_draft.error = Some(format!("Could not read {path}: {e}"));
            }
        }
    }

    pub fn routing_paste_import(&mut self, tx: &mut Tx) {
        tx.read_clipboard(
            |s: &mut State, content: &rune::ClipboardContent, _tx: &mut Tx| {
                let text = content.text().trim().to_owned();
                if text.is_empty() {
                    s.routing_draft.error = Some("The clipboard has no text to paste.".into());
                    return;
                }
                s.routing_draft.import_text.replace_text(text);
                s.routing_draft.error = None;
                s.routing_draft.status = Some("Pasted rules into the import box".into());
            },
        );
    }

    pub fn routing_import_url(&mut self) {
        let url = self.routing_draft.import_url.text.trim().to_string();
        if url.is_empty() {
            self.routing_draft.error = Some("Enter an http(s) URL to import rules from.".into());
            return;
        }
        if self.demo {
            self.routing_draft.error = None;
            self.routing_draft.status = Some("URL import is available in live mode".into());
            return;
        }
        if let Some(b) = &self.backend {
            self.routing_draft.error = None;
            self.routing_draft.url_base = self.snapshot.settings.routing.rules.clone();
            self.routing_draft.url_pending = true;
            self.routing_draft.status = Some("Fetching routing rules from URL…".into());
            b.import_routing_rules_url(url, false);
        } else {
            self.routing_draft.error = Some("Backend unavailable.".into());
        }
    }

    pub fn routing_export(&mut self, json: bool, all: bool) {
        let rules: Vec<RoutingRule> = if all {
            self.routing_draft.rules.clone()
        } else if let Some(idx) = self.routing_draft.selected {
            self.routing_draft
                .rules
                .get(idx)
                .cloned()
                .map(|r| vec![r])
                .unwrap_or_default()
        } else {
            self.routing_draft.rules.clone()
        };
        if rules.is_empty() {
            self.routing_draft.error = Some("No rules to export.".into());
            return;
        }
        let out = if json {
            export_rules_json(&rules)
        } else {
            Ok(export_rules_text(&rules))
        };
        match out {
            Ok(text) => {
                self.routing_draft.error = None;
                self.routing_draft.export_text = TextEdit::new(text);
                self.routing_draft.status = Some(if all {
                    format!("Exported all {} rules", rules.len())
                } else if self.routing_draft.selected.is_some() {
                    "Exported selected rule".into()
                } else {
                    format!("Exported {} rules", rules.len())
                });
            }
            Err(e) => {
                self.routing_draft.error = Some(e);
            }
        }
    }

    pub fn routing_copy_export(&mut self, tx: &mut Tx, json: bool, all: bool) {
        self.routing_export(json, all);
        let text = self.routing_draft.export_text.text.clone();
        if !text.trim().is_empty() {
            tx.copy(text);
            tx.announce("Routing rules copied", rune::LiveRegion::Polite);
            self.push_local_toast(NoticeKind::Success, "Routing rules copied to clipboard");
        }
    }

    pub(super) fn routing_from_draft(&self) -> Result<RoutingSettings, String> {
        let parse_port = |text: &str, label: &str| -> Result<u16, String> {
            let t = text.trim();
            if t.is_empty() {
                return Ok(0);
            }
            match t.parse::<u16>() {
                Ok(p) if p > 0 => Ok(p),
                _ => Err(format!("{label}: enter 1–65535 or leave empty.")),
            }
        };
        let second_port = parse_port(&self.routing_draft.second_port.text, "Second port")?;
        let lan_port = parse_port(&self.routing_draft.lan_port.text, "LAN port")?;
        let reserved = [self.snapshot.settings.mixed_port, self.snapshot.settings.api_port];
        if second_port != 0 && reserved.contains(&second_port) {
            return Err("Second port must differ from the mixed and API ports.".into());
        }
        if lan_port != 0 && reserved.contains(&lan_port) {
            return Err("LAN port must differ from the mixed and API ports.".into());
        }
        if second_port != 0 && second_port == lan_port {
            return Err("Second port and LAN port must differ.".into());
        }
        let interval: u32 = match self.routing_draft.geo_interval.text.trim().parse() {
            Ok(v) if v <= 8760 => v,
            _ => return Err("Geo auto-update interval: enter 0–8760 hours.".into()),
        };
        let strategies_xray = ["AsIs", "IPIfNonMatch", "IPOnDemand"];
        let strategies_sbox = ["prefer_ipv4", "prefer_ipv6", "ipv4_only", "ipv6_only"];
        let freedom_xray = ["AsIs", "UseIP", "UseIPv4", "UseIPv6"];
        let freedom_sbox = ["", "prefer_ipv4", "prefer_ipv6", "ipv4_only", "ipv6_only"];
        let rules = sanitize_rules(self.routing_draft.rules.clone());
        let mut routing = RoutingSettings {
            rules,
            default_outbound: {
                let v = self.routing_draft.default_outbound.text.trim();
                if v.is_empty() { "proxy".to_string() } else { v.to_string() }
            },
            routing_domain_strategy_xray: strategies_xray
                .get(self.routing_draft.strategy_xray_idx)
                .unwrap_or(&"AsIs")
                .to_string(),
            routing_domain_strategy_singbox: strategies_sbox
                .get(self.routing_draft.strategy_singbox_idx)
                .unwrap_or(&"prefer_ipv4")
                .to_string(),
            freedom_domain_strategy_xray: freedom_xray
                .get(self.routing_draft.freedom_xray_idx)
                .unwrap_or(&"AsIs")
                .to_string(),
            freedom_domain_strategy_singbox: freedom_sbox
                .get(self.routing_draft.freedom_singbox_idx)
                .unwrap_or(&"")
                .to_string(),
            geo_source_url: self.routing_draft.geo_source.text.trim().to_string(),
            srs_source_url: self.routing_draft.srs_source.text.trim().to_string(),
            route_rules_template_source_url: self
                .routing_draft
                .template_source
                .text
                .trim()
                .to_string(),
            geo_update_interval_hours: interval,
            last_geo_update: self.snapshot.settings.routing.last_geo_update,
            preset: RoutingPreset::ALL
                .get(self.routing_draft.preset_idx)
                .copied()
                .unwrap_or(RoutingPreset::Default)
                .tag()
                .to_string(),
            custom_ruleset_path_singbox: self
                .routing_draft
                .custom_singbox
                .text
                .trim()
                .to_string(),
            custom_ruleset_path_xray: self
                .routing_draft
                .custom_xray
                .text
                .trim()
                .to_string(),
            second_port,
            lan_port,
        };
        sanitize_routing(&mut routing, &reserved);
        Ok(routing)
    }

    pub fn routing_save(&mut self) -> bool {
        if self.routing_draft.editing_new || self.routing_draft.selected.is_some() {
            if !self.routing_apply_rule() {
                return false;
            }
        }
        let routing = match self.routing_from_draft() {
            Ok(r) => r,
            Err(e) => {
                self.routing_draft.error = Some(e);
                return false;
            }
        };
        self.end_dialog();
        if self.demo {
            self.snapshot.settings.routing = routing;
            self.bump_demo();
            self.push_local_toast(NoticeKind::Success, "Routing settings saved");
        } else if let Some(b) = &self.backend {
            self.snapshot.settings.routing = routing.clone();
            b.update_routing(routing);
            self.push_local_toast(NoticeKind::Success, "Routing settings saved");
        }
        true
    }

    pub fn routing_update_geo(&mut self) {
        let routing = match self.routing_from_draft() {
            Ok(r) => r,
            Err(e) => {
                self.routing_draft.error = Some(e);
                return;
            }
        };
        self.routing_draft.error = None;
        if self.demo {
            let mut routing = routing;
            routing.last_geo_update = Some(now_unix());
            self.snapshot.settings.routing = routing;
            self.bump_demo();
            self.routing_draft.status = Some("Geo update simulated in demo mode".into());
            self.push_local_toast(
                NoticeKind::Info,
                "Geo sources would be downloaded in live mode",
            );
        } else if let Some(b) = &self.backend {
            self.snapshot.settings.routing = routing.clone();
            b.update_routing(routing);
            b.update_geo_sources();
            self.routing_draft.status =
                Some("Downloading geo files and referenced rule sets…".into());
            self.push_local_toast(NoticeKind::Info, "Geo update started in background");
        }
    }

    pub fn open_dns(&mut self) {
        self.preferences_page = 0;
        self.dialog = Dialog::Dns;
        self.menu = None;
        self.dns_draft = DnsDraft::from_settings(&self.snapshot.settings);
    }

    pub(super) fn dns_draft_build(&self, include_raw: bool) -> DnsSettings {
        let d = &self.dns_draft;
        DnsSettings {
            enabled: d.enabled,
            use_system_hosts: d.use_system_hosts,
            add_common_hosts: d.add_common_hosts,
            hosts: d.hosts.text.trim().to_string(),
            direct_dns: d.direct_dns.text.trim().to_string(),
            remote_dns: d.remote_dns.text.trim().to_string(),
            bootstrap_dns: d.bootstrap_dns.text.trim().to_string(),
            direct_expected_ips: d.direct_expected_ips.text.trim().to_string(),
            fakeip_enabled: d.fakeip_enabled,
            fakeip_global: d.fakeip_global,
            fakeip_ipv4_range: d.fakeip_ipv4_range.text.trim().to_string(),
            fakeip_ipv6_enabled: d.fakeip_ipv6_enabled,
            fakeip_ipv6_range: d.fakeip_ipv6_range.text.trim().to_string(),
            fakeip_filter: d.fakeip_filter.text.trim().to_string(),
            block_aaaa: d.block_aaaa,
            block_binding_query: d.block_binding_query,
            block_svcb_https: d.block_svcb_https,
            serve_stale: d.serve_stale,
            parallel_query: d.parallel_query,
            strategy_freedom: DNS_STRATEGIES
                .get(d.strategy_freedom_idx)
                .copied()
                .unwrap_or("AsIs")
                .to_string(),
            strategy_proxy: DNS_STRATEGIES
                .get(d.strategy_proxy_idx)
                .copied()
                .unwrap_or("AsIs")
                .to_string(),
            strategy_proxy_dial: DNS_STRATEGIES
                .get(d.strategy_proxy_dial_idx)
                .copied()
                .unwrap_or("AsIs")
                .to_string(),
            xray_dns_json: if include_raw {
                d.xray_dns_json.text.trim().to_string()
            } else {
                String::new()
            },
            singbox_dns_json: if include_raw {
                d.singbox_dns_json.text.trim().to_string()
            } else {
                String::new()
            },
        }
    }

    pub(super) fn dns_from_draft(&self) -> Result<DnsSettings, String> {
        validate_hosts_table(&self.dns_draft.hosts.text)?;
        validate_expected_ips(&self.dns_draft.direct_expected_ips.text)?;
        let mut settings = self.dns_draft_build(true);
        if settings.fakeip_enabled {
            validate_fakeip_ranges(&settings)?;
        }
        if !settings.xray_dns_json.is_empty() {
            validate_dns_json_text(&settings.xray_dns_json, "Xray")?;
        }
        if !settings.singbox_dns_json.is_empty() {
            validate_dns_json_text(&settings.singbox_dns_json, "sing-box")?;
        }
        sanitize_dns(&mut settings);
        if settings.fakeip_enabled {
            validate_fakeip_ranges(&settings)?;
        }
        Ok(settings)
    }

    pub fn dns_import_default(&mut self, xray: bool) {
        let mut basic = self.dns_draft_build(false);
        basic.enabled = true;
        sanitize_dns(&mut basic);
        let mut settings = self.snapshot.settings.clone();
        settings.dns = basic;
        let text = if xray {
            default_xray_dns_json(&settings)
        } else {
            default_singbox_dns_json(&settings)
        };
        if xray {
            self.dns_draft.xray_dns_json = TextEdit::new(text);
        } else {
            self.dns_draft.singbox_dns_json = TextEdit::new(text);
        }
        self.dns_draft.error = None;
        self.dns_draft.status = Some(format!(
            "Imported default {} DNS JSON",
            if xray { "Xray" } else { "sing-box" }
        ));
    }

    pub fn dns_toggle_rule(&mut self, idx: usize) {
        if let Some(rule) = self.dns_draft.rules.get_mut(idx) {
            rule.enabled = !rule.enabled;
        }
    }

    pub fn dns_delete_rule(&mut self, idx: usize) {
        if idx < self.dns_draft.rules.len() {
            self.dns_draft.rules.remove(idx);
            self.dns_draft.error = None;
            self.dns_draft.status = Some("DNS rule deleted".into());
        }
    }

    pub fn dns_open_routing(&mut self, new_rule: bool) {
        let mut settings = self.snapshot.settings.clone();
        settings.routing.rules = self.dns_draft.rules.clone();
        self.dialog = Dialog::Routing;
        self.menu = None;
        self.routing_draft = RoutingDraft::from_settings(&settings);
        if new_rule {
            self.routing_draft.selected = None;
            self.routing_draft.editing_new = true;
            self.routing_draft.clear_rule_fields();
            self.routing_draft.rule_type_idx = 1;
            self.routing_draft.status = Some("Editing new DNS rule".into());
        } else if let Some(idx) = self
            .routing_draft
            .rules
            .iter()
            .position(|r| matches!(r.rule_type, RuleType::Dns | RuleType::All))
        {
            let rule = self.routing_draft.rules[idx].clone();
            self.routing_draft.selected = Some(idx);
            self.routing_draft.editing_new = false;
            self.routing_draft.load_rule(&rule);
        }
    }

    pub fn dns_save(&mut self) -> bool {
        let dns = match self.dns_from_draft() {
            Ok(d) => d,
            Err(e) => {
                self.dns_draft.error = Some(e);
                self.dns_draft.status = None;
                return false;
            }
        };
        let mut new_settings = self.snapshot.settings.clone();
        new_settings.dns = dns;
        new_settings.happy_eyeballs.enabled = self.dns_draft.happy_eyeballs;
        new_settings.routing.rules = sanitize_rules(self.dns_draft.rules.clone());
        self.end_dialog();
        if self.demo {
            self.snapshot.settings = new_settings;
            self.bump_demo();
            self.push_local_toast(NoticeKind::Success, "DNS settings saved");
        } else if let Some(b) = &self.backend {
            self.snapshot.settings = new_settings.clone();
            b.update_settings(new_settings);
            self.push_local_toast(NoticeKind::Success, "DNS settings saved");
        }
        true
    }

    // ---------------------------------------------------------------------
    // TUN / system proxy / tray integration
    // ---------------------------------------------------------------------

    pub fn open_integration(&mut self) {
        self.preferences_page = 0;
        self.dialog = Dialog::Integration;
        self.menu = None;
        self.integration_draft = IntegrationDraft::from_settings(&self.snapshot.settings);
    }

    pub fn integration_save(&mut self) -> bool {
        let (sysproxy_enabled, tun, sp, tray, start_on_boot) =
            match self.integration_draft.build() {
                Ok(v) => v,
                Err(e) => {
                    self.integration_draft.error = Some(e);
                    self.integration_draft.status = None;
                    return false;
                }
            };
        let mut new_settings = self.snapshot.settings.clone();
        new_settings.system_proxy = sysproxy_enabled;
        new_settings.tun = tun;
        new_settings.system_proxy_settings = sp;
        new_settings.tray = tray;
        new_settings.start_on_boot = start_on_boot;
        self.end_dialog();
        self.apply_settings_change(
            new_settings,
            "TUN & system integration saved",
            true,
        );
        true
    }

    #[cfg(not(target_os="linux"))]
    pub fn integration_restart_elevated(&mut self, tx: &mut Tx) {
        if self.demo {
            self.push_local_toast(
                NoticeKind::Info,
                "Restart with elevated privileges (demo)",
            );
            return;
        }
        let result = match &self.backend {
            Some(b) => b.restart_elevated(),
            None => Err("Backend unavailable".to_string()),
        };
        match result {
            Ok(()) => {
                self.shutdown();
                tx.quit();
            }
            Err(e) => {
                self.push_local_toast(
                    NoticeKind::Error,
                    format!("Elevated restart failed: {e}"),
                );
            }
        }
    }

    #[cfg(not(target_os="linux"))]
    pub fn integration_uwp_loopback(&mut self) {
        if self.demo {
            self.push_local_toast(
                NoticeKind::Info,
                "UWP loopback exemption (Windows only, demo)",
            );
            return;
        }
        let result = match &self.backend {
            Some(b) => b.enable_uwp_loopback(),
            None => Err("Backend unavailable".to_string()),
        };
        match result {
            Ok(()) => self.push_local_toast(
                NoticeKind::Success,
                "UWP loopback exemption applied",
            ),
            Err(e) => self.push_local_toast(
                NoticeKind::Warning,
                format!("UWP loopback: {e}"),
            ),
        }
    }

    pub(super) fn apply_settings_change(&mut self, new_settings: Settings, message: &str, toast: bool) {
        if self.demo {
            self.snapshot.settings = new_settings;
            self.bump_demo();
        } else if let Some(b) = &self.backend {
            self.snapshot.settings = new_settings.clone();
            b.update_settings(new_settings);
        }
        self.sync_hotkeys();
        if toast {
            self.push_local_toast(NoticeKind::Success, message);
        }
    }

    pub fn set_system_proxy_enabled(&mut self, enabled: bool) {
        if self.snapshot.settings.system_proxy == enabled {
            return;
        }
        let mut s = self.snapshot.settings.clone();
        s.system_proxy = enabled;
        self.apply_settings_change(
            s,
            if enabled {
                "System proxy enabled"
            } else {
                "System proxy disabled"
            },
            true,
        );
    }

    pub fn toggle_system_proxy_from_tray(&mut self) {
        let next = !self.snapshot.settings.system_proxy;
        self.set_system_proxy_enabled(next);
    }

    pub fn toggle_tun_from_tray(&mut self) {
        let mut s = self.snapshot.settings.clone();
        s.tun.enabled = !s.tun.enabled;
        bifrost_core::sanitize_tun(&mut s.tun);
        let msg = if s.tun.enabled {
            "TUN mode enabled"
        } else {
            "TUN mode disabled"
        };
        self.apply_settings_change(s, msg, true);
    }

    /// Attach the Rune app handle so tray, hide-to-tray and dock settings can be applied.
    pub fn attach_handle(&mut self, handle: rune::AppHandle<State>) {
        let tray = self.snapshot.settings.tray.clone();
        handle.set_dock_icon(tray.show_in_dock);
        self.last_dock_icon = Some(tray.show_in_dock);
        if tray.enabled && tray.auto_hide_on_startup {
            handle.hide();
        }
        self.app_handle = Some(handle);
        self.sync_hotkeys();
    }

    pub fn should_hide_on_close(&self) -> bool {
        let t = &self.snapshot.settings.tray;
        t.enabled && t.hide_on_close
    }

    /// Hide the main window to the tray. Returns true when handled.
    pub fn hide_to_tray(&mut self) -> bool {
        if !self.should_hide_on_close() || self.tray.is_none() {
            return false;
        }
        if let Some(h) = &self.app_handle {
            h.hide();
            return true;
        }
        false
    }

    pub fn show_window(&mut self) {
        if let Some(h) = &self.app_handle {
            h.open();
        }
    }

    /// Create/update/remove the system tray icon and apply macOS dock visibility.
    /// Called from the app poll loop; no-op in demo/headless modes without a handle.
    pub fn sync_desktop(&mut self, _tx: &mut Tx) -> bool {
        if self.demo || self.app_handle.is_none() {
            return false;
        }
        let settings = self.snapshot.settings.clone();
        if self.last_dock_icon != Some(settings.tray.show_in_dock) {
            if let Some(h) = &self.app_handle {
                h.set_dock_icon(settings.tray.show_in_dock);
            }
            self.last_dock_icon = Some(settings.tray.show_in_dock);
        }
        if !settings.tray.enabled {
            if self.tray.is_some() {
                self.tray = None;
                self.tray_signature.clear();
            }
            self.tray_attempted = false;
            return false;
        }
        if self.tray.is_none() && !self.tray_attempted {
            self.tray_attempted = true;
            let handle = self.app_handle.clone().expect("app handle checked above");
            let spec = rune::TraySpec::new(
                "dev.bifrost.app",
                "Bifrost",
                tray_icon_rgba(),
            )
            .tooltip("Bifrost")
            .menu(build_tray_menu(&self.snapshot));
            let event_handle = handle.clone();
            let on_event = move |event: rune::TrayEvent| match event {
                rune::TrayEvent::Activate { token } => {
                    if let Some(token) = token {
                        event_handle.activate(token);
                    } else {
                        event_handle.open();
                    }
                }
                rune::TrayEvent::Menu(id) => match id.as_str() {
                    "show" => event_handle.open(),
                    "quit" => event_handle.quit(),
                    "toggle" => event_handle.update(|s: &mut State, _tx: &mut Tx| {
                        s.toggle_connect();
                    }),
                    "proxy" => event_handle.update(|s: &mut State, _tx: &mut Tx| {
                        s.toggle_system_proxy_from_tray();
                    }),
                    "tun" => event_handle.update(|s: &mut State, _tx: &mut Tx| {
                        s.toggle_tun_from_tray();
                    }),
                    other => {
                        if let Some(pid) = other.strip_prefix("server:") {
                            let pid = pid.to_string();
                            event_handle.update(move |s: &mut State, _tx: &mut Tx| {
                                s.connect(&pid);
                            });
                        }
                    }
                },
                _ => {}
            };
            match rune::Tray::new(spec, on_event) {
                Ok(tray) => {
                    self.tray_signature = tray_signature(&self.snapshot);
                    self.tray = Some(tray);
                }
                Err(e) => {
                    self.show_window();
                    self.push_local_toast(
                        NoticeKind::Warning,
                        format!("Tray icon unavailable: {e}"),
                    );
                }
            }
        }
        if let Some(tray) = &self.tray {
            let sig = tray_signature(&self.snapshot);
            if sig != self.tray_signature {
                tray.set_menu(build_tray_menu(&self.snapshot));
                self.tray_signature = sig;
            }
        }
        false
    }

    pub fn open_rename(&mut self, id: &str) {
        let Some(sub) = self.snapshot.subscriptions.iter().find(|s| s.id == id) else {
            return;
        };
        self.dialog = Dialog::RenameSub(id.to_owned());
        self.rename_name = TextEdit::new(sub.name.clone());
        self.rename_name.focused = true;
        self.rename_error = None;
        self.menu = None;
    }

    pub fn open_edit_sub(&mut self, id: &str) {
        let Some(sub) = self.snapshot.subscriptions.iter().find(|s| s.id == id) else {
            return;
        };
        self.sub_edit = SubEditDraft::from_subscription(sub);
        self.sub_edit.name.focused = true;
        self.form_page = 0;
        self.dialog = Dialog::EditSub(id.to_owned());
        self.menu = None;
    }

    /// Validate and save the per-subscription settings dialog. Returns true on success.
    pub fn submit_edit_sub(&mut self) -> bool {
        let Dialog::EditSub(id) = self.dialog.clone() else {
            return false;
        };
        let Some(existing) = self
            .snapshot
            .subscriptions
            .iter()
            .find(|s| s.id == id)
            .cloned()
        else {
            self.sub_edit.error = Some("Subscription not found.".into());
            return false;
        };
        // Keep the invalid field visible even if Save was pressed on another page.
        self.form_page = 0;
        let name = self.sub_edit.name.text.trim().to_owned();
        if name.is_empty() {
            self.sub_edit.error = Some("Subscription name can't be empty.".into());
            return false;
        }
        let is_local = existing.kind == SubKind::Local;
        let url_text = self.sub_edit.urls.text.trim().to_owned();
        let urls = if is_local {
            Vec::new()
        } else {
            let urls = parse_subscription_url_list(&url_text);
            if urls.is_empty() {
                self.sub_edit.error = Some("Enter at least one subscription URL.".into());
                return false;
            }
            for (index, u) in urls.iter().enumerate() {
                if let Err(msg) = theme::validate_sub_url(u) {
                    self.sub_edit.error = Some(format!("URL {} · {msg}", index + 1));
                    return false;
                }
            }
            urls
        };
        if !is_local {
            if let Some(other) = self.snapshot.subscriptions.iter().find(|s| {
                s.id != id
                    && s.kind == SubKind::Remote
                    && urls.iter().any(|u| s.url.trim() == u || s.all_urls().contains(u))
            }) {
                self.sub_edit.error = Some(format!(
                    "This URL is already used by “{}”.",
                    other.name
                ));
                return false;
            }
        }
        let sort = match self.sub_edit.sort.text.trim().parse::<u32>() {
            Ok(v) => v,
            Err(_) => {
                self.sub_edit.error = Some("Sort order must be a non-negative integer.".into());
                return false;
            }
        };
        let filter = self.sub_edit.filter.text.trim().to_owned();
        if let Err(e) = compile_remarks_filter(&filter) {
            self.form_page = 1;
            self.sub_edit.error = Some(format!("Filter regex: {e}"));
            return false;
        }
        let headers_json = self.sub_edit.headers_json.text.trim().to_owned();
        if let Err(e) = parse_extra_headers_json(&headers_json) {
            self.form_page = 1;
            self.sub_edit.error = Some(format!("Headers JSON: {e}"));
            return false;
        }
        let target_raw = CONVERT_TARGETS
            .get(self.sub_edit.convert_target_idx)
            .copied()
            .unwrap_or("");
        let convert_target = match normalize_convert_target(target_raw) {
            Ok(t) => t,
            Err(e) => {
                self.form_page = 1;
                self.sub_edit.error = Some(e);
                return false;
            }
        };
        if !convert_target.is_empty()
            && self.snapshot.settings.sub_convert_url.trim().is_empty()
        {
            self.form_page = 1;
            self.sub_edit.error = Some(
                "Conversion URL: set a subscription conversion service URL in Settings first."
                    .into(),
            );
            return false;
        }
        let pre_resolve_domains = match self.sub_edit.pre_resolve_mode {
            0 => None,
            1 => Some(true),
            _ => Some(false),
        };
        let edit = SubscriptionEdit {
            name: name.clone(),
            urls: url_text,
            enabled: self.sub_edit.enabled,
            sort: Some(sort),
            user_agent: self.sub_edit.user_agent.text.trim().to_owned(),
            filter,
            convert_target,
            memo: self.sub_edit.memo.text.trim().to_owned(),
            headers_json,
            pre_resolve_domains,
        };
        if self.demo {
            let Some(sub) = self.snapshot.subscriptions.iter_mut().find(|s| s.id == id) else {
                self.sub_edit.error = Some("Subscription not found.".into());
                return false;
            };
            sub.name = edit.name.clone();
            if !is_local {
                let mut list = parse_subscription_url_list(&edit.urls);
                if !list.is_empty() {
                    sub.url = list.remove(0);
                    sub.extra_urls = list;
                }
                sub.last_error = None;
            }
            sub.enabled = edit.enabled;
            sub.sort = sort;
            sub.user_agent = edit.user_agent.clone();
            sub.filter = edit.filter.clone();
            sub.convert_target = edit.convert_target.clone();
            sub.memo = edit.memo.clone();
            sub.headers_json = edit.headers_json.clone();
            sub.pre_resolve_domains = edit.pre_resolve_domains;
            self.snapshot.subscriptions.sort_by_key(|s| s.sort);
            self.sub_edit.error = None;
            self.end_dialog();
            self.bump_demo();
            self.push_local_toast(NoticeKind::Success, format!("Saved “{name}”"));
            true
        } else if let Some(b) = &self.backend {
            match b.update_subscription_settings(&id, edit) {
                Ok(()) => {
                    self.sub_edit.error = None;
                    self.end_dialog();
                    self.push_local_toast(NoticeKind::Success, format!("Saved “{name}”"));
                    true
                }
                Err(e) => {
                    self.sub_edit.error = Some(e);
                    false
                }
            }
        } else {
            false
        }
    }

    pub fn open_confirm_delete_sub(&mut self, id: &str) {
        if self.snapshot.subscriptions.iter().any(|s| s.id == id) {
            self.dialog = Dialog::ConfirmDeleteSub(id.to_owned());
            self.menu = None;
        }
    }
}
