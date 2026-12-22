---
title: Creating a package
weight: 10
summary: fracht new and fracht init.
---
This page covers creating a package in a new or an existing directory, and the files fracht generates.

## New package

```console
$ fracht new hello            # application
$ fracht new mylib --lib      # library, no src/main.cpp
$ fracht new old --cxx-std 11
$ fracht new tool --license "MIT OR Apache-2.0"
```

`fracht new <path>` creates the directory. It fails if the directory exists and is not empty.

| Option | Effect |
|---|---|
| `--lib` | Creates a library: no `src/main.cpp`. |
| `--name <NAME>` | Sets the package name. The default is the name of the directory. |
| `--cxx-std <STD>` | Sets the C++ standard, such as `17`. |
| `--license <SPDX>` | Sets the `license` line of the manifest. The default is `MIT`. |
| `--template <NAME>` | Uses a [template]({{< relref "reference/templates.md" >}}) from `~/.fracht/templates`. |
| `--vcs none` | Creates no git repository. |
| `--workspace` | Creates a [workspace]({{< relref "guide/workspaces.md" >}}) instead of a package: a top `Fracht.toml` and the `.gitignore`, `.clang-format` and `.clang-tidy`, no code. |

A package name uses lowercase ASCII letters, digits, `-` and `_`, starts with a letter and has at most 64 characters. `fracht new` and `fracht init` also refuse C++ keywords such as `class`, `main`, `std` and `googletest`, because the generated code would not compile; `--name` chooses another name.

Without `--cxx-std`, fracht uses C++17, or the newest standard the compiler knows completely if that is older, and says so.

fracht runs `git init` in the package, unless the directory already lies in a git repository or the machine has no `git` program. Nothing is committed.

fracht writes no license file. The `license` line is a statement about your package. Change it or remove it if it does not fit. The generated files carry no license conditions from fracht.

## Existing directory

```console
$ fracht init
     Created application `app`; added .clang-format, .clang-tidy, .gitignore, Fracht.toml, ..., a git repository
$ fracht init
note: `app` already has every file of the template; nothing was changed
```

`fracht init [path]` works in `.` by default. It adds the files that are missing, keeps the ones that exist, and creates a git repository if the directory is not in one. In a directory whose `src/` already has code, it adds `Fracht.toml`, the settings files and the missing directories, but none of the template's sources, headers and tests; `src/main.cpp` decides whether the package is an application:

```console
$ fracht init
     Created library `legacy`; added .clang-format, .clang-tidy, .gitignore, Fracht.toml
note: src/ already has sources, so the template's sources, headers and tests were left out: include/legacy/legacy.hpp, src/legacy.cpp, tests/legacy_test.cpp
  without src/main.cpp the package is a library; a program's source goes in src/main.cpp or src/bin/<name>.cpp
```

With a `Fracht.toml` present, the package's name comes from it. It accepts the same options as `fracht new`, except `--eject-template`.

## Generated files

| File | Purpose |
|---|---|
| `Fracht.toml` | The manifest. |
| `include/<name>/<name>.hpp` | Public header declaring `<name>::greeting()`. |
| `src/<name>.cpp` | Library source defining it. |
| `src/main.cpp` | Program that prints the greeting. Not created with `--lib`. |
| `tests/<name>_test.cpp` | A googletest test. |
| `.clang-format`, `.clang-tidy` | Settings for [`fracht fmt` and `fracht tidy`]({{< relref "guide/formatting-and-linting.md" >}}). |
| `.gitignore` | Contains `/build` and `/.cache`. `fracht init` appends the entries an existing `.gitignore` lacks and leaves the rest of it as it is. |

Change any of it. Your own [templates]({{< relref "reference/templates.md" >}}) replace the built-in set.

## See also

- [Package layout]({{< relref "guide/package-layout.md" >}})
- [`fracht new`]({{< relref "commands/fracht-new.md" >}}), [`fracht init`]({{< relref "commands/fracht-init.md" >}})
