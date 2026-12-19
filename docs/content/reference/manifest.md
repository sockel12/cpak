---
title: The manifest
weight: 10
summary: Every table and key of Fracht.toml.
---
`Fracht.toml` describes a package. Only `[package]` is required. Unknown tables and keys are errors that name the line.

```toml
[package]
name = "app"
version = "0.1.0"
cxx-std = "17"

[dependencies]
fmt = "10"

[dev-dependencies]
googletest = "1"
```

Tables: `[package]`, `[dependencies]`, `[dev-dependencies]`, `[profile.dev]`, `[profile.release]`, `[tools]`, `[build]`, `[build.cmake]`, `[exports]` and `[source]`.

## [package]

| Key | Type | Default | Meaning |
|---|---|---|---|
| `name` | string | required | Lowercase ASCII letters, digits, `-` and `_`. Starts with a letter. At most 64 characters. |
| `version` | string | required | A SemVer 2.0 version, such as `"1.4.2"` or `"2.0.0-rc.1"`. |
| `cxx-std` | string | required | The oldest C++ standard the package compiles with: `"98"`, `"11"`, `"14"`, `"17"`, `"20"`, `"23"` or `"26"`. `"03"` means `"98"`. |
| `description` | string | none | Free text. No command uses it yet. |
| `license` | string | none | Free text, by convention an SPDX expression such as `MIT`. `fracht new` and `fracht init` write it. No other command uses it. |
| `upstream-version` | string | none | The upstream version of a recipe when it is not valid SemVer, such as `1.1.1w`. No command uses it yet. |

`cxx-std` is a string. fracht compiles the package and all its dependencies with this standard. Packages that depend on it need at least this standard. See [Compiler and standard]({{< relref "reference/compiler-and-standard.md" >}}).

## [dependencies] and [dev-dependencies]

Both tables map a package name to a dependency. `[dev-dependencies]` are used only to build the package's tests. They are not passed on to dependents and not listed when the package is published.

```toml
[dependencies]
fmt = "10.2"
mylib = { path = "../mylib" }
```

The forms of a dependency, the rules for combining keys and the choice of versions are in [Specifying dependencies]({{< relref "reference/specifying-dependencies.md" >}}).

## [profile.dev] and [profile.release]

Settings of the two build profiles. `fracht build` uses `dev`; `--release` uses `release`. Both tables and all keys are optional.

| Key | Type | dev | release | Meaning |
|---|---|---|---|---|
| `opt-level` | `0`, `1`, `2`, `3` or `"s"` | `0` | `2` | Passes `-O0`, `-O1`, `-O2`, `-O3` or `-Os`. Any level above 0 also defines `NDEBUG`. |
| `debug` | bool | `true` | `false` | Adds `-g`. |
| `link` | string | `"dynamic"` | `"dynamic"` | `"dynamic"` links as usual. `"static-runtime"` adds `-static-libstdc++ -static-libgcc`. `"static"` adds `-static` and works reliably only with musl. |

```toml
[profile.release]
opt-level = 3
link = "static-runtime"
```

`link` applies when the program and the test program are linked. The other keys apply to every package in the build, dependencies included.

## [tools]

Version requirements for external programs, keyed by program name.

```toml
[tools]
clang-format = ">=18, <19"
```

`clang-format`, `clang-tidy`, `clang-apply-replacements` and `cmake` are enforced. `git` is not. See [Formatting and linting]({{< relref "guide/formatting-and-linting.md" >}}).

## [build]

Controls how a package is compiled. Every key is optional.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `system` | `"native"` or `"cmake"` | `"native"` | `"cmake"` builds the package with CMake. |
| `sources` | list of strings | none | Source files, relative to the package or, for a recipe, to the downloaded code. Entries may contain `*` and `**`. Setting it ends the fixed layout. |
| `exclude` | list of strings | `[]` | Source files not to compile, as paths or patterns like those of `sources`. Applies to the fixed layout and to `sources`. Not for `system = "cmake"`. |
| `include-dirs` | list of strings | `["include"]` | Public include directories that dependents get. Recipes only. |
| `private-include-dirs` | list of strings | `[]` | Include directories used only to compile this package. Recipes only. |
| `defines` | list of strings | `[]` | Macros for compiling this package, such as `"FOO"` or `"FOO=1"`. |
| `flags` | list of strings | `[]` | Extra compiler flags for every compile command of this package. |
| `link-flags` | list of strings | `[]` | Extra linker flags, used when this package is the root and its program or test program is linked. |

