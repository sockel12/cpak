use std::io::{self, Write};
use std::process::ExitCode;

use fracht_core::brand;
use fracht_ops::selftest::{self, CHECKS, Config};

#[derive(clap::Args)]
pub struct Args {
    /// Copy stdin to stdout. The process check runs this binary in that mode.
    #[arg(long, hide = true)]
    echo: bool,
}

pub fn run(args: &Args) -> ExitCode {
    if args.echo {
        return echo();
    }
    let executable = match std::env::current_exe() {
        Ok(path) => path,
        Err(error) => {
            let _ = writeln!(io::stderr(), "error: cannot locate the running executable: {error}");
            return ExitCode::FAILURE;
        }
    };
    let config = Config {
        echo_command: vec![executable.into(), "self-test".into(), "--echo".into()],
        scratch_root: std::env::temp_dir(),
    };

    // Write errors are ignored: the exit code carries the result.
    let mut out = io::stdout().lock();
    let _ = writeln!(
        out,
        "{} {} self-test on {}",
        brand::TOOL_NAME,
        env!("CARGO_PKG_VERSION"),
        platform()
    );
    let mut failed = 0;
    for check in CHECKS {
        // Flushed before running so a hanging check is visible by name.
        let _ = write!(out, "  {:<12} ", check.name);
        let _ = out.flush();
        let _ = match check.run(&config) {
            Ok(()) => writeln!(out, "ok"),
            Err(failure) => {
                failed += 1;
                writeln!(out, "FAIL: {failure}")
            }
        };
    }

    if failed == 0 {
        let _ = writeln!(out, "self-test: PASS");
        ExitCode::SUCCESS
    } else {
        let _ = writeln!(out, "self-test: FAIL ({failed} of {} checks)", CHECKS.len());
        ExitCode::FAILURE
    }
}

fn echo() -> ExitCode {
    match io::copy(&mut io::stdin().lock(), &mut io::stdout().lock()) {
        Ok(_) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

pub fn platform() -> String {
    let libc = if cfg!(target_env = "musl") { " musl" } else { "" };
    let kernel = selftest::kernel_release().map(|release| format!(", kernel {release}"));
    format!(
        "{} {}{libc}{}",
        std::env::consts::ARCH,
        std::env::consts::OS,
        kernel.unwrap_or_default()
    )
}
