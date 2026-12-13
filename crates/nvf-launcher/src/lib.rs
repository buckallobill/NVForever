//! Shared launcher models and platform front ends. Android does not link the desktop UI or updater.

#[cfg(feature = "desktop")]
mod app;
pub mod bench;
pub mod catalog;
#[cfg(feature = "desktop")]
mod codemods;
pub mod display;
#[cfg(feature = "desktop")]
mod custom_theme;
#[cfg(feature = "desktop")]
mod dlss;
#[cfg(feature = "desktop")]
mod fomod;
#[cfg(feature = "desktop")]
mod fonts;
#[cfg(feature = "desktop")]
mod home_folder;
pub mod launch;
#[cfg(feature = "desktop")]
mod modlist;
#[cfg(any(feature = "mobile", test))]
pub mod mobile;
pub mod news;
#[cfg(feature = "desktop")]
mod path_box;
#[cfg(feature = "desktop")]
mod readable;
#[cfg(feature = "desktop")]
mod picture_loader;
#[cfg(feature = "desktop")]
mod reports;
pub mod start;
#[cfg(feature = "desktop")]
mod system_dialog;
mod theme;
#[cfg(feature = "desktop")]
mod theme_picture;
#[cfg(feature = "desktop")]
mod tools;
#[cfg(feature = "desktop")]
mod update;

#[cfg(feature = "desktop")]
pub use app::App;
