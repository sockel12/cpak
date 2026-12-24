---
title: fracht for agents
weight: 5
summary: The layout, commands, files and first errors of a fracht package on one page, for coding agents.
---
This page is for a coding agent, or a person, working in a C++ package that fracht builds. It links to the reference for everything else.

## Recognizing a package

A directory with a `Fracht.toml` is a package. Commands look for it in the current directory and its parents. The layout is fixed; there is no list of source files and no build script:

| Path | Role |
|---|---|
| `include/<name>/` | Public headers. |
| `src/` | Library sources and private headers. `src/main.cpp` makes a program, `src/bin/<name>.cpp` further programs. |
| `tests/` | Test sources, built only by `fracht test`. |

All three directories must exist. New files are found on the next build. Include the package's own headers with quotes, `#include "app/app.hpp"`, and those of dependencies with angle brackets. A minimal `Fracht.toml`:

```toml
[package]
name = "app"
version = "0.1.0"
cxx-std = "17"

[dev-dependencies]
googletest = "1"
```

A package with `.c` files also needs `c-std`, such as `c-std = "11"`. Code that a program writes, such as Qt's `moc` or `protoc`, comes from a [`[[generate]]`]({{< relref "reference/manifest.md#generate" >}}) table; fracht runs it before compiling and writes its output into `build/<profile>/generated/`. The program can be one that fracht builds first from a package under [`[build-dependencies]`]({{< relref "reference/manifest.md#build-dependencies" >}}), written `${bin:<package>}`. See [Package layout]({{< relref "guide/package-layout.md" >}}) and [the manifest]({{< relref "reference/manifest.md" >}}).

A `Fracht.toml` with a `[workspace]` table, in the directory or above it, makes the packages it lists one [workspace]({{< relref "reference/workspaces.md" >}}): one `Fracht.lock` and one `build/` at the top. At the top, `build`, `test`, `fmt` and `tidy` act on every member and `-p <name>` picks one; inside a member, they act on that member. A member's programs go to `build/<profile>/<member>/bin/`, and its library to `build/<profile>/<member>/lib/`, also when another member uses it, which compiles it once and with its warnings. `[conan]`, `[profile]`, `[patch]` and `[override]` count only at the top, and a value written `{ workspace = true }` comes from the top's `[workspace.package]` or `[workspace.dependencies]`. `fracht new --workspace <dir>` creates a workspace, and `fracht new <path>` inside it adds the package to `members`; `fracht init --workspace` makes a workspace of a directory that holds packages.

## A working session

```console
$ fracht new app            # or `fracht new --lib app`, or `fracht init` in an existing directory
$ fracht build
$ fracht run -- <args>
$ fracht test               # build and run every test program
$ fracht test Greeting      # only the tests whose name contains Greeting
$ fracht add fmt@10         # a dependency from the registry; --dev for tests only
$ fracht add mylib --path ../mylib
$ fracht fmt                # format with clang-format; --check changes nothing
$ fracht tidy               # check with clang-tidy
```

Programs go to `build/dev/bin/<name>`, the test program to `build/dev/bin/<name>-tests`, and with `--release` to `build/release/`. A test that runs one of the package's programs takes its path from the macro `FRACHT_BIN_<NAME>` (`FRACHT_BIN_MY_TOOL` for `my-tool`), a string literal that `fracht test` defines for the test sources; do not write `build/dev/bin/...` into a test. A warning is shown again on every build, under a `Fresh` line, until it is fixed. The flags that matter:

| Flag | Effect |
|---|---|
| `--release` | Optimized build in `build/release/`. |
| `--offline` | Use only what is already downloaded; never touch the network. |
| `--locked` | Fail if `Fracht.lock` would have to change. For CI. |
| `-C <DIR>` | Run as if started in `DIR`. |

`fracht add` without a source needs a configured registry; fracht has none built in. Only the built-in googletest is available without one. See [Configuration]({{< relref "reference/configuration.md" >}}).

## Shipping a program

`fracht bundle --release` writes `build/release/bundle/` with the programs in `bin/` and the shared libraries they load in `lib/`, which is what one copies to another machine. `[run.env]` in `Fracht.toml` sets variables for the programs `fracht run` and `fracht test` start, with `${package-dir}`; `[[bundle.copy]]` and `[bundle.env]` say what else goes into the bundle and which variables its start scripts set. See [Shipping a program]({{< relref "guide/shipping.md" >}}) and [`fracht bundle`]({{< relref "commands/fracht-bundle.md" >}}).

Every package is a static library unless the root package's `[libraries]`, in a workspace the top's, names it in `shared`, or the package itself has `library = "shared"` under `[package]`; then it is built as `lib<name>.so.<soversion>` and programs load it through a run path, with no change to the sources. A static package that both a program and a shared package would link in is refused, with a message that says what to add to `shared`. See [Shared libraries]({{< relref "guide/shared-libraries.md" >}}).

## Machine-readable output

- `build/compile_commands.json` describes the most recent build, for clangd and other tools. `fracht compdb` writes it without compiling.
- `fracht metadata` prints the package, its programs and test programs with their paths, and the locked dependencies as JSON. It needs no compiler and writes nothing. See [`fracht metadata`]({{< relref "commands/fracht-metadata.md" >}}).
- `fracht doctor` shows the compiler and tools fracht finds.
- `--message-format json` on `fracht build`, `fracht test --no-run` (which builds the test programs without running them), `fracht tidy` and `fracht compdb` prints the errors and warnings of the compilers, clang-tidy and fracht as one JSON object per line on standard output, with `file` and `line` where known; progress lines stay on standard error. `fracht run` and `fracht test` without `--no-run` do not take it. See [JSON messages]({{< relref "reference/message-format.md" >}}).
- `fracht lsp` is a language server for `Fracht.toml` and fracht's `config.toml` and `credentials.toml`: errors in the words of `fracht build`, completion and hover. An editor starts it without arguments. Only 64-bit builds have it. See [`fracht lsp`]({{< relref "commands/fracht-lsp.md" >}}).

