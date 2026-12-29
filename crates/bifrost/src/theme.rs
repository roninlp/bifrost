//! Visual language for Bifrost: OpenCode's own theme ([`rune_theme_opencode`]) plus the few
//! typographic helpers, semantic colours and formatting functions the views share.
//!
//! The palette is monochrome on purpose — surfaces and type carry the hierarchy. Colour is
//! reserved for the ember brand mark, the active-connection indicator and tiny semantic dots or
//! plain coloured latency/status text.

use std::cell::{Cell, RefCell};

use bifrost_core::{NoticeKind, Protocol};
use rune::{Color, Family, TextStyle};
use rune_kit::Kit;

thread_local! {
    static FONT_SCALE: Cell<f32> = const { Cell::new(1.0) };
    static FONT_FAMILY: RefCell<&'static str> = const { RefCell::new("Inter") };
}

/// Set the active typography preferences for this frame (called from the root view).
pub fn set_typography(scale_percent: u16, family: &str) {
    let scale = (scale_percent.clamp(85, 140) as f32) / 100.0;
    FONT_SCALE.with(|s| s.set(scale));
    let fam: &'static str = match family.trim() {
        "IBM Plex Mono" => "IBM Plex Mono",
        "System" | "" => "System",
        _ => "Inter",
    };
    FONT_FAMILY.with(|f| *f.borrow_mut() = fam);
}

fn sans_family() -> Family {
    FONT_FAMILY.with(|f| match *f.borrow() {
        "IBM Plex Mono" => Family::Mono,
        "System" => Family::try_intern("system-ui").unwrap_or(Family::Sans),
        _ => Family::Sans,
    })
}

fn mono_family() -> Family {
    FONT_FAMILY.with(|f| match *f.borrow() {
        "System" => Family::SystemMono,
        _ => Family::Mono,
    })
}

fn scaled(size: f32) -> f32 {
    let s = FONT_SCALE.with(|s| s.get());
    (size * s * 2.0).round() / 2.0
}

/// The OpenCode kit with an optional safe accent preset override. The default preset returns
/// the unmodified cached kit.
pub fn kit_for(dark: bool, accent: &str) -> Kit {
    let base = rune_theme_opencode::kit(dark);
    let mut k = base.clone();
    if let Some((scale_name, step)) = match accent.trim().to_ascii_lowercase().as_str() {
        "ember" => Some(("ember", 9)),
        "teal" => Some(("cyan", 9)),
        "violet" => Some(("purple", 9)),
        "green" => Some(("apple", 9)),
        "amber" => Some(("amber", 9)),
        "rose" => Some(("coral", 9)),
        _ => None,
    } {
        let accent_color = rune_theme_opencode::scale(scale_name, dark, step);
        k.c.bg_accent = accent_color;
        k.c.text_accent = accent_color;
        k.c.icon_accent = accent_color;
        k.c.border_active = accent_color;
        k.c.border_focus = accent_color;
        k.c.submit_hover = accent_color;
    }
    let scale = FONT_SCALE.with(|s| s.get());
    let sans = sans_family();
    let mono = mono_family();
    if (scale - 1.0).abs() > 0.001 || sans != Family::Sans || mono != Family::Mono {
        let ty = &mut k.ty;
        ty.ui = scale_style(ty.ui, scale, sans);
        ty.ui_medium = scale_style(ty.ui_medium, scale, sans);
        ty.ui_compact = scale_style(ty.ui_compact, scale, sans);
        ty.small = scale_style(ty.small, scale, sans);
        ty.small_medium = scale_style(ty.small_medium, scale, sans);
        ty.body = scale_style(ty.body, scale, sans);
        ty.body_medium = scale_style(ty.body_medium, scale, sans);
        ty.text_small = scale_style(ty.text_small, scale, sans);
        ty.text_small_medium = scale_style(ty.text_small_medium, scale, sans);
        ty.text_xsmall = scale_style(ty.text_xsmall, scale, sans);
        ty.text_xsmall_medium = scale_style(ty.text_xsmall_medium, scale, sans);
        ty.mono = scale_style(ty.mono, scale, mono);
    }
    k.metrics.dialog = Some(rune_kit::DialogMetrics {
        padding: 22.0,
        radius: 12.0,
        title: Some(sans_title()),
        close_button_size: Some(rune_kit::ControlSize::Regular),
        border_width: 1.0,
        border_color: Some(k.c.border_weak),
        ..rune_kit::DialogMetrics::kit(&k)
    });
    k
}

