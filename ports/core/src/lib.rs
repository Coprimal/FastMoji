//! Platform-independent part of the FastMoji Windows and Linux ports: a Rust port of
//! `FastMoji/Core` (search, trigger and emoticon detectors, history, settings), of the picker
//! model, and of the decisions `AppCoordinator` takes on each key ([`engine`]).
//!
//! The emoji, symbol and kaomoji data are the macOS app's own files, embedded at build time.

pub mod catalog;
pub mod emoticon;
pub mod engine;
pub mod history;
pub mod picker;
pub mod search;
pub mod settings;
pub mod trigger;
pub mod view;

/// The version shown in Settings.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const PROJECT_URL: &str = "https://github.com/Coprimal/FastMoji";
