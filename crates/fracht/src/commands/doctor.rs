use std::process::ExitCode;

use fracht_core::doctor::render;
use fracht_ops::doctor::{self, Inputs};

use crate::commands::self_test;
use crate::{Context, shell};

pub fn doctor(context: &Context) -> ExitCode {
    let report = doctor::examine(Inputs {
        tool_version: env!("CARGO_PKG_VERSION"),
        platform: self_test::platform(),
        start: &context.cwd,
    });
    let _ = shell::stdout(&render(&report));
    if report.problems().is_empty() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
