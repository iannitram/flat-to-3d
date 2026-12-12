//! Flat to 3D engine: installed games, recipes, stereo routes and the launch wrapper.

pub mod api;
pub mod catalog;
pub mod cli;
pub mod epic_user_settings;
pub mod exec;
pub mod face;
pub mod fsx;
pub mod ini_patch;
pub mod injectors;
pub mod install;
pub mod launch_options;
pub mod paths;
pub mod recipes;
pub mod runs;
pub mod state;
pub mod status;
pub mod steam;
pub mod switches;
pub mod sys;
pub mod systems;
#[doc(hidden)]
pub mod testing;
pub mod undo;
pub mod wrapper;

pub use face::{collection, logs, rows};

use std::fmt;

/// The one error a stub returns, so tests and callers can tell "not built yet" apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotBuilt(pub &'static str);

impl fmt::Display for NotBuilt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "not built yet: {}", self.0)
    }
}

impl std::error::Error for NotBuilt {}
