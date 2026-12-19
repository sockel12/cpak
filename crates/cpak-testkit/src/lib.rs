//! Test support for cpak: sandboxed projects, a fake compiler and assertions.
//! Helpers panic on failure, since a panic is how a test reports one.
#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

pub mod fakecc;

mod bins;
mod cmd;
mod pattern;
mod project;
mod registry;
mod sandbox;

pub use bins::cpak as cpak_program;
pub use cmd::{Assert, Cmd};
pub use project::{Project, ProjectBuilder, package, project};
pub use registry::{Registry, RegistryBuilder, registry};
