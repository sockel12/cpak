---
title: fracht init
weight: 2
summary: Create a package in an existing directory, keeping the files it has.
---
Create a package in an existing directory, keeping the files it has.

## Synopsis

```text
fracht init [OPTIONS] [PATH]
```

## Description

`fracht init` turns an existing directory into a package. It adds the files of the template that are missing and keeps the ones that exist; a name that exists as anything, a symbolic link that leads nowhere included, counts as existing and is not written through. In a directory that already has a `Fracht.toml`, the package's name and standard come from it, so `fracht init` can restore a deleted file of the template; a `--name` that differs from the manifest is an error. It also creates a git repository, under the same conditions as `fracht new`.

`fracht init` adds no code next to code that is there. If `src/` holds a C or C++ source or header, it adds nothing to `src/`, `include/` and `tests/`: no second `main`, and no sample library compiled together with yours. If only `tests/` holds one, it adds nothing to `tests/`. It names what it left out and why. Whether the package is an application then follows from what is there: a `src/main.cpp` (or `.cc`, `.cxx`, `.c++`, `.C`, `.CPP`, and `.c` for a program in C) makes it one, otherwise it is a library, whatever `--lib` says, and fracht says which it assumed. A program in another file of `src/` is compiled into the library; move it to `src/main.cpp` or `src/bin/<name>.cpp`. If `src/` or `tests/` holds a `.c` file, the new `Fracht.toml` gets `c-std = "gnu11"` next to `cxx-std`, or the newest GNU C that the C compiler knows completely if that is older, such as `gnu99` for GCC 4.4.7, and fracht says so: existing C code was most likely built with the compiler's default, a GNU dialect, and strict ISO C hides POSIX functions such as `strdup`. Change it to the standard the code is written for. `cxx-std` is written as for any package, since the template's tests are C++. An existing `.gitignore` is kept, but the template's entries it lacks, such as `/build`, are appended to it, and the output says which. If nothing is missing, it says so and changes nothing.

The options are those of `fracht new`, except `--eject-template`.

Below the top of a [workspace]({{< relref "reference/workspaces.md" >}}), `fracht init` notes whether the package is a member and, when it writes `Fracht.toml`, takes from the workspace what the top's `[workspace.package]` sets, as `fracht new` does.

## Options

| Option | Description |
|---|---|
| `[PATH]` | Directory to turn into a package. Default: `.`. |
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--lib` | Create a library: no src/main.cpp. |
| `--name <NAME>` | Package name; defaults to the directory's name. |
| `-v, --verbose` | Show the commands that are run. |
| `--cxx-std <STD>` | C++ standard, such as 17; defaults to 17 or the newest the compiler knows. |
| `--license <SPDX>` | License of the package, as an SPDX expression such as "MIT OR Apache-2.0"; defaults to MIT. |
| `--template <NAME>` | Use this template from the templates directory in fracht's home. |
| `--vcs <VCS>` | Version control: git creates a repository unless the package lies in one [default: git] [possible values: git, none]. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview]({{< relref "commands/_index.md" >}}).

## Examples

```console
$ fracht init
```

Initializes the current directory as an application.

```console
$ fracht init src-tree --lib
```

Initializes `src-tree` as a library.

```console
$ fracht init --name widget --cxx-std 20
```

Sets the package name and the standard.

## See also

- [`fracht new`]({{< relref "commands/fracht-new.md" >}})
- [Creating a package]({{< relref "guide/creating-a-package.md" >}})
