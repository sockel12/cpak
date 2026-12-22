use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use fracht_core::brand;
use fracht_core::checksum::Sha256;

use crate::bins;
use crate::cmd::Cmd;
use crate::fakecc::{
    CMake, CMakeIdentity, ClangTools, Conan, ConanIdentity, Generator, GeneratorIdentity, Identity,
    Toolchain, ToolsIdentity,
};
use crate::sandbox::Sandbox;

pub fn project() -> ProjectBuilder {
    ProjectBuilder { files: Vec::new() }
}

/// A small application in the fixed layout: a library part, a `main` and a
/// test. Add `.file(..)` calls to replace or extend its files.
pub fn package(name: &str) -> ProjectBuilder {
    let manifest = format!(
        "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
         [dev-dependencies]\ngoogletest = \"1\"\n"
    );
    let include = format!("#include \"{name}/{name}.hpp\"\n");
    project()
        .file("Fracht.toml", &manifest)
        .file(&format!("include/{name}/{name}.hpp"), "#pragma once\nint answer();\n")
        .file(&format!("src/{name}.cpp"), &format!("{include}int answer() {{ return 42; }}\n"))
        .file("src/main.cpp", &format!("{include}int main() {{ return answer() - 42; }}\n"))
        .file(
            &format!("tests/{name}_test.cpp"),
            &format!("{include}#include <gtest/gtest.h>\nTEST(Answer, Is42) {{ EXPECT_EQ(42, answer()); }}\n"),
        )
}

pub struct ProjectBuilder {
    files: Vec<(PathBuf, String)>,
}

impl ProjectBuilder {
    pub fn file(mut self, path: &str, contents: &str) -> Self {
        self.files.push((PathBuf::from(path), contents.to_owned()));
        self
    }

    pub fn build(self) -> Project {
        let project = Project { sandbox: Sandbox::create() };
        for dir in [project.root(), project.home(), project.temp()] {
            fs::create_dir_all(dir).expect("create sandbox layout");
        }
        for (path, contents) in self.files {
            project.write(path, &contents);
        }
        project
    }
}

/// A project directory with its own home and temp directories, so a test
/// neither sees nor changes anything of the developer's.
pub struct Project {
    sandbox: Sandbox,
}

impl Project {
    pub fn root(&self) -> PathBuf {
        self.sandbox.path().join("project")
    }

    pub fn home(&self) -> PathBuf {
        self.sandbox.path().join("home")
    }

    /// Writes a file below the project directory, creating directories as needed.
    pub fn write(&self, path: impl AsRef<Path>, contents: &str) {
        self.write_bytes(path, contents.as_bytes());
    }

    /// [`Project::write`] for contents that are not text, such as an ELF file.
    pub fn write_bytes(&self, path: impl AsRef<Path>, contents: &[u8]) {
        let path = self.root().join(path);
        fs::create_dir_all(path.parent().expect("file path has a parent"))
            .expect("create project directory");
        fs::write(&path, contents).expect("write project file");
    }

    /// Writes a file into fracht's home directory, e.g. `config.toml`.
    pub fn write_home(&self, path: &str, contents: &str) {
        let path = self.home().join(brand::HOME_DIR_NAME).join(path);
        fs::create_dir_all(path.parent().expect("file path has a parent"))
            .expect("create home directory");
        fs::write(&path, contents).expect("write home file");
    }

    /// Removes fracht's home directory: settings, credentials and every cache.
    pub fn wipe_home(&self) {
        fs::remove_dir_all(self.home().join(brand::HOME_DIR_NAME)).expect("remove home directory");
    }

