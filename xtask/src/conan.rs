//! Runs `[conan]` against real Conan 1 and Conan 2: a local recipe, a package
//! that uses it and two libraries from ConanCenter, and a `[[generate]]`
//! step whose tool comes from `[tool_requires]`, built and run with
//! nothing activated. The fixtures are in `xtask/conan/`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::scenario::{self, Fracht, Ran, build_fracht, has, write};
use crate::shell::{self, Result};

const USAGE: &str = "usage: cargo xtask conan [--conan1 <conan>] [--conan2 <conan>] \
                     [--cache <directory>] [--fracht <fracht>]\n  \
                     the Conan programs may also be given as FRACHT_CONAN1 and FRACHT_CONAN2";

const RECIPE: &str = include_str!("../conan/recipe/conanfile.py");
const TOOL_RECIPE: &str = include_str!("../conan/tool/conanfile.py");
const CONANFILE: &str = include_str!("../conan/app/conanfile.txt");
const MAIN: &str = include_str!("../conan/app/src/main.cpp");
const TEST: &str = include_str!("../conan/app/tests/app_test.cpp");

/// ConanCenter's prebuilt binaries of Conan 1 stop at GCC 11, and this
/// profile asks for those whatever compiler is installed.
const GCC_11: &str = "[settings]\nos=Linux\narch=x86_64\nbuild_type=Release\ncompiler=gcc\n\
                      compiler.version=11\ncompiler.libcxx=libstdc++11\n";

#[derive(Default, PartialEq, Debug)]
struct Options {
    conan1: Option<PathBuf>,
    conan2: Option<PathBuf>,
    cache: Option<PathBuf>,
    fracht: Option<PathBuf>,
}

fn parse(args: &[String], environment: impl Fn(&str) -> Option<String>) -> Result<Options> {
    let mut options = Options {
        conan1: environment("FRACHT_CONAN1").map(PathBuf::from),
        conan2: environment("FRACHT_CONAN2").map(PathBuf::from),
        ..Options::default()
    };
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        let slot = match flag.as_str() {
            "--conan1" => &mut options.conan1,
            "--conan2" => &mut options.conan2,
            "--cache" => &mut options.cache,
            "--fracht" => &mut options.fracht,
            _ => return Err(format!("unknown argument `{flag}`\n{USAGE}").into()),
        };
        let value = args.next().ok_or(format!("`{flag}` needs a value\n{USAGE}"))?;
        *slot = Some(PathBuf::from(value));
    }
    if options.conan1.is_none() && options.conan2.is_none() {
        return Err(format!("no Conan to test: give at least one of the two\n{USAGE}").into());
    }
    Ok(options)
}

pub fn run(args: &[String]) -> Result<()> {
    let options = parse(args, |name| std::env::var(name).ok())?;
    let mut conans = Vec::new();
    for (major, path) in [(1, &options.conan1), (2, &options.conan2)] {
        if let Some(path) = path {
            conans.push(Conan::find(major, path)?);
        }
    }
    let fracht = match &options.fracht {
        Some(path) => std::path::absolute(path)?,
        None => build_fracht()?,
    };
    if !shell::on_path("c++") {
        return Err("`c++` is not on PATH; the Conan scenario needs a C++ compiler".into());
    }

    let work = std::env::temp_dir().join(format!("fracht-conan-{}", std::process::id()));
    if work.exists() {
        fs::remove_dir_all(&work)?;
    }
    fs::create_dir_all(&work)?;
    let homes = match &options.cache {
        Some(cache) => std::path::absolute(cache)?,
        None => work.join("homes"),
    };
    for conan in &conans {
        println!("conan: Conan {} ({})", conan.version, conan.program.display());
        if let Err(error) = scenario(conan, &fracht, &work, &homes) {
            eprintln!("conan: kept {} for inspection", work.display());
            return Err(error);
        }
    }
    fs::remove_dir_all(&work)?;
    println!("conan: all steps passed with {} Conan version(s)", conans.len());
    Ok(())
}

