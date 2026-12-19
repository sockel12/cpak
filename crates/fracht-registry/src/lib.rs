//! The fracht registry server: serves an index and archives from a data
//! directory and implements the publish API of
//! docs/content/reference/registry-protocol.md.

pub mod config;
pub mod http;
pub mod registry;
pub mod route;
pub mod server;
pub mod storage;
pub mod upload;

#[cfg(test)]
mod testdir;

pub use config::{BaseUrl, ServerConfig, Token, parse_tokens};
pub use registry::Registry;
pub use server::{ServeError, ServerHandle, serve};
