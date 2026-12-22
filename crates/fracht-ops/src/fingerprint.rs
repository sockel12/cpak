//! Decides whether an action's output is still valid. A fingerprint records
//! the command and the state of every input when the output was made, and
//! what the command printed then, which is valid exactly as long.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fracht_core::checksum::Sha256;
use serde::{Deserialize, Serialize};

use crate::fsx;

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Stamp {
    path: PathBuf,
    size: u64,
    modified: (u64, u32),
    hash: Option<String>,
    /// Compared by content whatever its time: a program that fracht built,
    /// which a build that writes the same bytes again leaves as it was.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    by_content: bool,
}

pub enum Verdict {
    Stale,
    Fresh,
    /// Fresh, and the inputs have aged enough to drop their content hashes:
    /// the fingerprint to keep instead.
    FreshAndSettled(Fingerprint),
}

/// The state of an action's inputs just before its command starts. An input
/// edited while the command runs may or may not be in the output, so only
/// its state from before may be recorded: the edit then calls for a new run.
pub struct Snapshot {
    /// When the command started, by the clock of the file system: a file's
    /// time is compared with it, and both may be whole seconds.
    started: SystemTime,
    declared: Vec<Stamp>,
    /// Inputs the previous run reported, such as headers, which this run
    /// will most likely report again.
    known: Vec<Stamp>,
}

impl Snapshot {
    /// `started` is the modification time of a file written just before.
    /// None if a declared input cannot be read. The declared inputs in
    /// `by_content` are compared by their content alone.
    pub fn take(
        started: SystemTime,
        declared: &[PathBuf],
        known: &[PathBuf],
        by_content: &[PathBuf],
    ) -> Option<Self> {
        let now = SystemTime::now();
        let stamp = |path: &PathBuf| Stamp::of(path, now, by_content.contains(path));
        let declared = declared.iter().map(stamp).collect::<Option<_>>()?;
        let known = known.iter().filter_map(|path| Stamp::of(path, now, false)).collect();
        Some(Self { started, declared, known })
    }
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
    /// The declared inputs as the snapshot found them, and those the command
    /// reported reading. None if an input cannot be read, or if a reported
    /// one the snapshot does not know may have changed since the command started.
    pub fn of(
        command: String,
        snapshot: Snapshot,
        reported: &[PathBuf],
        printed: String,
    ) -> Option<Self> {
        let Snapshot { started, mut declared, known } = snapshot;
        let now = SystemTime::now();
        for path in reported {
            if declared.iter().any(|stamp| stamp.path == *path) {
                continue;
            }
            let stamp = match known.iter().find(|stamp| stamp.path == *path) {
                Some(stamp) => stamp.clone(),
                None => Stamp::not_after(path, started, now)?,
            };
            declared.push(stamp);
        }
        Some(Self { command, inputs: declared, printed })
    }

    pub fn load(path: &Path) -> Option<Self> {
        serde_json::from_slice(&fsx::read_small(path, fsx::Small::BUILD_STATE).ok()?).ok()
    }

    pub fn to_json(&self) -> String {
        // Serializing strings, numbers and paths cannot fail.
        serde_json::to_string(self).unwrap_or_default()
    }

    /// What the command printed when it made the output.
    pub fn printed(&self) -> &str {
        &self.printed
    }

    pub fn verdict(&self, command: &str) -> Verdict {
        if self.command != command {
            return Verdict::Stale;
        }
        let now = SystemTime::now();
        let mut settled = false;
        let mut inputs = Vec::with_capacity(self.inputs.len());
        for recorded in &self.inputs {
            let Some(current) = Stamp::of(&recorded.path, now, recorded.by_content) else {
                return Verdict::Stale;
            };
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
            inputs.push(current);
        }
        if !settled {
            return Verdict::Fresh;
        }
        // The stamps just compared, not new ones: an edit since then must not be recorded.
        let command = self.command.clone();
        Verdict::FreshAndSettled(Self { command, inputs, printed: self.printed.clone() })
    }
}

