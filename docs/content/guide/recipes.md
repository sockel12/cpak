---
title: Recipes and CMake
weight: 80
---
A recipe is a package whose `Cpak.toml` describes someone else's code instead
of containing it. You write the recipe once, publish it to a registry, and
everybody who depends on it gets the code built by cpak. The recipe's
`[source]` table names the upstream archive; its `[build]` table says how to
compile it.

There are two kinds: native recipes, where cpak compiles the listed source
files itself, and CMake recipes, where cpak runs CMake.

## [source]

```toml
[source]
url = "https://example.com/tiny-1.0.tar.gz"
sha256 = "<64 hex digits>"
strip-prefix = "tiny-1.0"
```

- The download is a gzip-compressed tar file (`.tar.gz`). Nothing else is
  supported.
- `sha256` is checked before anything is unpacked. A mismatch is an error
  that shows both checksums.
- `strip-prefix` is the leading directory of the archive to remove. Without it
  a single wrapping directory is removed automatically; with it, every file
  must lie below that directory.
- Links to files inside the archive become copies; other links and special
  files are left out.
- The download is unpacked once into `~/.cpak/src/upstream/` and never
  changed. The URL may be rewritten by a mirror
  ([Configuring registries]({{< relref "registries/configuration.md" >}})), and
  `file://` URLs work.
- If a directory named `upstream/` sits next to the recipe's `Cpak.toml`, cpak
  uses it instead of downloading anything (the `[source]` table must still be
  there). Use it while writing a recipe. `upstream/` is never part of a
  published archive; `cpak vendor` copies it into `vendor/`.

A recipe's published archive holds only its `Cpak.toml` and top-level
`LICENSE*`, `COPYING*`, `NOTICE*` and `README*` files.

## Native recipes

```toml
[package]
name = "tiny"
version = "1.0.0"
cxx-std = "98"

[source]
url = "https://example.com/tiny-1.0.tar.gz"
sha256 = "..."

[build]
sources = ["src/*.c"]
include-dirs = ["."]
defines = ["TINY_STATIC"]

[exports]
defines = ["TINY_STATIC"]
system-libs = ["m"]
```

- `sources` lists files relative to the unpacked code. An entry without `*`
  is a path and is used as written, even if the file does not exist (the
  compiler then fails). An entry with `*` is a pattern over the files of the
  upstream tree: `*` matches any part of one file or directory name, `**`
  matches any number of directories. A pattern selects only files ending in
  `.c`, `.cc`, `.cpp` or `.cxx`:
  `src/*.cc`, `src/**/*.cc`, `src/**/u*.cc`.
- `.c` files are compiled with the C compiler and without a `-std=` flag;
  the others with the C++ compiler and the package's `cxx-std`.
- `include-dirs` are the directories dependents get on their include path
  (default `include`). `private-include-dirs` are used only to build the
  recipe itself. Both are relative to the unpacked code, and `"."` is the
  code's root.
- Everything is compiled with `-w`.
- Without `sources`, and without `system = "cmake"`, the recipe provides
  headers only.
- `defines`, `flags` and `link-flags` ([Cpak.toml]({{< relref "reference/manifest.md" >}}))
  are available as for native packages.

`cxx-std` of a recipe is the oldest standard the upstream code builds with.
The same recipe `tiny` above, with an `upstream/` directory next to it, builds
like this:

```
$ cpak run
   Compiling tiny src/tiny.c
   Compiling app src/app.cpp
   Compiling app src/main.cpp
   Archiving libtiny.a
   Archiving libapp.a
     Linking app
    Finished dev profile in 0.40s
     Running build/dev/bin/app
```

## CMake recipes

```toml
[package]
name = "greet"
version = "2.0.0"
cxx-std = "11"

[source]
url = "https://example.com/greet-2.0.tar.gz"
sha256 = "..."
strip-prefix = "greet-2.0"

[build]
system = "cmake"

[build.cmake]
minimum = "3.5"
options = { GREET_SHOUT = "ON" }

[exports]
libs = ["greet"]
include-dirs = ["include"]
```

```
$ cpak run
 Configuring greet
    Building greet
   Compiling app src/app.cpp
   ...
```

cpak runs `cmake <source> -DCMAKE_TOOLCHAIN_FILE=... -DCMAKE_INSTALL_PREFIX=...
-DCMAKE_BUILD_TYPE=Release -D<option>=<value>...`, then `cmake --build ...
--target install`. The upstream project must have a `CMakeLists.txt` at its
root and must install its static libraries into `lib/`. Everything is built
and installed below `build/<profile>/cmake/<name>/` (or the shared directory,
for packages from a registry).

`[exports]` tells cpak what the install produced:

- `libs` names the static libraries, in link order, without `lib` and `.a`.
  cpak links `prefix/lib/lib<name>.a` for each. They must match what the
  project really installs. An empty list is allowed for a headers-only
  library.
- `include-dirs` are directories below the install prefix (default
  `include`). Dependents compile with them as system include directories.
- `defines` and `system-libs` work as for native packages.

### What cpak passes to CMake

cpak writes a toolchain file, `toolchain.cmake`, and passes it with
`-DCMAKE_TOOLCHAIN_FILE`. It sets:

