---
title: Testing
weight: 20
summary: End-to-end tests and the test kit.
---
End-to-end tests are in `crates/fracht/tests/` and use `fracht-testkit`. They run the real `fracht` program in a sandbox. Each project gets its own home and temporary directories and a scrubbed environment.

```rust
use fracht_testkit::{fakecc, project};

#[test]
fn version_names_the_tool() {
    project().build().fracht("--version").assert().success().stdout_has("fracht ");
}

#[test]
fn fake_compiler_records_what_it_was_asked() {
    let p = project().file("src/main.cpp", "int main() {}\n").build();
    let gcc = p.install(fakecc::gcc("4.4.7"));

    p.command(gcc.cxx()).args("-c src/main.cpp -o build/main.o").assert().success();

    assert_eq!(gcc.invocations()[0].args, ["-c", "src/main.cpp", "-o", "build/main.o"]);
}
```

Run `cargo test -p fracht`, not a single `--test`. Only the former rebuilds the fake tools, which are an example program of the `fracht` crate.

## The test kit

| Item | Purpose |
|---|---|
| `project()` | Builds a project in a sandbox: `.file(path, contents)`, `.build()`. |
| `package(name)` | `project()` with a ready-made application. |
| `.fracht("build --release")` | Runs a fracht command in the project. |
| `.command(program)`, `.write`, `.read`, `.write_home`, `.root()` | Run any program, and read and write files. |
| `.home_files()` | Every file in fracht's home directory with the checksum of its contents, to compare the directory before and after a command. |
| `fakecc::gcc(version)`, `fakecc::clang(version)` | A fake compiler that answers version queries, records every call and writes a placeholder output file. It can simulate any version, including GCC 4.4.7 with only draft standards. It compiles by reading preprocessor lines: `#warning` warns and `#error` fails. A line `// fakecc stderr: <text>` makes it print the text, with `$SOURCE` replaced by the source's path, to give it the words of a real compiler; `// fakecc link error: <text>` makes linking the object fail with the text. Each recorded call has the locale variables it saw. A program it links prints its name and arguments when run, and exits with 3 if its name is in the comma-separated list `FAKECC_FAILING_PROGRAMS`, or aborts if it is in `FAKECC_ABORTING_PROGRAMS`. After `gcc.edit_while_compiling(&file)` each compilation appends a line to that file, as an edit saved during the build would, until `gcc.stop_editing()`. Started with `FAKECC_COPY_TO=<path>`, it copies its own executable there and exits; the test kit uses this on Linux when a hard link is impossible, so that no test process holds a fake tool open for writing. `p.install(...)` installs it, and `.toolchain(&gcc)` on a command passes it as `CXX` and `CC`. |
| `fakecc::clang_tools(version)` | Fake clang-format, clang-tidy and clang-apply-replacements. They react to marker words such as `UNFORMATTED` and `TIDY_WARNING` in the files they get. Install with `p.install_tools(...)`, pass with `.clang_tools(&tools)`. |
| `fakecc::cmake(version)` | A fake CMake that follows comment lines in a `CMakeLists.txt`: `# installs: <path>`, `# requires: <package>`, `# fails: <message>`. Install with `p.install_cmake(...)`, pass with `.cmake(&cmake)`. |
| `registry()` | `registry().package("fmt", "10.2.1").dep("zlib", "^1").publish(&p)` writes a directory registry and makes it the project's default. Also `.cxx_std(..)`, `.file(..)`, `.manifest_tables(..)` and `.yanked()`. |
| `.assert()` | Runs the command. Then `.success()`, `.failure()`, `.stdout_has(..)`, `.stderr_has(..)`, `.stdout_lacks(..)`, `.stderr_lacks(..)`. Patterns accept `[..]` as a wildcard within a line. |

Helpers in a test file must not panic, because the lints allow that only inside `#[test]` functions. Put such helpers into the test kit.

`tests/real_compiler.rs` and the tests named `a_real_compilers_…` in `message_format.rs` run with the compiler, CMake and clang-format of the machine. Other tests need git, `/bin/sh` or `/usr/bin/env`. The module `machine` of the test kit finds these programs. A test without one skips: it returns early and writes `SKIPPED <test>: <reason>` to the real standard error, which `cargo test` shows also for tests that pass. If the comma-separated list in `FRACHT_TEST_REQUIRE` names the requirement, the test fails instead. The requirements are `cxx` (a C++ compiler and `ar` in `/usr/bin`), `cross-compiler`, `cmake`, `clang-format`, `git`, `sh`, `env`, `linux` (the system is Linux; a real-compiler test of `fracht bundle` needs it) and `macos` (the system is macOS, for the real-compiler test of a bundle for macOS).

| Where | `FRACHT_TEST_REQUIRE` |
|---|---|
| CI, Ubuntu 24.04 on x86_64, which installs `g++-aarch64-linux-gnu` | `clang-format,cmake,cross-compiler,cxx,env,git,linux,sh` |
| CI, Ubuntu 26.04 and Ubuntu 24.04 on arm64 | `clang-format,cmake,cxx,env,git,linux,sh` |
| `macos.yml`, macOS | `cmake,cxx,env,git,macos,sh` |
| `cargo xtask centos6`, in the container with GCC 4.4.7 | `cxx,env,linux,sh` |
| Elsewhere | not set |

Set `FRACHT_TEST_KEEP=1` to keep the sandbox directories. `FRACHT_TEST_BIN_DIR` points the tests to prebuilt binaries; `cargo xtask centos6` uses it.

## Coverage

The `coverage` job of the CI workflow runs the tests of the workspace, without `xtask`, under `cargo llvm-cov`. The percentage is line coverage of `fracht-core`, `fracht-ops`, `fracht` and `fracht-registry`, rounded down. Test support does not count: `crates/fracht-testkit`, `tests/` and `examples/` directories. The job writes a table per crate into its summary and fails below 40%, which would mean that the coverage of the `fracht` processes the tests start got lost. The test kit passes `LLVM_PROFILE_FILE` through its scrubbed environment for that reason. On a push to `main`, the workflow commits the badge data, `coverage.json`, to the `badges` branch, which the badge in the README reads.

To measure locally, install `cargo-llvm-cov` and the `llvm-tools-preview` component and run the commands of the `coverage` job in `.github/workflows/ci.yml`. A plain `cargo llvm-cov` does not build the fake compiler, so the end-to-end tests fail under it.

## Test files

| File | Covers |
|---|---|
| `scaffold.rs` | `new`, `init`, templates |
| `build.rs` | Building, standards, incremental builds |
| `deps.rs` | Adding, resolving, lockfile, vendor, offline |
| `registry.rs` | Registries, publishing, yanking, the server |
| `cmake.rs` | CMake and recipes |
| `tools.rs` | fmt, tidy, doctor |
| `real_compiler.rs` | The real tools of the machine |
| `e2e.rs` | Basic runs of the program, and the fake compiler |
