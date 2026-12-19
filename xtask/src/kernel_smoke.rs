//! Boots the CentOS 6 kernel (2.6.32) in QEMU with the i686 binaries as its
//! entire userland. Containers share the host's kernel, so only a VM can show
//! that the binaries run on a kernel this old.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::cpio::Archive;
use crate::shell::{self, Result, root};
use crate::{dist, docker};

const KERNEL_URL: &str = "https://vault.centos.org/6.10/os/i386/images/pxeboot/vmlinuz";
const KERNEL_SHA256: &str = "36468214f2442b021f531c5ed20367abce696c76321ac0f0334cc016b4322750";
const EXPECTED_KERNEL: &str = "2.6.32";
/// Must match `MARKER` in xtask/guest-init.
const MARKER: &str = "KERNEL-SMOKE:";
const QEMU: &str = "qemu-system-i386";
const TIME_LIMIT: Duration = Duration::from_secs(600);

pub fn run() -> Result<()> {
    let binaries = dist::built_baseline()?;
    let work = root().join("target/kernel-smoke");
    fs::create_dir_all(&work)?;
    fetch_kernel(&work.join("kernel"))?;
    fs::write(work.join("initramfs.cpio"), initramfs(&binaries)?)?;

    let console = boot(&work)?;
    fs::write(work.join("console.log"), &console)?;
    judge(&console)
}

fn fetch_kernel(dir: &Path) -> Result<()> {
    let path = dir.join("vmlinuz");
    if path.is_file() && sha256(&path)? == KERNEL_SHA256 {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    shell::run(
        Command::new("curl")
            .args(["--fail", "--silent", "--show-error", "--location", "--proto", "=https"])
            .arg("--output")
            .arg(&path)
            .arg(KERNEL_URL),
    )?;
    let actual = sha256(&path)?;
    if actual != KERNEL_SHA256 {
        fs::remove_file(&path)?;
        return Err(format!("{KERNEL_URL} has sha256 {actual}, expected {KERNEL_SHA256}").into());
    }
    Ok(())
}

fn sha256(path: &Path) -> Result<String> {
    Ok(Sha256::digest(fs::read(path)?).iter().map(|byte| format!("{byte:02x}")).collect())
}

fn initramfs(binaries: &Path) -> Result<Vec<u8>> {
    let mut archive = Archive::default();
    for directory in ["bin", "dev", "proc", "root", "tests", "tmp"] {
        archive.directory(directory);
    }
    archive.character_device("dev/console", 5, 1);
    archive.character_device("dev/null", 1, 3);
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
fn boot(work: &Path) -> Result<String> {
    // The host's QEMU is used if present, otherwise one in a container.
    let container =
        (!shell::on_path(QEMU)).then(|| format!("fracht-kernel-smoke-{}", std::process::id()));
    let (mut command, vm_dir) = match &container {
        None => (Command::new(QEMU), work.to_owned()),
        Some(name) => {
            docker::require()?;
            let image = docker::build_image("qemu")?;
            let mut command = Command::new("docker");
            command
                .args(["run", "--rm", "--name", name, "--volume"])
                .arg(docker::mount(work, "/vm:ro"))
                .args([&image, QEMU]);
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

fn judge(console: &str) -> Result<()> {
    let kernel_line = format!("{MARKER} KERNEL ");
    let kernel = console
        .lines()
        .find_map(|line| line.strip_prefix(&kernel_line))
        .ok_or_else(|| format!("the guest never reported its kernel\n{}", tail(console)))?;
    if !kernel.starts_with(EXPECTED_KERNEL) {
        return Err(format!("the VM ran kernel {kernel}, not {EXPECTED_KERNEL}").into());
    }
    if console.lines().any(|line| line == format!("{MARKER} RESULT PASS")) {
        println!("all checks passed on kernel {kernel}");
        Ok(())
    } else {
        Err(format!(
            "checks failed on kernel {kernel}; full log in target/kernel-smoke/console.log"
        )
        .into())
    }
}

fn tail(console: &str) -> String {
    let lines: Vec<&str> = console.lines().collect();
    lines[lines.len().saturating_sub(30)..].join("\n")
}