A package has the fixed layout when it has no `[source]` table, `system` is `"native"` and `sources` is not set. In that case `include/` is its public include directory and `src/` its private one, and `include-dirs` and `private-include-dirs` are an error:

```text
`include-dirs` under [build] is for recipes, which name their `sources`; this package uses the fixed layout
```

Packages without the fixed layout pass their include directories with `-I`.

### Leaving files out

`exclude` takes files out of what fracht compiles: in the fixed layout out of `src/` and `tests/`, otherwise out of what `sources` names. It does not end the fixed layout.

```toml
[build]
exclude = ["src/legacy/**", "tests/slow_test.cpp"]
```

- Entries are relative to the package root, or for a recipe to the downloaded code, and use `/`. An entry without `*` names one file. In a pattern, `*` matches part of one file or directory name and `**` any number of directories.
- Only files that would otherwise be compiled can be excluded. An entry that matches none of them is an error that names it, so that a typo does not go unnoticed:

  ```text
  error: `exclude` under [build] of package `app` has the pattern `src/legasy/**`, which matches none of its sources
  ```

- An absolute path, a path with `\` or one that leaves the package through `..` is an error.
- Excluded files are not compiled, not in `build/compile_commands.json`, not checked by `fracht tidy` and not checked for the [include rule]({{< relref "guide/package-layout.md#include-rule" >}}). They are still formatted by `fracht fmt` and still part of the archive that `fracht package` and `fracht publish` make.

### [build.cmake]

| Key | Type | Default | Meaning |
|---|---|---|---|
| `options` | table of strings | `{}` | Cache entries, passed to CMake as `-D<name>=<value>`. |
| `minimum` | string | none | The oldest CMake that can build the package, such as `"3.10"`. fracht refuses an older one and names the `cmake` it found. |
| `source-dir` | string | `"."` | The directory with the project's top-level `CMakeLists.txt`, relative to the package root or, for a recipe, to the downloaded code. It must lie inside it: an absolute path or `..` is an error. Needs `system = "cmake"`. |

```toml
[build.cmake]
minimum = "3.5"
options = { FMT_DOC = "OFF", CMAKE_POSITION_INDEPENDENT_CODE = "ON" }
```

If `source-dir` has no `CMakeLists.txt`, the build stops before running CMake and names the directory it looked in. See [Recipes]({{< relref "reference/recipes.md" >}}) for an example.

## [exports]

What dependents get besides headers and library.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `defines` | list of strings | `[]` | Macros defined when compiling this package and everything that depends on it. |
| `system-libs` | list of strings | `[]` | System libraries to link, as `-l<name>`. `"pthread"` becomes `-pthread` for compiling and linking. |
| `libs` | list of strings | `[]` | CMake builds only. The static libraries the build installs into `lib/`, without `lib` and `.a`, in link order. |
| `include-dirs` | list of strings | `["include"]` | CMake builds only. Include directories below the install prefix. |

## [source]

Makes the package a recipe for code someone else maintains. See [Recipes]({{< relref "reference/recipes.md" >}}).

| Key | Type | Meaning |
|---|---|---|
| `url` | string | Where to download the code: a `.tar.gz` file. |
| `sha256` | string | SHA-256 of the file, 64 hexadecimal digits. Required. |
| `strip-prefix` | string | The leading directory in the archive to drop, such as `fmt-10.2.1`. Without it, a single wrapping directory is dropped automatically. |

A recipe with neither `build.sources` nor `system = "cmake"` provides headers only.
