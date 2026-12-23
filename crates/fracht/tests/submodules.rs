//! Git dependencies whose repositories have submodules. `.gitmodules` and
//! the gitlinks come from the dependency, so most tests here are of what
//! fracht refuses to do with them.

use std::path::PathBuf;

use fracht_testkit::{Project, machine, package};

/// A repository next to the project, on branch `dev`.
struct Repo<'a> {
    p: &'a Project,
    dir: PathBuf,
}

impl<'a> Repo<'a> {
    fn new(p: &'a Project, name: &str) -> Self {
        let dir = p.root().with_file_name(name);
        p.write(dir.join(".keep"), "");
        let repo = Self { p, dir };
        repo.git(&["init", "--quiet"]);
        repo.git(&["symbolic-ref", "HEAD", "refs/heads/dev"]);
        repo
    }

    fn git(&self, args: &[&str]) -> String {
        let mut command = self
            .p
            .command("/usr/bin/git")
            .args("-c user.name=t -c user.email=t@example.invalid")
            .dir(&self.dir);
        for arg in args {
            command = command.arg(arg);
        }
        command.assert().success().stdout().trim().to_owned()
    }

    fn file(&self, path: &str, contents: &str) -> &Self {
        self.p.write(self.dir.join(path), contents);
        self.git(&["add", "--", path]);
        self
    }

    fn package(&self) -> &Self {
        self.file(
            "Fracht.toml",
            "[package]\nname = \"dep\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n",
        )
        .file("include/dep/dep.hpp", "#pragma once\n")
    }

    /// The form of `--cacheinfo` that old git versions also take.
    fn gitlink(&self, path: &str, commit: &str) -> &Self {
        self.git(&["update-index", "--add", "--cacheinfo", "160000", commit, path]);
        self
    }

    fn commit(&self) -> String {
        self.git(&["commit", "--quiet", "--allow-empty", "-m", "c"]);
        self.git(&["rev-parse", "HEAD"])
    }

    /// Points `dev` at a commit of a tree made by hand, as no index would hold it.
    fn commit_tree(&self, entries: &str) -> String {
        let tree = self
            .p
            .command("/usr/bin/git")
            .dir(&self.dir)
            .args("mktree")
            .assert_with_input(entries.as_bytes())
            .success()
            .stdout()
            .trim()
            .to_owned();
        let commit = self.git(&["commit-tree", &tree, "-m", "crafted"]);
        self.git(&["update-ref", "refs/heads/dev", &commit]);
        commit
    }

    fn blob(&self, contents: &str) -> String {
        self.p
            .command("/usr/bin/git")
            .dir(&self.dir)
            .args("hash-object -w --stdin")
            .assert_with_input(contents.as_bytes())
            .success()
            .stdout()
            .trim()
            .to_owned()
    }

    fn url(&self) -> String {
        self.dir.display().to_string()
    }
}

