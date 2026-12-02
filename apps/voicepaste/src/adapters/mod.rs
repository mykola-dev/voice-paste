#[cfg(target_os = "windows")]
mod application_icon;
pub mod audio;
mod config_publication;
#[cfg(target_os = "windows")]
mod diagnostics;
mod files;
#[cfg(target_os = "windows")]
mod hotkey;
#[cfg(target_os = "windows")]
pub mod launch;
#[cfg(target_os = "windows")]
mod memory;
#[cfg(any(target_os = "macos", test))]
mod model_parts;
mod model_preparation;
#[cfg(target_os = "windows")]
pub mod models;
#[cfg(target_os = "macos")]
#[path = "models/macos.rs"]
pub mod models;
pub mod overlay;
pub mod paste;
#[cfg(target_os = "windows")]
pub mod platform;
#[cfg(target_os = "macos")]
#[path = "platform/macos.rs"]
pub mod platform;
#[cfg(target_os = "windows")]
pub(crate) mod runtime_assets;
pub(crate) mod settings_theme;
pub mod settings_window;
#[cfg(target_os = "windows")]
mod startup;
pub mod statistics;
#[cfg(target_os = "windows")]
pub mod storage;
pub(crate) mod ui_session;
mod unique_audio;
#[cfg(target_os = "macos")]
pub mod storage {
    pub use super::platform::storage::Storage;
}
#[cfg(target_os = "windows")]
pub mod tray_icons;
pub mod worker;

#[cfg(all(test, target_os = "windows"))]
mod boundaries;
