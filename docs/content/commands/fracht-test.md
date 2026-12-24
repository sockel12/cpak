---
title: fracht test
weight: 5
summary: Build and run the package's tests.
---
Build and run the package's tests.

## Synopsis

```text
fracht test [OPTIONS] [--test <NAME>] [FILTER] [-- <ARGS>...]
fracht test [OPTIONS] [--test <NAME>] --no-run [--message-format <FORMAT>]
```

## Description

`fracht test` builds the package, its programs and its test programs, and runs the test programs. Each test program is linked with the package's library and its dependencies including `[dev-dependencies]`. Each package is built with the features that the dependencies and dev-dependencies ask for; where that differs from `fracht build`, the tests get a build of their own and `fracht build` keeps its own. See [Features]({{< relref "reference/build-output.md#features" >}}).

- The sources in `tests/` that no `[[test]]` claims make the default test program `build/<profile>/bin/<name>-tests`. Its name for `--test` is the package's name.
- Each [`[[test]]`]({{< relref "reference/manifest.md#bin-and-test" >}}) makes `build/<profile>/bin/<name>-<test>-tests`.

The sources of the test programs are compiled with `FRACHT_BIN_<NAME>`, one macro for each program of the package, which holds the path of the built program as a string literal; see [Testing a program of the package]({{< relref "guide/testing.md#testing-a-program-of-the-package" >}}).

With `--target`, the test programs are below `build/target/<triple>/<profile>/bin/`, and one that this machine cannot execute gives the error of [cross compiling]({{< relref "reference/compiler-and-standard.md#cross-compiling" >}}).

The test programs run one after the other, the default one first, then the `[[test]]` tables in the order of the manifest. Each run starts with a `Running build/<profile>/bin/<file>` line, so the output that follows belongs to that program. `--test <name>` runs only one.

`--no-run` builds the test programs and runs none. It ends with a `Built build/<profile>/bin/<file>` line for each test program, or with `--test <name>` for that one, and with exit code 0 once the build has succeeded. A `FILTER` or arguments after `--` together with `--no-run` are a usage error. [`fracht metadata`]({{< relref "commands/fracht-metadata.md" >}}) names the test programs and where they are. With `--no-run`, `--message-format json` prints the messages of the build as JSON lines on standard output; see [JSON messages]({{< relref "reference/message-format.md" >}}). Without `--no-run` it is a usage error, because the test programs write to standard output.

The test programs start in the directory `fracht test` was started in, or in the one given with `-C`. A test that opens files by relative paths therefore depends on where `fracht test` is run; `fracht -C <package> test` runs it from the package's root wherever you are.

When one test program runs, the exit code is that of the test program, or 128 plus the number of the signal that ended it (see [exit codes]({{< relref "commands/_index.md#exit-codes" >}})); on Linux and macOS it takes the place of fracht, as with `fracht run`. When several run, all of them run even if one fails; then the command fails and names those that failed:

```text
error: 1 of 2 test programs failed
  build/dev/bin/app-tests (exit status: 1)
```

Ctrl-C while several run does not end fracht at once. The terminal sends the signal to the test program that is running as well; fracht says that it waits for that program, starts no further one, and when the program has ended prints which test programs passed, failed, were interrupted and did not run, and ends with exit code 130:

```text
error: interrupted: 1 of 3 test programs ran to the end
  build/dev/bin/app-tests: passed
  build/dev/bin/app-second-tests: interrupted (signal: 2 (SIGINT))
  build/dev/bin/app-third-tests: not run
```

A second Ctrl-C ends fracht at once, with exit code 130, and leaves the test program to end by itself. Only Ctrl-C, that is `SIGINT`, is treated so; `SIGTERM` sent to fracht ends it as before. Ctrl-C while fracht still builds ends it at once; see [Build output]({{< relref "reference/build-output.md" >}}) for why that leaves nothing half built that a later build would take for finished. With one test program, which takes the place of fracht, the program gets Ctrl-C alone.