## What not to do

- Do not edit `Fracht.lock`. `fracht add`, `fracht remove`, `fracht update` and `fracht build` write it. Commit it.
- Do not write into `build/dev/`, `build/release/`, `build/target/`, `build/package/`, `build/conan/` or `build/compile_commands.json`; fracht owns them and `fracht clean` removes them. See [Build output]({{< relref "reference/build-output.md" >}}).
- Do not edit files in `vendor/`. `fracht vendor` writes them; a changed copy is not used, and the build warns and takes the package from its source.
- Do not run `conan install` for a package with `[conan]`; `fracht build` runs it when the conanfile or the profile changed. Only a binary that Conan reports as missing needs `--build=missing` once, with the command fracht shows.
- Do not run `fracht publish` or `fracht yank` unless asked. They change a shared registry.
- Do not edit or commit files in `build/<profile>/generated/`, and do not copy them into `src/`: a `[[generate]]` step writes them again. Change its input, its `args` or its tool instead.
- Do not keep a copy such as `src/app_old.cpp` next to the original: every source in `src/` is compiled. `exclude` under `[build]` leaves a file out.

## First errors

A `.c` file without `c-std`. Add the key it names:

```text
error: package `app` has the C source src/util.c, but no C standard
  add c-std = "11" to [package] in its Fracht.toml, or the standard the code is written for: 90, 99, 11, 17, 23, or gnu90, gnu99, gnu11, gnu17, gnu23 for the GNU dialect
```

An own header in angle brackets. Write the include as the hint says:

```text
error: headers of the package itself must be included with quotes
  src/g.cpp:1: write #include "app/app.hpp" instead of <app/app.hpp>
```

An unknown key in the manifest, here `cxx_std` for `cxx-std`. Use one of the keys listed:

```text
error: /home/you/app/Fracht.toml: TOML parse error at line 4, column 1
  |
4 | cxx_std = "17"
  | ^^^^^^^
unknown field `cxx_std`, expected one of `name`, `version`, `cxx-std`, `c-std`, `description`, `license`, `upstream-version`, `library`
```

Two dependencies that need different versions of a third. fracht uses one version of each package; change a requirement so that one version satisfies both, and see `fracht tree`. If you cannot change the dependency, `fmt = "11.0.2"` under `[override]` of the top manifest replaces every requirement on `fmt`, and `[patch]` takes a package from your own copy for the whole graph; see [Patching and overriding]({{< relref "reference/specifying-dependencies.md#patching-and-overriding" >}}):

```text
error: no combination of versions satisfies every requirement
Because c 1.0.0 depends on a ^2 and b 1.0.0 depends on a ^1, b 1.0.0 is incompatible with c 1.0.0.
And because app depends on b ^1.0.0 and c ^1.0.0, the dependencies of app cannot be satisfied.
```

A tool of `[[generate]]` that is not installed. Install it, put its directory into `PATH`, or name its file in `tool`. With `[conan]`, a tool of the conanfile's `[tool_requires]` is found by name, and `moc` of Conan's Qt runs, without anything exported: do not source `conanbuild.sh` or `conanrun.sh` for them:

```text
error: tool `moc` of [[generate]] `moc` in package `app` was not found
  looked for it in PATH, which is /usr/local/bin:/usr/bin:/bin; install it, put its directory into PATH, or name its file in `tool`
```

No compiler. Install GCC or Clang, or set `CXX`:

```text
error: no C++ compiler found
  looked for c++, g++ and clang++ in PATH; set CXX to choose one
```

`Fracht.lock` out of date under `--locked`. Build once without `--locked` and commit `Fracht.lock`:

```text
error: Fracht.lock is out of date and `--locked` forbids changing it
  run without `--locked` to update it
```

A system dependency that is missing. Install the development package of the library, or add the directory of its `.pc` file to `PKG_CONFIG_PATH`; if the package has `[conan]`, add the library to its conanfile instead. Never set `LD_LIBRARY_PATH` and never source a Conan `activate.sh`, `conanrun.sh` or `conanbuild.sh`: fracht gives programs the run paths of the libraries they use and, with `[conan]`, Conan's run environment, and the tools of `[[generate]]` steps Conan's run and build environments. See [`[system-dependencies]`]({{< relref "reference/manifest.md#system-dependencies" >}}) and [`[conan]`]({{< relref "reference/manifest.md#conan" >}}):

```text
error: system dependency `zlib` of package `app` was not found
  looked for zlib.pc in:
    /usr/lib/x86_64-linux-gnu/pkgconfig
    /usr/share/pkgconfig
  install the development package of the library, which has zlib.pc, or add the directory of zlib.pc to PKG_CONFIG_PATH
```

## More

- [Commands]({{< relref "commands/_index.md" >}}): every command, the global options and the exit codes.
- [The manifest]({{< relref "reference/manifest.md" >}}), [Specifying dependencies]({{< relref "reference/specifying-dependencies.md" >}}), [Compiler and standard]({{< relref "reference/compiler-and-standard.md" >}}), [Limitations]({{< relref "reference/limitations.md" >}}).
- Every page of this documentation is also Markdown, at its address with `.md` in place of `.html`. <https://sockel12.github.io/fracht/llms.txt> lists them, and <https://sockel12.github.io/fracht/llms-full.txt> holds all of them in one file.
