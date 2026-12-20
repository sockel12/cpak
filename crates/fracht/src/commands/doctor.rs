use std::process::ExitCode;

use fracht_core::doctor::render;
use fracht_core::target::TargetName;
use fracht_ops::doctor::{self, Inputs};

use crate::commands::self_test;
use crate::{Context, shell};

#[derive(clap::Args)]
pub struct DoctorArgs {
    /// Show the cross compiler for this target, <TRIPLE>-g++, instead of the native one
    #[arg(long, value_name = "TRIPLE")]
    target: Option<TargetName>,
}

pub fn doctor(context: &Context, args: &DoctorArgs) -> ExitCode {
    let report = doctor::examine(Inputs {
        tool_version: env!("CARGO_PKG_VERSION"),
        platform: self_test::platform(),
        start: &context.cwd,
        target: args.target.clone(),
    });
    let _ = shell::stdout(&render(&report));
    if report.problems().is_empty() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
