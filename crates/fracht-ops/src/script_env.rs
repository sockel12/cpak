//! Has a shell source scripts and reports the variables they set.

use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use fracht_core::script_env::{self, Applied, Sourcing};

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

/// What sourcing the scripts of `stages`, in this order, makes of fracht's
/// own environment after each stage, learnt with one start of the shell.
pub fn sourced(stages: &[Vec<(PathBuf, Sourcing)>]) -> Result<Vec<Applied>, ScriptEnvError> {
    if stages.iter().all(Vec::is_empty) {
        return Ok(vec![Applied::default(); stages.len()]);
    }
    let fracht = std::env::current_exe().map_err(ScriptEnvError::OwnProgram)?;
    let sourcing: Vec<Vec<Sourcing>> =
        stages.iter().map(|stage| stage.iter().map(|(_, sourcing)| *sourcing).collect()).collect();
    let own: Vec<String> =
        std::env::vars_os().map(|(name, _)| name.to_string_lossy().into_owned()).collect();
    let scripts: Vec<&PathBuf> = stages.iter().flatten().map(|(path, _)| path).collect();
    let output = Command::new(SHELL)
        .arg("-c")
        .arg(script_env::shell_script(&sourcing, &own))
        .arg(&fracht)
        .args(&scripts)
        .stdin(Stdio::null())
        .output()
        .map_err(ScriptEnvError::Spawn)?;
    let count = script_env::report_count(stages.len());
    let reports = output.status.success().then(|| script_env::parse_reports(&output.stdout, count));
    let Some(Some(reports)) = reports else {
        return Err(ScriptEnvError::Failed {
            scripts: scripts.into_iter().cloned().collect(),
            status: output.status.to_string(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        });
    };
    let (known, own) = reports.split_at(stages.len() + 1);
    Ok((1..=stages.len())
        .map(|stage| script_env::applied((&known[0], &known[stage]), (&own[0], &own[stage])))
        .collect())
}

/// The variables as the system holds them.
pub fn os_variables(variables: &[script_env::Variable]) -> Vec<(OsString, OsString)> {
    variables
        .iter()
        .map(|(name, value)| (os_string(name.clone()), os_string(value.clone())))
        .collect()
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
pub fn os_string(bytes: Vec<u8>) -> OsString {
    std::os::unix::ffi::OsStringExt::from_vec(bytes)
}

#[cfg(not(unix))]
pub fn os_string(bytes: Vec<u8>) -> OsString {
    OsString::from(String::from_utf8_lossy(&bytes).into_owned())
}

/// The variable as text, for output that must be text.
pub fn lossy((name, value): &(OsString, OsString)) -> (String, String) {
    (name.to_string_lossy().into_owned(), value.to_string_lossy().into_owned())
}
