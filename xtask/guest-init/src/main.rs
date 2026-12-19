//! PID 1 of the kernel smoke test VM. It sets up the little a userland needs,
//! runs `fracht self-test` and every executable in `/tests`, and reports on the
//! console, where `cargo xtask kernel-smoke` reads the result.

#[cfg(target_os = "linux")]
mod guest;

#[cfg(target_os = "linux")]
fn main() {
    guest::run()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("guest-init only works as the init process of a Linux VM");
    std::process::exit(1);
}
