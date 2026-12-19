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
| `include-dirs` | list of strings | `["include"]` | Public include directories that dependents get. Recipes only. |
| `private-include-dirs` | list of strings | `[]` | Include directories used only to compile this package. Recipes only. |
| `defines` | list of strings | `[]` | Macros for compiling this package, such as `"FOO"` or `"FOO=1"`. |
| `flags` | list of strings | `[]` | Extra compiler flags for every compile command of this package. |
| `link-flags` | list of strings | `[]` | Extra linker flags, used only when this package is the root and its program or test program is linked. A dependency's `[build] link-flags` are ignored; see `link-flags` in [`[exports]`](#exports). |

A package has the fixed layout when it has no `[source]` table, `system` is `"native"` and `sources` is not set. In that case `include/` is its public include directory and `src/` its private one, and `include-dirs` and `private-include-dirs` are an error:

```text
`include-dirs` under [build] is for recipes, which name their `sources`; this package uses the fixed layout
```

Packages without the fixed layout pass their include directories with `-I`.

### [build.cmake]

| Key | Type | Default | Meaning |
|---|---|---|---|
| `options` | table of strings | `{}` | Cache entries, passed to CMake as `-D<name>=<value>`. |
| `minimum` | string | none | The oldest CMake that can build the package, such as `"3.10"`. fracht refuses an older one and names the `cmake` it found. |

```toml
[build.cmake]
minimum = "3.5"
options = { FMT_DOC = "OFF", CMAKE_POSITION_INDEPENDENT_CODE = "ON" }
```

## [exports]

What dependents get besides headers and library.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `defines` | list of strings | `[]` | Macros defined when compiling this package and everything that depends on it. |
| `flags` | list of strings | `[]` | Compiler flags for this package and everything that depends on it, directly or through other packages. |
| `link-flags` | list of strings | `[]` | Linker flags for every program and test program that contains this package. |
| `system-libs` | list of strings | `[]` | System libraries to link, as `-l<name>`. `"pthread"` becomes `-pthread` for compiling and linking. |
| `libs` | list of strings | `[]` | CMake builds only. The static libraries the build installs into `lib/`, without `lib` and `.a`, in link order. |
| `include-dirs` | list of strings | `["include"]` | CMake builds only. Include directories below the install prefix. |

```toml
[exports]
defines = ["GUI_STATIC"]
flags = ["-ffp-contract=off"]
link-flags = ["-framework", "Cocoa", "-framework", "IOKit"]
system-libs = ["dl", "m"]
```

fracht passes `flags` and `link-flags` to the compiler as written, one entry per argument. A flag and its value are two entries, as in `"-framework", "Cocoa"`. fracht does not check, sort or merge them, and they are specific to the compiler: GCC and Clang accept the same flags for most purposes, but not for all.

A compile command gets the exported flags of the package's dependencies, deepest dependency first, then the package's own `exports.flags`, then its `[build] flags`. The later flag wins where two contradict each other, so a package can override what it inherits.

A link command lists the objects and the static libraries of the program's packages, each package before its dependencies. The exported `link-flags` follow, in the same order of packages, each package's list once. Then come the root's `[build] link-flags`, the flags of the profile's `link` setting and the `system-libs` as `-l<name>`. Two packages that export the same flags both have them on the command line.

The exports of a `[dev-dependencies]` package apply only to compiling and linking the tests.

`[build] link-flags` and `[exports] link-flags` differ in who gets them:

- `[build] link-flags` are for the program of the package you are building. A package's `[build] link-flags` are ignored when it is a dependency.
- `[exports] link-flags` are for every program that contains the package, including its own. A library that needs a framework or a linker switch puts it here, so its users do not have to.

`system-libs` takes library names only. An entry that is empty, contains whitespace, starts with `-` or contains `/` or `\` is an error. Anything that is not `-l<name>` belongs in `link-flags`:

```text
the entry "framework Cocoa" of `exports.system-libs` contains whitespace; it takes library names such as "m", which become -l<name>
  put other linker arguments into `exports.link-flags`, one argument per entry, such as link-flags = ["-framework", "Cocoa"]
```

`build/compile_commands.json` shows the exported flags as they are used. For what a package built with CMake gets, see [Recipes]({{< relref "reference/recipes.md" >}}).

## [source]

Makes the package a recipe for code someone else maintains. See [Recipes]({{< relref "reference/recipes.md" >}}).

| Key | Type | Meaning |
|---|---|---|
| `url` | string | Where to download the code: a `.tar.gz` file. |
| `sha256` | string | SHA-256 of the file, 64 hexadecimal digits. Required. |
| `strip-prefix` | string | The leading directory in the archive to drop, such as `fmt-10.2.1`. Without it, a single wrapping directory is dropped automatically. |

A recipe with neither `build.sources` nor `system = "cmake"` provides headers only.
