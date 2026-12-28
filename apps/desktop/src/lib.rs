pub mod caption;
pub mod catalog;
#[cfg(any(windows, target_os = "macos"))]
pub mod instance;
pub mod locale;
pub mod profile;
#[path = "ui/reader/resolution.rs"]
pub mod resolution;
pub mod theme;
