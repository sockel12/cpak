//! `fracht lsp`: a language server for `Fracht.toml`, `config.toml` and
//! `credentials.toml`, built on the parser `fracht build` uses. What is
//! computed from a document's text is pure; `package` and `server` read the
//! disk, and only to look, never to write.

mod complete;
mod context;
mod diagnose;
mod hover;
mod kind;
mod package;
mod place;
mod protocol;
mod schema;
mod server;
mod symbols;
mod text;
mod uri;

pub use protocol::FramingError;
pub use server::{Ending, serve};
