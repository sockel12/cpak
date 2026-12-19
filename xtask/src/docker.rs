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
    build(name, None)
}

/// Like [`build_image`], for a platform other than the host's. An image store
/// that keeps the platform of each image finds it only under that platform.
pub fn build_image_for(name: &str, platform: &str) -> Result<String> {
    build(name, Some(platform))
}

fn build(name: &str, platform: Option<&str>) -> Result<String> {
    let tag = format!("fracht-{name}");
    let dockerfile = root().join(format!("docker/{name}.Dockerfile"));
    let mut command = Command::new("docker");
    command.args(["build", "--progress", "plain", "--tag", &tag]);
    if let Some(platform) = platform {
        command.args(["--platform", platform]);
    }
    shell::run_quiet(command.arg("--file").arg(dockerfile).arg(root()))?;
    Ok(tag)
}

pub fn mount(host: &std::path::Path, container: &str) -> String {
    format!("{}:{container}", host.display())
}
