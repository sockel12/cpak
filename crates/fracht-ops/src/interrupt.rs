//! Catching Ctrl-C, so that a command that runs child programs can wait for
//! the one that is running instead of ending at once.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use fracht_core::interrupt::EXIT_CODE;

#[derive(Debug, thiserror::Error)]
pub enum CatchError {
    #[error("cannot catch Ctrl-C: {0}\n  Ctrl-C will end fracht at once, as it does without this")]
    Io(#[from] std::io::Error),
    #[cfg(not(unix))]
    #[error("Ctrl-C cannot be caught on this system\n  it will end fracht at once")]
    Unsupported,
}

/// Counts the Ctrl-C presses since `catch`.
#[derive(Clone)]
pub struct Interrupts(Arc<AtomicUsize>);

impl Interrupts {
    pub fn occurred(&self) -> bool {
        self.0.load(Ordering::SeqCst) > 0
    }
}

/// From now on a first Ctrl-C only counts and calls `first`, and a second ends
/// the process at once. The terminal sends the signal to the whole foreground
/// process group, so the child programs get it themselves. A thread of its
/// own reads the signals from a pipe, which is why `first` may print.
#[cfg(unix)]
pub fn catch(first: impl Fn() + Send + 'static) -> Result<Interrupts, CatchError> {
    use signal_hook::consts::SIGINT;
    use signal_hook::iterator::Signals;

    let mut signals = Signals::new([SIGINT])?;
    let count = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&count);
    std::thread::Builder::new().name("interrupts".to_owned()).spawn(move || {
        for _ in signals.forever() {
            if seen.fetch_add(1, Ordering::SeqCst) == 0 {
                first();
            } else {
                std::process::exit(i32::from(EXIT_CODE));
            }
        }
    })?;
    Ok(Interrupts(count))
}

#[cfg(not(unix))]
pub fn catch(_: impl Fn() + Send + 'static) -> Result<Interrupts, CatchError> {
    let _ = (EXIT_CODE, Ordering::SeqCst);
    Err(CatchError::Unsupported)
}

/// Sends `SIGINT` to this process, as Ctrl-C does.
#[cfg(unix)]
pub fn raise() -> std::io::Result<()> {
    signal_hook::low_level::raise(signal_hook::consts::SIGINT)
}
