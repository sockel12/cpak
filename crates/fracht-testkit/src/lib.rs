//! Test support for fracht: sandboxed projects, a fake compiler and assertions.
//! Helpers panic on failure, since a panic is how a test reports one.
#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

pub mod elf;
pub mod fakecc;
#[cfg(feature = "lsp")]
pub mod lsp;
pub mod machine;
pub mod macho;

mod bins;
mod cmd;
mod host;
mod pattern;
mod project;
mod registry;
mod sandbox;

pub use bins::fracht as fracht_program;
pub use cmd::{Assert, Cmd, Running, interrupt, process_exists, waiting_program};
pub use host::{FileHost, Flavor, HostRules, Interference, Moment};
pub use project::{Project, ProjectBuilder, package, project};
pub use registry::{Registry, RegistryBuilder, registry, unchecked_archive};
