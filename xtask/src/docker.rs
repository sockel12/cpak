use std::process::{Command, Stdio};

use crate::shell::{self, Result, root};

pub fn require() -> Result<()> {
    let running = Command::new("docker")
        .arg("info")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if running { Ok(()) } else { Err("Docker is not running; start it and try again".into()) }
}

/// Builds `docker/<name>.Dockerfile` as image `fracht-<name>` and returns the tag.
pub fn build_image(name: &str) -> Result<String> {
    let tag = format!("fracht-{name}");
    let dockerfile = root().join(format!("docker/{name}.Dockerfile"));
    shell::run_quiet(
        Command::new("docker")
            .args(["build", "--progress", "plain", "--tag", &tag, "--file"])
            .arg(dockerfile)
            .arg(root()),
    )?;
    Ok(tag)
}

pub fn mount(host: &std::path::Path, container: &str) -> String {
    format!("{}:{container}", host.display())
}
