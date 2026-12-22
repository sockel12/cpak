---
title: fracht build
weight: 3
summary: Compile the package and its dependencies.
---
Compile the package and its dependencies.

## Synopsis

```text
fracht build [OPTIONS]
```

## Description

`fracht build` resolves the dependencies, writes `Fracht.lock` if it changed, then compiles, archives and links what is out of date. An unchanged package compiles nothing.

`fracht build` builds the library and every program, not the tests. The programs are `src/main.cpp`, those of `src/bin/` and those of `[[bin]]` tables; see [Programs]({{< relref "guide/package-layout.md#programs" >}}). Each goes to `build/<profile>/bin/<name>`. The programs of dependencies are not built.

It checks the [include rule]({{< relref "guide/package-layout.md#include-rule" >}}) in `include/`, `src/` and the sources of `[[bin]]`; the tests are checked by `fracht test`. `build/compile_commands.json` describes the tests as well.

The dev profile builds into `build/dev`. `--release` builds into `build/release`. `--target <triple>` builds with the cross compiler `<triple>-g++` into `build/target/<triple>/dev` or `.../release`; see [Cross compiling]({{< relref "reference/compiler-and-standard.md#cross-compiling" >}}). `--dry-run` prints every command of a full build once and runs none, those that build the programs of [build-dependencies]({{< relref "reference/manifest.md#build-dependencies" >}}) first. `--features`, `--all-features` and `--no-default-features` choose the [features]({{< relref "reference/manifest.md#features" >}}) of the package; each dependency is built with the features that its users ask for. They never change `Fracht.lock`, and only the dependencies that the build needs are downloaded. With `--locked`, the command fails if `Fracht.lock` would change. With `--offline`, it uses only what is already on the machine. In a package with [`[conan]`]({{< relref "reference/manifest.md#conan" >}}), it first runs `conan install` if the conanfile or the profile changed, showing Conan's output.

Before it compiles anything, it checks the [system dependencies]({{< relref "reference/manifest.md#system-dependencies" >}}) of the package and of its dependencies. One that is missing or does not fit is an error, and nothing is compiled. `fracht run` and `fracht test` do the same.

Warnings of a step are printed under it, and again under a `Fresh` line on every later build while the step is up to date. `--message-format json` prints them, and fracht's own messages, as JSON lines on standard output; see [JSON messages]({{< relref "reference/message-format.md" >}}).

In a [workspace]({{< relref "reference/workspaces.md" >}}), `fracht build` at the top builds every member, and in a member's directory that member; `-p <name>` picks members, `--workspace` takes all. The members share one `Fracht.lock` and one `build/`, and each member's programs go to `build/<profile>/<member>/bin/`. The selected members are built together, `-j N` steps at a time for all of them.

## Options

| Option | Description |
|---|---|
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--dry-run` | Print the commands of a full build instead of running them. |
| `--message-format <FORMAT>` | `human` (default) or `json`: print the messages of fracht and the compilers as JSON lines on stdout. See [JSON messages]({{< relref "reference/message-format.md" >}}). |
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
$ fracht build
```

Builds the package with the dev profile.

```console
$ fracht build --release -j 8
```

Builds with optimizations, eight jobs at a time.

```console
$ fracht build --locked --offline
```

Builds without changing the lockfile or touching the network.

```console
$ fracht build --no-default-features --features compress,tls
```

Builds with the features `compress` and `tls` and without those that `default` lists.

```console
$ fracht build --dry-run
```

Prints the compiler commands.

```console
$ fracht build --message-format json
```

Prints the errors and warnings of the build as JSON lines.

```console
$ fracht build --release --target x86_64-linux-musl
```

Builds with `x86_64-linux-musl-g++` into `build/target/x86_64-linux-musl/release`. See [Portable binaries]({{< relref "guide/portable-binaries.md" >}}).

## See also

- [`fracht run`]({{< relref "commands/fracht-run.md" >}})
- [`fracht test`]({{< relref "commands/fracht-test.md" >}})
- [`fracht compdb`]({{< relref "commands/fracht-compdb.md" >}})
- [JSON messages]({{< relref "reference/message-format.md" >}})
- [Building and running]({{< relref "guide/building.md" >}})
- [Build output and caches]({{< relref "reference/build-output.md" >}})