In a package with [`[conan]`]({{< relref "reference/manifest.md#conan" >}}), Conan's run environment is applied to fracht's environment for the test programs as `fracht run` applies it for programs: a variable that Conan sets has Conan's value even if the shell set another, and lists such as `LD_LIBRARY_PATH` get Conan's directories in front of the shell's. Then the variables of [`[run.env]`]({{< relref "reference/manifest.md#runenv" >}}) of the packages of the tests, dev-dependencies included, are added, except those already set in fracht's own environment.

Before compiling, it checks the [include rule]({{< relref "guide/package-layout.md#include-rule" >}}) in `tests/` as well as in `include/`, `src/` and the sources of `[[bin]]`.

What `FILTER` becomes depends on the package's test framework:

- If `googletest` is one of the package's `[dependencies]` or `[dev-dependencies]`, the filter becomes `--gtest_filter`. A plain word runs the tests whose name contains it (`--gtest_filter=*Greeting*`). A filter containing `*`, `?`, `:` or `-` is passed as given.
- Otherwise the filter is passed unchanged as the first argument. Catch2 and doctest, for example, take a test spec there: `fracht test '[parse]'` runs `<name>-tests [parse]`.

The filter and the arguments after `--` go to every test program that runs. A `FILTER` together with `--gtest_filter` after `--` is an error, because googletest would use only the last one; give the filter in one of the two forms.

In a [workspace]({{< relref "reference/workspaces.md" >}}), `fracht test` at the top tests every member, one after the other, under a `Testing member` line each, and in a member's directory that member; `-p <name>` picks members. A failure names its member. Members without tests are skipped.

## Options

| Option | Description |
|---|---|
| `[FILTER]` | Run only the matching tests: a googletest filter, or for other frameworks their test spec |
| `[ARGS]...` | Arguments for every test program that runs, such as --gtest_repeat=10 |
| `--test <NAME>` | Run only this test program; the default one has the package's name. |
| `--no-run` | Build the test programs without running them. |
| `--message-format <FORMAT>` | `human` (default) or `json`: print the messages of fracht and the compilers as JSON lines on stdout. Needs `--no-run`. |
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--release` | Build with optimizations, into build/release. |
| `-j, --jobs <N>` | Number of parallel jobs; defaults to the number of CPUs. |
| `-v, --verbose` | Show the commands that are run. |
| `--locked` | Fail if Fracht.lock would have to change. |
| `--target <TRIPLE>` | Build for this target with its cross compiler `<TRIPLE>-g++`, into `build/target/<TRIPLE>`. |
| `--features <FEATURES>` | Switch on these [features]({{< relref "reference/manifest.md#features" >}}) of the package, separated by commas or spaces. May be given more than once. |
| `--all-features` | Switch on every feature of the package. |
| `--no-default-features` | Leave the package's `default` feature off. |
| `--offline` | Use only what is already on this machine; never touch the network. |
| `-p, --package <NAME>` | In a [workspace]({{< relref "reference/workspaces.md" >}}), act on this member; may be given more than once. |
| `--workspace` | In a workspace, act on every member. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview]({{< relref "commands/_index.md" >}}).

## Examples

```console
$ fracht test
```

Runs all tests.

```console
$ fracht test Greeting
```

Runs the tests whose name contains `Greeting`.

```console
$ fracht test --test long
```

Runs only the test program of `[[test]]` `long`.

```console
$ fracht test 'Greeting.*' -- --gtest_repeat=10
```

Uses a googletest filter and repeats each test ten times.

```console
$ fracht test --release
```

Runs the tests of the release build.

```console
$ fracht test --no-run
```

Builds the test programs, for running them under a debugger, for example.

## See also

- [`fracht build`]({{< relref "commands/fracht-build.md" >}})
- [`fracht metadata`]({{< relref "commands/fracht-metadata.md" >}})
- [Testing]({{< relref "guide/testing.md" >}})
