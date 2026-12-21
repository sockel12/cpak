//! Has a shell source scripts and reports the variables they set.

use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use fracht_core::script_env::{self, Sourcing};

/// Every system fracht runs on has it there.
const SHELL: &str = "/bin/sh";

#[derive(Debug, thiserror::Error)]
pub enum ScriptEnvError {
    #[error("cannot find fracht's own program to report the environment: {0}")]
    OwnProgram(io::Error),
    #[error("cannot run {SHELL}: {0}")]
    Spawn(io::Error),
    #[error("{SHELL} could not source {} ({status}){}", listed(.scripts), said(.stderr))]
    Failed { scripts: Vec<PathBuf>, status: String, stderr: String },
}

fn listed(scripts: &[PathBuf]) -> String {
    let names: Vec<String> = scripts.iter().map(|script| script.display().to_string()).collect();
    names.join(" and ")
}

fn said(stderr: &str) -> String {
    let stderr = stderr.trim_end();
    if stderr.is_empty() { String::new() } else { format!(":\n{stderr}") }
}

/// The variables that sourcing `scripts` in this order sets or changes in
/// fracht's own environment, sorted by name.
pub fn sourced(
    scripts: &[(PathBuf, Sourcing)],
) -> Result<Vec<(OsString, OsString)>, ScriptEnvError> {
    if scripts.is_empty() {
        return Ok(Vec::new());
    }
    let fracht = std::env::current_exe().map_err(ScriptEnvError::OwnProgram)?;
    let sourcing: Vec<Sourcing> = scripts.iter().map(|(_, sourcing)| *sourcing).collect();
    let output = Command::new(SHELL)
        .arg("-c")
        .arg(script_env::shell_script(&sourcing))
        .arg(&fracht)
        .args(scripts.iter().map(|(path, _)| path))
        .stdin(Stdio::null())
        .output()
        .map_err(ScriptEnvError::Spawn)?;
    let reports = output.status.success().then(|| script_env::parse_reports(&output.stdout));
    let Some(Some((before, after))) = reports else {
        return Err(ScriptEnvError::Failed {
            scripts: scripts.iter().map(|(path, _)| path.clone()).collect(),
            status: output.status.to_string(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        });
    };
    let changed = script_env::changes(&before, &after);
    Ok(changed.into_iter().map(|(name, value)| (os_string(name), os_string(value))).collect())
}

/// fracht's own environment, as [`script_env::dump`] writes it.
pub fn dump_own() -> Vec<u8> {
    script_env::dump(std::env::vars_os().map(|(name, value)| (bytes(name), bytes(value))))
}

#[cfg(unix)]
fn bytes(text: OsString) -> Vec<u8> {
    std::os::unix::ffi::OsStringExt::into_vec(text)
}

#[cfg(not(unix))]
fn bytes(text: OsString) -> Vec<u8> {
    text.to_string_lossy().into_owned().into_bytes()
}

#[cfg(unix)]
fn os_string(bytes: Vec<u8>) -> OsString {
    std::os::unix::ffi::OsStringExt::from_vec(bytes)
}

#[cfg(not(unix))]
fn os_string(bytes: Vec<u8>) -> OsString {
    OsString::from(String::from_utf8_lossy(&bytes).into_owned())
}

/// The variable as text, for output that must be text.
pub fn lossy((name, value): &(OsString, OsString)) -> (String, String) {
    (name.to_string_lossy().into_owned(), value.to_string_lossy().into_owned())
}
