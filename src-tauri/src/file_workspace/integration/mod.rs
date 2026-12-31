//! Bounded W1-10 integration adapters.
//!
//! This module composes the existing W1 services into a process-local Tauri
//! surface.  It is deliberately not a new authority: Browse owns ephemeral
//! refs, the read gate owns byte-read admission, ThumbnailService owns
//! thumbnail work, and PreviewSession owns only disposable lifecycle state.

mod browse;
mod change;
pub mod commands;
mod compare;
pub(crate) use compare::MAX_FILE_BYTES as COMPARE_MAX_FILE_BYTES;
mod audio_compat;
mod connected_locations;
mod folder;
mod known_locations;
mod launch;
#[cfg(windows)]
pub(crate) use launch::open_search_path;
pub(crate) use launch::supports_preview_open;
mod location;
pub mod media;
pub(crate) mod places;
mod preview;
mod preview_preload;
mod runtime;
mod runtime_owner;
mod search_focus;
#[cfg(target_os = "windows")]
mod shell_menu;
pub(crate) mod storage;
pub mod system_clipboard;
mod thumbnail;
pub mod types;

pub use known_locations::{KnownLocation, KnownLocationKind};
pub use runtime::FileWorkspaceRuntime;
pub use runtime_owner::{main_generation_from_window, FileWorkspaceRuntimeOwner};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod preview_lifecycle_tests;

#[cfg(test)]
mod native_preview_tests;

#[cfg(test)]
mod folder_preview_tests;

#[cfg(test)]
mod performance;
