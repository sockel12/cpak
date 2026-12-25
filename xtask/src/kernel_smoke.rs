//! Boots an old CentOS kernel in QEMU with the static binaries of one target
//! as its entire userland. Containers share the host's kernel, so only a VM
//! can show that the binaries run on a kernel this old.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use fracht_core::checksum::Sha256;

use crate::cpio::Archive;
use crate::shell::{self, Result, root};
use crate::{dist, docker};

struct Guest {
    kernel: &'static str,
    kernel_url: &'static str,
    kernel_sha256: &'static str,
    qemu: &'static str,
    target: &'static str,
}

/// CentOS 6.10, the oldest supported system, with the 32-bit build.
const CENTOS_6: Guest = Guest {
    kernel: "2.6.32",
    kernel_url: "https://vault.centos.org/6.10/os/i386/images/pxeboot/vmlinuz",
    kernel_sha256: "36468214f2442b021f531c5ed20367abce696c76321ac0f0334cc016b4322750",
    qemu: "qemu-system-i386",
    target: dist::BASELINE,
};
/// CentOS 7.9, the oldest system that the language server supports, with the 64-bit build.
const CENTOS_7: Guest = Guest {
    kernel: "3.10",
    kernel_url: "https://vault.centos.org/7.9.2009/os/x86_64/images/pxeboot/vmlinuz",
    kernel_sha256: "ab8ea479170dc4b74d20074e399701ca87e3a8057224f5ab30794de23ee72e90",
    qemu: "qemu-system-x86_64",
    target: dist::X86_64,
};
const GUESTS: [Guest; 2] = [CENTOS_6, CENTOS_7];
/// Must match `MARKER` in xtask/guest-init.
const MARKER: &str = "KERNEL-SMOKE:";
/// Without KVM, as on the runners of the CI, the tests of the workspace take
/// about ten minutes in the VM; the limit is there to end a VM that hangs.
const TIME_LIMIT: Duration = Duration::from_secs(1200);

pub fn run(args: &[String]) -> Result<()> {
    let guest = match args {
        [] => &CENTOS_6,
        [kernel] => GUESTS.iter().find(|guest| guest.kernel == kernel).ok_or_else(|| {
            let known: Vec<&str> = GUESTS.iter().map(|guest| guest.kernel).collect();
            format!("no kernel {kernel}; choose one of {}", known.join(", "))
        })?,
        _ => return Err("usage: cargo xtask kernel-smoke [<kernel version>]".into()),
    };
    let binaries = dist::built(guest.target)?;
    let work = root().join("target/kernel-smoke").join(guest.kernel);
    fs::create_dir_all(&work)?;
    fetch_kernel(guest, &work.join("kernel"))?;
    fs::write(work.join("initramfs.cpio"), initramfs(&binaries)?)?;

    let console = boot(guest, &work)?;
    let log = work.join("console.log");
    fs::write(&log, &console)?;
    judge(guest, &console, &log)
}

