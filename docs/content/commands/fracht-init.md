---
title: fracht init
weight: 2
summary: Create a package or a workspace in an existing directory, keeping the files it has.
---
Create a package or a workspace in an existing directory, keeping the files it has.

## Synopsis

```text
fracht init [OPTIONS] [PATH]
```

## Description

`fracht init` turns an existing directory into a package. It adds the files of the template that are missing and keeps the ones that exist; a name that exists as anything, a symbolic link that leads nowhere included, counts as existing and is not written through. In a directory that already has a `Fracht.toml`, the package's name and standard come from it, so `fracht init` can restore a deleted file of the template; a `--name` that differs from the manifest is an error. It also creates a git repository, under the same conditions as `fracht new`.

`fracht init` adds no code next to code that is there. If `src/` holds a C or C++ source or header, it adds nothing to `src/`, `include/` and `tests/`: no second `main`, and no sample library compiled together with yours. If only `tests/` holds one, it adds nothing to `tests/`. It names what it left out and why. Whether the package is an application then follows from what is there: a `src/main.cpp` (or `.cc`, `.cxx`, `.c++`, `.C`, `.CPP`, and `.c` for a program in C) makes it one, otherwise it is a library, whatever `--lib` says, and fracht says which it assumed. A program in another file of `src/` is compiled into the library; move it to `src/main.cpp` or `src/bin/<name>.cpp`. If `src/` or `tests/` holds a `.c` file, the new `Fracht.toml` gets `c-std = "gnu11"` next to `cxx-std`, or the newest GNU C that the C compiler knows completely if that is older, such as `gnu99` for GCC 4.4.7, and fracht says so: existing C code was most likely built with the compiler's default, a GNU dialect, and strict ISO C hides POSIX functions such as `strdup`. Change it to the standard the code is written for. `cxx-std` is written as for any package, since the template's tests are C++. An existing `.gitignore` is kept, but the template's entries it lacks, such as `/build`, are appended to it, and the output says which. If nothing is missing, it says so and changes nothing.

The options are those of `fracht new`, except `--eject-template`.

Below the top of a [workspace]({{< relref "reference/workspaces.md" >}}), `fracht init` makes the package a member and takes from the workspace what the top's `[workspace.package]` sets when it writes `Fracht.toml`, and it adds the directory to `members` in the top's `Fracht.toml` when no entry covers it, all as `fracht new` does.

## Workspaces

`fracht init --workspace` turns the directory into a [workspace]({{< relref "reference/workspaces.md" >}}) instead of a package, and never overwrites a file. `--lib`, `--name` and `--template` cannot be combined with it. What it does depends on the `Fracht.toml` it finds:

- None: it writes a top manifest with `[workspace]`, whose `members` lists every directory below that has a `Fracht.toml`, and a `[workspace.package]` table as `fracht new --workspace` writes it (`--cxx-std` and `--license` set it). That turns a repository of several packages into a workspace in one step. The paths are relative, sorted and written with `/`. Hidden directories, `build/`, `vendor/` and `upstream/` are not searched, nor is a package; a directory whose manifest has a `[workspace]` of its own is left out, with a note. The packages' manifests are not changed; they can take `version`, `license` and `cxx-std` from `[workspace.package]` by writing `{ workspace = true }`.
- One with `[package]` and no `[workspace]`: it appends a `[workspace]` table with the same `members` to it and leaves everything else in the file as it is. The package is then a member of its own workspace. `--cxx-std` and `--license` are an error here, since there is no `[workspace.package]` to set.
- One with `[workspace]`: it says so and changes nothing.

It adds the `.gitignore`, `.clang-format` and `.clang-tidy` that are missing, appends the entries a `.gitignore` lacks, and creates a git repository as `fracht new` does. In a directory below another workspace it is an error, as for `fracht new --workspace`.

```text
     Created workspace in /src/shop; added Fracht.toml, .clang-format, .clang-tidy, .gitignore entries /build, /.cache
note: `members` lists the packages below it: app, libs/core
  they keep their own `version`, `license` and `cxx-std`; `{ workspace = true }` in a package takes the value from [workspace.package]
```

```text
note: /src/shop/Fracht.toml already has [workspace]; nothing was changed
```

## Options

| Option | Description |
|---|---|
| `[PATH]` | Directory to turn into a package, or into a workspace with `--workspace`. Default: `.`. |
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--lib` | Create a library: no src/main.cpp. |
| `--name <NAME>` | Package name; defaults to the directory's name. |
| `-v, --verbose` | Show the commands that are run. |
| `--cxx-std <STD>` | C++ standard, such as 17; defaults to 17 or the newest the compiler knows. |
| `--license <SPDX>` | License of the package, as an SPDX expression such as "MIT OR Apache-2.0"; defaults to MIT. |
| `--template <NAME>` | Use this template from the templates directory in fracht's home. |
| `--vcs <VCS>` | Version control: git creates a repository unless the package lies in one [default: git] [possible values: git, none]. |
| `--workspace` | Create a workspace, without a package, instead of a package. |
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

```console
$ fracht init --workspace
```

Turns a directory with several packages into a workspace that lists them.

## See also

- [`fracht new`]({{< relref "commands/fracht-new.md" >}})
- [Creating a package]({{< relref "guide/creating-a-package.md" >}})
