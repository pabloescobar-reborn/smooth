//! Everything the shell asks of Windows, one module per feature.
//!
//! Slow or blocking calls run on worker threads and report back through a `Post` closure.
//! Nothing here knows about the interface.
pub mod account;
pub mod agents;
pub mod apps;
pub mod audio;
pub mod clipboard;
pub mod devices;
pub mod dns;
pub mod files;
mod gpu;
pub mod headset;
pub mod image;
pub mod jumps;
pub mod keys;
pub mod logon;
pub mod media;
pub mod net;
pub mod night_light;
pub mod notify;
pub mod ocr;
pub mod pair;
pub mod power;
pub mod privacy;
pub mod quiet;
pub mod settings;
pub mod sqlite;
pub mod stats;
pub mod taskbar;
pub mod tray;
pub mod util;
pub mod wallpaper;
pub mod web;
pub mod wins;

use std::sync::Arc;

/// How a worker thread reports back.
pub type Post<T> = Arc<dyn Fn(T) + Send + Sync>;

pub use windows::core::{Error, Result};
