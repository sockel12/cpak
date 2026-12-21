# The manifest

> Every table and key of Fracht.toml.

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

Tables: `[package]`, `[dependencies]`, `[dev-dependencies]`, `[profile.dev]`, `[profile.release]`, `[tools]`, `[build]`, `[build.cmake]`, `[build.test]`, `[exports]`, `[features]`, `[target.'cfg(…)']`, `[source]`, and the arrays of tables `[[bin]]` and `[[test]]`.

## [package]

| Key | Type | Default | Meaning |
|---|---|---|---|
| `name` | string | required | Lowercase ASCII letters, digits, `-` and `_`. Starts with a letter. At most 64 characters. |
| `version` | string | required | A SemVer 2.0 version, such as `"1.4.2"` or `"2.0.0-rc.1"`. |
| `cxx-std` | string | required for C++ sources | The oldest C++ standard the package compiles with: `"98"`, `"11"`, `"14"`, `"17"`, `"20"`, `"23"` or `"26"`, or `"gnu98"` … `"gnu26"` for the GNU dialect. `"03"` means `"98"`. |
| `c-std` | string | required for C sources | The standard of the package's C sources: `"90"`, `"99"`, `"11"`, `"17"`, `"23"`, or `"gnu90"`, `"gnu99"`, `"gnu11"`, `"gnu17"`, `"gnu23"` for the GNU dialect. |
| `description` | string | none | Free text. No command uses it yet. |
| `license` | string | none | Free text, by convention an SPDX expression such as `MIT`. `fracht new` and `fracht init` write it. No other command uses it. |
| `upstream-version` | string | none | The upstream version of a recipe when it is not valid SemVer, such as `1.1.1w`. No command uses it yet. |

`cxx-std` is a string. A package that compiles a C++ file needs it: the sources of its library and programs and, for the package you build, its tests. fracht compiles the package and all its dependencies with the level of the `cxx-std` of the package you build, such as C++20. Packages that depend on it need at least this level. The dialect is each package's own: with `cxx-std = "gnu17"`, the package's C++ sources are compiled with `-std=gnu++<level>`, and other packages are not affected. Other spellings, such as `"gnu++17"` or `"c++17"`, are errors that name the right one.

`c-std` is a string. A package that compiles a `.c` file needs it. fracht compiles each package's C files with that package's own `c-std`, as `-std=c99` or `-std=gnu99`; it plays no part in choosing versions. Other spellings, such as `"c99"`, `"89"` or `"18"`, are errors that name the right one.

