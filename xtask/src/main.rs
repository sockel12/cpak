mod artifactory;
mod centos6;
mod ci;
mod conan;
mod cpio;
mod dist;
mod docker;
mod elf;
mod gitea;
mod kernel_smoke;
mod scenario;
mod shell;
mod third_party;
mod vendor_googletest;

use std::process::ExitCode;

const USAGE: &str = "\
usage: cargo xtask <command>

  ci            format check, clippy and all tests on this machine
  dist          build the static Linux binaries (in Docker)
  centos6       run the i686 binaries in a CentOS 6 container (old userland, GCC 4.4.7)
  kernel-smoke [3.10]
                run the i686 binaries on kernel 2.6.32 under QEMU, or with 3.10
                the x86_64 binaries on kernel 3.10
  gitea         publish to and consume from a registry hosted on Gitea (in Docker)
  artifactory   publish to and consume from a registry hosted on Artifactory OSS (in Docker)
  conan [--conan1 <conan>] [--conan2 <conan>] [--cache <dir>] [--fracht <fracht>]
                run [conan] against real Conan 1 and Conan 2 (needs network and a C++ compiler)
  vendor-googletest <version>
                rebuild an embedded googletest archive from the upstream release
  third-party [--check]
                rewrite LICENSE_THIRD_PARTY.txt from the dependencies, or check it";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("ci") => ci::run(),
        Some("dist") => dist::run(&args[1..]),
        Some("centos6") => centos6::run(),
        Some("kernel-smoke") => kernel_smoke::run(&args[1..]),
        Some("gitea") => gitea::run(),
        Some("artifactory") => artifactory::run(),
        Some("conan") => conan::run(&args[1..]),
        Some("vendor-googletest") => vendor_googletest::run(&args[1..]),
        Some("third-party") => third_party::run(&args[1..]),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}