fn app(dependency: &str) -> Project {
    let manifest = format!(
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n[dependencies]\n\
         dep = {{ git = \"{dependency}\", branch = \"dev\" }}\n"
    );
    package("app").file("Fracht.toml", &manifest).build()
}

fn gitmodules(entries: &[(&str, &str)]) -> String {
    let section = |(path, url): &(&str, &str)| {
        format!("[submodule \"{path}\"]\n\tpath = {path}\n\turl = {url}\n")
    };
    entries.iter().map(section).collect()
}

/// The exported trees of git dependencies, by their path below the home.
fn trees(p: &Project) -> PathBuf {
    p.home().join(".fracht/src/git-2")
}

fn tree_files(p: &Project) -> Vec<String> {
    p.files_below(trees(p))
}

#[test]
fn submodules_come_with_a_git_dependency_nested_and_relative() {
    if machine::git().is_none() {
        return;
    }
    let p = app("");
    let leaf = Repo::new(&p, "leaf");
    leaf.file("leaf.h", "leaf\n");
    let leaf_commit = leaf.commit();
    let mid = Repo::new(&p, "mid");
    mid.file("mid.h", "mid\n")
        .file(".gitmodules", &gitmodules(&[("deep/leaf", "../leaf")]))
        .gitlink("deep/leaf", &leaf_commit);
    let mid_commit = mid.commit();
    let dep = Repo::new(&p, "dep");
    // An entry without a gitlink is left out, as git leaves it.
    let declared = gitmodules(&[("third_party/mid", &mid.url()), ("gone", "/nowhere/gone")]);
    dep.package().file(".gitmodules", &declared).gitlink("third_party/mid", &mid_commit);
    let dep_commit = dep.commit();
    p.write(
        "Fracht.toml",
        &p.read("Fracht.toml").replace("git = \"\"", &format!("git = \"{}\"", dep.url())),
    );

    p.fracht("fetch").assert().success();

    let files = tree_files(&p);
    let below =
        |path: &str| files.iter().any(|file| file.ends_with(&format!("-{dep_commit}/{path}")));
    assert!(below("third_party/mid/mid.h"), "{files:?}");
    assert!(below("third_party/mid/deep/leaf/leaf.h"), "{files:?}");
    assert!(below("third_party/mid/.gitmodules"), "{files:?}");
    assert!(!files.iter().any(|file| file.contains("/gone")), "{files:?}");
    let lock = p.read("Fracht.lock");
    assert!(
        !lock.contains("leaf") && !lock.contains("mid"),
        "the dependency's commit pins its submodules:\n{lock}"
    );

    p.fracht("vendor").assert().success();
    assert!(p.root().join("vendor/dep-1.0.0/third_party/mid/deep/leaf/leaf.h").is_file());
    p.wipe_home();
    p.fracht("tree --offline").assert().success().stdout_has("dep 1.0.0 (vendor)");
}

#[test]
fn a_submodule_the_parent_moves_follows_on_update() {
    if machine::git().is_none() {
        return;
    }
    let p = app("");
    let leaf = Repo::new(&p, "leaf");
    leaf.file("leaf.h", "one\n");
    let first = leaf.commit();
    let dep = Repo::new(&p, "dep");
    dep.package().file(".gitmodules", &gitmodules(&[("sub", &leaf.url())])).gitlink("sub", &first);
    dep.commit();
    p.write(
        "Fracht.toml",
        &p.read("Fracht.toml").replace("git = \"\"", &format!("git = \"{}\"", dep.url())),
    );
    p.fracht("fetch").assert().success();
    let locked = p.read("Fracht.lock");

    leaf.file("leaf.h", "two\n");
    let second = leaf.commit();
    dep.gitlink("sub", &second);
    let moved = dep.commit();
    p.fracht("fetch").assert().success();
    assert_eq!(p.read("Fracht.lock"), locked, "a branch moves only on update");

    p.fracht("update").assert().success().stderr_has("Updating dep: [..] -> [..]");
    let tree = trees(&p).join(format!("{}-{moved}", key_of(&p, &moved)));
    assert_eq!(std::fs::read_to_string(tree.join("sub/leaf.h")).unwrap(), "two\n");
}

/// The name of the tree of `commit` starts with the key of the repository.
fn key_of(p: &Project, commit: &str) -> String {
    let files = tree_files(p);
    let suffix = format!("-{commit}");
    let tree =
        files.iter().find_map(|file| file.split('/').next().filter(|top| top.ends_with(&suffix)));
    tree.map(|top| top.trim_end_matches(&suffix).to_owned()).unwrap_or_default()
}

#[test]
fn offline_uses_the_cached_submodules_and_names_the_missing_one() {
    if machine::git().is_none() {
        return;
    }
    let p = app("");
    let leaf = Repo::new(&p, "leaf");
    leaf.file("leaf.h", "leaf\n");
    let leaf_commit = leaf.commit();
    let dep = Repo::new(&p, "dep");
    dep.package()
        .file(".gitmodules", &gitmodules(&[("libs/leaf", &leaf.url())]))
        .gitlink("libs/leaf", &leaf_commit);
    dep.commit();
    p.write(
        "Fracht.toml",
        &p.read("Fracht.toml").replace("git = \"\"", &format!("git = \"{}\"", dep.url())),
    );
    p.fracht("fetch").assert().success();

    std::fs::remove_dir_all(trees(&p)).unwrap();
    p.fracht("fetch --offline").assert().success();
    assert!(tree_files(&p).iter().any(|file| file.ends_with("/libs/leaf/leaf.h")));

    std::fs::remove_dir_all(trees(&p)).unwrap();
    let clones = p.home().join(".fracht/git");
    for clone in std::fs::read_dir(&clones).unwrap() {
        let clone = clone.unwrap().path();
        let config = std::fs::read_to_string(clone.join("config")).unwrap_or_default();
        if config.contains(&leaf.url()) {
            std::fs::remove_dir_all(clone).unwrap();
        }
    }
    p.fracht("fetch --offline").assert().failure().stderr_has(&format!(
        "error: the dependency `dep`: the submodule `libs/leaf` of {}: {} has not been fetched \
         before and `--offline` forbids the network",
        dep.url(),
        leaf.url()
    ));
}

/// What `.gitmodules` names reaches git only if it can neither be read as an
/// option nor run a command, and fracht writes no file outside the tree.
#[test]
fn submodules_that_would_run_a_command_or_escape_are_refused() {
    if machine::git().is_none() {
        return;
    }
    let p = app("");
    let pwned = p.root().with_file_name("PWNED");
    let leaf = Repo::new(&p, "leaf");
    leaf.file("leaf.h", "leaf\n");
    let leaf_commit = leaf.commit();
    let dep = Repo::new(&p, "dep");
    dep.package();
    p.write(
        "Fracht.toml",
        &p.read("Fracht.toml").replace("git = \"\"", &format!("git = \"{}\"", dep.url())),
    );
    let touch = format!("touch {}", pwned.display());
    let cases = [
        (format!("--upload-pack={touch}"), "which git would read as an option".to_owned()),
        (
            format!("ext::sh -c {}", touch.replace(' ', "% ")),
            "which names the remote helper `ext`[..]".to_owned(),
        ),
        ("fd::7".to_owned(), "which names the remote helper `fd`[..]".to_owned()),
        (
            "evil://host.invalid/x".to_owned(),
            "whose scheme `evil` is none of https, http, ssh and git[..]".to_owned(),
        ),
        (
            format!("ssh://-oProxyCommand={}/x", touch.replace(' ', "%20")),
            "whose host starts with `-`, which ssh would read as an option".to_owned(),
        ),
        (
            "leaf.git".to_owned(),
            "a relative path that does not start with `./` or `../`[..]".to_owned(),
        ),
    ];
    for (url, why) in cases {
        dep.file(".gitmodules", &gitmodules(&[("sub", &url)])).gitlink("sub", &leaf_commit);
        dep.commit();
        p.fracht("update").assert().failure().stderr_has(&format!(
            "error: the dependency `dep`: {} at [..]: the submodule at `sub` has the URL `{url}`, {why}",
            dep.url()
        ));
    }
    assert!(!pwned.exists());

    dep.file(".gitmodules", &gitmodules(&[("other", &leaf.url())]));
    dep.commit();
    p.fracht("update")
        .assert()
        .failure()
        .stderr_has("error: the dependency `dep`: [..]: the tree has a submodule at `sub`, which .gitmodules does not name")
        .stderr_has("  git cannot fetch it either; add it to .gitmodules in the dependency's repository");
    dep.git(&["rm", "--quiet", "--cached", ".gitmodules"]);
    dep.commit();
    p.fracht("update")
        .assert()
        .failure()
        .stderr_has("error: [..]: the tree has a submodule at `sub`, but no .gitmodules that says where it comes from");
}

/// Trees that git's own commands would not make, as a hostile repository can hold.
#[test]
fn a_submodule_is_written_only_inside_the_tree_and_not_through_a_link() {
    if machine::git().is_none() {
        return;
    }
    let p = app("");
    let leaf = Repo::new(&p, "leaf");
    leaf.file("leaf.h", "leaf\n");
    let leaf_commit = leaf.commit();
    let dep = Repo::new(&p, "dep");
    p.write(
        "Fracht.toml",
        &p.read("Fracht.toml").replace("git = \"\"", &format!("git = \"{}\"", dep.url())),
    );
    let manifest = dep.blob("[package]\nname = \"dep\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n");
    let entry = |mode: &str, kind: &str, object: &str, name: &str| {
        format!("{mode} {kind} {object}\t{name}\n")
    };
    let top = |path: &str, extra: &str| {
        entry("100644", "blob", &manifest, "Fracht.toml")
            + &entry(
                "100644",
                "blob",
                &dep.blob(&gitmodules(&[(path, &leaf.url())])),
                ".gitmodules",
            )
            + extra
    };
    for (name, why) in
        [("..", "has a `.` or `..` component"), (".git", "names `.git` or lies inside it")]
    {
        dep.commit_tree(&top(name, &entry("160000", "commit", &leaf_commit, name)));
        p.fracht("update").assert().failure().stderr_has(&format!(
            "error: the dependency `dep`: [..]: the submodule path `{name}` {why}, so fracht does not write it"
        ));
    }

    let inner = dep.commit_tree(&entry("160000", "commit", &leaf_commit, "sub"));
    let inner_tree = dep.git(&["rev-parse", &format!("{inner}^{{tree}}")]);
    let link = dep.blob(&p.root().with_file_name("outside").display().to_string());
    dep.commit_tree(&top(
        "link/sub",
        &(entry("120000", "blob", &link, "link") + &entry("040000", "tree", &inner_tree, "link")),
    ));
    p.fracht("update").assert().failure().stderr_has(
        "error: the dependency `dep`: [..]: the submodule at `link/sub` lies below the symbolic link `link`; fracht writes no file through a link",
    );
    assert!(!p.root().with_file_name("outside").exists());
}

/// A dependency fetched over the network may not make fracht read the
/// repositories of this machine; mirrors apply to submodules as to it.
#[test]
fn a_dependency_from_the_network_names_no_local_submodule() {
    if machine::git().is_none() {
        return;
    }
    let p = app("https://git.invalid/group/dep.git");
    let net = p.root().with_file_name("net");
    p.write_home(
        "config.toml",
        &format!("[mirrors]\n\"https://git.invalid/group/\" = \"{}/\"\n", net.display()),
    );
    let leaf = Repo::new(&p, "net/leaf.git");
    leaf.file("leaf.h", "leaf\n");
    let leaf_commit = leaf.commit();
    let dep = Repo::new(&p, "net/dep.git");
    dep.package();

    dep.file(".gitmodules", &gitmodules(&[("sub", "../leaf.git")])).gitlink("sub", &leaf_commit);
    dep.commit();
    p.fracht("fetch").assert().success();
    assert!(tree_files(&p).iter().any(|file| file.ends_with("/sub/leaf.h")));

    let local =
        "a local path or file:// URL, which a dependency fetched over the network may not name[..]";
    for (url, why) in [
        (leaf.url(), local),
        (format!("file://{}", leaf.url()), local),
        (
            "../../../leaf.git".to_owned(),
            "whose `..` climb above the host or the root of the dependency's URL",
        ),
    ] {
        dep.file(".gitmodules", &gitmodules(&[("sub", &url)]));
        dep.commit();
        p.fracht("update").assert().failure().stderr_has(&format!(
            "error: the dependency `dep`: https://git.invalid/group/dep.git at [..]: the submodule at `sub` has the URL `{url}`, {why}"
        ));
    }
}

#[test]
fn submodules_nest_sixteen_levels_deep_and_no_deeper() {
    if machine::git().is_none() {
        return;
    }
    let p = app("");
    let chain = Repo::new(&p, "chain");
    p.write(
        "Fracht.toml",
        &p.read("Fracht.toml").replace("git = \"\"", &format!("git = \"{}\"", chain.url())),
    );
    chain.package();
    let mut commit = chain.commit();
    chain.file(".gitmodules", &gitmodules(&[("sub", &chain.url())]));
    for level in 1..=17 {
        chain.gitlink("sub", &commit);
        commit = chain.commit();
        chain.git(&["tag", &format!("v{level}")]);
    }
    let manifest = p.read("Fracht.toml");
    let at = |tag: &str| manifest.replace("branch = \"dev\"", &format!("tag = \"{tag}\""));
    p.write("Fracht.toml", &at("v16"));
    p.fracht("fetch").assert().success();
    assert!(
        tree_files(&p)
            .iter()
            .any(|file| file.ends_with(&format!("{}Fracht.toml", "sub/".repeat(16))))
    );

    p.write("Fracht.toml", &at("v17"));
    p.fracht("fetch").assert().failure().stderr_has(&format!(
        "error: the dependency `dep`: the submodule `{}sub` of {}: the submodules nest deeper than 16 levels below the dependency, the last at {}",
        "sub/".repeat(16),
        chain.url(),
        chain.url()
    ));
}

/// A dependency and a submodule `sub` of it at the leaf's current commit.
fn with_submodule(p: &Project) -> (Repo<'_>, Repo<'_>) {
    let leaf = Repo::new(p, "leaf");
    leaf.file("leaf.h", "leaf\n");
    let commit = leaf.commit();
    let dep = Repo::new(p, "dep");
    dep.package().file(".gitmodules", &gitmodules(&[("sub", &leaf.url())])).gitlink("sub", &commit);
    dep.commit();
    p.write(
        "Fracht.toml",
        &p.read("Fracht.toml").replace("git = \"\"", &format!("git = \"{}\"", dep.url())),
    );
    (dep, leaf)
}

/// The names in the directory of trees that are trees, not locks or markers.
fn tree_dirs(p: &Project) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(trees(p)) else { return Vec::new() };
    let dirs = entries.flatten().filter(|entry| entry.path().is_dir());
    dirs.map(|entry| entry.file_name().to_string_lossy().into_owned()).collect()
}

/// A tree that an older fracht exported, without the submodules, has the
/// same key and commit, so the trees moved to a new directory.
#[test]
fn a_tree_that_an_older_fracht_exported_is_not_used() {
    if machine::git().is_none() {
        return;
    }
    let p = app("");
    with_submodule(&p);
    p.fracht("fetch").assert().success();
    let [name] = tree_dirs(&p).try_into().unwrap();
    let old = p.home().join(".fracht/src/git").join(&name);
    p.write(
        old.join("Fracht.toml"),
        &std::fs::read_to_string(trees(&p).join(&name).join("Fracht.toml")).unwrap(),
    );
    p.write(old.join("OLD-TREE"), "");
    std::fs::remove_dir_all(trees(&p).join(&name)).unwrap();

    p.fracht("fetch").assert().success();
    assert!(trees(&p).join(&name).join("sub/leaf.h").is_file());
    assert!(!trees(&p).join(&name).join("OLD-TREE").exists());

    p.fracht("cache clean").assert().success();
    assert!(!old.exists() && !trees(&p).exists());
}

/// The tree is written one repository at a time, but renamed into place
/// only once all of them are there.
#[test]
fn a_submodule_that_fails_late_leaves_no_tree() {
    if machine::git().is_none() || !machine::shell() {
        return;
    }
    let p = app("");
    let (dep, leaf) = with_submodule(&p);
    let missing = p.root().with_file_name("missing");
    let leaf_commit = leaf.git(&["rev-parse", "HEAD"]);
    let both = gitmodules(&[("sub", &leaf.url()), ("zz", &missing.display().to_string())]);
    dep.file(".gitmodules", &both).gitlink("zz", &leaf_commit);
    dep.commit();
    // A git in front of the real one looks at the partial tree when the
    // late submodule is cloned: what came before is written already, not
    // held in memory.
    let wrapper = p.root().with_file_name("wrapper");
    let seen = p.root().with_file_name("seen");
    let partial = "\"$FRACHT_HOME\"/src/git-2/*.partial-*";
    p.write(
        wrapper.join("git"),
        &format!(
            "#!/bin/sh\ncase \"$*\" in *clone*missing*) ls {partial}/Fracht.toml {partial}/sub/leaf.h \
             > \"$SEEN\" 2>&1;; esac\nexec /usr/bin/git \"$@\"\n"
        ),
    );
    use std::os::unix::fs::PermissionsExt;
    let executable = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(wrapper.join("git"), executable).unwrap();
    p.fracht("fetch")
        .env("PATH", format!("{}:/usr/bin:/bin", wrapper.display()))
        .env("SEEN", &seen)
        .assert()
        .failure()
        .stderr_has(&format!(
            "error: the dependency `dep`: the submodule `zz` of {}: `git clone[..]",
            dep.url()
        ));
    let listed = std::fs::read_to_string(&seen).unwrap();
    assert!(listed.contains("/Fracht.toml\n") && listed.contains("/sub/leaf.h\n"), "{listed}");
    assert_eq!(tree_dirs(&p), Vec::<String>::new());
}

/// A gitlink may name a commit that the submodule's repository no longer
/// has on any branch or tag; here it is gone altogether, so that no git
/// version can hand it out.
#[test]
fn a_submodule_commit_that_no_branch_holds_is_an_error_that_says_what_to_do() {
    if machine::git().is_none() {
        return;
    }
    let p = app("");
    let (dep, leaf) = with_submodule(&p);
    let kept = leaf.git(&["rev-parse", "HEAD"]);
    leaf.file("leaf.h", "lost\n");
    let lost = leaf.commit();
    dep.gitlink("sub", &lost);
    dep.commit();
    leaf.git(&["reset", "--quiet", "--hard", &kept]);
    leaf.git(&["reflog", "expire", "--expire=now", "--all"]);
    leaf.git(&["gc", "--quiet", "--prune=now"]);
    p.command("/usr/bin/git")
        .dir(p.root().with_file_name("leaf"))
        .args("cat-file -e")
        .arg(&lost)
        .assert()
        .failure();

    p.fracht("fetch")
        .assert()
        .failure()
        .stderr_has(&format!(
            "error: the dependency `dep`: the submodule `sub` of {}: {} has no commit {lost} on a branch or tag, and fetching the commit itself failed",
            dep.url(),
            leaf.url()
        ))
        .stderr_has(&format!("[..]; ask the dependency's authors to push it to a branch or tag of {}, or depend on a commit of the dependency whose submodules are there", leaf.url()));
    assert_eq!(tree_dirs(&p), Vec::<String>::new());
}
