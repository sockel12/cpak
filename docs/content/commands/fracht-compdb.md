---
title: fracht compdb
weight: 7
summary: Write build/compile_commands.json without compiling.
---
Write build/compile_commands.json without compiling.

## Synopsis

```text
fracht compdb [OPTIONS]
```

## Description

`fracht compdb` writes `build/compile_commands.json` without compiling anything. The file lists every source of the package, its programs, its test programs and its dependencies, with the exact flags of the build. JSON holds only UTF-8, so a path that is not valid UTF-8 is an error that names it; `fracht build` and `fracht tidy`, which write the file as well, report it the same way. Files left out with `exclude` in `[build]` are not in it. `--release` selects the release flags, `--target` the cross compiler and its target.

`build`, `run`, `test`, `bundle` and `tidy` write the file too.

The command installs no [CMake recipe]({{< relref "reference/recipes.md" >}}) either, since an editor runs it in the background. A recipe with `pkg-config` under `[exports]` is read where its install is there, from an earlier `fracht build`; where it is not, the file is written without the libraries, defines and include directories its modules would add, and a note names the packages whose modules are not known yet. `fracht build` installs them and writes the file again.

A package with [`[[generate]]`]({{< relref "reference/manifest.md#generate" >}}) steps has their sources in the file, below `build/<profile>/generated/`. `fracht compdb` runs the steps, of the package and its dependencies, so that those files and the generated headers exist when clangd reads them; it compiles nothing. A tool that is not found is an error, and the file is not written.

In a [workspace]({{< relref "reference/workspaces.md" >}}), there is one `build/compile_commands.json` at the top. It describes the members selected, and keeps the entries of the other members from before.

## Options

| Option | Description |
|---|---|
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--message-format <FORMAT>` | `human` (default) or `json`: print fracht's messages, such as an error in `Fracht.toml`, as JSON lines on stdout. See [JSON messages]({{< relref "reference/message-format.md" >}}). |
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
$ fracht compdb
```

Writes the compilation database.

```console
$ fracht compdb --release
```

Writes it with the release flags.

## See also

- [`fracht build`]({{< relref "commands/fracht-build.md" >}})
- [Building and running]({{< relref "guide/building.md" >}})
