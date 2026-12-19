---
title: fracht test
weight: 5
summary: Build and run the package's tests.
---
Build and run the package's tests.

## Synopsis

```text
fracht test [OPTIONS] [FILTER] [-- <ARGS>...]
```

## Description

`fracht test` builds every source file in `tests/` into `build/<profile>/bin/<name>-tests`, links it with the package's library and its dependencies including `[dev-dependencies]`, and runs it. The exit code is that of the test program.

Before compiling, it checks the [include rule]({{< relref "guide/package-layout.md#include-rule" >}}) in `tests/` as well as in `include/` and `src/`.

`FILTER` is a plain word, which runs the tests whose name contains it, or a googletest filter. A filter containing `*`, `?`, `:` or `-` is passed as given. Arguments after `--` go to the test program.

## Options

| Option | Description |
|---|---|
| `[FILTER]` | Run only the tests whose name contains this, or matches it as a googletest filter |
| `[ARGS]...` | Arguments for the test program, such as --gtest_repeat=10 |
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--release` | Build with optimizations, into build/release. |
| `-j, --jobs <N>` | Number of parallel jobs; defaults to the number of CPUs. |
| `-v, --verbose` | Show the commands that are run. |
| `--locked` | Fail if Fracht.lock would have to change. |
| `--offline` | Use only what is already on this machine; never touch the network. |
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
$ fracht test 'Greeting.*' -- --gtest_repeat=10
```

Uses a googletest filter and repeats each test ten times.

```console
$ fracht test --release
```

Runs the tests of the release build.

## See also

- [`fracht build`]({{< relref "commands/fracht-build.md" >}})
- [Testing]({{< relref "guide/testing.md" >}})
