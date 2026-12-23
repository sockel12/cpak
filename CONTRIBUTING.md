# Working on fracht

fracht is a Cargo-like package manager and build tool for C++.

## Layout

| Path | Role |
|---|---|
| `crates/fracht-core` | Pure logic. No file, network or process access. |
| `crates/fracht-ops` | Everything with side effects. |
| `crates/fracht` | The binary: argument parsing, output, wiring. |
| `crates/fracht-testkit` | Test support: sandboxed projects, fake tools, a registry builder, assertions. |
| `crates/fracht-registry` | The registry server, a library and a program of its own. |
| `xtask` | Developer commands, run as `cargo xtask <command>`. |
| `xtask/guest-init` | The init program of the QEMU guest that `kernel-smoke` boots. |
| `docs` | The documentation, a Hugo site: `hugo server --source docs`. |

Dependencies point inward: `fracht` uses `fracht-ops` and `fracht-core`; `fracht-core` uses neither.

## Commands

| Command | What it does | Needs |
|---|---|---|
| `cargo xtask ci` | Format check, clippy, all tests, that `LICENSE_THIRD_PARTY.txt` is current, and `cargo deny check` if `cargo-deny` is installed, as it is in CI | Rust |
| `cargo xtask dist` | Static i686, x86_64 and arm64 musl binaries in `target/dist/`, with the license files next to them | Docker |
| `cargo xtask centos6` | Runs the i686 binaries and tests in a CentOS 6 container, then the tests again and a new project with GCC 4.4.7 there | Docker, `dist` |
| `cargo xtask kernel-smoke` | Runs them on kernel 2.6.32 in QEMU | Docker or QEMU, `dist` |
| `cargo xtask kernel-smoke 3.10` | Runs the x86_64 binaries and tests, the language server's included, on kernel 3.10 (CentOS 7) in QEMU | Docker or QEMU, `dist` |
| `cargo xtask gitea` | Publishes to and consumes from a registry hosted on a Gitea in a throwaway container, as the registry hosting documentation describes, and removes the container again | Docker, git, curl, a C++ compiler |
| `cargo xtask artifactory` | The same against Artifactory OSS in a throwaway container: `fracht publish` and `fracht yank` write the registry there | Docker, curl, a C++ compiler |
| `cargo xtask conan --conan1 <conan> --conan2 <conan>` | Runs `[conan]` against real Conan 1 and Conan 2: a local recipe with `conan create`, a package with two libraries from ConanCenter, `fracht run` and `fracht test` with nothing activated, `fracht doctor`, and a `conanfile.py` with `layout()`. The Conan homes are in a temporary directory, or in `--cache <directory>` to keep downloads between runs | Network, a C++ compiler, the two `conan` programs |
| `cargo xtask vendor-googletest <version>` | Adds a googletest release to the built-in packages | Network |
| `cargo xtask third-party` | Rewrites `LICENSE_THIRD_PARTY.txt` from the dependencies; run it after changing them | Rust |

CentOS 6 with kernel 2.6.32 is the oldest supported host, and Rust does not
officially support kernels below 3.2. A container shares the host's kernel, so
`centos6` checks the old userland and only `kernel-smoke` checks the kernel.
`kernel-smoke 3.10` does the same for the floor of the language server,
CentOS 7 with kernel 3.10, with the x86_64 binaries. Run all three after
changing anything that touches the operating system, and add a
check to `fracht self-test` when fracht starts using a new OS facility.

## CI and releases

The workflows in `.github/workflows/` call the same commands as above.

| Workflow | When | What |
|---|---|---|
| `ci.yml` | push to `main`, every pull request | `cargo xtask ci` on Ubuntu 24.04 and 26.04 (x86_64) and Ubuntu 24.04 on arm64; `cargo xtask dist`; `centos6`, `kernel-smoke` and `kernel-smoke 3.10`; the static arm64 binaries on an arm64 machine; the documentation build and the check of its Markdown; `gitea` and `artifactory`; the optional `conan` job (not a required check); test coverage, which a push to `main` publishes to the `badges` branch |
| `macos.yml` | push to `main`, by hand | `cargo xtask ci` on macOS. It is apart from `ci.yml` because macOS runners are often not to be had; run it by hand for a branch that changes what differs on macOS, with `gh workflow run macos.yml --ref <branch>`, and see that it passed on the commit before a release tag |
| `docs.yml` | push to `main` that changes `docs/` | Publishes the documentation to GitHub Pages |
| `audit.yml` | weekly | `cargo deny check advisories` |
| `windows.yml` | push to a branch `windows/**`, by hand | Builds on Windows and runs the `fracht-core` tests, which may fail, and a lab of experiments; nothing in it blocks a merge |
| `release.yml` | a tag `v<version>` | All checks, then archives for Linux (i686, x86_64, arm64) and macOS (Apple silicon, Intel) with checksums and a build attestation, as a draft release |

To release: set the version in `Cargo.toml`, merge, then tag that commit on
`main` `v<version>` and push the tag. The workflow refuses a tag on a commit
that is not on `main`, and a tag that does not match the version. Publish the draft by hand once it looks right.

