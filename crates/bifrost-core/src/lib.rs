//! Bifrost core: share-link and subscription parsing, profile model,
//! sing-box/Xray config generation, v2rayN import and persistence.
//! No Rune dependency lives here so the core is testable on its own.

pub mod backend;
pub mod config;
pub mod engine;
pub mod link;
pub mod model;
pub mod store;
pub mod subscription;
pub mod system_proxy;
pub mod v2rayn;

pub use backend::{Backend, Busy, DelayState, EngineStatus, Snapshot, Wake};
pub use config::{
    ConfigError, PoolOptions, SingleOptions, build_singbox_pool, build_singbox_single,
    build_xray_single, is_connectable, sing_box_supported, xray_required, xray_supported,
};
pub use engine::{
    ConnectionTotals, CoreAvailability, CoreKind, Engine, EngineError, EngineEvent, PoolHandleInfo,
    RealTestOptions, Traffic, core_available, find_core,
};
pub use link::{LinkError, parse_link, parse_links};
pub use model::{
    Notice, NoticeKind, PersistedState, Profile, Protocol, Settings, SubKind, SubUsage,
    Subscription, ThemePref, TlsMode, fnv1a64, now_unix, stable_id,
};
pub use store::{default_config_dir, load_state, save_state, state_path};
pub use subscription::{
    FetchedSubscription, SubError, SubHeaderInfo, fetch_subscription, parse_content_disposition,
    parse_profile_title, parse_subscription_body, parse_subscription_headers,
    parse_subscription_text, parse_subscription_userinfo, parse_update_interval,
};
pub use v2rayn::{
    ImportResult, ImportSummary, V2rayNError, import_to_state, read_v2rayn, v2rayn_default_path,
};

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
