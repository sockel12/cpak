use std::ffi::CStr;
use std::fs::{self, OpenOptions};
use std::io;
use std::net::UdpSocket;
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

/// Must match `MARKER` in xtask/src/kernel_smoke.rs.
const MARKER: &str = "KERNEL-SMOKE:";

pub fn run() -> ! {
    match prepare().and_then(|()| run_checks()) {
        Ok(true) => println!("{MARKER} RESULT PASS"),
        Ok(false) => println!("{MARKER} RESULT FAIL"),
        Err(error) => println!("{MARKER} RESULT FAIL (init: {error})"),
    }
    end_vm()
}

fn prepare() -> io::Result<()> {
    mount(c"proc", c"/proc", c"proc")?;
    mount(c"tmpfs", c"/tmp", c"tmpfs")?;
    bring_up_loopback()?;
    credit_entropy()
}

fn run_checks() -> io::Result<bool> {
    let kernel = fs::read_to_string("/proc/sys/kernel/osrelease")?;
    println!("{MARKER} KERNEL {}", kernel.trim());

    let mut tests: Vec<PathBuf> = fs::read_dir("/tests")?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<_>>()?;
    tests.sort();
    let mut commands = vec![("fracht self-test".to_owned(), self_test())];
    commands.extend(tests.into_iter().map(|test| (test.display().to_string(), Command::new(test))));

    let mut all_passed = true;
    for (label, mut command) in commands {
        println!("{MARKER} RUN {label}");
        let passed = command
            .env_clear()
            .env("PATH", "/bin")
            .env("HOME", "/root")
            .env("TMPDIR", "/tmp")
            .env("FRACHT_TEST_BIN_DIR", "/bin")
            // Shows what the tests write, such as why one skipped.
            .env("RUST_TEST_NOCAPTURE", "1")
            .status()
            .inspect_err(|error| println!("cannot start {label}: {error}"))
            .is_ok_and(|status| status.success());
        println!("{MARKER} {} {label}", if passed { "PASS" } else { "FAIL" });
        all_passed &= passed;
    }
    Ok(all_passed)
}

fn self_test() -> Command {
    let mut command = Command::new("/bin/fracht");
    command.arg("self-test");
    command
}

fn mount(source: &CStr, target: &CStr, filesystem: &CStr) -> io::Result<()> {
    // SAFETY: the three strings are NUL-terminated and outlive the call; no option data is passed.
    let status = unsafe {
        libc::mount(source.as_ptr(), target.as_ptr(), filesystem.as_ptr(), 0, std::ptr::null())
    };
    succeeded(status)
}

fn bring_up_loopback() -> io::Result<()> {
    // Any IPv4 socket serves as a handle for interface ioctls.
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    // SAFETY: ifreq is plain data for which all-zero bytes are a valid value.
    let mut request: libc::ifreq = unsafe { std::mem::zeroed() };
    for (slot, byte) in request.ifr_name.iter_mut().zip(b"lo") {
        *slot = *byte as libc::c_char;
    }
    // SAFETY: the kernel reads the interface name from `request` and writes the flags
    // into it; `request` is a valid ifreq for both calls.
    unsafe {
        succeeded(libc::ioctl(socket.as_raw_fd(), libc::SIOCGIFFLAGS as _, &mut request))?;
        request.ifr_ifru.ifru_flags |= libc::IFF_UP as libc::c_short;
        succeeded(libc::ioctl(socket.as_raw_fd(), libc::SIOCSIFFLAGS as _, &request))
    }
}

/// A VM without disk or network collects no entropy, and before `getrandom`
/// existed (kernel 3.17) the TLS library waits on /dev/random until some is
/// there. Nothing here is secret, so fixed bytes are credited as entropy.
fn credit_entropy() -> io::Result<()> {
    /// `RNDADDENTROPY` from <linux/random.h>.
    const ADD_ENTROPY: u32 = 0x4008_5203;

    /// `struct rand_pool_info` with its flexible buffer given a fixed size.
    #[repr(C)]
    struct Credit {
        entropy_bits: libc::c_int,
        buffer_size: libc::c_int,
        buffer: [u8; 512],
    }

    let credit = Credit { entropy_bits: 4096, buffer_size: 512, buffer: [0xa5; 512] };
    let pool = OpenOptions::new().write(true).open("/dev/random")?;
    // SAFETY: `credit` has the layout the kernel expects for this request and is only read.
    succeeded(unsafe { libc::ioctl(pool.as_raw_fd(), ADD_ENTROPY as _, &credit) })
}

fn succeeded(status: libc::c_int) -> io::Result<()> {
    if status == -1 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// QEMU runs with `-no-reboot`, so a reboot ends the VM. Unlike a power-off it
/// needs no ACPI support in the guest kernel.
fn end_vm() -> ! {
    // SAFETY: neither call takes pointers.
    unsafe {
        libc::sync();
        libc::reboot(libc::RB_AUTOBOOT);
    }
    // Only reached if the reboot failed. PID 1 must not exit: that panics the kernel.
    loop {
        std::thread::sleep(Duration::from_secs(60));
    }
}