fn fetch_kernel(guest: &Guest, dir: &Path) -> Result<()> {
    let path = dir.join("vmlinuz");
    if path.is_file() && sha256(&path)? == guest.kernel_sha256 {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    shell::run(
        Command::new("curl")
            .args(["--fail", "--silent", "--show-error", "--location", "--proto", "=https"])
            .arg("--output")
            .arg(&path)
            .arg(guest.kernel_url),
    )?;
    let actual = sha256(&path)?;
    if actual != guest.kernel_sha256 {
        fs::remove_file(&path)?;
        let (url, expected) = (guest.kernel_url, guest.kernel_sha256);
        return Err(format!("{url} has sha256 {actual}, expected {expected}").into());
    }
    Ok(())
}

fn sha256(path: &Path) -> Result<String> {
    Ok(Sha256::of(&fs::read(path)?).as_str().to_owned())
}

fn initramfs(binaries: &Path) -> Result<Vec<u8>> {
    let mut archive = Archive::default();
    for directory in ["bin", "dev", "proc", "root", "tests", "tmp"] {
        archive.directory(directory);
    }
    archive.character_device("dev/console", 5, 1);
    archive.character_device("dev/null", 1, 3);
    archive.character_device("dev/zero", 1, 5);
    archive.character_device("dev/random", 1, 8);
    archive.character_device("dev/urandom", 1, 9);

    archive.executable("init", &fs::read(binaries.join("guest-init"))?);
    for name in ["fracht", "fracht-registry", "fakecc"] {
        archive.executable(&format!("bin/{name}"), &fs::read(binaries.join(name))?);
    }
    let mut tests: Vec<PathBuf> = fs::read_dir(binaries.join("tests"))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<std::io::Result<_>>()?;
    tests.sort();
    for test in tests {
        let name = test.file_name().unwrap_or_default().to_string_lossy();
        archive.executable(&format!("tests/{name}"), &fs::read(&test)?);
    }
    Ok(archive.finish())
}

/// Runs the VM to completion and returns everything it wrote to its console.
fn boot(guest: &Guest, work: &Path) -> Result<String> {
    let qemu = guest.qemu;
    // The host's QEMU is used if present, otherwise one in a container.
    let container =
        (!shell::on_path(qemu)).then(|| format!("fracht-kernel-smoke-{}", std::process::id()));
    let (mut command, vm_dir) = match &container {
        None => (Command::new(qemu), work.to_owned()),
        Some(name) => {
            docker::require()?;
            let image = docker::build_image("qemu")?;
            let mut command = Command::new("docker");
            command
                .args(["run", "--rm", "--name", name, "--volume"])
                .arg(docker::mount(work, "/vm:ro"))
                .args([&image, qemu]);
            (command, PathBuf::from("/vm"))
        }
    };
    command
        .arg("-kernel")
        .arg(vm_dir.join("kernel/vmlinuz"))
        .arg("-initrd")
        .arg(vm_dir.join("initramfs.cpio"))
        // panic=-1 reboots on a kernel panic and -no-reboot turns a reboot into an exit,
        // so the VM ends whether the guest finishes or crashes.
        .args(["-append", "console=ttyS0 panic=-1", "-no-reboot"])
        .args(["-m", "512", "-display", "none", "-serial", "stdio", "-monitor", "none"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped());

    let mut vm = command.spawn().map_err(|error| format!("cannot start the VM: {error}"))?;
    let output = vm.stdout.take().ok_or("the VM has no console output")?;
    let console = thread::spawn(move || relay(output));

    let finished_in_time = wait(&mut vm)?;
    if !finished_in_time {
        let _ = vm.kill();
        if let Some(name) = &container {
            let _ = Command::new("docker").args(["rm", "--force", name]).output();
        }
    }
    let console = console.join().map_err(|_| "reading the VM console failed")?;
    if finished_in_time {
        Ok(console)
    } else {
        Err(format!("the VM did not finish within {TIME_LIMIT:?}\n{}", tail(&console)).into())
    }
}

/// Collects the console output, showing it from the first marker on to skip the kernel's boot log.
fn relay(output: impl std::io::Read) -> String {
    let mut console = String::new();
    let mut guest_started = false;
    let mut reader = BufReader::new(output);
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line).is_ok_and(|read| read > 0) {
        let text = String::from_utf8_lossy(&line);
        let text = text.trim_end();
        guest_started |= text.starts_with(MARKER);
        if guest_started {
            println!("{text}");
        }
        console.push_str(text);
        console.push('\n');
        line.clear();
    }
    console
}

fn wait(vm: &mut Child) -> Result<bool> {
    let deadline = Instant::now() + TIME_LIMIT;
    while vm.try_wait()?.is_none() {
        if Instant::now() > deadline {
            return Ok(false);
        }
        thread::sleep(Duration::from_millis(200));
    }
    Ok(true)
}

fn judge(guest: &Guest, console: &str, log: &Path) -> Result<()> {
    let kernel_line = format!("{MARKER} KERNEL ");
    let kernel = console
        .lines()
        .find_map(|line| line.strip_prefix(&kernel_line))
        .ok_or_else(|| format!("the guest never reported its kernel\n{}", tail(console)))?;
    if !kernel.starts_with(guest.kernel) {
        return Err(format!("the VM ran kernel {kernel}, not {}", guest.kernel).into());
    }
    let tally = Tally::of(console);
    for skip in &tally.skips {
        println!("skipped: {skip}");
    }
    println!(
        "kernel {kernel}: fracht self-test and {} test programs; {} tests passed, {} failed, \
         {} ignored; {} skip messages",
        tally.programs,
        tally.passed,
        tally.failed,
        tally.ignored,
        tally.skips.len()
    );
    if console.lines().any(|line| line == format!("{MARKER} RESULT PASS")) {
        println!("all checks passed on kernel {kernel}");
        Ok(())
    } else {
        Err(format!("checks failed on kernel {kernel}; full log in {}", log.display()).into())
    }
}

/// What the guest ran, counted from its console, so that a change that
/// quietly runs fewer tests shows in the numbers.
#[derive(Default)]
struct Tally {
    programs: usize,
    passed: usize,
    failed: usize,
    ignored: usize,
    skips: Vec<String>,
}

impl Tally {
    fn of(console: &str) -> Tally {
        let program_line = format!("{MARKER} RUN /tests/");
        let mut tally = Tally::default();
        for line in console.lines() {
            if line.starts_with(&program_line) {
                tally.programs += 1;
            } else if let Some(result) = line.strip_prefix("test result: ") {
                tally.passed += count(result, "passed");
                tally.failed += count(result, "failed");
                tally.ignored += count(result, "ignored");
            } else if line.contains("SKIPPED") || line.contains("skipped the ") {
                tally.skips.push(line.to_owned());
            }
        }
        tally
    }
}

/// The number before `what` in a libtest summary such as
/// `ok. 12 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.50s`.
fn count(result: &str, what: &str) -> usize {
    result
        .split(';')
        .filter_map(|part| part.trim().rsplit_once(' '))
        .find(|(_, word)| *word == what)
        .and_then(|(number, _)| number.rsplit(' ').next()?.parse().ok())
        .unwrap_or(0)
}

fn tail(console: &str) -> String {
    let lines: Vec<&str> = console.lines().collect();
    lines[lines.len().saturating_sub(30)..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tally_counts_programs_tests_and_skips_from_the_console() {
        let console = "\
KERNEL-SMOKE: RUN fracht self-test
KERNEL-SMOKE: PASS fracht self-test
KERNEL-SMOKE: RUN /tests/fracht-cli
test a ... ok
test b ... SKIPPED: no /bin/sh
test result: ok. 12 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.50s
KERNEL-SMOKE: RUN /tests/fracht-build
skipped the launcher cases: this system has no /usr/bin/env
test result: FAILED. 3 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out
";
        let tally = Tally::of(console);
        assert_eq!(
            (tally.programs, tally.passed, tally.failed, tally.ignored, tally.skips.len()),
            (2, 15, 2, 1, 2)
        );
    }
}
