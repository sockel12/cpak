---
title: fracht run
weight: 4
summary: Build and run one of the package's programs.
---
Build and run one of the package's programs.

## Synopsis

```text
fracht run [OPTIONS] [--bin <NAME>] [-- <ARGS>...]
```

## Description

`fracht run` builds the package and all its programs, and runs `build/<profile>/bin/<name>`. Arguments after `--` go to the program. The exit code of the program is the exit code of `fracht run`; a program ended by a signal gives 128 plus its number (see [exit codes]({{< relref "commands/_index.md#exit-codes" >}})). On Linux and macOS the program takes the place of fracht, so Ctrl-C reaches the program alone and the shell waits until it has ended.

The program starts in the directory `fracht run` was started in, or in the one given with `-C`; not in the package's root unless that is where you are. A program that opens files by relative paths finds them there.

With one program, whether it comes from `src/main.cpp`, `src/bin/` or a `[[bin]]`, `fracht run` runs it. With several, `--bin <name>` chooses one; the program of `src/main.cpp` has the package's name. Without `--bin`, the command fails and lists the names:

```text
error: package `app` has several programs: app, pack, zip, pe_pack
  choose one with `fracht run --bin <name>`
```

A package without any program has nothing to run, and the command fails.

The program gets fracht's environment. In a package with [`[conan]`]({{< relref "reference/manifest.md#conan" >}}), Conan's run environment is applied to it as a shell would apply `source conanrun.sh`: a variable that Conan sets, such as `QT_PLUGIN_PATH`, has Conan's value even if the shell set another, and lists such as `LD_LIBRARY_PATH` get Conan's directories in front of the shell's; see [the run environment]({{< relref "reference/manifest.md#the-run-environment" >}}). Then the variables of [`[run.env]`]({{< relref "reference/manifest.md#runenv" >}}) of the packages of the build are added, except those already set in fracht's own environment, which keep the shell's value.

With `--target`, the program is `build/target/<triple>/<profile>/bin/<name>`. If this machine cannot execute it, the error says that it was built for that target and where it is; see [Cross compiling]({{< relref "reference/compiler-and-standard.md#cross-compiling" >}}).

In a [workspace]({{< relref "reference/workspaces.md" >}}), `fracht run` builds the members selected, as `fracht build` does, and runs the one program among them; if they have several, choose with `-p <member>` or `--bin <name>`.

## Options

| Option | Description |
|---|---|
| `[ARGS]...` | Arguments for the program |
| `--bin <NAME>` | The program to run, if the package has several. |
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
$ fracht run
```

Builds and runs the program.

```console
$ fracht run --bin zip -- archive.zip
```

Runs the program `zip`, from `src/bin/zip.cpp`.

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
- [`fracht bundle`]({{< relref "commands/fracht-bundle.md" >}})
- [Building and running]({{< relref "guide/building.md" >}})