fn sans_title() -> TextStyle {
    sans(17.0, 620.0).lh(scaled(23.0))
}

fn scale_style(st: TextStyle, scale: f32, family: Family) -> TextStyle {
    TextStyle {
        size: (st.size * scale * 2.0).round() / 2.0,
        line_height: if st.line_height > 0.0 {
            (st.line_height * scale).ceil()
        } else {
            0.0
        },
        family,
        ..st
    }
}

/// OpenCode's ember brand colour (step 9) for the current appearance.
pub fn brand(dark: bool) -> Color {
    rune_theme_opencode::brand(dark)
}

/// Inter text style with an explicit line height and OpenCode-style tracking.
pub fn sans(size: f32, weight: f32) -> TextStyle {
    let size = scaled(size);
    TextStyle::new(size, weight)
        .family(sans_family())
        .lh((size * 1.45).ceil())
        .tracking(if size >= 12.0 { -0.04 } else { 0.05 })
}

/// IBM Plex Mono text style (tabular metadata, addresses, latency, speeds).
pub fn mono(size: f32, weight: f32) -> TextStyle {
    let size = scaled(size);
    TextStyle::new(size, weight)
        .family(mono_family())
        .lh((size * 1.45).ceil())
}

/// Small tracked uppercase section label ("GROUPS", "ENDPOINT", …).
pub fn caps(size: f32) -> TextStyle {
    let size = scaled(size);
    TextStyle::new(size, 560.0)
        .lh((size * 1.4).ceil())
        .tracking(0.55)
}

/// Compact protocol marker used in rows and the inspector: short, uppercase, monospace.
pub fn protocol_tag(p: Protocol) -> &'static str {
    match p {
        Protocol::Vless => "VLESS",
        Protocol::Vmess => "VMESS",
        Protocol::Trojan => "TROJAN",
        Protocol::Shadowsocks => "SS",
        Protocol::ShadowsocksR => "SSR",
        Protocol::Hysteria => "HY",
        Protocol::Hysteria2 => "HY2",
        Protocol::Tuic => "TUIC",
        Protocol::WireGuard => "WG",
        Protocol::AnyTls => "ANYTLS",
        Protocol::Socks => "SOCKS",
        Protocol::Http => "HTTP",
        Protocol::Naive => "NAIVE",
        Protocol::Masque => "MASQUE",
        Protocol::Custom => "CUSTOM",
    }
}

/// Colour of the small latency dot, by response time.
pub fn latency_color(ms: u32, k: &Kit) -> Color {
    if ms < 100 {
        k.c.success.fg
    } else if ms < 220 {
        k.c.warning.fg
    } else {
        k.c.danger.fg
    }
}

/// Small semantic dot colour for a notice kind.
pub fn notice_color(kind: NoticeKind, k: &Kit) -> Color {
    match kind {
        NoticeKind::Info => k.c.info.fg,
        NoticeKind::Success => k.c.success.fg,
        NoticeKind::Warning => k.c.warning.fg,
        NoticeKind::Error => k.c.danger.fg,
    }
}

// ---------------------------------------------------------------------------
// Formatting
// ---------------------------------------------------------------------------

/// Transfer rate from bytes per second: `2.4 MB/s`, `386 KB/s`, `0 B/s`.
pub fn fmt_rate(bps: u64) -> String {
    let v = bps as f64;
    if v >= 1e9 {
        format!("{:.2} GB/s", v / 1e9)
    } else if v >= 1e8 {
        format!("{:.0} MB/s", v / 1e6)
    } else if v >= 1e6 {
        format!("{:.1} MB/s", v / 1e6)
    } else if v >= 1e3 {
        format!("{:.0} KB/s", v / 1e3)
    } else {
        format!("{:.0} B/s", v)
    }
}

/// Compact data volume: `946 MB`, `1.24 GB`, `186 MB`.
pub fn fmt_bytes(n: u64) -> String {
    let v = n as f64;
    if v >= 1e12 {
        format!("{:.2} TB", v / 1e12)
    } else if v >= 1e9 {
        format!("{:.2} GB", v / 1e9)
    } else if v >= 1e6 {
        format!("{:.0} MB", v / 1e6)
    } else if v >= 1e3 {
        format!("{:.0} KB", v / 1e3)
    } else {
        format!("{:.0} B", v)
    }
}