    /// Every file in fracht's home directory, by its path below it, with the
    /// checksum of its contents. Empty if there is no home directory.
    pub fn home_files(&self) -> BTreeMap<String, Sha256> {
        fn collect(dir: &Path, prefix: &str, files: &mut BTreeMap<String, Sha256>) {
            let Ok(entries) = fs::read_dir(dir) else { return };
            for entry in entries {
                let entry = entry.expect("list home directory");
                let relative = format!("{prefix}{}", entry.file_name().to_string_lossy());
                if entry.file_type().expect("inspect home entry").is_dir() {
                    collect(&entry.path(), &format!("{relative}/"), files);
                } else {
                    let contents = fs::read(entry.path()).expect("read home file");
                    files.insert(relative, Sha256::of(&contents));
                }
            }
        }
        let mut files = BTreeMap::new();
        collect(&self.home().join(brand::HOME_DIR_NAME), "", &mut files);
        files
    }

    /// The files below `dir` of the project, by their path below it with
    /// `/` between names, sorted; none if it does not exist.
    pub fn files_below(&self, dir: impl AsRef<Path>) -> Vec<String> {
        fn collect(dir: &Path, prefix: &str, files: &mut Vec<String>) {
            let Ok(entries) = fs::read_dir(dir) else { return };
            for entry in entries {
                let entry = entry.expect("list directory");
                let relative = format!("{prefix}{}", entry.file_name().to_string_lossy());
                if entry.file_type().expect("inspect entry").is_dir() {
                    collect(&entry.path(), &format!("{relative}/"), files);
                } else {
                    files.push(relative);
                }
            }
        }
        let mut files = Vec::new();
        collect(&self.root().join(dir), "", &mut files);
        files.sort();
        files
    }

    #[track_caller]
    pub fn read(&self, path: impl AsRef<Path>) -> String {
        let path = self.root().join(path);
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    }

    fn temp(&self) -> PathBuf {
        self.sandbox.path().join("tmp")
    }

    /// Runs fracht in the project directory, e.g. `p.fracht("build --release")`.
    pub fn fracht(&self, command_line: &str) -> Cmd {
        self.command(bins::fracht()).args(command_line)
    }

    /// Runs any program in the project directory with the sandbox environment.
    pub fn command(&self, program: impl AsRef<OsStr>) -> Cmd {
        let mut command = Command::new(program);
        command
            .current_dir(self.root())
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.home())
            .env(brand::HOME_ENV, self.home().join(".fracht"))
            .env("TMPDIR", self.temp())
            .env("LC_ALL", "C");
        // Under `cargo llvm-cov` the programs are instrumented; without this they
        // would write `default.profraw` into the project and their coverage would be lost.
        if let Some(profile_file) = std::env::var_os("LLVM_PROFILE_FILE") {
            command.env("LLVM_PROFILE_FILE", profile_file);
        }
        Cmd::new(command)
    }

    /// Puts a fake compiler into the sandbox. Pass the result to [`Cmd::toolchain`].
    pub fn install(&self, compiler: Identity) -> Toolchain {
        let dir = self.sandbox.path().join("toolchains").join(compiler.dir_name());
        Toolchain::install(dir, compiler)
    }

    /// Puts a fake CMake into the sandbox. Pass the result to [`Cmd::cmake`].
    pub fn install_cmake(&self, cmake: CMakeIdentity) -> CMake {
        let dir = self.sandbox.path().join("toolchains").join(cmake.dir_name());
        CMake::install(dir, &cmake)
    }

    /// Puts a fake Conan into the sandbox. Pass the result to [`Cmd::conan`].
    pub fn install_conan(&self, conan: ConanIdentity) -> Conan {
        let dir = self.sandbox.path().join("toolchains").join(conan.dir_name());
        Conan::install(dir, &conan)
    }

    /// Puts a fake code generator into the sandbox. Pass the result to [`Cmd::generators`].
    pub fn install_generator(&self, generator: GeneratorIdentity) -> Generator {
        let dir = self.sandbox.path().join("toolchains").join(generator.dir_name());
        Generator::install(dir, &generator)
    }

    /// Puts fake clang tools into the sandbox. Pass the result to [`Cmd::clang_tools`].
    pub fn install_tools(&self, tools: ToolsIdentity) -> ClangTools {
        let dir = self.sandbox.path().join("toolchains").join(tools.dir_name());
        ClangTools::install(dir, &tools)
    }
}
