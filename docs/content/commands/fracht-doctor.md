---
title: fracht doctor
weight: 19
summary: Show the compiler and tools found on this machine and what is wrong with them.
---
Show the compiler and tools found on this machine and what is wrong with them.

## Synopsis

```text
fracht doctor [OPTIONS]
```

## Description

`fracht doctor` shows the compiler, the tools and, inside a package, the package, with what is wrong and hints. It exits with 1 if something keeps fracht from working: no compiler, an unsupported `cxx-std` or `c-std`, an unreadable manifest, or a tool that does not satisfy a `[tools]` requirement. A tool that is only missing is not a problem.

The compiler part names the compiler's target, such as `x86_64-pc-linux-gnu`, and in the line `cfg` the facts that the conditions of [`[target.'cfg(…)']` tables]({{< relref "reference/manifest.md#target" >}}) are evaluated against, such as `os = "linux", arch = "x86_64", compiler = "gcc", unix`. A target fracht does not recognize gets a hint. The line `standards` shows the C++ standards of the C++ compiler, and below them the C standards of the C compiler.

If variables are set that a compiler, linker, CMake or make would read to decide how to build, such as `CFLAGS` or `CPATH`, a part `Environment` names them, without their values, because fracht does not pass them to a build (see [Passed to a build]({{< relref "reference/environment-variables.md#passed-to-a-build" >}})). They are not a problem. Without such variables the part is left out.

```text
Environment
  CFLAGS, CPATH: set, but builds do not get them
    flags belong in the profile or the manifest; see https://sockel12.github.io/fracht/reference/environment-variables.html#passed-to-a-build
```

With `--target <triple>`, the compiler part shows the cross compiler that `fracht build --target <triple>` would use, or why there is none.

The command also works outside a package, where it skips the package part.

## Options

| Option | Description |
|---|---|
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--target <TRIPLE>` | Show the cross compiler for this target, `<TRIPLE>-g++`, instead of the native one. |
| `-v, --verbose` | Show the commands that are run. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview]({{< relref "commands/_index.md" >}}).

## Examples

```console
$ fracht doctor
```

Prints the findings.

```console
$ fracht -C ../app doctor
```

Checks the package in `../app`.

```console
$ fracht doctor --target aarch64-linux-gnu
```

Shows the cross compiler for `aarch64-linux-gnu`.

## See also

- [Compiler and standard]({{< relref "reference/compiler-and-standard.md" >}})
- [Environment variables]({{< relref "reference/environment-variables.md" >}})
- [Formatting and linting]({{< relref "guide/formatting-and-linting.md" >}})
