---
title: fracht tidy
weight: 18
summary: Check the package's sources with clang-tidy.
---
Check the package's sources with clang-tidy.

## Synopsis

```text
fracht tidy [OPTIONS] [FILES]...
```

## Description

`fracht tidy` writes `build/compile_commands.json` and runs clang-tidy on every source file the package compiles, programs and test programs included, or on the files you name. Dependencies, files left out with `exclude` in `[build]` and the sources that [`[[generate]]`]({{< relref "reference/manifest.md#generate" >}}) steps write are not checked, and `--fix` never changes them. `fracht tidy` runs those steps first, so that the generated headers the package includes exist. The checks come from the package's `.clang-tidy`. Like `fracht test`, it first checks the [include rule]({{< relref "guide/package-layout.md#include-rule" >}}) in `tests/`.

With `--fix`, fracht applies the suggested fixes with `clang-apply-replacements`. It changes only files of the package: if the fixes for a source would change a file outside it, such as one that a symbolic link leads to or a header of a dependency, it applies none of the fixes for that source and says so:

```text
warning: did not apply the fixes clang-tidy suggested for src/shared/shared.cpp, because they change /home/you/shared/shared.cpp, which is outside the package
  fracht tidy --fix changes only the package's own files; fix the others where they live
```

The command needs the dependency graph, so it accepts `--release`, `--target`, `--locked` and `--offline` like `fracht build`.

The command ends with 1 if clang-tidy reports an error in a file, and with 0 if it reports only warnings. clang-tidy's findings are warnings unless the package's `.clang-tidy` makes them errors: with `WarningsAsErrors: '*'` there, any finding makes the command fail, as a CI job needs.

clang-tidy's findings go to standard output and its remarks to standard error, as without fracht. With `--message-format json`, standard output holds JSON lines instead: each finding becomes a `compiler-message` whose `option` is the check; see [JSON messages]({{< relref "reference/message-format.md" >}}).

In a [workspace]({{< relref "reference/workspaces.md" >}}), `fracht tidy` at the top checks every member, and in a member's directory that member; `-p <name>` picks members.

## Options

| Option | Description |
|---|---|
| `[FILES]...` | Source files to check; all of the package's if none is given |
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--fix` | Apply the fixes clang-tidy suggests. |
| `--message-format <FORMAT>` | `human` (default) or `json`: print the messages of fracht and clang-tidy as JSON lines on stdout. |
| `--release` | Build with optimizations, into build/release. |
| `-v, --verbose` | Show the commands that are run. |
| `-j, --jobs <N>` | Number of parallel jobs; defaults to the number of CPUs. |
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
$ fracht tidy
```

Checks all sources.

```console
$ fracht tidy src/main.cpp
```

Checks one file.

```console
$ fracht tidy --fix
```

Applies the suggested fixes.

## See also

- [`fracht fmt`]({{< relref "commands/fracht-fmt.md" >}})
- [Formatting and linting]({{< relref "guide/formatting-and-linting.md" >}})
