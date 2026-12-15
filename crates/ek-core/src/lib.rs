//! Storage, version tree, locks, jobs and presets shared by the web UI, CLI and MCP.

pub mod error;
pub mod jobs;
pub mod locks;
pub mod meta;
pub mod reference;
pub mod store;
pub mod testing;
pub mod upload;

pub use error::{Error, Result};