/// Quota figure with a sensible number of decimals: `12.4 GB`, `1.24 TB`, `860 MB`.
pub fn fmt_quota(n: u64, total: u64) -> String {
    let v = n as f64;
    if total >= 1_000_000_000_000 {
        format!("{:.1} TB", v / 1e12)
    } else if total >= 1_000_000_000 {
        let scaled = v / 1e9;
        if scaled >= 100.0 {
            format!("{scaled:.0} GB")
        } else {
            format!("{scaled:.1} GB")
        }
    } else if total >= 1_000_000 {
        format!("{:.0} MB", v / 1e6)
    } else {
        format!("{:.0} B", v)
    }
}

/// `just now`, `12 min ago`, `3 hours ago`, `2 days ago`.
pub fn fmt_relative(ts: i64, now: i64) -> String {
    let d = now.saturating_sub(ts);
    if d < 45 {
        "just now".to_owned()
    } else if d < 3600 {
        let m = ((d + 30) / 60).max(1);
        format!("{m} min ago")
    } else if d < 86_400 {
        let h = d / 3600;
        if h == 1 {
            "1 hour ago".to_owned()
        } else {
            format!("{h} hours ago")
        }
    } else {
        let days = d / 86_400;
        if days == 1 {
            "1 day ago".to_owned()
        } else {
            format!("{days} days ago")
        }
    }
}

/// How an expiry timestamp should be tinted.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Normal,
    Soon,
    Danger,
}

/// Human expiry relative to `now`: `Expires in 23 days`, `Expires today`, `Expired 3 days ago`.
pub fn fmt_expiry(expire: i64, now: i64) -> (String, Tone) {
    if expire <= 0 {
        return ("No expiry date".to_owned(), Tone::Normal);
    }
    let d = expire - now;
    if d <= 0 {
        let ago = (-d).max(0) / 86_400;
        let text = if ago == 0 {
            "Expired today".to_owned()
        } else if ago == 1 {
            "Expired 1 day ago".to_owned()
        } else {
            format!("Expired {ago} days ago")
        };
        return (text, Tone::Danger);
    }
    let days = d / 86_400;
    if days == 0 {
        ("Expires today".to_owned(), Tone::Soon)
    } else if days == 1 {
        ("Expires in 1 day".to_owned(), Tone::Soon)
    } else if days <= 7 {
        (format!("Expires in {days} days"), Tone::Soon)
    } else {
        (format!("Expires in {days} days"), Tone::Normal)
    }
}

/// Safe host part of a URL (`https://sub.example.net/path?token=…` → `sub.example.net`).
pub fn url_host(url: &str) -> String {
    let after = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let authority = after
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(after)
        .rsplit('@')
        .next()
        .unwrap_or(after);
    let host = authority.split(':').next().unwrap_or(authority);
    if host.is_empty() {
        "—".to_owned()
    } else {
        host.to_owned()
    }
}

/// Suggested name for a subscription URL (its host without `www.`).
pub fn suggested_sub_name(url: &str) -> String {
    let host = url_host(url);
    let host = host.trim_start_matches("www.");
    if host == "—" || host.is_empty() {
        "Subscription".to_owned()
    } else {
        host.to_owned()
    }
}

/// Validate a subscription URL: must be http(s) with a host.
pub fn validate_sub_url(raw: &str) -> Result<(), &'static str> {
    let url = raw.trim();
    if url.is_empty() {
        return Err("Enter a subscription URL.");
    }
    let rest = if let Some(r) = url.strip_prefix("https://") {
        r
    } else if let Some(r) = url.strip_prefix("http://") {
        r
    } else {
        return Err("The URL must start with http:// or https://.");
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit('@').next().unwrap_or(host);
    let host = host.split(':').next().unwrap_or(host);
    if host.is_empty()
        || host.contains(char::is_whitespace)
        || !host.contains('.') && host != "localhost"
    {
        return Err("Enter a valid host, for example https://subs.example.net/link.");
    }
    if url.chars().any(char::is_whitespace) {
        return Err("The URL cannot contain spaces.");
    }
    Ok(())
}
