---
title: Writing tests
weight: 20
---
End-to-end tests are in `crates/cpak/tests/` and use `cpak-testkit`. They run
the real `cpak` program in a sandbox: each project gets its own home and
temporary directories and a scrubbed environment.

```rust
use cpak_testkit::{fakecc, project};

#[test]
fn version_names_the_tool() {
    project().build().cpak("--version").assert().success().stdout_has("cpak ");
}

#[test]
fn fake_compiler_records_what_it_was_asked() {
    let p = project().file("src/main.cpp", "int main() {}\n").build();
    let gcc = p.install(fakecc::gcc("4.4.7"));

    p.command(gcc.cxx()).args("-c src/main.cpp -o build/main.o").assert().success();

    assert_eq!(gcc.invocations()[0].args, ["-c", "src/main.cpp", "-o", "build/main.o"]);
}
```

## The pieces

- `project()` is a builder for a project in a sandbox (`.file(path,
  contents)`, `.build()`); `package(name)` is the same with a ready-made
  application in it. A `Project` has `.cpak("build --release")` for a cpak
  command, `.command(program)` for any program, `.write`, `.read`,
  `.write_home` and `.root()`.
- **Fake compiler.** `fakecc::gcc(version)` and `fakecc::clang(version)`
  describe a compiler that answers version queries, records every call and
  writes a placeholder output file. Tests need no real compiler and can
  simulate any version, including GCC 4.4.7 with only draft standards.
  `p.install(...)` puts it in the sandbox and `.toolchain(&gcc)` on a command
  hands it to cpak as `CXX` and `CC`.
- **Fake clang tools.** `p.install_tools(fakecc::clang_tools(version))` does
  the same for clang-format, clang-tidy and clang-apply-replacements. They
  react to marker words such as `UNFORMATTED` and `TIDY_WARNING` in the files
  they get. `.clang_tools(&tools)` on a command points cpak to them.
- **Fake CMake.** `p.install_cmake(fakecc::cmake(version))` installs a CMake
  that does what comment lines in a `CMakeLists.txt` say:
  `# installs: <path>`, `# requires: <package>`, `# fails: <message>`.
  `.cmake(&cmake)` on a command points cpak to it.
- **Registry builder.**
  `registry().package("fmt", "10.2.1").dep("zlib", "^1").publish(&p)` writes a
  directory registry and makes it the project's default. It also has
  `.cxx_std(..)`, `.file(..)`, `.manifest_tables(..)` and `.yanked()`.
- **Assertions.** `.assert()` runs the command; then `.success()`,
  `.failure()`, `.stdout_has(..)`, `.stderr_has(..)`, `.stdout_lacks(..)`,
  `.stderr_lacks(..)`. Patterns accept `[..]` as a wildcard within a line.

Helpers in a test file must not panic (the lints allow that only inside
`#[test]` functions); put such helpers into the testkit.

`tests/real_compiler.rs` runs with the compiler, CMake and clang-format of the
machine, and prints `SKIPPED` where one is missing. Set `CPAK_TEST_KEEP=1` to
keep the sandbox directories for inspection. `CPAK_TEST_BIN_DIR` points the
tests to prebuilt binaries; `cargo xtask centos6` uses that.

`cargo xtask centos6` also builds and tests projects with a real GCC 4.4.7 in
a CentOS 6 container ([xtask commands]({{< relref "development/xtask.md" >}})).
Everything else in the test suite uses the fake compiler for that version.

## Test files

| File | Covers |
|---|---|
| `scaffold.rs` | `new`, `init`, templates |
| `build.rs` | building, standards, incremental builds |
| `deps.rs` | adding, resolving, lockfile, vendor, offline |
| `registry.rs` | registries, publishing, yanking, the server |
| `cmake.rs` | CMake and recipes |
| `tools.rs` | fmt, tidy, doctor |
| `real_compiler.rs` | the real tools of the machine |
| `e2e.rs` | basic runs of the program and fake compiler |

For exact messages, the tests are the best reference; this documentation was
checked against them.