impl Stamp {
    fn of(path: &Path, now: SystemTime, by_content: bool) -> Option<Self> {
        let (mut stamp, trusted) = Self::stat(path, now)?;
        if !trusted || by_content {
            stamp.hash = Some(stamp.content_hash()?);
        }
        stamp.by_content = by_content;
        Some(stamp)
    }

    /// None also if the file was modified after `time`, before or while its
    /// content is read. A time equal to `time` counts as before, as Cargo
    /// counts it: a header written just before the command, such as one a
    /// CMake build installed, often has it, above all with whole seconds.
    /// That leaves one edit unseen: of an input never seen before, within the
    /// same tick of the clock as the start. Declared inputs and the ones of
    /// the last run are exact through the snapshot.
    fn not_after(path: &Path, time: SystemTime, now: SystemTime) -> Option<Self> {
        let modified = || fs::metadata(path).ok()?.modified().ok().filter(|&m| m <= time);
        let before = modified()?;
        let stamp = Self::of(path, now, false)?;
        (modified()? == before).then_some(stamp)
    }

    /// The stamp without its hash, and whether its time is old enough at `now` to be trusted.
    fn stat(path: &Path, now: SystemTime) -> Option<(Self, bool)> {
        let metadata = fs::metadata(path).ok()?;
        let modified = metadata.modified().ok()?;
        let since_epoch = modified.duration_since(UNIX_EPOCH).unwrap_or_default();
        let stamp = Self {
            path: path.to_owned(),
            size: metadata.len(),
            modified: (since_epoch.as_secs(), since_epoch.subsec_nanos()),
            hash: None,
            by_content: false,
        };
        // A time in the future (clock change, network drive) is not trusted either.
        let trusted = now.duration_since(modified).is_ok_and(|age| age >= TIMESTAMP_TRUST_AGE);
        Some((stamp, trusted))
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
    use crate::testdir::TestDir;

    #[test]
    fn what_the_command_printed_is_kept_and_an_older_fingerprint_without_it_is_stale() {
        let snapshot = Snapshot::take(SystemTime::now(), &[], &[], &[]).unwrap();
        let fingerprint =
            Fingerprint::of("hash".to_owned(), snapshot, &[], "a.cpp:1:2: warning: w\n".into());
        let json = fingerprint.unwrap().to_json();
        let kept: Fingerprint = serde_json::from_str(&json).unwrap();
        assert_eq!(kept.printed(), "a.cpp:1:2: warning: w\n");
        let older = r#"{"command":"hash","inputs":[]}"#;
        assert!(serde_json::from_str::<Fingerprint>(older).is_err());
    }

    fn file(dir: &Path, name: &str, contents: &str, modified: SystemTime) -> PathBuf {
        fs::create_dir_all(dir).unwrap();
        let path = dir.join(name);
        fs::write(&path, contents).unwrap();
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(modified).unwrap();
        path
    }

    fn ago(seconds: u64) -> SystemTime {
        SystemTime::now() - Duration::from_secs(seconds)
    }

    fn fresh(fingerprint: &Fingerprint) -> bool {
        !matches!(fingerprint.verdict("hash"), Verdict::Stale)
    }

    #[test]
    fn an_input_edited_after_the_snapshot_is_stale_whatever_its_age() {
        let dir = TestDir::new("fingerprint-edited");
        for (name, age) in [("young.cpp", ago(0)), ("old.cpp", ago(60))] {
            let source = file(&dir, name, "int a;\n", age);
            let snapshot =
                Snapshot::take(SystemTime::now(), std::slice::from_ref(&source), &[], &[]).unwrap();
            // Same size, and within the same second on a file system with one-second times.
            fs::write(&source, "int b;\n").unwrap();
            let fingerprint = Fingerprint::of("hash".into(), snapshot, &[], String::new()).unwrap();
            assert!(!fresh(&fingerprint), "{name}");
        }
    }

    #[test]
    fn a_reported_input_unknown_to_the_snapshot_is_recorded_unless_younger_than_the_start() {
        let dir = TestDir::new("fingerprint-reported");
        let started = ago(10);
        let before = file(&dir, "before.hpp", "", ago(11));
        let at = file(&dir, "at.hpp", "", started);
        let after = file(&dir, "after.hpp", "", ago(0));
        let of = |reported: &[PathBuf]| {
            let snapshot = Snapshot::take(started, &[], &[], &[]).unwrap();
            Fingerprint::of("hash".into(), snapshot, reported, String::new())
        };
        assert!(fresh(&of(std::slice::from_ref(&before)).unwrap()));
        assert!(fresh(&of(&[before.clone(), at]).unwrap()));
        assert!(of(&[before, after]).is_none());
    }

    #[test]
    fn a_header_written_in_the_tick_the_command_started_does_not_run_it_again() {
        let dir = TestDir::new("fingerprint-same-tick");
        // As with whole seconds: the header and the start marker share a time.
        let started = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let header = file(&dir, "installed.hpp", "int a;\n", started);
        let snapshot = Snapshot::take(started, &[], &[], &[]).unwrap();

        let fingerprint = Fingerprint::of("hash".into(), snapshot, &[header], String::new());

        let fingerprint = fingerprint.expect("a fingerprint, so the next build compiles nothing");
        assert!(matches!(fingerprint.verdict("hash"), Verdict::Fresh));
    }

    #[test]
    fn a_reported_input_the_snapshot_knew_is_recorded_as_it_was_then() {
        let dir = TestDir::new("fingerprint-known");
        let header = file(&dir, "a.hpp", "int a;\n", ago(0));
        let snapshot =
            Snapshot::take(SystemTime::now(), &[], std::slice::from_ref(&header), &[]).unwrap();
        fs::write(&header, "int b;\n").unwrap();
        let fingerprint = Fingerprint::of("hash".into(), snapshot, &[header], String::new());
        assert!(!fresh(&fingerprint.unwrap()));
    }

    #[test]
    fn an_input_compared_by_content_is_fresh_when_written_again_with_the_same_bytes() {
        let dir = TestDir::new("fingerprint-by-content");
        let tool = file(&dir, "schemac", "program 1\n", ago(60));
        let declared = std::slice::from_ref(&tool);
        let snapshot = Snapshot::take(SystemTime::now(), declared, &[], declared).unwrap();
        let fingerprint = Fingerprint::of("hash".into(), snapshot, &[], String::new()).unwrap();
        file(&dir, "schemac", "program 1\n", ago(10));
        assert!(matches!(fingerprint.verdict("hash"), Verdict::Fresh));
        file(&dir, "schemac", "program 2\n", ago(10));
        assert!(!fresh(&fingerprint));

        let by_time = Snapshot::take(SystemTime::now(), declared, &[], &[]).unwrap();
        let by_time = Fingerprint::of("hash".into(), by_time, &[], String::new()).unwrap();
        file(&dir, "schemac", "program 2\n", ago(30));
        assert!(!fresh(&by_time), "any other input is compared by its time");
    }

    #[test]
    fn a_settled_fingerprint_keeps_the_times_it_compared() {
        let dir = TestDir::new("fingerprint-settled");
        let source = file(&dir, "a.cpp", "int a;\n", ago(0));
        let snapshot =
            Snapshot::take(SystemTime::now(), std::slice::from_ref(&source), &[], &[]).unwrap();
        let fingerprint = Fingerprint::of("hash".into(), snapshot, &[], String::new()).unwrap();
        file(&dir, "a.cpp", "int a;\n", ago(60));
        let Verdict::FreshAndSettled(settled) = fingerprint.verdict("hash") else { panic!() };
        assert!(settled.inputs.iter().all(|stamp| stamp.hash.is_none()));
        assert!(matches!(settled.verdict("hash"), Verdict::Fresh));
    }
}
