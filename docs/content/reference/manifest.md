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

Tables: `[package]`, `[dependencies]`, `[dev-dependencies]`, `[profile.dev]`, `[profile.release]`, `[tools]`, `[build]`, `[build.cmake]`, `[exports]`, `[target.'cfg(…)']`, `[source]`, and the arrays of tables `[[bin]]` and `[[test]]`.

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

`clang-format`, `clang-tidy`, `clang-apply-replacements` and `cmake` are enforced. `git` is not. Any other key is an error that lists these five. See [Formatting and linting]({{< relref "guide/formatting-and-linting.md" >}}).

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
| `link-flags` | list of strings | `[]` | Extra linker flags, used only when this package is the root and its program or test program is linked. A dependency's `[build] link-flags` are ignored; see `link-flags` in [`[exports]`](#exports). |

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

## [[bin]] and [[test]]

Programs and test programs besides those the [package layout]({{< relref "guide/package-layout.md#programs" >}}) gives without a manifest entry. `src/main.cpp` and `src/bin/` need no `[[bin]]`. A `[[bin]]` is for a program whose sources lie elsewhere, a `[[test]]` for a second test program.

```toml
[[bin]]
name = "pe_pack"
sources = ["tools/pack/**"]

[[test]]
name = "long"
sources = ["tests/long/**"]
```