A package of headers only, and one that CMake builds, needs neither. See [Compiler and standard](https://sockel12.github.io/fracht/reference/compiler-and-standard.md).

```toml
[package]
name = "cjson"
version = "1.7.18"
c-std = "99"
```

## [dependencies] and [dev-dependencies]

Both tables map a package name to a dependency. `[dev-dependencies]` are used only to build the package's tests. They are not passed on to dependents and not listed when the package is published. A dependency under `[dependencies]` may be [optional](https://sockel12.github.io/fracht/reference/manifest.md#optional-dependencies), and any dependency may ask for [features](https://sockel12.github.io/fracht/reference/manifest.md#features-of-dependencies) of the package it names.

```toml
[dependencies]
fmt = "10.2"
mylib = { path = "../mylib" }
```

The forms of a dependency, the rules for combining keys and the choice of versions are in [Specifying dependencies](https://sockel12.github.io/fracht/reference/specifying-dependencies.md).

## [profile.dev] and [profile.release]

Settings of the two build profiles. `fracht build` uses `dev`; `--release` uses `release`. Both tables and all keys are optional.

| Key | Type | dev | release | Meaning |
|---|---|---|---|---|
| `opt-level` | `0`, `1`, `2`, `3` or `"s"` | `0` | `2` | Passes `-O0`, `-O1`, `-O2`, `-O3` or `-Os`. Any level above 0 also defines `NDEBUG`. |
| `debug` | bool | `true` | `false` | Adds `-g`. |
| `link` | string | `"dynamic"` | `"dynamic"` | `"dynamic"` links as usual. `"static-runtime"` adds `-static-libstdc++ -static-libgcc`, for GNU toolchains such as GCC on Linux; on macOS it is an error, because there is no static C++ runtime to link. `"static"` adds `-static` and works reliably only with musl. |
| `defines` | list of strings | `[]` | `[]` | Macros for compiling every package of the build, such as `"_GLIBCXX_ASSERTIONS"`. |
| `flags` | list of strings | `[]` | `[]` | Compiler flags for every package of the build. |
| `link-flags` | list of strings | `[]` | `[]` | Linker flags for every program and test program. |

```toml
[profile.release]
opt-level = 3
link = "static-runtime"
```

`link` and `link-flags` apply when the programs and test programs are linked. The other keys apply to every package in the build, dependencies included. Only the profiles of the package you build count; those of its dependencies are ignored. Profiles cannot be made conditional with a [target table](https://sockel12.github.io/fracht/reference/manifest.md#target), and their lists take no [placeholders](https://sockel12.github.io/fracht/reference/manifest.md#placeholders): an entry reaches the compiler exactly as written.

A sanitizer or a checking standard library has to reach every package, or the parts of the program disagree about the layout of their objects. That is what the profile's lists are for:

```toml
[profile.dev]
defines = ["_GLIBCXX_ASSERTIONS"]
flags = ["-fsanitize=address", "-fno-omit-frame-pointer"]
link-flags = ["-fsanitize=address"]
```

Every setting of the profile, these lists included, is part of the name of a dependency's build directory (see [Build output](https://sockel12.github.io/fracht/reference/build-output.md#dependencies)), so a changed profile builds the dependencies again in a directory of their own instead of mixing objects built with and without the sanitizer. A package that CMake builds gets them through its toolchain file; see [Recipes](https://sockel12.github.io/fracht/reference/recipes.md). Where the lists go on a command line is described under [Order of flags](https://sockel12.github.io/fracht/reference/manifest.md#order-of-flags).

## [tools]

Version requirements for external programs, keyed by program name.

```toml
[tools]
clang-format = ">=18, <19"
```

`clang-format`, `clang-tidy`, `clang-apply-replacements` and `cmake` are enforced. `git` is not. Any other key is an error that lists these five. See [Formatting and linting](https://sockel12.github.io/fracht/guide/formatting-and-linting.md).

## [build]

Controls how a package is compiled. Every key is optional.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `system` | `"native"` or `"cmake"` | `"native"` | `"cmake"` builds the package with CMake. |
| `sources` | list of strings | none | Source files, relative to the package or, for a recipe, to the downloaded code. Entries may contain `*` and `**`. Setting it ends the fixed layout. |
| `exclude` | list of strings | `[]` | Source files not to compile, as paths or patterns like those of `sources`. Applies to the fixed layout and to `sources`. Not for `system = "cmake"`. |
| `include-dirs` | list of strings | `["include"]` | Public include directories that dependents get. Only for a package that names its `sources`, and for a recipe. |
| `private-include-dirs` | list of strings | `[]` | Include directories used only to compile this package. Only for a package that names its `sources`, and for a recipe that does. |
| `defines` | list of strings | `[]` | Macros for compiling this package, such as `"FOO"` or `"FOO=1"`. Not for `system = "cmake"`. Takes [placeholders](https://sockel12.github.io/fracht/reference/manifest.md#placeholders). |
| `flags` | list of strings | `[]` | Extra compiler flags for every compile command of this package. Not for `system = "cmake"`. Takes placeholders. |
| `link-flags` | list of strings | `[]` | Extra linker flags, used only when this package is the root and its program or test program is linked. A dependency's `[build] link-flags` are ignored; see `link-flags` in [`[exports]`](https://sockel12.github.io/fracht/reference/manifest.md#exports). Only for the fixed layout, since only it has programs. Takes placeholders. |

A package has the fixed layout when it has no `[source]` table, `system` is `"native"` and `sources` is not set. In that case `include/` is its public include directory and `src/` its private one, and `include-dirs` and `private-include-dirs` are an error:

```text
`include-dirs` under [build] is for recipes, which name their `sources`; this package uses the fixed layout
```

Packages without the fixed layout pass their include directories with `-I`.

Any key that cannot have an effect for the kind of package is an error that says why and where the setting belongs. These are:

| Package | Keys that are an error |
|---|---|
| Fixed layout | `[build] include-dirs`, `private-include-dirs`; `[build.cmake] options`, `minimum`; `[exports] libs`, `include-dirs` |
| Names its `sources`, or a recipe | `[build] link-flags`; `[build.cmake] options`, `minimum`; `[exports] libs`, `include-dirs` |
| Recipe without `sources` | as above, and `[build] defines`, `flags`, `private-include-dirs` |
| `system = "cmake"` | `[build] sources`, `include-dirs`, `private-include-dirs`, `defines`, `flags`, `link-flags`, `exclude` |

The same holds for these keys in [target tables](https://sockel12.github.io/fracht/reference/manifest.md#target). For example:

```text
`flags` under [build] has no effect, because CMake builds this package
  set it in the CMake project, or through `options` under [build.cmake], such as CMAKE_CXX_FLAGS; what the users of the package need belongs in [exports]
```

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
- Excluded files are not compiled, not in `build/compile_commands.json`, not checked by `fracht tidy` and not checked for the [include rule](https://sockel12.github.io/fracht/guide/package-layout.md#include-rule). They are still formatted by `fracht fmt` and still part of the archive that `fracht package` and `fracht publish` make.

### [build.cmake]

| Key | Type | Default | Meaning |
|---|---|---|---|
| `options` | table of strings | `{}` | Cache entries, passed to CMake as `-D<name>=<value>`. Needs `system = "cmake"`. |
| `minimum` | string | none | The oldest CMake that can build the package, such as `"3.10"`. fracht refuses an older one and names the `cmake` it found. Needs `system = "cmake"`. |
| `source-dir` | string | `"."` | The directory with the project's top-level `CMakeLists.txt`, relative to the package root or, for a recipe, to the downloaded code. It must lie inside it: an absolute path or `..` is an error. It may lie below `build/`, as in `build/cmake`, but not in `build/dev`, `build/release` or `build/package`, which fracht writes. Needs `system = "cmake"`. |

```toml
[build.cmake]
minimum = "3.5"
options = { FMT_DOC = "OFF", CMAKE_POSITION_INDEPENDENT_CODE = "ON" }
```

If `source-dir` has no `CMakeLists.txt`, the build stops before running CMake and names the directory it looked in. See [Recipes](https://sockel12.github.io/fracht/reference/recipes.md) for an example.

### [build.test]

Settings for compiling the package's own test sources: every file of the default test program and of each [`[[test]]`](https://sockel12.github.io/fracht/reference/manifest.md#bin-and-test). They do not reach the library, the programs or any other package.

```toml
[build.test]
defines = ["APP_TEST_DATA=\"${package-dir}/tests/data\""]
flags = ["-Wno-unused-parameter"]
```

| Key | Type | Default | Meaning |
|---|---|---|---|
| `defines` | list of strings | `[]` | Macros for the test sources, after those of `[build]`. Takes [placeholders](https://sockel12.github.io/fracht/reference/manifest.md#placeholders). |
| `flags` | list of strings | `[]` | Compiler flags for the test sources, after those of `[build]`. Takes placeholders. |

`[build.test]` needs the fixed layout, as `[[test]]` does: in a recipe, in a package with `sources` under `[build]` and in one that CMake builds it is an error. A change to it compiles the test sources again and nothing else. The test sources also find headers in `tests/` with quotes; see [Testing](https://sockel12.github.io/fracht/guide/testing.md#helpers-and-test-data).

### Placeholders

The `defines`, `flags` and `link-flags` of `[build]` and `[exports]`, the `defines` and `flags` of `[build.test]` and the same lists in [target tables](https://sockel12.github.io/fracht/reference/manifest.md#target) can name facts about the package:

| Placeholder | Becomes | Example |
|---|---|---|
| `${name}` | The `name` of the package. | `app` |
| `${version}` | The `version` of the package, as written in `[package]`. | `1.4.2` |
| `${package-dir}` | The absolute path of the directory with the package's `Fracht.toml`. | `/home/you/app` |
| `$$` | A single `$`. | `$` |

```toml
[build]
defines = ["APP_VERSION=\"${version}\""]
```

```cpp
std::cout << "app " << APP_VERSION << '\n';
```

- The facts are those of the package whose manifest contains the entry. `[exports] defines = ["LIB_VERSION=\"${version}\""]` gives every package that uses the library the library's version, not its own.
- `${package-dir}` is where the manifest lies: the project, the directory of a path dependency, a vendored copy in `vendor/`, or the unpacked sources of a registry, `url` or `git` package in the [home directory](https://sockel12.github.io/fracht/reference/build-output.md#the-home-directory). For a recipe it is the directory of the recipe, not of the downloaded code.
- An unknown placeholder such as `${package_dir}`, or a `${` without its `}`, is an error that names the known ones. It is reported when the manifest is read, also for a target table that does not hold on this system, and by commands that need no compiler, such as `fracht package`:

  ```text
  unknown placeholder `${package_dir}` in "APP_DIR=${package_dir}"; the placeholders are `${name}`, `${version}` and `${package-dir}`; write `$$` for a `$` of its own
  ```
- A `$` that is not followed by `{` or `$` stays as it is, so `"-Wl,-rpath,$ORIGIN"` needs no escaping.
- fracht starts the compiler without a shell. An entry is one argument, quotes and spaces included, on the command line and in `build/compile_commands.json`. Write the quotes of a string macro into the entry, as above, and nothing else. An empty entry in `defines`, `flags` or `link-flags`, in any table including the profiles, is an error that names the list, because an empty `-D` would take the next argument as the macro.
- The archive that `fracht package` makes keeps the placeholders as written; they are replaced where the package is built.

`${package-dir}` puts an absolute path into the compiler's command line and, if the code uses the macro, into the program. Such a program differs between two machines and between two directories on one machine, and it points to a directory that may not exist where the program runs. Use it for tests and tools that run where they were built, not for paths a shipped program reads.

### Relative paths in flags

Flags reach the compiler as written, and the compiler resolves a relative path in them against the directory it runs in. A package's sources are compiled in the package's root (for a recipe, in its downloaded code), each package in its own; every link runs in the root of the package you build. So a relative path means something else wherever a flag travels:

- `[exports] flags` of a dependency are also used to compile its users, in their directories: `"-include", "config.hpp"` finds the user's file, not the library's.
- `[exports] link-flags` are used in the link of the package you build: `"-L", "prebuilt"` looks in its directory.
- `[build] flags` are used only in the package's own directory, so `"-iquote", "tests"` there works in a path dependency too.

Write such paths with `${package-dir}`, which is always the declaring package's directory:

```toml
[exports]
flags = ["-include", "${package-dir}/include/lib/config.hpp"]
link-flags = ["-L${package-dir}/prebuilt", "-lextra"]
```

### Order of flags

A compile command lists, in this order:

1. the standard, such as `-std=c++17` (not for C), and the profile's optimization flags: `-O0 -g`, or `-O2 -DNDEBUG`;
2. `-Wall -Wextra` for the package you build, `-w` for a dependency;
3. the package's own include directories with `-iquote`, `include/` then `src/`, and for a test source `tests/` after them;
4. the include directories of the dependencies with `-isystem`;
5. the defines: the profile's `defines`, the exported defines of the dependencies, deepest first, the package's own `[exports] defines`, `[build] defines`, then for a test source `[build.test] defines`;
6. `-pthread`, if a package of the build has `"pthread"` in `system-libs`;
7. the profile's `flags`;
8. the exported flags of the dependencies, deepest first, then the package's own `[exports] flags`;
9. `[build] flags`, then for a test source `[build.test] flags`;
10. `-MD -MF <file> -c <source> -o <object>`.

Where two flags contradict each other the compiler takes the later one, so a package's own flags override the profile's and what it inherits, and the test settings override those of `[build]`. Defines follow the same rule: a macro defined twice with different values gives a warning, and the later definition counts, so `[build] defines = ["SPDLOG_ACTIVE_LEVEL=0"]` overrides the value a dependency exports. A profile define comes first and is overridden by any package that defines the same macro.

A link command lists the objects and libraries, the exported `link-flags` in link order, the profile's `link-flags`, the root's `[build] link-flags`, the flags of the profile's `link` setting and the `system-libs`; see [`[exports]`](https://sockel12.github.io/fracht/reference/manifest.md#exports).

## [[bin]] and [[test]]

Programs and test programs besides those the [package layout](https://sockel12.github.io/fracht/guide/package-layout.md#programs) gives without a manifest entry. `src/main.cpp` and `src/bin/` need no `[[bin]]`. A `[[bin]]` is for a program whose sources lie elsewhere, a `[[test]]` for a second test program.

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
| `sources` | list of strings | Required, at least one entry. Paths or patterns relative to the package root, like those of `exclude` in [`[build]`](https://sockel12.github.io/fracht/reference/manifest.md#build). |

Both need the fixed layout: in a recipe, in a package with `sources` under `[build]` and in one that CMake builds they are an error.

A `[[bin]]`:

- builds `build/<profile>/bin/<name>` from the `.c`, `.cc`, `.cpp`, `.cxx`, `.c++`, `.C` and `.CPP` files that its patterns match. They may lie anywhere in the package, such as in `tools/`, except in `tests/`.
- takes the files it names out of the library, if they are in `src/`.
- compiles its files like those of `src/`: with `-Wall -Wextra`, with `include/` and `src/` on the include path for quoted includes, and under the [include rule](https://sockel12.github.io/fracht/guide/package-layout.md#include-rule).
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
| `defines` | list of strings | `[]` | Macros defined when compiling this package and everything that depends on it. Takes [placeholders](https://sockel12.github.io/fracht/reference/manifest.md#placeholders). |
| `flags` | list of strings | `[]` | Compiler flags for this package and everything that depends on it, directly or through other packages. Takes placeholders. |
| `link-flags` | list of strings | `[]` | Linker flags for every program and test program that contains this package. Takes placeholders. |
| `system-libs` | list of strings | `[]` | System libraries to link, as `-l<name>`. `"pthread"` becomes `-pthread` for compiling and linking. |
| `libs` | list of strings | `[]` | CMake builds only, an error otherwise. The static libraries the build installs into `lib/`, without `lib` and `.a`, in link order. |
| `include-dirs` | list of strings | `["include"]` | CMake builds only, an error otherwise. Include directories below the install prefix. |

```toml
[exports]
defines = ["GUI_STATIC"]
flags = ["-ffp-contract=off"]
link-flags = ["-framework", "Cocoa", "-framework", "IOKit"]
system-libs = ["dl", "m"]
```

fracht passes `flags` and `link-flags` to the compiler as written, one entry per argument. A flag and its value are two entries, as in `"-framework", "Cocoa"`. fracht does not check, sort or merge them, and they are specific to the compiler: GCC and Clang accept the same flags for most purposes, but not for all.

A compile command gets the exported flags of the package's dependencies, deepest dependency first, then the package's own `exports.flags`, then its `[build] flags`. The later flag wins where two contradict each other, so a package can override what it inherits. The whole order is under [Order of flags](https://sockel12.github.io/fracht/reference/manifest.md#order-of-flags).

A link command lists the objects and the static libraries of the program's packages, each package before its dependencies. The exported `link-flags` follow, in the same order of packages, each package's list once. Then come the profile's `link-flags`, the root's `[build] link-flags`, the flags of the profile's `link` setting and the `system-libs` as `-l<name>`. The `system-libs` keep the order they are written in, and the packages come in the same order as their libraries, each before its dependencies. A library that several packages name is linked once, at its last place, so that it follows every library that needs it: write `["ssl", "crypto"]`, not the other way round. Two packages that export the same flags both have them on the command line.

The exports of a `[dev-dependencies]` package apply only to compiling and linking the tests.

`[build] link-flags` and `[exports] link-flags` differ in who gets them:

- `[build] link-flags` are for the program of the package you are building. A package's `[build] link-flags` are ignored when it is a dependency.
- `[exports] link-flags` are for every program that contains the package, including its own. A library that needs a framework or a linker switch puts it here, so its users do not have to.

`system-libs` takes library names only. An entry that is empty, contains whitespace, starts with `-` or contains `/` or `\` is an error. Anything that is not `-l<name>` belongs in `link-flags`:

```text
the entry "framework Cocoa" of `exports.system-libs` contains whitespace; it takes library names such as "m", which become -l<name>
  put other linker arguments into `exports.link-flags`, one argument per entry, such as link-flags = ["-framework", "Cocoa"]
```

`build/compile_commands.json` shows the exported flags as they are used. For what a package built with CMake gets, see [Recipes](https://sockel12.github.io/fracht/reference/recipes.md).

## [features]

Named options of the package. A feature switches on other features of the package, [optional dependencies](https://sockel12.github.io/fracht/reference/manifest.md#optional-dependencies), features of dependencies, and the [target tables](https://sockel12.github.io/fracht/reference/manifest.md#target) whose condition names it with `cfg(feature = "…")`; fracht defines no macro for it. The syntax is Cargo's.

```toml
[features]
default  = ["tls"]
tls      = ["dep:openssl", "curl/ssl"]
compress = ["zlib/simd"]
full     = ["tls", "compress"]

[dependencies]
openssl = { version = "3", optional = true }
curl    = "8"
zlib    = { version = "1.3", optional = true, default-features = false }

[target.'cfg(feature = "tls")'.exports]
defines = ["HTTP_TLS"]

[target.'cfg(not(feature = "tls"))'.build]
exclude = ["src/tls/**"]
```

Each key is a feature. Its value lists what it switches on as well:

| Entry | Switches on |
|---|---|
| `"tls"` | the feature `tls` of this package |
| `"dep:openssl"` | the optional dependency `openssl` |
| `"curl/ssl"` | the feature `ssl` of the dependency `curl`; if `curl` is optional, `curl` too |

- `default` is the feature that is on unless the command line says `--no-default-features`, and with it what it lists. A package without `default` has no feature on by default.
- A feature name has lowercase ASCII letters, digits, `-` and `_`, starts with a letter or a digit and has at most 64 characters.
- An entry must name a declared feature, or a dependency under `[dependencies]`; `dep:` must name an optional one. Mistakes are errors that say what exists:

  ```text
  the feature `full` under [features] lists `zip`, which is not a feature of this package
    its features are `compress`, `default`, `full` and `tls`; list only features declared under [features]
  ```

  ```text
  the feature `tls` under [features] lists `dep:curl`, but `curl` is not optional
    it is always on; add `optional = true` to it under [dependencies], or remove `dep:curl`
  ```

The package you build gets the features of `--features`, `--all-features` and `--no-default-features`; see [`fracht build`](https://sockel12.github.io/fracht/commands/fracht-build.md). `--features` with a name the package does not declare is an error that lists the declared ones, reported before anything is downloaded; in a package without `[features]`, `--features` is an error and the other two flags change nothing.

### Features of dependencies

A dependency asks for features of the package it names with `features`, and leaves its `default` feature off with `default-features = false`:

```toml
[dependencies]
curl = { version = "8", features = ["http2"], default-features = false }
```

A program cannot link one library built in two ways, so every package is built with one set of features per build: the union of what everything that uses it asks for, plus `default` unless every user says `default-features = false`. Write features so that they only add: switching one on must never take away what code that does not ask for it relies on.

Asking for a feature that the package does not declare is an error, as is `default-features = false` for a package without `default`:

```text
`app` asks for the feature `http3` of `curl`, which `curl` does not declare
  its features are `default`, `http2` and `ssl`; correct the name
```

`fracht build` and `fracht run` build what the package's `[dependencies]` reach; `fracht test` adds what its `[dev-dependencies]` reach and ask for. A package that the tests need with more features, or on top of a dependency that differs, is built a second time for the tests, so that the program and the test programs each get what they ask for and neither build undoes the other; see [Build output](https://sockel12.github.io/fracht/reference/build-output.md#features).

### Optional dependencies

A dependency with `optional = true` is built only if a feature that is on switches it on, with `dep:<name>` or `<name>/<feature>`. There is no feature named after it unless you declare one.

```toml
[features]
tls = ["dep:openssl"]

[dependencies]
openssl = { version = "3", optional = true }
```

- An optional dependency that no feature switches on is an error, and so is `optional` under `[dev-dependencies]`.
- `Fracht.lock` holds an optional dependency of the package you build even while no feature switches it on: the lockfile is resolved as if every feature of that package were on, with the dev-dependencies, so that `--features` never changes it. Of a dependency's optional dependencies, it holds those that a feature somebody asks for switches on. Versions do not depend on features.
- Only what a build needs is downloaded; `fracht fetch` and `fracht vendor` take everything in `Fracht.lock`.
- A package built with CMake finds with `find_package` only the dependencies that are switched on.

## [target]

Settings for some systems or [features](https://sockel12.github.io/fracht/reference/manifest.md#features) only. A table `[target.'cfg(…)'.build]` or `[target.'cfg(…)'.exports]` adds to `[build]` or `[exports]` where its condition holds. The syntax is Cargo's.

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
| `feature = "<name>"` | the [feature](https://sockel12.github.io/fracht/reference/manifest.md#features) of that name is on for the package |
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
| `feature` | the features the package declares under [`[features]`](https://sockel12.github.io/fracht/reference/manifest.md#features) |

The keys and values are a closed set and are written in lowercase. Anything else is an error that lists the choices, so that a typo cannot make a table silently never apply:

```text
error: /home/you/app/Fracht.toml: TOML parse error at line 12, column 9
   |
12 | [target.'cfg(os = "macOS")'.exports]
   |         ^^^^^^^^^^^^^^^^^^^
unknown value "macOS" for `os`; the values are "linux", "macos", "windows" and "freebsd"
```

A `feature` the package does not declare is an error as well, also in a dependency:

```text
[target.'cfg(feature = "compres")'] names the feature `compres`, which this package does not declare, so the table would never apply
  its features are `compress`, `default`, `full` and `tls`; correct the name or declare the feature under [features]
```

`compiler = "clang"` includes Apple Clang. `"msvc"` is accepted, but fracht cannot drive Visual C++ yet, so it never holds. A target triple as the key, as in Cargo's `[target.x86_64-pc-linux-gnu]`, is an error.

### What a condition is evaluated against

`feature` is evaluated against the features that are on for the package in this build. `os`, `arch` and `compiler` describe the system the compiler builds for, not the system fracht runs on. fracht asks the compiler with `-dumpmachine` and reads the operating system and processor from the answer, so a cross compiler set with `CXX` gets the tables of its target. `compiler` is the kind of compiler fracht detected. [`fracht doctor`](https://sockel12.github.io/fracht/commands/fracht-doctor.md) shows these facts in its `cfg` line.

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
| `[target.'cfg(…)'.build.test]` | `defines`, `flags` |
| `[target.'cfg(…)'.exports]` | `defines`, `flags`, `link-flags`, `system-libs`, `libs` |

The keys mean what they mean in `[build]`, `[build.cmake]`, `[build.test]` and `[exports]`, and are checked the same way. [Placeholders](https://sockel12.github.io/fracht/reference/manifest.md#placeholders) are replaced after the tables that hold have been added. Every other key or table is an error that says it cannot be made conditional, among them `system`, `include-dirs`, `minimum`, `source-dir`, `[profile]` and the dependencies:

```text
`dependencies` cannot be made conditional; [target.'cfg(…)'] takes `build` and `exports`
  dependencies are the same on every system; declare them under [dependencies]
```

How the tables combine:

- A list is appended to the unconditional list, then the lists of the other tables that hold. The tables count in the order in which their `cfg(…)` first appears in the file. So in `flags` the unconditional entries come first, and a later table can override an earlier one, as a compiler takes the last of two contradicting flags.
- An option in `[target.'cfg(…)'.build.cmake] options` replaces the option of the same name in `[build.cmake]`. Where several tables that hold set the same option, the one later in the file wins.
- `exclude` patterns apply only where their table holds, but every pattern of the manifest, in every target table, must match a file that would be compiled on some system. A typo in the Windows table shows on Linux too. The [include rule](https://sockel12.github.io/fracht/guide/package-layout.md#include-rule) also covers the files that only a target table leaves out.
- A program or test program is not built on a system where a target table leaves out all of its sources. That is how a package has a tool for one system only:

  ```toml
  [target.'cfg(not(windows))'.build]
  exclude = ["src/bin/regedit.cpp"]
  ```
- `sources` adds to the `sources` of `[build]` and needs them; in the fixed layout it is an error. Each entry must match a file whether or not its table holds.
- For a package built with CMake, `exclude` is an error as in `[build]`, and `defines`, `flags`, `link-flags` and `sources` are ignored as they are in `[build]`. `options` and the `[exports]` keys apply.

Commands that need no compiler, such as `fracht package`, `fracht publish` and `fracht tree`, read target tables as data. The `exclude` and `sources` of every table count for them, whatever features are on. They and every other command check each condition when the manifest is read. A changed table that holds rebuilds what its lists reach, because the lists are part of the command lines; a changed table that does not hold rebuilds nothing.

## [source]

Makes the package a recipe for code someone else maintains. See [Recipes](https://sockel12.github.io/fracht/reference/recipes.md).

| Key | Type | Meaning |
|---|---|---|
| `url` | string | Where to download the code: a `.tar.gz` file. |
| `sha256` | string | SHA-256 of the file, 64 hexadecimal digits. Required. |
| `strip-prefix` | string | The leading directory in the archive to drop, such as `fmt-10.2.1`. Without it, a single wrapping directory is dropped automatically. |

A recipe with neither `build.sources` nor `system = "cmake"` provides headers only.
