//! Decides whether an action's output is still valid. A fingerprint records
//! the command and the state of every input when the output was made.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Some file systems store modification times in whole seconds, and a file can
/// change twice within one. Inputs younger than this are compared by content.
const TIMESTAMP_TRUST_AGE: Duration = Duration::from_secs(2);

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fingerprint {
    command: String,
    inputs: Vec<Stamp>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Stamp {
    path: PathBuf,
    size: u64,
    modified: (u64, u32),
    hash: Option<String>,
}

pub enum Verdict {
    Stale,
    Fresh,
    /// Fresh, and the inputs have aged enough to drop their content hashes.
    FreshAndSettled,
}

pub fn command_hash(parts: impl IntoIterator<Item = impl AsRef<[u8]>>) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part.as_ref());
        hasher.update([0]);
    }
    hex(&hasher.finalize())
}

impl Fingerprint {
    /// None if an input cannot be read.
    pub fn of(command: String, inputs: &[PathBuf]) -> Option<Self> {
        let now = SystemTime::now();
        let inputs = inputs.iter().map(|path| Stamp::of(path, now)).collect::<Option<_>>()?;
        Some(Self { command, inputs })
    }

    pub fn load(path: &Path) -> Option<Self> {
        serde_json::from_slice(&fs::read(path).ok()?).ok()
    }

    pub fn to_json(&self) -> String {
        // Serializing strings, numbers and paths cannot fail.
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn inputs(&self) -> Vec<PathBuf> {
        self.inputs.iter().map(|stamp| stamp.path.clone()).collect()
    }

    pub fn verdict(&self, command: &str) -> Verdict {
        if self.command != command {
            return Verdict::Stale;
        }
        let now = SystemTime::now();
        let mut settled = false;
        for recorded in &self.inputs {
            let Some(current) = Stamp::of(&recorded.path, now) else { return Verdict::Stale };
            let same = match &recorded.hash {
                Some(hash) => {
                    current.size == recorded.size && current.content_hash().as_ref() == Some(hash)
                }
                None => current.size == recorded.size && current.modified == recorded.modified,
            };
            if !same {
                return Verdict::Stale;
            }
            settled |= recorded.hash.is_some() && current.hash.is_none();
        }
        if settled { Verdict::FreshAndSettled } else { Verdict::Fresh }
    }
}

impl Stamp {
    fn of(path: &Path, now: SystemTime) -> Option<Self> {
        let metadata = fs::metadata(path).ok()?;
        let modified = metadata.modified().ok()?;
        let since_epoch = modified.duration_since(UNIX_EPOCH).unwrap_or_default();
        let mut stamp = Self {
            path: path.to_owned(),
            size: metadata.len(),
            modified: (since_epoch.as_secs(), since_epoch.subsec_nanos()),
            hash: None,
        };
        // A time in the future (clock change, network drive) is not trusted either.
        let trusted = now.duration_since(modified).is_ok_and(|age| age >= TIMESTAMP_TRUST_AGE);
        if !trusted {
            stamp.hash = Some(stamp.content_hash()?);
        }
        Some(stamp)
    }

    fn content_hash(&self) -> Option<String> {
        if let Some(hash) = &self.hash {
            return Some(hash.clone());
        }
        Some(hex(&Sha256::digest(fs::read(&self.path).ok()?)))
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