| Key | Type | Meaning |
|---|---|---|
| `name` | string | Required. The rules of a package name apply. Unique among the `[[bin]]` tables, or among the `[[test]]` tables. |
| `sources` | list of strings | Required, at least one entry. Paths or patterns relative to the package root, like those of `exclude` in [`[build]`](#build). |

Both need the fixed layout: in a recipe, in a package with `sources` under `[build]` and in one that CMake builds they are an error.

A `[[bin]]`:

- builds `build/<profile>/bin/<name>` from the `.c`, `.cc`, `.cpp` and `.cxx` files that its patterns match. They may lie anywhere in the package, such as in `tools/`, except in `tests/`.
- takes the files it names out of the library, if they are in `src/`.
- compiles its files like those of `src/`: with `-Wall -Wextra`, with `include/` and `src/` on the include path for quoted includes, and under the [include rule]({{< relref "guide/package-layout.md#include-rule" >}}).
- links the package's library and its `[dependencies]`.

A `[[test]]`:

- takes the files of `tests/` that its patterns match. Every pattern must lie below `tests/`.
- builds them into `build/<profile>/bin/<package>-<name>-tests`, linked with the library, the `[dependencies]` and the `[dev-dependencies]`.
- leaves the rest of `tests/` to the default test program `<package>-tests`. If the `[[test]]` tables take every file, there is no default test program.

`exclude` in `[build]` applies first. Every pattern of `sources` must match at least one source file that `exclude` leaves in. These are errors that name both sides:

| Error | Example |
|---|---|
| A pattern that matches no file | ``[[bin]] `pe_pack` has the pattern `tool/pack/**`, which matches none of the package's source files`` |
| A file that two programs claim | ``tools/pack/main.cpp belongs to [[bin]] `pe_pack` and to [[bin]] `tool` `` |
| Two programs with one name | ``two programs are named `app`: the program `app` of src/main.cpp and [[bin]] `app` `` |
| A `[[test]]` named like the package | ``[[test]] `app` has the name of the package`` |
| A program named like a test program | ``the program `app-tests` of src/bin/app-tests.cpp and the default test program `app` both have the output file build/<profile>/bin/app-tests`` |
| A `[[test]]` pattern outside `tests/` | ``[[test]] `long` has the pattern `slow/**`, which is not below tests/`` |
| A `[[bin]]` file in `tests/` | ``[[bin]] `tool` names tests/tool.cpp, but tests/ holds test sources`` |

A `[[bin]]` may have the package's name if there is no `src/main.cpp`. A `[[test]]` may not: `fracht test --test <package>` selects the default test program.

Only the programs and test programs of the package you build are built. Those of dependencies are not, whether they come from `src/main.cpp`, `src/bin/` or `[[bin]]`. `fracht package` packs the files a `[[bin]]` names, also those outside `include/`, `src/` and `tests/`, of any kind: write `tools/pack/**` rather than `tools/pack/*.cpp` to pack the headers next to the sources too.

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

## [target]

Settings for some systems only. A table `[target.'cfg(…)'.build]` or `[target.'cfg(…)'.exports]` adds to `[build]` or `[exports]` where its condition holds. The syntax is Cargo's.

```toml
[target.'cfg(os = "macos")'.exports]
link-flags = ["-framework", "Cocoa", "-framework", "IOKit"]

[target.'cfg(os = "linux")'.exports]
system-libs = ["dl", "m"]

[target.'cfg(windows)'.build]
defines = ["NOMINMAX"]

[target.'cfg(not(windows))'.build]
exclude = ["src/**/*_win32.cpp"]

[target.'cfg(all(os = "linux", arch = "x86_64"))'.build]
flags = ["-msse4.2"]

[target.'cfg(compiler = "gcc")'.build]
flags = ["-Wno-maybe-uninitialized"]
```

### Conditions

The key of a target table is `cfg(` followed by one condition and `)`, in quotes because of the parentheses. Spaces and line breaks between the parts are free.

| Condition | Holds when |
|---|---|
| `os = "<value>"` | the target system is that one |
| `arch = "<value>"` | the target processor is that one |
| `compiler = "<value>"` | the compiler is of that kind |
| `unix` | the target system is Linux, macOS or FreeBSD |
| `windows` | the target system is Windows, the same as `os = "windows"` |
| `all(<condition>, …)` | every condition in the list holds; `all()` always holds |
| `any(<condition>, …)` | at least one condition in the list holds; `any()` never holds |
| `not(<condition>)` | the one condition does not hold |

Conditions nest, the items of a list are separated by commas, and a comma after the last item is allowed.

| Key | Values |
|---|---|
| `os` | `"linux"`, `"macos"`, `"windows"`, `"freebsd"` |
| `arch` | `"x86"`, `"x86_64"`, `"arm"`, `"aarch64"` |
| `compiler` | `"gcc"`, `"clang"`, `"msvc"` |

The keys and values are a closed set and are written in lowercase. Anything else is an error that lists the choices, so that a typo cannot make a table silently never apply:

```text
error: /home/you/app/Fracht.toml: TOML parse error at line 12, column 9
   |
12 | [target.'cfg(os = "macOS")'.exports]
   |         ^^^^^^^^^^^^^^^^^^^
unknown value "macOS" for `os`; the values are "linux", "macos", "windows" and "freebsd"
```

`compiler = "clang"` includes Apple Clang. `"msvc"` is accepted, but fracht cannot drive Visual C++ yet, so it never holds. A target triple as the key, as in Cargo's `[target.x86_64-pc-linux-gnu]`, is an error.

### What a condition is evaluated against

Conditions describe the system the compiler builds for, not the system fracht runs on. fracht asks the compiler with `-dumpmachine` and reads the operating system and processor from the answer, so a cross compiler set with `CXX` gets the tables of its target. `compiler` is the kind of compiler fracht detected. [`fracht doctor`]({{< relref "commands/fracht-doctor.md" >}}) shows these facts in its `cfg` line.

| `-dumpmachine` prints, for example | `os` | `arch` |
|---|---|---|
| `x86_64-linux-gnu`, `x86_64-pc-linux-gnu`, `x86_64-redhat-linux` | `linux` | `x86_64` |
| `i686-redhat-linux`, `i386-linux-gnu`, `i686-linux-musl` | `linux` | `x86` |
| `aarch64-linux-gnu`, `aarch64-unknown-linux-musl` | `linux` | `aarch64` |
| `arm-linux-gnueabihf`, `armv7l-unknown-linux-gnueabihf` | `linux` | `arm` |
| `arm64-apple-darwin25.1.0`, `x86_64-apple-darwin23.6.0` | `macos` | `aarch64`, `x86_64` |
| `x86_64-w64-mingw32`, `i686-w64-mingw32`, `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc` | `windows` | `x86_64`, `x86`, `aarch64` |
| `x86_64-unknown-freebsd14.1`, `amd64-portbld-freebsd14.1` | `freebsd` | `x86_64` |

A system or processor outside the table, such as RISC-V, NetBSD or Android, is unknown. On an unknown system `os = "…"`, `unix` and `windows` never hold, so only a negation such as `not(windows)` does; the same goes for an unknown processor and `arch`. `fracht doctor` points out a target it did not recognize.

One compiler builds the package and all its dependencies, so the target tables of every package, including packages from a registry, are evaluated for the same target.

### What can be conditional

| Table | Keys |
|---|---|
| `[target.'cfg(…)'.build]` | `defines`, `flags`, `link-flags`, `exclude`, `sources` |
| `[target.'cfg(…)'.build.cmake]` | `options` |
| `[target.'cfg(…)'.exports]` | `defines`, `flags`, `link-flags`, `system-libs`, `libs` |

The keys mean what they mean in `[build]`, `[build.cmake]` and `[exports]`, and are checked the same way. Every other key or table is an error that says it cannot be made conditional, among them `system`, `include-dirs`, `minimum`, `source-dir`, `[profile]` and the dependencies:

```text
`dependencies` cannot be made conditional; [target.'cfg(…)'] takes `build` and `exports`
  dependencies are the same on every system; declare them under [dependencies]
```

How the tables combine:

- A list is appended to the unconditional list, then the lists of the other tables that hold. The tables count in the order in which their `cfg(…)` first appears in the file. So in `flags` the unconditional entries come first, and a later table can override an earlier one, as a compiler takes the last of two contradicting flags.
- An option in `[target.'cfg(…)'.build.cmake] options` replaces the option of the same name in `[build.cmake]`. Where several tables that hold set the same option, the one later in the file wins.
- `exclude` patterns apply only where their table holds, but every pattern of the manifest, in every target table, must match a file that would be compiled on some system. A typo in the Windows table shows on Linux too. The [include rule]({{< relref "guide/package-layout.md#include-rule" >}}) also covers the files that only a target table leaves out.
- A program or test program is not built on a system where a target table leaves out all of its sources. That is how a package has a tool for one system only:

  ```toml
  [target.'cfg(not(windows))'.build]
  exclude = ["src/bin/regedit.cpp"]
  ```
- `sources` adds to the `sources` of `[build]` and needs them; in the fixed layout it is an error. Each entry must match a file whether or not its table holds.
- For a package built with CMake, `exclude` is an error as in `[build]`, and `defines`, `flags`, `link-flags` and `sources` are ignored as they are in `[build]`. `options` and the `[exports]` keys apply.

Commands that need no compiler, such as `fracht package`, `fracht publish` and `fracht tree`, read target tables as data. They and every other command check each condition when the manifest is read. A changed table that holds rebuilds what its lists reach, because the lists are part of the command lines; a changed table that does not hold rebuilds nothing.

## [source]

Makes the package a recipe for code someone else maintains. See [Recipes]({{< relref "reference/recipes.md" >}}).

| Key | Type | Meaning |
|---|---|---|
| `url` | string | Where to download the code: a `.tar.gz` file. |
| `sha256` | string | SHA-256 of the file, 64 hexadecimal digits. Required. |
| `strip-prefix` | string | The leading directory in the archive to drop, such as `fmt-10.2.1`. Without it, a single wrapping directory is dropped automatically. |

A recipe with neither `build.sources` nor `system = "cmake"` provides headers only.
