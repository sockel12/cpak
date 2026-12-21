---
title: fracht new
weight: 1
summary: Create a package in a new directory.
---
Create a package in a new directory.

## Synopsis

```text
fracht new [OPTIONS] [PATH]
```

## Description

`fracht new <path>` creates the directory, writes the template into it and creates `include/`, `src/` and `tests/`. It fails if the directory exists and is not empty.

The package name is the name of the directory unless you pass `--name`. A name that is valid in a manifest can still be refused here, because the code generated from it would not compile: a C++ keyword or alternative token such as `class` or `and` (the template puts the code into a namespace of that name, with `-` as `_`), `main`, `std`, and the name of a dependency the template adds, such as `googletest`. `--name` then gives the package another name, whatever its directory is called. Without `--cxx-std`, fracht uses C++17, or the newest standard the compiler knows completely if that is older. `--license` sets the `license` line of the manifest; the default is `MIT`. fracht writes no license file.

fracht then runs `git init` in the new directory, unless the directory lies in a git repository or there is no `git` program. `--vcs none` leaves that out.

`--template` selects a template from `~/.fracht/templates`. `--eject-template <DIR>` writes the built-in template to `DIR` instead of creating a package, and needs no path.

Below the top of a [workspace]({{< relref "reference/workspaces.md" >}}), `fracht new` notes that the new package is a member, or warns that it is not one and that commands in it fail until `members` or `exclude` names it. In a member, each of `version`, `license`, `cxx-std` and `c-std` that the top's `[workspace.package]` sets is written as `{ workspace = true }` instead of a value, unless `--license` or `--cxx-std` gives it.

## Options

| Option | Description |
|---|---|
| `[PATH]` | Directory to create. |
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--lib` | Create a library: no src/main.cpp. |
| `--name <NAME>` | Package name; defaults to the directory's name. |
| `-v, --verbose` | Show the commands that are run. |
| `--cxx-std <STD>` | C++ standard, such as 17; defaults to 17 or the newest the compiler knows. |
| `--license <SPDX>` | License of the package, as an SPDX expression such as "MIT OR Apache-2.0"; defaults to MIT. |
| `--template <NAME>` | Use this template from the templates directory in fracht's home. |
| `--vcs <VCS>` | Version control: git creates a repository unless the package lies in one [default: git] [possible values: git, none]. |
| `--eject-template <DIR>` | Instead of creating a package, write the built-in template to DIR. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview]({{< relref "commands/_index.md" >}}).

## Examples

```console
$ fracht new hello
```

Creates an application in `hello/`.

```console
$ fracht new mylib --lib
```

Creates a library without `src/main.cpp`.

```console
$ fracht new old --cxx-std 11 --license "MIT OR Apache-2.0"
```

Sets the standard and the license of the manifest.

```console
$ fracht new --eject-template ~/.fracht/templates/company
```

Writes the built-in template as a starting point for your own.

## See also

- [`fracht init`]({{< relref "commands/fracht-init.md" >}})
- [Creating a package]({{< relref "guide/creating-a-package.md" >}})
- [Templates]({{< relref "reference/templates.md" >}})
