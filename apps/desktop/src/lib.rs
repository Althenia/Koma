#[path = "ui/reader/facts.rs"]
pub mod book;
pub mod cache;
pub mod caption;
#[cfg(any(windows, target_os = "macos"))]
pub mod catalog;
pub mod copies;
#[cfg(any(windows, target_os = "macos"))]
pub mod display;
pub mod flight;
pub mod frame;
#[cfg(any(windows, target_os = "macos"))]
pub mod instance;
#[cfg(any(windows, target_os = "macos"))]
pub mod loading;
pub mod locale;
#[path = "ui/downloads/magnet.rs"]
pub mod magnet;
pub mod options;
#[path = "ui/reader/turn.rs"]
pub mod page_turn;
pub mod pictures;
pub mod profile;
pub mod queue;
#[path = "ui/reader/resolution.rs"]
pub mod resolution;
#[cfg(any(windows, target_os = "macos"))]
pub mod restore;
#[path = "ui/restore/lens.rs"]
pub mod restore_lens;
#[path = "ui/restore/plan.rs"]
pub mod restore_plan;
pub mod saving;
#[cfg(any(windows, target_os = "macos"))]
pub mod stand_in;
#[cfg(any(windows, target_os = "macos"))]
pub mod start;
pub mod theme;
#[cfg(any(windows, target_os = "macos"))]
pub mod update;
#[path = "ui/downloads/viewport.rs"]
pub mod viewport;
#[path = "ui/collections/plan.rs"]
pub mod wall;
