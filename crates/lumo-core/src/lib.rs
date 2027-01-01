//! Storage, version tree, locks, jobs and presets shared by the desktop UI, CLI and MCP.

pub mod atomic;
pub mod error;
pub mod jobs;
pub mod locks;
pub mod meta;
pub mod reference;
pub mod store;
pub mod testing;
pub mod upload;

pub use error::{Error, Result};
