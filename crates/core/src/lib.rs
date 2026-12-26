//! Everything the shell decides without asking Windows. All of it is unit-tested.
pub mod agents;
pub mod blur;
pub mod bubble;
pub mod calc;
pub mod codes;
pub mod config;
pub mod date;
pub mod devices;
pub mod edit;
pub mod feeds;
pub mod habits;
pub mod flow;
pub mod i18n;
pub mod ics;
pub mod jumps;
pub mod layout;
pub mod looks;
pub mod lyrics;
pub mod mic;
pub mod night_light;
pub mod peek;
pub mod quickadd;
pub mod release;
pub mod removal;
pub mod search;
pub mod song;
pub mod stash;
pub mod store;
pub mod tasks;
pub mod toast;
pub mod usage;

pub use smooth_shapes::{color, geom, rect, Rect};

/// The one place the product name lives.
pub const APP: &str = "Smooth";
