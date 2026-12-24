//! Exercises every OS facility the tool relies on. Rust does not support
//! kernels older than 3.2, so on such hosts this is what shows the binary
//! works instead of assuming it.

mod https;

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, File, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use fracht_core::archive;
use fracht_core::checksum::Sha256;

pub struct Config {
    /// Program and arguments that copy stdin to stdout.
    pub echo_command: Vec<OsString>,
    pub scratch_root: PathBuf,
}

#[derive(Debug, thiserror::Error)]
pub enum Failure {
    #[error("{action}: {source}")]
    Io { action: &'static str, source: io::Error },
    #[error("{0}")]
    Unexpected(String),
}

pub struct Check {
    pub name: &'static str,
    run: fn(&Config) -> Result<(), Failure>,
}

impl Check {
    pub fn run(&self, config: &Config) -> Result<(), Failure> {
        (self.run)(config)
    }
}

pub const CHECKS: &[Check] = &[
    Check { name: "threads", run: threads },
    Check { name: "parallelism", run: parallelism },
    Check { name: "process", run: process },
    Check { name: "filesystem", run: filesystem },
    Check { name: "file-lock", run: file_lock },
    Check { name: "hashing", run: hashing },
    Check { name: "archives", run: archives },
    Check { name: "time", run: time },
    Check { name: "signal", run: signal },
    Check { name: "https", run: https::round_trip },
];

pub fn kernel_release() -> Option<String> {
    let release = fs::read_to_string("/proc/sys/kernel/osrelease").ok()?;
    Some(release.trim().to_owned())
}

trait During<T> {
    fn during(self, action: &'static str) -> Result<T, Failure>;
}

impl<T> During<T> for io::Result<T> {
    fn during(self, action: &'static str) -> Result<T, Failure> {
        self.map_err(|source| Failure::Io { action, source })
    }
}

fn ensure(condition: bool, problem: &str) -> Result<(), Failure> {
    if condition { Ok(()) } else { Err(Failure::Unexpected(problem.to_owned())) }
}

struct Scratch {
    path: PathBuf,
}

impl Scratch {
    fn create(config: &Config, check: &str) -> Result<Self, Failure> {
        let name = format!("self-test-{}-{check}", std::process::id());
        let path = config.scratch_root.join(name);
        fs::create_dir_all(&path).during("create scratch directory")?;
        Ok(Self { path })
    }

