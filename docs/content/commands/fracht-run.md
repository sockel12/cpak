---
title: fracht run
weight: 4
summary: Build and run the package's program.
---
Build and run the package's program.

## Synopsis

```text
fracht run [OPTIONS] [-- <ARGS>...]
```

## Description

`fracht run` builds the package and runs `build/<profile>/bin/<name>`. Arguments after `--` go to the program. The exit code of the program is the exit code of `fracht run`.

A package without `src/main.cpp` has no program, and the command fails.

## Options

| Option | Description |
|---|---|
| `[ARGS]...` | Arguments for the program |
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
$ fracht run
```

Builds and runs the program.

```console
$ fracht run --release -- --input data.txt
```

Runs the release build with arguments.

```console
$ fracht run -C ../tool
```

Runs the package in `../tool`.

## See also

- [`fracht build`]({{< relref "commands/fracht-build.md" >}})
- [Building and running]({{< relref "guide/building.md" >}})
