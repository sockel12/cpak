//! Publishes and yanks of one package at the same moment. Artifactory has no
//! conditional writes, so fracht's checks after writing are what keeps every
//! line; these checks pin both.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Child;

use super::{Artifactory, Auth, quote, registry_toml, set_version, step};
use crate::scenario::{Fracht, has, write};
use crate::shell::Result;

const ROUNDS: usize = 5;

pub fn scenario(artifactory: &Artifactory, scratch: &Path, program: &Path) -> Result<()> {
    conditional_writes_are_ignored(artifactory, scratch)?;
    let index = format!("{}index/", artifactory.repository_url());
    let fracht = Fracht::new(program, &scratch.join("race-home"));
    write(&fracht.home.join("config.toml"), &registry_toml(&index, "bearer"))?;
    let fracht = fracht.with_token(&artifactory.publisher_token);
    let races = scratch.join("races");

    for writers in [2, 8] {
        step(&format!("{writers} publishes of different versions at once, {ROUNDS} times"));
        let mut rewrote = 0;
        for round in 1..=ROUNDS {
            let name = format!("race{writers}r{round}");
            let dirs = packages(&fracht, &races, &name, writers, |k| format!("0.{k}.0"))?;
            let results = all_at_once(&fracht, &dirs, |_| vec!["publish".to_owned()])?;
            let lines = artifactory.index_of(&index, &name)?;
            for (k, (success, stderr)) in results.iter().enumerate() {
                if !success {
                    return Err(format!("publish {} of {name} failed:\n{stderr}", k + 1).into());
                }
                has(&lines, &format!("\"vers\":\"0.{}.0\"", k + 1))?;
                rewrote += usize::from(stderr.contains("more time"));
            }
            if lines.contains("\"yanked\":true") {
                return Err(format!("a claim of {name} stayed yanked:\n{lines}").into());
            }
        }
        step(&format!(
            "  every line arrived; {rewrote} of {} publishes had to write the index again",
            writers * ROUNDS
        ));
    }

    step(&format!("two publishes of one version with different archives, {ROUNDS} times"));
    for round in 1..=ROUNDS {
        let name = format!("same{round}");
        let dirs = packages(&fracht, &races, &name, 2, |_| "0.1.0".to_owned())?;
        for (k, dir) in dirs.iter().enumerate() {
            let source = dir.join(format!("src/{name}.cpp"));
            let text = fs::read_to_string(&source)?;
            write(&source, &format!("{text}// writer {k}\n"))?;
        }
        let results = all_at_once(&fracht, &dirs, |_| vec!["publish".to_owned()])?;
        let winners = results.iter().filter(|(success, _)| *success).count();
        if winners != 1 {
            return Err(format!(
                "{winners} of two publishes of {name} 0.1.0 succeeded: {results:?}"
            )
            .into());
        }
        let loser = results.iter().find(|(success, _)| !success).map(|(_, stderr)| stderr.clone());
        let loser = loser.unwrap_or_default();
        if !loser.contains("someone else published this version at the same moment")
            && !loser.contains("already published")
        {
            return Err(format!("the loser of {name} said:\n{loser}").into());
        }
        if round == 1 {
            quote(&loser);
        }
        let user = races.join(format!("{name}-user"));
        fracht.ok(&races, &["new", &format!("{name}-user"), "--vcs", "none"])?;
        let manifest = fs::read_to_string(user.join("Fracht.toml"))?;
        write(
            &user.join("Fracht.toml"),
            &manifest.replace("[dependencies]\n", &format!("[dependencies]\n{name} = \"0.1.0\"\n")),
        )?;
        let fresh = Fracht::new(program, &races.join(format!("{name}-home")));
        write(&fresh.home.join("config.toml"), &registry_toml(&index, "bearer"))?;
        fresh.with_token(&artifactory.reader_token).ok(&user, &["fetch"])?;
    }

    step(&format!("a publish and a yank of another version at once, {ROUNDS} times"));
    for round in 1..=ROUNDS {
        let name = format!("yank{round}");
        let dirs = packages(&fracht, &races, &name, 1, |_| "0.1.0".to_owned())?;
        fracht.ok(&dirs[0], &["publish"])?;
        set_version(&dirs[0], "0.1.0", "0.2.0")?;
        let both = [dirs[0].clone(), races.clone()];
        let yank: Vec<String> =
            ["yank", "0.1.0", "--package", &name].iter().map(|word| (*word).to_owned()).collect();
        let results = all_at_once(&fracht, &both, |k| {
            if k == 0 { vec!["publish".to_owned()] } else { yank.clone() }
        })?;
        if results.iter().any(|(success, _)| !success) {
            return Err(format!("publish and yank of {name}: {results:?}").into());
        }
        let lines = artifactory.index_of(&index, &name)?;
        has(&lines, "\"vers\":\"0.1.0\"")?;
        has(&lines, "\"yanked\":true")?;
        has(&lines, "\"vers\":\"0.2.0\"")?;
    }
    Ok(())
}

