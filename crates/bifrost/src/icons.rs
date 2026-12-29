//! Icon catalog: OpenCode's own 16-unit icon set plus a few matching glyphs for proxy concepts.
//!
//! Everything is a `'static` `Icon` so it can be handed to rune-kit slots (`leading_with` for
//! tinted buttons, `IconButton::new(&ic::…)`, `TextInput::leading_icon(&ic::…)`, …).

#![allow(dead_code)]

use rune::Icon;

pub use rune_theme_opencode::icons::{
    CHEVRON_DOWN, CHEVRON_RIGHT, CLOSE, COPY, DOWNLOAD, EDIT, GLOBE, LINK,
    MAGNIFYING_GLASS as SEARCH, PLUS, REFRESH, SERVER, SETTINGS_GEAR as SETTINGS, TRASH,
};

macro_rules! icon {
    ($name:ident, $id:literal, $body:literal) => {
        pub static $name: Icon = Icon {
            name: $id,
            view: 16.0,
            body: $body,
        };
    };
}

// Bifrost brand mark: a small bridge drawn in the OpenCode stroke style (16-unit grid).
icon!(
    LOGO,
    "bifrost-logo",
    r#"<path d="M1.5 12.5H14.5M3.5 12.5V3.5M12.5 12.5V3.5M3.5 5C5.2 7 6.6 8 8 8C9.4 8 10.8 7 12.5 5M6 12.5V9.4M10 12.5V9.4" stroke-linecap="round" stroke-linejoin="round" stroke="currentColor"/>"#
);

// Routing rules (branching arrows).
icon!(
    ROUTE,
    "bifrost-route",
    r#"<circle cx="3.5" cy="4" r="1.5" stroke="currentColor"/><circle cx="12.5" cy="12" r="1.5" stroke="currentColor"/><circle cx="12.5" cy="4" r="1.5" stroke="currentColor"/><path d="M5 4H11M5 4C8 4 9 7 10 10C10.4 11.2 11 12 11 12H11" stroke-linecap="round" stroke-linejoin="round" stroke="currentColor"/>"#
);

// Subscriptions / feed.
icon!(
    SUBSCRIPTIONS,
    "bifrost-subscriptions",
    r#"<circle cx="3.3" cy="12.7" r="1.2" fill="currentColor"/><path d="M2.5 8.3C5 8.3 7.7 11 7.7 13.5M2.5 4.3C7.6 4.3 11.7 8.4 11.7 13.5" stroke-linecap="round" stroke="currentColor"/>"#
);

// Power (connect / disconnect).
icon!(
    POWER,
    "bifrost-power",
    r#"<path d="M8 1.8V7.2" stroke-linecap="round" stroke="currentColor"/><path d="M5 3.9A5.3 5.3 0 1 0 11 3.9" stroke-linecap="round" stroke="currentColor"/>"#
);

// Latency test / speed.
icon!(
    BOLT,
    "bifrost-bolt",
    r#"<path d="M9 1.6L3.4 9.1H7.3L6.4 14.4L12.6 7H8.4L9 1.6Z" stroke-linejoin="round" stroke="currentColor"/>"#
);

// Light theme toggle glyph.
icon!(
    MOON,
    "bifrost-moon",
    r#"<path d="M13.2 9.6A5.5 5.5 0 0 1 6.4 2.8A5.6 5.6 0 1 0 13.2 9.6Z" stroke-linejoin="round" stroke="currentColor"/>"#
);

// Dark theme toggle glyph.
icon!(
    SUN,
    "bifrost-sun",
    r#"<circle cx="8" cy="8" r="2.7" stroke="currentColor"/><path d="M8 1.4V2.9M8 13.1V14.6M1.4 8H2.9M13.1 8H14.6M3.4 3.4L4.4 4.4M11.6 11.6L12.6 12.6M12.6 3.4L11.6 4.4M4.4 11.6L3.4 12.6" stroke-linecap="round" stroke="currentColor"/>"#
);

// Download speed arrow.
icon!(
    ARROW_DOWN,
    "bifrost-arrow-down",
    r#"<path d="M8 2.5V12.5M4.2 9L8 12.8L11.8 9" stroke-linecap="round" stroke-linejoin="round" stroke="currentColor"/>"#
);

// Upload speed arrow.
icon!(
    ARROW_UP,
    "bifrost-arrow-up",
    r#"<path d="M8 13.5V3.5M4.2 7L8 3.2L11.8 7" stroke-linecap="round" stroke-linejoin="round" stroke="currentColor"/>"#
);

// QR code / sharing.
icon!(
    QR,
    "bifrost-qr",
    r#"<rect x="2.2" y="2.2" width="4" height="4" stroke="currentColor"/><rect x="9.8" y="2.2" width="4" height="4" stroke="currentColor"/><rect x="2.2" y="9.8" width="4" height="4" stroke="currentColor"/><path d="M9.5 9.5H11.2V11.2H9.5ZM12.4 9.5H13.8V10.9M9.5 12.4V13.8H10.9M12 12H13.8V13.8H12Z" stroke="currentColor"/>"#
);

// Latency gauge.
icon!(
    GAUGE,
    "bifrost-gauge",
    r#"<path d="M2.2 11.6A5.8 5.8 0 1 1 13.8 11.6" stroke-linecap="round" stroke="currentColor"/><path d="M8 9.8L10.6 7.2" stroke-linecap="round" stroke="currentColor"/><circle cx="8" cy="10.2" r="1" fill="currentColor"/>"#
);

// Local data / import.
icon!(
    DATABASE,
    "bifrost-database",
    r#"<path d="M8 2C10.6 2 12.8 2.9 12.8 4S10.6 6 8 6S3.2 5.1 3.2 4S5.4 2 8 2Z" stroke="currentColor"/><path d="M3.2 4V8C3.2 9.1 5.4 10 8 10S12.8 9.1 12.8 8V4M3.2 8V12C3.2 13.1 5.4 14 8 14S12.8 13.1 12.8 12V8" stroke="currentColor"/>"#
);

// Keyboard shortcuts.
icon!(
    KEYBOARD,
    "bifrost-keyboard",
    r#"<rect x="1.8" y="3.8" width="12.4" height="8.4" rx="1.6" stroke="currentColor"/><path d="M4.3 6.4H4.4M6.7 6.4H6.8M9.1 6.4H9.2M11.5 6.4H11.6M4.9 9.3H11.1" stroke-linecap="round" stroke="currentColor"/>"#
);

// Real-delay test (clock).
icon!(
    CLOCK,
    "bifrost-clock",
    r#"<circle cx="8" cy="8" r="5.6" stroke="currentColor"/><path d="M8 4.9V8L10.1 9.3" stroke-linecap="round" stroke-linejoin="round" stroke="currentColor"/>"#
);

icon!(
    MORE,
    "bifrost-more",
    r#"<path d="M3 8h.01M8 8h.01M13 8h.01" stroke="currentColor" stroke-width="2.5" stroke-linecap="round"/>"#
);
icon!(
    FILTER,
    "bifrost-filter",
    r#"<path d="M1.5 3.5h13M4 8h8M6.5 12.5h3" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/>"#
);