struct Conan {
    major: u32,
    version: String,
    program: PathBuf,
}

impl Conan {
    fn find(major: u32, program: &Path) -> Result<Conan> {
        let program = std::path::absolute(program)?;
        if !program.is_file() {
            return Err(format!(
                "{} is not a file; the Conan {major} scenario needs the `conan` program of an \
                 installation of Conan {major}, such as venv/bin/conan",
                program.display()
            )
            .into());
        }
        let said = scenario::stdout_of(Command::new(&program).arg("--version"))?;
        let version = parse_version(&said)
            .filter(|version| version.split('.').next() == Some(&major.to_string()))
            .ok_or_else(|| {
                format!(
                    "{} should be Conan {major}, but `--version` said `{}`",
                    program.display(),
                    said.trim()
                )
            })?;
        Ok(Conan { major, version: version.to_owned(), program })
    }
}

fn parse_version(said: &str) -> Option<&str> {
    said.trim().strip_prefix("Conan version ").map(str::trim)
}

/// A command of Conan with a configuration of its own: what the developer
/// or an activated virtualenv set must not reach it.
fn conan_command(program: &Path, homes: &Homes) -> Command {
    let mut command = Command::new(program);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("CONAN") {
            command.env_remove(name);
        }
    }
    command.env("CONAN_USER_HOME", &homes.user).env("CONAN_HOME", &homes.home);
    command
}

struct Homes {
    user: PathBuf,
    home: PathBuf,
}

fn scenario(conan: &Conan, fracht: &Path, work: &Path, homes: &Path) -> Result<()> {
    let major = conan.major;
    let step = |what: &str| println!("conan {}: {what}", conan.version);
    let homes = Homes {
        user: homes.join(format!("conan{major}/user")),
        home: homes.join(format!("conan{major}/home")),
    };
    let dir = work.join(format!("conan{major}"));

    let profile = if major == 1 {
        let profiles = homes.user.join(".conan/profiles");
        write(&profiles.join("gcc11"), GCC_11)?;
        Some("gcc11")
    } else {
        shell::run_quiet(
            conan_command(&conan.program, &homes).args(["profile", "detect", "--force"]),
        )?;
        None
    };

    for (name, text) in [("ourmod", RECIPE), ("gentool", TOOL_RECIPE)] {
        step(&format!("conan create of the local recipe {name}/1.0"));
        let recipe = dir.join(name);
        write(&recipe.join("conanfile.py"), text)?;
        let mut create = conan_command(&conan.program, &homes);
        create.arg("create").arg(&recipe);
        if let Some(profile) = profile {
            create.args(["-pr", profile]);
        }
        shell::run_quiet(&mut create)?;
    }

    let app = dir.join("app");
    let profile_line = profile.map(|name| format!("profile = \"{name}\"\n")).unwrap_or_default();
    write(
        &app.join("Fracht.toml"),
        &format!(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
             [conan]\nconanfile = \"conanfile.txt\"\n{profile_line}\n\
             [system-dependencies]\nzlib = \">=1.3\"\nfmt = \">=11\"\n\n\
             [[generate]]\nname = \"gen\"\ntool = \"gentool\"\ninputs = []\n\
             args = [\"${{output}}\"]\noutputs = [\"gen.hpp\"]\n"
        ),
    )?;
    write(&app.join("conanfile.txt"), CONANFILE)?;
    write(&app.join("include/app/app.hpp"), "#pragma once\n")?;
    write(&app.join("src/main.cpp"), MAIN)?;
    write(&app.join("tests/app_test.cpp"), TEST)?;

    let tool = Fracht::new(fracht, &dir.join("fracht-home"))
        .with_env("CONAN", &conan.program.display().to_string())
        .with_env("CONAN_USER_HOME", &homes.user.display().to_string())
        .with_env("CONAN_HOME", &homes.home.display().to_string());

    step(
        "fracht run: conan install, the tool of [tool_requires] runs by name with its \
         build environment, build, and the program sees the recipe's variable",
    );
    let first = tool.ok(&app, &["run"])?;
    first.stderr_has("Installing conanfile.txt")?;
    first.stderr_has(&format!("(Conan {})", conan.version))?;
    program_saw_the_libraries(&first)?;

    step("fracht run again: Conan does not start");
    let second = tool.ok(&app, &["run"])?;
    if second.stderr.contains("Installing conanfile.txt") {
        return Err(format!("the second run started Conan again:\n{}", second.stderr).into());
    }
    program_saw_the_libraries(&second)?;

    step("fracht test: the test program gets the run environment");
    tool.ok(&app, &["test"])?.stdout_has("test: zlib 1.3.1 OUR_MODULE_PATH=/")?;

    step("fracht doctor");
    let doctor = tool.ok(&app, &["doctor"])?;
    doctor.stdout_has(&format!("  conan                     {}  ", conan.version))?;
    doctor.stdout_has("installed and current in ")?;
    doctor.stdout_has("fmt >=11: found 11.0.2 at ")?;
    doctor.stdout_has("zlib >=1.3: found 1.3.1 at ")?;

    step(
        "fracht run with a build-profile: Conan installs again with it, and everything is \
         found again",
    );
    let build_profile = if major == 1 {
        GCC_11.to_owned()
    } else {
        fs::read_to_string(homes.home.join("profiles/default"))?
    };
    write(&app.join("build-profile"), &build_profile)?;
    let manifest = fs::read_to_string(app.join("Fracht.toml"))?;
    let keys = "conanfile = \"conanfile.txt\"\n";
    write(
        &app.join("Fracht.toml"),
        &manifest.replace(keys, &format!("{keys}build-profile = \"build-profile\"\n")),
    )?;
    let again = tool.ok(&app, &["run"])?;
    again.stderr_has("build profile build-profile (Conan")?;
    program_saw_the_libraries(&again)?;
    let last = tool.ok(&app, &["run"])?;
    if last.stderr.contains("Installing conanfile.txt") {
        return Err(format!("the run after it started Conan again:\n{}", last.stderr).into());
    }
    Ok(())
}

