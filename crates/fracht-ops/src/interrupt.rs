//! Catching Ctrl-C, so that a command that runs child programs can wait for
//! the one that is running instead of ending at once.

use std::process::ExitStatus;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, thiserror::Error)]
pub enum CatchError {
    #[error("cannot catch Ctrl-C: {0}\n  Ctrl-C will end fracht at once, as it does without this")]
    Io(#[from] std::io::Error),
    #[cfg(not(unix))]
    #[error("Ctrl-C cannot be caught on this system\n  it will end fracht at once")]
    Unsupported,
}

/// Whether Ctrl-C was pressed since `catch`.
#[derive(Clone)]
pub struct Interrupts(Arc<AtomicBool>);

impl Interrupts {
    pub fn occurred(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    /// [`Self::occurred`] for the moment a child has ended. The terminal sends
    /// Ctrl-C to the child and to fracht at once, and the child's end can be
    /// seen here before the handler has run, so a child that `SIGINT` ended
    /// is given a moment for it.
    #[cfg(unix)]
    pub fn occurred_when_ended(&self, child: ExitStatus) -> bool {
        use std::os::unix::process::ExitStatusExt;
        use std::time::{Duration, Instant};

        const GRACE: Duration = Duration::from_millis(250);
        if child.signal() == Some(signal_hook::consts::SIGINT) {
            let deadline = Instant::now() + GRACE;
            while !self.occurred() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        self.occurred()
    }

    #[cfg(not(unix))]
    pub fn occurred_when_ended(&self, _: ExitStatus) -> bool {
        self.occurred()
    }
}

/// From now on a first Ctrl-C is only noted and calls `first`, and a second
/// ends the process at once. The terminal sends the signal to the whole
/// foreground process group, so the child programs get it themselves. The
/// handler itself notes the signal, so that it is known as early as can be; a
/// thread of its own reads the signals from a pipe, which is why `first` may
/// print.
#[cfg(unix)]
pub fn catch(first: impl Fn() + Send + 'static) -> Result<Interrupts, CatchError> {
    use fracht_core::interrupt::EXIT_CODE;
    use signal_hook::consts::SIGINT;
    use signal_hook::iterator::Signals;

    let occurred = Arc::new(AtomicBool::new(false));
    signal_hook::flag::register(SIGINT, Arc::clone(&occurred))?;
    let mut signals = Signals::new([SIGINT])?;
    std::thread::Builder::new().name("interrupts".to_owned()).spawn(move || {
        let mut presses = signals.forever();
        if presses.next().is_some() {
            first();
        }
        if presses.next().is_some() {
            std::process::exit(i32::from(EXIT_CODE));
        }
    })?;
    Ok(Interrupts(occurred))
}

#[cfg(not(unix))]
pub fn catch(_: impl Fn() + Send + 'static) -> Result<Interrupts, CatchError> {
    Err(CatchError::Unsupported)
}

/// Sends `SIGINT` to this process, as Ctrl-C does.
#[cfg(unix)]
pub fn raise() -> std::io::Result<()> {
    signal_hook::low_level::raise(signal_hook::consts::SIGINT)
}
