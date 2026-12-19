use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=FRACHT_BUILD_COMMIT");
    println!("cargo:rerun-if-env-changed=FRACHT_BUILD_DATE");
    println!("cargo:rerun-if-changed=build.rs");

    let commit = env("FRACHT_BUILD_COMMIT")
        .map(|hash| hash.chars().take(9).collect::<String>())
        .or_else(|| git(&["rev-parse", "--short=9", "HEAD"]));
    let date = env("FRACHT_BUILD_DATE").or_else(|| git(&["log", "-1", "--format=%cs"]));
    if let (Some(commit), Some(date)) = (commit, date) {
        println!("cargo:rustc-env=FRACHT_COMMIT={commit}");
        println!("cargo:rustc-env=FRACHT_COMMIT_DATE={date}");
    }
    watch_head();
}

fn env(name: &str) -> Option<String> {
    let value = std::env::var(name).ok()?;
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// A worktree keeps `HEAD` in its own git directory and the branch refs in the common one.
fn watch_head() {
    let (Some(git_dir), Some(common_dir)) =
        (git(&["rev-parse", "--git-dir"]), git(&["rev-parse", "--git-common-dir"]))
    else {
        return;
    };
    let head = PathBuf::from(&git_dir).join("HEAD");
    if let Ok(content) = std::fs::read_to_string(&head) {
        if let Some(reference) = content.trim().strip_prefix("ref: ") {
            println!(
                "cargo:rerun-if-changed={}",
                PathBuf::from(&common_dir).join(reference).display()
            );
        }
        println!("cargo:rerun-if-changed={}", head.display());
    }
}