fn program_saw_the_libraries(ran: &Ran) -> Result<()> {
    if ran.stdout.contains("OUR_MODULE_PATH=(unset)") {
        return Err(format!(
            "the program did not get OUR_MODULE_PATH, which the recipe's run environment sets:\n{}",
            ran.stdout
        )
        .into());
    }
    has(&ran.stdout, "fmt 110002 zlib 1.3.1 OUR_MODULE_PATH=/")?;
    has(&ran.stdout, "generated by gentool")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn arguments_beat_nothing_and_the_environment_fills_in() {
        let none = |_: &str| None;
        let options = parse(&strings(&["--conan1", "a", "--cache", "c"]), none).unwrap();
        assert_eq!(options.conan1, Some("a".into()));
        assert_eq!(options.cache, Some("c".into()));
        assert_eq!(options.conan2, None);

        let environment = |name: &str| (name == "FRACHT_CONAN2").then(|| "b".to_owned());
        let options = parse(&[], environment).unwrap();
        assert_eq!(options.conan2, Some("b".into()));
    }

    #[test]
    fn a_run_needs_a_conan_and_knows_its_arguments() {
        let none = |_: &str| None;
        assert!(parse(&[], none).unwrap_err().to_string().contains("at least one"));
        let error = parse(&strings(&["--conan1"]), none).unwrap_err().to_string();
        assert!(error.contains("needs a value"), "{error}");
        let error = parse(&strings(&["--what"]), none).unwrap_err().to_string();
        assert!(error.contains("unknown argument `--what`"), "{error}");
    }

    #[test]
    fn the_version_is_what_conan_prints_after_its_name() {
        assert_eq!(parse_version("Conan version 1.66.0\n"), Some("1.66.0"));
        assert_eq!(parse_version("Conan version 2.35.0"), Some("2.35.0"));
        assert_eq!(parse_version("conan 2"), None);
    }
}
