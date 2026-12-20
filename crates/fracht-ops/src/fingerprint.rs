//! Decides whether an action's output is still valid. A fingerprint records
//! the command and the state of every input when the output was made, and
//! what the command printed then, which is valid exactly as long.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fracht_core::checksum::Sha256;
use serde::{Deserialize, Serialize};

/// Some file systems store modification times in whole seconds, and a file can
/// change twice within one. Inputs younger than this are compared by content.
const TIMESTAMP_TRUST_AGE: Duration = Duration::from_secs(2);

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fingerprint {
    command: String,
    inputs: Vec<Stamp>,
    /// Without a default: a fingerprint written before it was kept is stale.
    printed: String,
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
    let mut bytes = Vec::new();
    for part in parts {
        bytes.extend_from_slice(part.as_ref());
        bytes.push(0);
    }
    Sha256::of(&bytes).into()
}

impl Fingerprint {
    /// None if an input cannot be read.
    pub fn of(command: String, inputs: &[PathBuf], printed: String) -> Option<Self> {
        let now = SystemTime::now();
        let inputs = inputs.iter().map(|path| Stamp::of(path, now)).collect::<Option<_>>()?;
        Some(Self { command, inputs, printed })
    }

    pub fn load(path: &Path) -> Option<Self> {
        serde_json::from_slice(&fs::read(path).ok()?).ok()
    }

    pub fn to_json(&self) -> String {
        // Serializing strings, numbers and paths cannot fail.
        serde_json::to_string(self).unwrap_or_default()
    }

    /// What the command printed when it made the output.
    pub fn printed(&self) -> &str {
        &self.printed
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
        Some(Sha256::of(&fs::read(&self.path).ok()?).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_command_printed_is_kept_and_an_older_fingerprint_without_it_is_stale() {
        let fingerprint = Fingerprint::of("hash".to_owned(), &[], "a.cpp:1:2: warning: w\n".into());
        let json = fingerprint.unwrap().to_json();
        let kept: Fingerprint = serde_json::from_str(&json).unwrap();
        assert_eq!(kept.printed(), "a.cpp:1:2: warning: w\n");
        let older = r#"{"command":"hash","inputs":[]}"#;
        assert!(serde_json::from_str::<Fingerprint>(older).is_err());
    }
}