The `conan` job in `ci.yml` runs on every pull request but is not a required check, so that an outage of ConanCenter does not block a merge. It installs Conan 1 and 2 into two virtualenvs from `xtask/conan/conan1/requirements.txt` and `xtask/conan/conan2/requirements.txt`, which `pip-compile --generate-hashes requirements.in` wrote from the `requirements.in` next to each, in a container of `ubuntu-24.04` with its Python 3.12 (every package pinned by hash; Dependabot runs pip-compile on them, so transitive updates stay inside what Conan allows), and caches the Conan homes keyed on `xtask/conan/`. Dependabot updates both files; Conan 1 stays on 1.x. Conan 1 gets the profile `gcc11` because ConanCenter's binaries for it stop at GCC 11; if a new runner image ships a GCC that Conan 2's binaries do not cover, the job fails until ConanCenter does.

Dependabot proposes updates of crates and actions every week, and of the
build environment of the static binaries: the base images in `docker/`, pinned
by digest, and `cargo-zigbuild` and `ziglang` in
`docker/dist-requirements.txt`, pinned by version and hash. The Rust version
of that build comes from `rust-toolchain.toml`, not from the image. After a
crate update, run `cargo xtask third-party` on its branch. Images named in
xtask's code, such as `i386/centos:6` in `xtask/src/centos6.rs`, are updated
by hand. Builds and tests run with `--locked`: after changing a dependency,
update `Cargo.lock` with a plain `cargo build` before `cargo xtask`.

## Rules

- **Logic in `fracht-core`, effects in `fracht-ops`.** If a function can take data
  and return data, it belongs in core and gets a unit test.
- **Parse, don't validate.** Domain values are types that can only be built by
  parsing, so an invalid one cannot exist.
- **Commands are data.** Build a program-plus-arguments value; never
  concatenate a command line into a string.
- **Flags belong to the compiler family.** Only `crates/fracht-core/src/compiler/`
  spells a compiler or linker flag; the planner asks it in domain values.
  See "Adding a compiler family" in `docs/content/contributing/repository.md`.
- **Errors are typed** (`thiserror`) in core and ops. A user-facing message
  says what failed, why, and what to do about it.
- **No panics in product code.** `unwrap`, `expect` and `panic!` are denied by
  lint outside tests; `unsafe` is forbidden.
- **Deterministic output.** Sort what you list; no timestamps in generated
  files.
- **Comments say what the code cannot:** a reason, a constraint, a workaround.
  Do not restate the code, and do not document self-explanatory items.
- **Few dependencies, no C code** beyond `ring`. Anything else complicates the
  i686-musl cross-build.

## Tests

A change is done when its logic has unit tests, its behavior has one
end-to-end test, and `cargo xtask ci` passes.

End-to-end tests live in `crates/fracht/tests/` and use the testkit:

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

- `project()` creates a project in a sandbox with its own home and temp
  directories and a scrubbed environment.
- `fakecc::gcc(version)` and `fakecc::clang(version)` describe a fake
  compiler. It answers version queries, records every call and writes a
  placeholder output file, so tests need no real compiler and can simulate any
  version. `.toolchain(&gcc)` on a command hands it to fracht as `CXX` and `CC`.
  A program it "links" prints its name and arguments when run, and exits with
  3 if its name is in `FAKECC_FAILING_PROGRAMS` (`fakecc::FAILING_PROGRAMS`), and aborts
  if it is in `FAKECC_ABORTING_PROGRAMS` (`fakecc::ABORTING_PROGRAMS`).
  After `gcc.edit_while_compiling(&file)` each compilation appends a line to
  that file, as an edit saved during the build would, until `gcc.stop_editing()`.
  Installing a fake tool hard-links the built program on Linux, so that no test
  process holds it open for writing (`exec` would fail with "Text file busy");
  where that fails, the program is started with `FAKECC_COPY_TO=<path>`, copies
  itself there and exits.
- `p.install_tools(fakecc::clang_tools(version))` does the same for
  clang-format, clang-tidy and clang-apply-replacements, which react to marker
  words such as `UNFORMATTED` and `TIDY_WARNING` in the files they are given.
  `.clang_tools(&tools)` on a command points fracht to them.
- `p.install_cmake(fakecc::cmake(version))` installs a fake CMake, which does
  what comment lines in a `CMakeLists.txt` say: `# installs: <path>`,
  `# requires: <package>`, `# fails: <message>`. `.cmake(&cmake)` on a command
  points fracht to it.
- `package(name)` is `project()` with a ready-made application in it.
- `registry().package("fmt", "10.2.1").dep("zlib", "^1").publish(&p)` writes a
  directory registry and makes it the project's default.
- `tests/real_compiler.rs` runs with the compiler, CMake and clang-format of
  the machine. `fracht_testkit::machine` finds them and git, `/bin/sh` and
  `/usr/bin/env`, and says whether the system is Linux; a test without what
  it needs prints `SKIPPED <test>: <reason>`, or fails if
  `FRACHT_TEST_REQUIRE` names the requirement (see the testing page).
- Run `cargo test -p fracht`, not a single `--test`: only the former rebuilds
  the fake tools, which are an example program of the `fracht` crate.
- Helpers in a test file must not panic (the lints only allow it inside
  `#[test]` functions); put such helpers into the testkit.
- `stdout_has` and `stderr_has` accept `[..]` as a wildcard within a line.
- Set `FRACHT_TEST_KEEP=1` to keep sandbox directories for inspection.
