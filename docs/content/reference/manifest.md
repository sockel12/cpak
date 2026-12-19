---
title: Cpak.toml
weight: 10
---
`Cpak.toml` is the manifest of a package. It is TOML. Unknown tables and
keys are errors, with the line number; a mistyped key is not ignored.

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

Only `[package]` is required. Tables: `[package]`, `[dependencies]`,
`[dev-dependencies]`, `[profile.dev]`, `[profile.release]`, `[tools]`,
`[build]` (with `[build.cmake]`), `[exports]`, `[source]`.

## [package]

| Key | Type | Default | Meaning |
|---|---|---|---|
| `name` | string | required | Lowercase ASCII letters, digits, `-` and `_`; starts with a letter; at most 64 characters. |
| `version` | string | required | SemVer 2.0, for example `"1.4.2"` or `"2.0.0-rc.1"`. |
| `cxx-std` | string | required | Oldest C++ standard the package compiles with: `"98"`, `"11"`, `"14"`, `"17"`, `"20"`, `"23"`, `"26"` (`"03"` means `"98"`). |
| `description` | string | none | Free text. Read, but not used by any command. |
| `license` | string | none | Free text, by convention an SPDX expression such as `MIT`. `cpak new` and `cpak init` write it (`--license`, default `MIT`); no other command uses it. |
| `upstream-version` | string | none | The upstream version when it is not valid SemVer, such as `1.1.1w`. Read, but not used by any command. |

`cxx-std` is a string, not a number. The package is compiled with this
standard, and users of the package need at least it
([Compiler and standard]({{< relref "guide/compiler.md" >}})).

## [dependencies] and [dev-dependencies]

Both tables map a package name to a dependency. `[dev-dependencies]` are used
only to build the tests of this package; they are not passed on to packages
that depend on it, and a published package does not list them.

| Form | Example |
|---|---|
| Version requirement, default registry | `fmt = "10.2"` |
| Version in a named registry | `fmt = { version = "10.2", registry = "company" }` |
| Directory | `mylib = { path = "../mylib" }` |
| Directory, with a requirement | `mylib = { path = "../mylib", version = "1" }` |
| Git, tag | `mylib = { git = "https://example.com/mylib.git", tag = "v1.2.0" }` |
| Git, commit | `mylib = { git = "...", rev = "9f2c1ab" }` |
| Git, branch | `mylib = { git = "...", branch = "main" }` |
| Git, with a requirement | `mylib = { git = "...", tag = "v1.2.0", version = "1" }` |
| Archive | `mylib = { url = "https://example.com/mylib-1.0.tar.gz", sha256 = "<64 hex digits>" }` |

Rules, each enforced with an error message:

- A plain string is a version requirement in Cargo syntax
  ([Dependencies]({{< relref "guide/dependencies.md" >}})).
- A table needs `version`, `path`, `git` or `url`; `path`, `git` and `url`
  exclude each other.
- `registry` combines only with `version`.
- `path` combines only with `version`. A relative path starts at the
  directory of the manifest that names it.
- `git` needs exactly one of `tag`, `rev` or `branch`, and combines only with
  `version`. The commit is recorded in `Cpak.lock`; a branch moves only on
  `cpak update`. cpak runs the `git` program, and does not support
  submodules.
- `url` needs `sha256` and nothing else. The archive is a `.tar.gz`. If it has
  no `Cpak.toml` at its top level, a single wrapping directory is dropped. The
  archive must contain a cpak package (a `Cpak.toml`); otherwise the command
  fails with "URL is not a package: it has no Cpak.toml, neither at its top
  nor in a single top-level directory" and nothing is cached. Upstream source
  archives belong in a recipe (`[source]`).
- A `version` next to `path` or `git` is checked against the package found
  there. Without one, any version is accepted.
- A package that is published may depend only on registry packages.
  `cpak package` refuses `path`, `git` and `url` dependencies: "dependency `x`
  is not from a registry".

`cpak add` writes these forms for you.

## [profile.dev] and [profile.release]

Settings of the two build profiles. `dev` is the default; `--release` selects
`release`. Both tables are optional, and so is every key.