| Setting | Value |
|---|---|
| `CMAKE_C_COMPILER`, `CMAKE_CXX_COMPILER`, `CMAKE_AR` | the compiler and archiver cpak found ([Compiler and standard]({{< relref "guide/compiler.md" >}})) |
| `CMAKE_CXX_STANDARD`, `CMAKE_CXX_STANDARD_REQUIRED`, `CMAKE_CXX_EXTENSIONS` | the package's `cxx-std`, `ON`, `OFF` |
| `CMAKE_CXX_FLAGS` | the `-std=` flag. CMake older than 3.1 ignores `CMAKE_CXX_STANDARD`; the flag reaches every version. |
| `CMAKE_BUILD_TYPE` | always `Release` (on the command line) |
| `CMAKE_C_FLAGS_RELEASE`, `CMAKE_CXX_FLAGS_RELEASE` | the flags of the profile (`-O0 -g` for dev, `-O2 -DNDEBUG` for release) |
| `CMAKE_INSTALL_LIBDIR` | `lib` |
| `BUILD_SHARED_LIBS` | `OFF` |
| `BUILD_TESTING` | `OFF` |
| `FETCHCONTENT_FULLY_DISCONNECTED` | `ON` |

The build type is always Release because many projects derive file names
from it (`libfmtd.a` for a Debug build), and cpak must know the name of the
library. What the profile asks for is in the flags instead.

Tests are off and nothing is downloaded at configure time, so the build is
repeatable and works offline. A project that needs `FetchContent` must have
its dependencies provided differently (as cpak dependencies).

Packages, libraries and headers are searched only among the dependencies and
not among what is installed on the machine: `CMAKE_PREFIX_PATH` and
`CMAKE_FIND_ROOT_PATH` are the install prefixes of the recipe's
dependencies, and `CMAKE_FIND_ROOT_PATH_MODE_PACKAGE`, `_LIBRARY` and
`_INCLUDE` are `ONLY`. The package registries of CMake are off. A recipe can
relax this with an option, because the settings are cache entries:

```toml
[build.cmake]
options = { CMAKE_FIND_ROOT_PATH_MODE_LIBRARY = "BOTH" }
```

Use that when a project needs a system library that cpak does not manage
(for example `-lz` found with `find_library`).

### How a CMake project finds dependencies

A dependency that CMake built is found through its own installed package
files: its prefix is in `CMAKE_PREFIX_PATH`, so `find_package(Foo)` finds
`FooConfig.cmake` with the target names the upstream project defines. They may
differ from `<name>::<name>`.

A dependency that cpak built itself (native packages and native recipes) has a
package file that cpak writes for it, `lib/cmake/<name>/<name>-config.cmake`.
`find_package(<name>)` then provides:

- the imported target `<name>::<name>` (a static library, or an interface
  library for headers only), carrying the include directories, exported
  defines and link libraries of the package and everything it depends on;
- the variables `<name>_INCLUDE_DIRS` and `<name>_LIBRARIES`
  (`<name>::<name>`).

So a CMake project that depends on a native package `base` can write:

```cmake
find_package(base REQUIRED)
target_link_libraries(mylib PRIVATE base::base)
```

If the package is not among the dependencies, CMake's own error shows
("Could not find a package configuration file provided by ...").

## The CMAKE variable and version

cpak looks for `cmake` only when a package of the build needs it. The
`CMAKE` environment variable names a different program (a name searched in
`PATH`, or a path). `minimum` in `[build.cmake]` makes cpak check the version
first:

```
error: package `greet` is built with CMake and needs version 3.20 or newer, but /usr/bin/cmake is 3.10.2
  put a newer cmake first in PATH
```

If cmake is missing: "package `greet` is built with CMake, but cmake not
found; looked for `cmake` in PATH; set CMAKE to point to it".

CMake steps (configure and build) run one at a time, with no other step
beside them, because each one starts as many jobs as cpak has. `-j N` becomes
the number of parallel jobs of the CMake build through
`CMAKE_BUILD_PARALLEL_LEVEL` (CMake 3.12 and newer read it).

The output of CMake is shown only when the step fails or with `-v`.

## Limitations

One real library was built through a recipe, once, by hand: fmt 10.2.1,
downloaded from GitHub, built with CMake 3.31.6 and g++ 14.2 in a Debian 13
container, linked into a native project and rebuilt offline from the cache. A
run on macOS with CMake 4.x and Apple clang was done for a path dependency.
Nothing else was tried against a real CMake library.

- No patches: a recipe cannot change the upstream code. If upstream needs a
  change, vendor a fixed copy as a normal package or use `upstream/`.
- Only `.tar.gz` archives.
- The names in `exports.libs` must match the libraries the project installs
  into `lib/`; cpak does not discover them.
- Only static libraries are used.
- A CMake project's own tests, examples and options are not controlled by
  cpak beyond the table above; switch them off with `options`.
- A CMake package that is not shared (a path dependency, or one in
  `vendor/`) is built again when any file in its source directory changes.
  A shared build (from a registry, URL or git) is not built again unless its
  `CMakeLists.txt` or the command changes.