    fn join(&self, relative: &str) -> PathBuf {
        self.path.join(relative)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn threads(_: &Config) -> Result<(), Failure> {
    const WORKERS: usize = 4;
    let finished = Arc::new((Mutex::new(0usize), Condvar::new()));
    let (sender, receiver) = mpsc::channel();

    let workers: Vec<_> = (0..WORKERS)
        .map(|id| {
            let finished = Arc::clone(&finished);
            let sender = sender.clone();
            thread::spawn(move || {
                let (count, changed) = &*finished;
                *count.lock().unwrap_or_else(PoisonError::into_inner) += 1;
                changed.notify_all();
                sender.send(id).is_ok()
            })
        })
        .collect();
    drop(sender);

    let (count, changed) = &*finished;
    let guard = count.lock().unwrap_or_else(PoisonError::into_inner);
    let (guard, wait) = changed
        .wait_timeout_while(guard, Duration::from_secs(10), |done| *done < WORKERS)
        .unwrap_or_else(PoisonError::into_inner);
    ensure(!wait.timed_out(), "worker threads did not finish within 10 seconds")?;
    drop(guard);

    for worker in workers {
        let sent = worker.join().unwrap_or(false);
        ensure(sent, "a worker thread failed")?;
    }
    ensure(receiver.iter().count() == WORKERS, "channel lost messages")
}

fn parallelism(_: &Config) -> Result<(), Failure> {
    thread::available_parallelism().map(drop).during("query available parallelism")
}

fn process(config: &Config) -> Result<(), Failure> {
    const MESSAGE: &[u8] = b"over the pipe and back\n";
    let (program, args) = config
        .echo_command
        .split_first()
        .ok_or_else(|| Failure::Unexpected("no echo command configured".to_owned()))?;

    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .during("spawn child process")?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(MESSAGE).during("write to child process")?;
    }
    let output = child.wait_with_output().during("wait for child process")?;

    ensure(output.status.success(), "child process exited with an error")?;
    ensure(output.stdout == MESSAGE, "child process did not echo its input")
}

/// A signal sent to the process itself reaches the handler that `fracht test`
/// installs, and the process goes on.
#[cfg(unix)]
fn signal(_: &Config) -> Result<(), Failure> {
    let interrupts =
        crate::interrupt::catch(|| {}).map_err(|error| Failure::Unexpected(error.to_string()))?;
    ensure(!interrupts.occurred(), "an interruption was seen before any was sent")?;
    crate::interrupt::raise().during("raise SIGINT")?;
    let deadline = Instant::now() + Duration::from_secs(10);
    while !interrupts.occurred() {
        ensure(Instant::now() < deadline, "SIGINT did not reach the handler within 10 seconds")?;
        thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

#[cfg(not(unix))]
fn signal(_: &Config) -> Result<(), Failure> {
    Ok(())
}

fn filesystem(config: &Config) -> Result<(), Failure> {
    const CONTENT: &[u8] = b"fracht";
    let scratch = Scratch::create(config, "filesystem")?;
    let dir = scratch.join("nested/dir");
    fs::create_dir_all(&dir).during("create nested directories")?;

    let written = dir.join("written");
    let renamed = dir.join("renamed");
    let copied = dir.join("copied");
    let linked = dir.join("linked");
    fs::write(&written, CONTENT).during("write file")?;
    fs::rename(&written, &renamed).during("rename file")?;
    fs::copy(&renamed, &copied).during("copy file")?;
    fs::hard_link(&renamed, &linked).during("create hard link")?;
    unix_only(&dir, &renamed)?;

    ensure(fs::read(&linked).during("read file")? == CONTENT, "file content changed")?;
    fs::metadata(&copied).and_then(|meta| meta.modified()).during("read modification time")?;
    let entries = fs::read_dir(&dir).during("list directory")?.count();
    ensure(entries >= 3, "directory listing is missing entries")?;
    fs::remove_dir_all(&scratch.path).during("remove directory tree")
}

#[cfg(unix)]
fn unix_only(dir: &Path, target: &Path) -> Result<(), Failure> {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let link = dir.join("symlink");
    symlink(target, &link).during("create symbolic link")?;
    ensure(fs::read_link(&link).during("read symbolic link")? == target, "symlink target changed")?;
    let link_itself = fs::symlink_metadata(&link).during("inspect symbolic link")?;
    ensure(link_itself.is_symlink(), "a symbolic link was taken for its target")?;

    fs::set_permissions(target, fs::Permissions::from_mode(0o750)).during("set permissions")?;
    let mode = fs::metadata(target).during("read permissions")?.permissions().mode();
    ensure(mode & 0o777 == 0o750, "permissions were not applied")
}

#[cfg(not(unix))]
fn unix_only(_: &Path, _: &Path) -> Result<(), Failure> {
    Ok(())
}

fn file_lock(config: &Config) -> Result<(), Failure> {
    let scratch = Scratch::create(config, "file-lock")?;
    let path = scratch.join("lock");
    let holder = File::create(&path).during("create lock file")?;
    let contender = File::open(&path).during("open lock file")?;

    holder.lock().during("take exclusive lock")?;
    ensure(
        matches!(contender.try_lock(), Err(TryLockError::WouldBlock)),
        "a held lock did not block a second handle",
    )?;
    holder.unlock().during("release lock")?;
    ensure(contender.try_lock().is_ok(), "a released lock could not be taken")
}

fn hashing(_: &Config) -> Result<(), Failure> {
    const ABC_SHA256: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    let digest = Sha256::of(b"abc");
    ensure(digest.as_str() == ABC_SHA256, "SHA-256 produced a wrong digest")?;

    // HashMap seeds itself from the OS random source, which differs on old kernels.
    let squares: HashMap<u32, u32> = (0..1000).map(|n| (n, n * n)).collect();
    ensure(squares.get(&30) == Some(&900), "hash map lookup failed")
}

/// One tiny archive of each format, which only the machine's own arithmetic
/// can unpack, so that an old CPU or kernel shows up here and not in a download.
fn archives(_: &Config) -> Result<(), Failure> {
    const FORMATS: [(&str, &[u8]); 6] = [
        ("tar", include_bytes!("../../../fracht-core/tests/archives/good.tar")),
        ("tar.gz", include_bytes!("../../../fracht-core/tests/archives/good.tar.gz")),
        ("tar.xz", include_bytes!("../../../fracht-core/tests/archives/good.tar.xz")),
        ("tar.bz2", include_bytes!("../../../fracht-core/tests/archives/good.tar.bz2")),
        ("tar.zst", include_bytes!("../../../fracht-core/tests/archives/good.tar.zst")),
        ("zip", include_bytes!("../../../fracht-core/tests/archives/good.zip")),
    ];
    for (format, bytes) in FORMATS {
        let entries = archive::unpack_upstream(bytes)
            .map_err(|error| Failure::Unexpected(format!("unpack a .{format}: {error}")))?;
        let widget = entries.iter().find(|entry| entry.path == "widget-1.0/src/widget.c");
        let alias = entries.iter().find(|entry| entry.path == "widget-1.0/include/alias.h");
        let header = entries.iter().find(|entry| entry.path == "widget-1.0/include/widget.h");
        ensure(
            entries.len() == 4
                && widget.is_some_and(|entry| entry.contents.starts_with(b"#include"))
                && alias.map(|entry| &entry.contents) == header.map(|entry| &entry.contents),
            &format!("a .{format} did not unpack to what it holds"),
        )?;
    }
    Ok(())
}

fn time(_: &Config) -> Result<(), Failure> {
    const PAUSE: Duration = Duration::from_millis(20);
    let start = Instant::now();
    thread::sleep(PAUSE);
    ensure(start.elapsed() >= PAUSE, "monotonic clock ran backwards or too slowly")?;
    ensure(SystemTime::now().duration_since(UNIX_EPOCH).is_ok(), "system clock is before 1970")
}