| Key | Type | dev | release | Meaning |
|---|---|---|---|---|
| `opt-level` | `0`, `1`, `2`, `3` or `"s"` | `0` | `2` | `-O0`, `-O1`, `-O2`, `-O3`, `-Os`. Any level above 0 also defines `NDEBUG`. |
| `debug` | bool | `true` | `false` | Adds `-g`. |
| `link` | string | `"dynamic"` | `"dynamic"` | `"dynamic"`; `"static-runtime"` links the C++ runtime statically (`-static-libstdc++ -static-libgcc`); `"static"` links fully static (`-static`), which works reliably only with musl. |

```toml
[profile.release]
opt-level = 3
link = "static-runtime"
```

`link` applies when linking the executable and the test program. The other
keys apply to every package of the build, dependencies included.

## [tools]

Required versions of external programs, by program name. Values are version
requirements.

```toml
[tools]
clang-format = ">=18, <19"
```

`cmake` is enforced when a package of the build uses CMake; `git` is not
enforced. See [Formatting and linting]({{< relref "guide/tools.md" >}}).

## [build]

How the package itself is compiled. Every key is optional.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `system` | `"native"` or `"cmake"` | `"native"` | `"cmake"` builds the package with CMake ([Recipes and CMake]({{< relref "guide/recipes.md" >}})). |
| `sources` | list of strings | none | Source files relative to the package (or to the downloaded code for a recipe). Entries may contain `*` and `**`. Setting it ends the fixed layout. |
| `include-dirs` | list of strings | `["include"]` | Public include directories, which dependents get. Only for packages that do not follow the fixed layout, see below. |
| `private-include-dirs` | list of strings | `[]` | Include directories used only to compile this package. Same condition. |
| `defines` | list of strings | `[]` | Macros for compiling this package: `"FOO"` or `"FOO=1"`, passed as `-D`. |
| `flags` | list of strings | `[]` | Extra compiler flags, appended to every compile command of this package. |
| `link-flags` | list of strings | `[]` | Extra linker flags; used when this package is the root and its program or test program is linked. |

A package follows the fixed layout when it has no `[source]` table, `system`
is `"native"` and `sources` is not set. A package that does follow it gets
`include/` as its public and `src/` as its private include directory (both
only for `#include "..."`), and `include-dirs` and `private-include-dirs`
are a manifest error there: "`include-dirs` under [build] is for recipes, which
name their `sources`; this package uses the fixed layout". All other packages use the keys above, and their own include
directories are passed with `-I`.

### [build.cmake]

| Key | Type | Default | Meaning |
|---|---|---|---|
| `options` | table of strings | `{}` | Cache entries, passed to CMake as `-D<name>=<value>`. |
| `minimum` | string | none | Oldest CMake version that can build this package, such as `"3.10"`. cpak refuses to build with an older one and names the `cmake` it found. |

```toml
[build.cmake]
minimum = "3.5"
options = { FMT_DOC = "OFF", CMAKE_POSITION_INDEPENDENT_CODE = "ON" }
```

## [exports]

What packages that depend on this one get, beyond headers and library.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `defines` | list of strings | `[]` | Macros defined (with `-D`) when compiling this package and everything that depends on it. |
| `system-libs` | list of strings | `[]` | System libraries to link, as `-l<name>`. `"pthread"` becomes `-pthread` for compiling and linking. |
| `libs` | list of strings | `[]` | CMake builds only: the static libraries the build installs into `lib/`, without `lib` and `.a`, in link order. |
| `include-dirs` | list of strings | `["include"]` | CMake builds only: include directories below the install prefix. |

## [source]

Makes the package a recipe for code that someone else maintains
([Recipes and CMake]({{< relref "guide/recipes.md" >}})).

| Key | Type | Meaning |
|---|---|---|
| `url` | string | Where to download the code: a `.tar.gz` file. |
| `sha256` | string | SHA-256 of that file, 64 hexadecimal digits. Required. |
| `strip-prefix` | string | The leading directory inside the archive to drop, for example `fmt-10.2.1`. Without it, a single wrapping directory is dropped automatically. |

A recipe without `build.sources` and without `system = "cmake"` is a package
of headers only: its include directories (default `include`, relative to the
downloaded code) are all it provides.