/// Which conditions a `PUT` to Artifactory honors: none of the standard ones.
fn conditional_writes_are_ignored(artifactory: &Artifactory, scratch: &Path) -> Result<()> {
    step(
        "PUT ignores If-Match, If-None-Match: * and If-Unmodified-Since; GET honors If-None-Match",
    );
    let url = format!("{}conditions/file", artifactory.repository_url());
    let (first, second) = (scratch.join("first"), scratch.join("second"));
    write(&first, "first\n")?;
    write(&second, "second\n")?;
    let put = |file: &PathBuf, header: &str| -> Result<String> {
        let file = file.to_string_lossy();
        let mut options = vec!["--upload-file", &file];
        if !header.is_empty() {
            options.extend(["--header", header]);
        }
        let answer = artifactory.call(Auth::Admin, &options, &[], &url)?;
        Ok(format!("{} {}", answer.status, artifactory.call(Auth::Admin, &[], &[], &url)?.body))
    };
    has(&put(&first, "")?, "201 first")?;
    let head = artifactory.call(Auth::Admin, &["--head"], &[], &url)?.body;
    let etag = head
        .lines()
        .find_map(|line| {
            line.to_ascii_lowercase().strip_prefix("etag: ").map(|tag| tag.trim().to_owned())
        })
        .ok_or("no ETag on a file")?;
    has(&put(&second, "If-Match: \"not-the-etag\"")?, "201 second")?;
    has(&put(&first, "If-None-Match: *")?, "201 first")?;
    has(&put(&second, "If-Unmodified-Since: Sat, 01 Jan 2000 00:00:00 GMT")?, "201 second")?;
    let with_old_tag = artifactory.call(
        Auth::Admin,
        &["--header", &format!("If-None-Match: {etag}")],
        &[],
        &url,
    )?;
    let head = artifactory.call(Auth::Admin, &["--head"], &[], &url)?.body;
    let current_tag = head
        .lines()
        .find_map(|line| {
            line.to_ascii_lowercase().strip_prefix("etag: ").map(|tag| tag.trim().to_owned())
        })
        .unwrap_or_default();
    let with_current_tag = artifactory.call(
        Auth::Admin,
        &["--header", &format!("If-None-Match: {current_tag}")],
        &[],
        &url,
    )?;
    with_current_tag.expect(304, "a GET with the current ETag in If-None-Match")?;
    with_old_tag.expect(200, "a GET with an old ETag in If-None-Match")?;
    // X-Checksum-Sha256 checks the upload itself, which is no compare-and-swap.
    let checked = artifactory.call(
        Auth::Admin,
        &[
            "--upload-file",
            &first.to_string_lossy(),
            "--header",
            "X-Checksum-Sha256: 0000000000000000000000000000000000000000000000000000000000000000",
        ],
        &[],
        &url,
    )?;
    checked.expect(409, "an upload whose X-Checksum-Sha256 does not match")?;
    Ok(())
}

/// `count` packages named `name` in directories of their own, the k-th with `version(k)`.
fn packages(
    fracht: &Fracht,
    races: &Path,
    name: &str,
    count: usize,
    version: impl Fn(usize) -> String,
) -> Result<Vec<PathBuf>> {
    let mut dirs = Vec::new();
    for k in 1..=count {
        let parent = races.join(format!("{name}-{k}"));
        fs::create_dir_all(&parent)?;
        fracht.ok(&parent, &["new", name, "--lib", "--vcs", "none"])?;
        let dir = parent.join(name);
        set_version(&dir, "0.1.0", &version(k))?;
        dirs.push(dir);
    }
    Ok(dirs)
}

/// Starts one fracht per directory before waiting for any; success and standard error of each.
fn all_at_once(
    fracht: &Fracht,
    dirs: &[PathBuf],
    args: impl Fn(usize) -> Vec<String>,
) -> Result<Vec<(bool, String)>> {
    let children: Vec<Child> = dirs
        .iter()
        .enumerate()
        .map(|(k, dir)| {
            fracht
                .command(dir, &args(k).iter().map(String::as_str).collect::<Vec<_>>())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
        })
        .collect::<std::io::Result<_>>()?;
    let mut results = Vec::new();
    for child in children {
        let finished = child.wait_with_output()?;
        results.push((
            finished.status.success(),
            String::from_utf8_lossy(&finished.stderr).into_owned(),
        ));
    }
    Ok(results)
}
