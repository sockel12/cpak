use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Set to keep sandbox directories after a test, to inspect them.
const KEEP_ENV: &str = "FRACHT_TEST_KEEP";

pub struct Sandbox {
    root: PathBuf,
}

impl Sandbox {
    pub fn create() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let name = format!("{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let root = std::env::temp_dir().join("fracht-testkit").join(name);

        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create sandbox directory");
        // macOS reaches its temp directory through a symlink; tests compare real paths.
        let root = fs::canonicalize(&root).expect("resolve sandbox directory");
        Self { root }
    }

    pub fn path(&self) -> &Path {
        &self.root
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        if std::env::var_os(KEEP_ENV).is_some() {
            eprintln!("sandbox kept at {}", self.root.display());
        } else {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}
