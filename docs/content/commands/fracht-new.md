---
title: fracht new
weight: 1
summary: Create a package or a workspace in a new directory.
---
Create a package or a workspace in a new directory.

## Synopsis

```text
fracht new [OPTIONS] [PATH]
```

## Description

`fracht new <path>` creates the directory, writes the template into it and creates `include/`, `src/` and `tests/`. It fails if the directory exists and is not empty.

The package name is the name of the directory unless you pass `--name`. A name that is valid in a manifest can still be refused here, because the code generated from it would not compile: a C++ keyword or alternative token such as `class` or `and` (the template puts the code into a namespace of that name, with `-` as `_`), `main`, `std`, and the name of a dependency the template adds, such as `googletest`. `--name` then gives the package another name, whatever its directory is called. Without `--cxx-std`, fracht uses C++17, or the newest standard the compiler knows completely if that is older. `--license` sets the `license` line of the manifest; the default is `MIT`. fracht writes no license file.

fracht then runs `git init` in the new directory, unless the directory lies in a git repository or there is no `git` program. `--vcs none` leaves that out.

`--template` selects a template from `~/.fracht/templates`. `--eject-template <DIR>` writes the built-in template to `DIR` instead of creating a package, and needs no path.

`fracht new --workspace <path>` creates a [workspace]({{< relref "reference/workspaces.md" >}}) instead: the directory gets a `Fracht.toml` with an empty `members` list and a `[workspace.package]` table with `version = "0.1.0"`, the `license` (default `MIT`) and the `cxx-std` (default as for a package), and the files of the template that a repository needs once: `.gitignore`, `.clang-format` and `.clang-tidy`. It adds no `include/`, `src/` or `tests/`, and creates a git repository as for a package. `--cxx-std`, `--license` and `--vcs` work as for a package; `--lib`, `--name`, `--template` and `--eject-template` cannot be combined with `--workspace`. A workspace cannot hold another, so `fracht new --workspace` below the top of a workspace is an error that names it, unless that workspace's `exclude` names the directory.

```text
error: /src/shop/inner is below the workspace in /src/shop, and a workspace cannot hold another
  create it outside that workspace, or add "inner" to `exclude` under [workspace] in /src/shop/Fracht.toml first; `fracht new <name>` there creates a package
```

Below the top of a workspace, `fracht new` makes the new package a member. If `members` does not cover its directory and `exclude` does not name it, fracht adds the path to `members` in the top's `Fracht.toml`, the way `cargo new` does: the array stays sorted if it was sorted, and comments and layout of the file stay. It says so:

```text
note: `app` is a member of the workspace in /src/shop; it shares its Fracht.lock and build/
  added "app" to `members` of [workspace] in /src/shop/Fracht.toml
```

Where a pattern such as `"libs/*"` covers the package already, nothing is edited and the note is the first line only. If `exclude` names it, nothing is edited either, and the note says that the package is a package of its own:

```text
note: `gen` is below the workspace in /src/shop but `exclude` there keeps it a package of its own
```

If the top's `Fracht.toml` cannot be edited, the package is still created, with a warning that says which line to add. In a member, each of `version`, `license`, `cxx-std` and `c-std` that the top's `[workspace.package]` sets is written as `{ workspace = true }` instead of a value, unless `--license` or `--cxx-std` gives it. A member does not get its own `.gitignore`, `.clang-format` or `.clang-tidy` where the top has that file: `fracht fmt` and `fracht tidy` use the nearest one above each source, which is the top's.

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
| `--workspace` | Create a workspace, without a package, instead of a package. |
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
$ fracht new --workspace shop
$ cd shop
$ fracht new app
$ fracht new libs/core --lib
```

Creates a workspace and two packages in it; `members` of `shop/Fracht.toml` becomes `["app", "libs/core"]`.

```console
$ fracht new --eject-template ~/.fracht/templates/company
```

Writes the built-in template as a starting point for your own.

## See also

- [`fracht init`]({{< relref "commands/fracht-init.md" >}})
- [Creating a package]({{< relref "guide/creating-a-package.md" >}})
- [Workspaces]({{< relref "guide/workspaces.md" >}})
- [Templates]({{< relref "reference/templates.md" >}})
