---
title: Recipes
weight: 40
summary: Packaging code that is not a fracht package, with native builds or CMake.
---
A recipe is a package whose `Fracht.toml` describes someone else's code instead of containing it. Write it once, publish it to a registry, and every package that depends on it gets the code built by fracht.

The `[source]` table names the upstream archive. The `[build]` table says how to compile it. A recipe is either native, where fracht compiles the listed sources, or a CMake recipe.

## [source]

```toml
[source]
url = "https://example.com/tiny-1.0.tar.gz"
sha256 = "<64 hex digits>"
strip-prefix = "tiny-1.0"
patches = ["patches/0001-fix-include.patch"]
```

- The download is a tar archive, uncompressed (`.tar`) or compressed with gzip (`.tar.gz`), xz (`.tar.xz`), bzip2 (`.tar.bz2`) or zstd (`.tar.zst`), or a zip archive (`.zip`). fracht reads the format from the first bytes of the file, not from the ending of `url`, so a `.tgz` that holds xz data unpacks as xz. A format that fracht recognizes but does not unpack, such as `.7z`, `.rar`, `.tar.lz`, `.tar.Z` and `.tar.lz4`, is named in the error; use another download of the same code, or repack it and point `url` to it with `file://`.
- The formats have these limits: xz may ask for a dictionary of up to 1 GiB (256 MiB with the 32-bit binary), and zstd for a window of up to 128 MiB, which covers the presets of both tools; fracht checks the checksums of xz, bzip2, zstd and gzip, and of every zip entry. A zip archive may hold stored and deflated entries and may be zip64; an encrypted entry, another method (such as bzip2 or LZMA inside a zip) and an archive in several parts are errors that say so. In a zip archive, fracht takes the central directory as the truth and refuses an entry whose local header disagrees. A file that holds several streams one after the other, as `pbzip2`, `pzstd` and `cat a.gz b.gz` write them, is read as one; only zeros may follow the last stream, anything else is an error. A zstd file may start with skippable frames; a zstd frame that needs a dictionary is an error.
- fracht checks `sha256` before unpacking. A mismatch is an error that shows both checksums.
- The code may unpack to at most 4 GiB (1 GiB with the 32-bit binary) and 1000000 entries. The limit counts the decompressed bytes, and fracht stops decompressing as soon as it is passed, so a small download that expands without end is refused after the limit, not after it has filled memory. Package archives from a registry have a limit of 512 MiB; an upstream archive is pinned by the `sha256` you wrote down, and projects such as Boost are larger. fracht unpacks the archive in memory before it writes the files, so it needs about as much free memory as the download and the unpacked code together.
- `strip-prefix` names the leading directory to remove. Without it, a single wrapping directory is removed. With it, every file must lie below that directory.
- Links to files inside the archive become copies. Other links and special files are left out.
- The code is unpacked once into `~/.fracht/src/upstream/` and never changed. With `patches`, the patched code has a directory of its own, named after the archive's `sha256` and the checksums of the patches in their order; the unpatched code and each other set of patches keep theirs. A command that downloads it first prints `Downloading <name> <version>`, once for each archive, so that a slow download is not silent; it prints nothing for code that is already unpacked, for a `file://` URL or for an `upstream/` directory. The line goes to standard error like `Compiling`, so `--message-format json` leaves standard output as it is.
- A [mirror]({{< relref "reference/configuration.md" >}}) may rewrite the URL. `file://` URLs and paths work, but not in a recipe that comes from a registry on the network: its code comes from the network too. Such a recipe stops with an error that names the URL and the registry.
- If a directory `upstream/` sits next to the recipe's `Fracht.toml`, fracht uses it instead of downloading. Keep the `[source]` table. Use this while writing a recipe. `upstream/` is never part of a published archive. fracht does not apply `patches` to it: it is taken as the code to build, as [`fracht vendor`]({{< relref "commands/fracht-vendor.md" >}}) writes it with the patches applied.

The published archive of a recipe holds only its `Fracht.toml`, the files that `patches` lists, and the top-level `LICENSE*`, `COPYING*`, `NOTICE*` and `README*` files.

## Patches

`patches` lists patch files that fracht applies to the upstream code before it builds it:

```toml
[source]
url = "https://example.com/zlib-1.3.1.tar.gz"
sha256 = "<64 hex digits>"
patches = ["patches/0001-fix-cmake-install.patch", "patches/0002-no-tests.patch"]
```

- Each path is relative to the directory of the recipe's `Fracht.toml` and must stay inside it: an absolute path, `..`, and a symbolic link that leads out of the directory are errors. Each file may be listed once.
- The patches apply in the order of the list, each to the code as the ones before it left it.
- Paths inside a patch are relative to the code below `strip-prefix`, or below the single wrapping directory that fracht removes. fracht removes one leading directory from each name, as `patch -p1` does, so `a/src/zlib.c` and `b/src/zlib.c` both mean `src/zlib.c`.
- fracht applies the patches itself; neither `patch` nor `git` needs to be installed.
- A listed file that is missing is an error when the recipe is built and when it is packaged. `fracht package` and `fracht publish` put the patches into the archive, and `fracht vendor` copies them with the recipe.
- A changed patch, a patch added or removed, and a changed order give the code a new directory, so the recipe is built again and what uses it is linked again. Unchanged patches rebuild nothing.

### What a patch may hold

A patch is a unified diff as `git diff`, `git format-patch` and `diff -u` write it:

```diff
diff --git a/src/tiny.c b/src/tiny.c
index 3b18e51..a5c1966 100644
--- a/src/tiny.c
+++ b/src/tiny.c
@@ -1,2 +1,2 @@
 #include "tiny.h"
-int tiny(void) { return 1; }
+int tiny(void) { return 2; }
```

- A patch may change several files. It may change a file, create one (`--- /dev/null`, or `new file mode`), and delete one (`+++ /dev/null`, or `deleted file mode`). A file that a patch deletes must lose all its lines.
- `new file mode 100755` and `new mode 100755` make a file executable, `new mode 100644` makes it not executable. `index` lines are ignored.
- `\ No newline at end of file` is honored on either side. Lines are compared and written byte for byte, so a file with CRLF line ends keeps them; the patch must have them too.
- Text before the first file, such as the mail header and the summary that `git format-patch` writes, is skipped, and so is the signature after the last hunk.
- Names in double quotes, as git writes names with spaces or other than ASCII characters, are read.
- Renames and copies (`rename from`, `copy from`, `similarity index`), binary changes (`GIT binary patch`, `Binary files … differ`), symbolic links (mode `120000`) and submodules (mode `160000`) are errors. `git diff --no-renames` writes a rename as a deletion and a creation.
- A name that, without its first directory, is empty, absolute, or holds `.`, `..`, an empty part, a backslash or a NUL is an error. A patch cannot create a file where the code has a directory of that name, a file below a file, or a name that differs from an existing one only in case.
- A patch may be 16 MiB, hold 100000 hunks, and a recipe may list 1000 patches. The patched code is held to the same limit as the unpacked archive.

### Strictness

A hunk applies only at the line its `@@ -l,c +l,c @@` header names, counted in the file before the patch, and only if every context line and every removed line is there as the patch has it. fracht does not search for the lines elsewhere and allows no fuzz. A hunk that does not apply stops the build and names the patch, the file, the hunk and the first line that differs:

```text
error: the source of `tiny`: patch `patches/0001-return-2.patch` does not apply to `src/tiny.c`: hunk 1, `@@ -1,2 +1,2 @@`, differs at line 2
  expected: "int tiny(void) { return 1; }\n"
  found:    "int tiny(void) { return 3; }\n"
  fracht applies a hunk only at the line it names, with every context line and every removed line as the patch has them; make the patch against the code that [source] names, with the patches before it applied
```

### Making a patch

Make the patch against exactly the code that `[source]` names, with the patches before it applied. With git:

```console
$ mkdir work && tar -xzf tiny-1.0.tar.gz -C work --strip-components=1
$ cd work && git init -q && git add -A && git commit -qm upstream
$ $EDITOR src/tiny.c
$ git diff --no-renames > ../tiny/patches/0001-return-2.patch
```

For a second patch, commit the first change and run `git diff` again after the next one; `git format-patch --no-renames upstream..` writes one file per commit. Without git, `diff -u` works on two copies whose directories stand in for `a/` and `b/`:

```console
$ cp -R work work.orig
$ $EDITOR work/src/tiny.c
$ diff -u work.orig/src/tiny.c work/src/tiny.c > ../tiny/patches/0001-return-2.patch
```

Keep the recipe next to a small program as a `path` dependency while you write the patches, and run `fracht build` after each one.

## Native recipes

```toml
[package]
name = "tiny"
version = "1.0.0"
c-std = "gnu99"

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

`sources` lists files relative to the unpacked code:

- An entry without `*` is a path and is used as written.
- An entry with `*` is a pattern. `*` matches part of one file or directory name, and `**` matches any number of directories. A pattern selects only files ending in `.c`, `.cc`, `.cpp`, `.cxx`, `.c++`, `.C` or `.CPP`. Examples: `src/*.cc`, `src/**/*.cc`, `src/**/u*.cc`.
- `.c` files are compiled with the C compiler and the recipe's own `c-std`, see [Compiler and standard]({{< relref "reference/compiler-and-standard.md#c-std" >}}). The others are compiled with the C++ compiler, at the level of the package you build and in the recipe's own dialect: one C++ level applies to the whole build, see [Compiler and standard]({{< relref "reference/compiler-and-standard.md#cxx-std" >}}).
- Everything is compiled with `-w`, also when you build the recipe itself in its own directory: the warnings are upstream's. A package that names its `sources` but has no `[source]` table is your own code and gets `-Wall -Wextra` when you build it.

`exclude` takes files out of what `sources` selects, such as the sources of another platform. Its entries are relative to the unpacked code as well, and each must match one of the selected files:

```toml
[build]
sources = ["src/**/*.c"]
exclude = ["src/win32/*.c"]
```

`include-dirs` are the directories dependents get on their include path. The default is `include`. `private-include-dirs` are used only to build the recipe. Both are relative to the unpacked code, and `"."` is its root. Like `sources`, they must lie inside it: an absolute path or `..` is an error. `defines`, `flags` and `link-flags` work as in [the manifest]({{< relref "reference/manifest.md" >}}).

`c-std` is required if the recipe compiles C, `cxx-std` if it compiles C++. `cxx-std` is the oldest standard the upstream code builds with. It is a minimum: the recipe is compiled with the standard of the package you build, which must be at least this one. A recipe without `sources` and without `system = "cmake"` provides headers only. Nothing of it is compiled, so `defines`, `flags`, `link-flags` and `private-include-dirs` under `[build]` would have no effect and are an error; put what users need into `[exports]`. A recipe has no programs, so `[build] link-flags` is an error in any recipe.

### A library that needs frameworks or system switches

A library that its users can link only with extra linker arguments says so in `[exports]`. Every program that contains the library, directly or through other packages, gets them. What differs between systems goes into `[target.'cfg(…)']` tables:

```toml
[package]
name = "window"
version = "0.3.0"
c-std = "99"

[source]
url = "https://example.com/window-0.3.tar.gz"
sha256 = "..."

[build]
sources = ["src/*.c"]

[exports]
flags = ["-funsigned-char"]

[target.'cfg(os = "macos")'.build]
sources = ["src/cocoa/*.c"]

[target.'cfg(os = "macos")'.exports]
link-flags = ["-framework", "Cocoa", "-framework", "IOKit"]

[target.'cfg(os = "linux")'.build]
sources = ["src/x11/*.c"]

[target.'cfg(os = "linux")'.exports]
system-libs = ["X11", "dl", "m"]

[target.'cfg(windows)'.build]
sources = ["src/win32/*.c"]
defines = ["WIN32_LEAN_AND_MEAN", "NOMINMAX"]

[target.'cfg(windows)'.exports]
system-libs = ["gdi32", "user32", "ws2_32"]
```

- `system-libs` is for libraries that are linked as `-l<name>`. `"framework Cocoa"` there is an error.
- `link-flags` holds every other linker argument, one argument per entry: `-framework Cocoa` is two entries.
- `flags` are compiler flags for the library and for every package that uses it. Use them for settings that the library and its users must agree on, such as whether `char` is signed.
- The `sources` of a target table add to those of `[build]`. Each entry must match a file of the downloaded code on every system, so a typo shows wherever the recipe is built.

The same keys work in a native package that is not a recipe; there `exclude` in a target table leaves out the files of the other systems. The conditions are evaluated against the target of the compiler, and one compiler builds the recipe and the package that uses it. The flags are passed as written and are specific to the compiler. See [`[target]`]({{< relref "reference/manifest.md#target" >}}) for the conditions and what can be conditional.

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

fracht runs `cmake` with a toolchain file and `-DCMAKE_BUILD_TYPE=Release`, then builds the `install` target. The upstream project needs a top-level `CMakeLists.txt` and must install its static libraries into `lib/`. The build tree and the install prefix are in the package's `build/` directory, below `build/<profile>/cmake/<name>/` or, for a recipe from a registry, below `build/<profile>/deps/<name>-<version>-<hash>/cmake/<name>/`. See [Build output and caches]({{< relref "reference/build-output.md" >}}).

### A CMake project in a subdirectory

By default the top-level `CMakeLists.txt` is at the root of the unpacked code. Some projects keep it elsewhere. zstd, for instance, has its library sources in `lib/` and its CMake project in `build/cmake/`, whose `CMakeLists.txt` finds the sources two directories up. `source-dir` names that directory, relative to the unpacked code:

```toml
[build]
system = "cmake"

[build.cmake]
source-dir = "build/cmake"
options = { ZSTD_BUILD_PROGRAMS = "OFF", ZSTD_BUILD_SHARED = "OFF" }

[exports]
libs = ["zstd"]
```

fracht passes the directory to CMake as the source directory. The rest of the unpacked code stays where it is, so the project still finds the files it refers to. A directory without `CMakeLists.txt` is an error, reported before CMake runs:

```text
error: package `zstd` is built with CMake, but it has no CMakeLists.txt
  looked in /home/you/.fracht/src/upstream/<sha256>/build/cmake; `source-dir` under [build.cmake] is `build/cmake`
```

`source-dir` cannot leave the unpacked code: an absolute path or `..` is an error.

### Options per system

CMake options that differ between systems go into `[target.'cfg(…)'.build.cmake]`. An option there replaces the one of the same name in `[build.cmake]`; where several tables that hold set it, the one later in the file wins. The `[exports]` keys can be conditional too, for libraries or system libraries that exist on one system only:

```toml
[build]
system = "cmake"

[build.cmake]
options = { CURL_USE_OPENSSL = "ON", BUILD_CURL_EXE = "OFF" }

[target.'cfg(os = "macos")'.build.cmake]
options = { CURL_USE_OPENSSL = "OFF", CURL_USE_SECTRANSP = "ON" }

[target.'cfg(windows)'.build.cmake]
options = { CURL_USE_OPENSSL = "OFF", CURL_USE_SCHANNEL = "ON" }

[exports]
libs = ["curl"]

[target.'cfg(os = "macos")'.exports]
link-flags = ["-framework", "CoreFoundation", "-framework", "Security"]

[target.'cfg(windows)'.exports]
system-libs = ["ws2_32", "crypt32"]
```

`minimum` and `source-dir` cannot be conditional. As in `[build]`, `exclude`, `defines`, `flags`, `link-flags` and `sources` in a target table are an error for a CMake build.

### What the install produced

`[exports]` tells fracht what the install produced:

- `libs` names the libraries in link order, without `lib` and `.a`; for a [shared]({{< relref "reference/manifest.md#libraries" >}}) package fracht links `lib<name>.so` (`.dylib` on macOS) of each instead. They must match what the project installs. An empty list is allowed for a library of headers only. If the install puts a static library into `lib/` that `libs` does not name, nothing links it, and fracht warns after each CMake build of the package:

  ```text
  warning: package `greet` installed libgreet.a, which `libs` under [exports] does not name, so nothing links it
    add it to its Fracht.toml: libs = ["greet"], in link order
  ```
- `include-dirs` are directories below the install prefix. The default is `include`. Dependents get them as system include directories.
- `defines`, `flags`, `link-flags` and `system-libs` reach the packages that depend on it as for a native package.

### Taking the exports from the .pc files

Almost every project installs pkg-config files, `lib/pkgconfig/*.pc`, that say which libraries it needs, in which order, with which defines. `pkg-config` under `[exports]` names the modules, and fracht reads them after the install instead of you listing everything:

```toml
# by hand
[exports]
libs = ["spdlog"]
defines = ["SPDLOG_COMPILED_LIB", "SPDLOG_FMT_EXTERNAL"]
system-libs = ["pthread"]

# from the .pc files
[exports]
pkg-config = ["spdlog"]
```

Abseil installs 212 libraries and a `.pc` file for each, with the libraries they need in `Requires:`. Name the modules the users need, and fracht finds the libraries and their order:

```toml
[exports]
pkg-config = ["absl_strings", "absl_flat_hash_map"]
```

What fracht does, in order:

- It reads the named modules **from the install prefix only**: `lib/pkgconfig`, `lib64/pkgconfig` and `share/pkgconfig` below it, in this order, the first file of a name winning. It never reads the system's `.pc` files and never runs a `pkg-config` program, so what is built does not depend on the machine. A module that is no file there is an error that lists the modules the prefix has, so that a typo shows at once:

  ```text
  error: `spdlg` under `pkg-config` in [exports] of package `spdlog` is no module of its install: it has spdlog
    name a module that the project installs, or list the libraries under `libs` instead
  ```
- It follows `Requires:`, and for a static package `Requires.private:`, among the modules of the prefix; a version in them (`fmt >= 9`) is ignored. A module that the prefix does not have is skipped: it belongs to a dependency of the recipe, such as `fmt` in the `.pc` file of spdlog or `zlib` in that of libpng, which is linked through the recipe's own `[dependencies]`. `-v` names what was skipped. Nothing checks that a dependency provides it: a library that is missing then shows as an undefined reference when a program is linked.
- From the modules it takes the libraries (`-l` of `Libs:`, and of `Libs.private:` for a static package) in link order: each module's libraries before those of the modules it requires, and a library that two modules need comes after both. A `-l` whose library the prefix does not hold is a system library, such as `-lm` or `-lpthread`, or `-pthread`, and goes into `system-libs`; but not if a dependency of the recipe has a library of that name, as `-lz` for a dependency `zlib`, which is linked anyway. `-l:libuv.a` is the library `uv`. `-framework X` is kept as a link flag. A shared package takes the public libraries only, since a shared library carries its own.
- From `Cflags:` it takes the defines (`-D`) and the include directories (`-I`) that lie below the prefix, which dependents get in addition to `include-dirs`. Other flags are left out, named under `-v`.
- A `.pc` file records the prefix it was written for, which may be another than where the package is, because the build directory moved, or the file says `/usr`. fracht moves the paths below that prefix, or below `exec_prefix`, to the install that is there, as pkg-config's `--define-prefix` does, and drops every `-I` and `-L` that does not lie below it, with a note that names the module and the path. The `.pc` file comes from the dependency's build, and nothing it names leaves the install.
- `libs`, `defines`, `system-libs` and `include-dirs` written beside `pkg-config` are added, not replaced. The libraries of the modules come first, and a library of `libs` that they do not name comes after them, where a library that the others need belongs, so that `libs` can fill in what a `.pc` file leaves out. A name in both lists keeps its place from the modules. `include-dirs` keeps its default `include` and the directories of the modules come after it.
- A module may require one that the recipe's own prefix does not hold but that a dependency's prefix does, as `absl_status` in the `.pc` file of protobuf or `absl_absl_log` in that of RE2. fracht does not follow the requirement into the other prefix, which would change what is linked; the dependency's recipe exports what it names. If that recipe does not export the libraries of the required module, or of the modules that one requires in its own prefix, they are missing from the link line and the program fails with undefined references, so fracht warns, once for each module and required module, and names the package, the module, the dependency and what to write:

  ```text
  warning: package `protobuf`: module `protobuf` requires `absl_status`, which dependency `abseil` installs but does not export: `absl_status` would be missing from the link line; add `absl_status` to `pkg-config` under [exports] of the recipe of `abseil`
  ```

  fracht cannot tell whether the program needs those libraries: a required module that the package only uses in code the program never calls, such as `absl_flags` for RE2, is warned about as well, and the program still links. A required module that no dependency installs stays as described above. This is a warning, not an error.
- The warning that the install holds a library `libs` does not name is not made for a package with `pkg-config`: choosing modules is choosing libraries.

`pkg-config` can be conditional like `libs`, in `[target.'cfg(…)'.exports]`. A native package with it is an error.

The modules are read after the install, so fracht installs a recipe with `pkg-config` before it plans the packages that use it: `fracht build`, `run`, `test`, `bundle` and `tidy` first run its CMake build, in the order of the dependencies, and then plan with what the files say. CMake does not run again when nothing changed. Only what the command needs is installed: a recipe that only the tests use is installed by `fracht test`, not by `fracht build`. `fracht build --dry-run` installs nothing and reads an install that is there; without one, it shows the recipe without its libraries. `fracht compdb` compiles and installs nothing either, so that an editor can run it in the background: it reads an install that is there, and otherwise writes the file without what the modules would add and says once, as a note, which packages' modules are not known yet; `fracht build` installs them and writes the file again. `fracht metadata` does not read the install.

`.pc` files describe a static install as well as a shared one; fracht has been tried on static installs only. A package that [`[libraries]`]({{< relref "reference/manifest.md#libraries" >}}) makes shared takes the libraries that exist as shared libraries from the modules, and says so as it does without `pkg-config` if the project installed only archives.

### Writing a recipe

Read the project's `CMakeLists.txt` and build once with `libs = []`; fracht then names what the install produced.

- `cmake_minimum_required(VERSION 3.15...3.31)` gives `minimum`, the number before `...`. You need not write it: without `minimum`, fracht reads it from the project's top-level `CMakeLists.txt`, see [The cmake program](#the-cmake-program).
- The `option(…)` lines give the options to set. The project is the top-level project of the build, so options that default to on there, such as tests, examples, documentation, command-line tools and a shared library, are on unless the recipe turns them off.
- If the project installs `.pc` files, name their modules under `pkg-config`: `ls lib/pkgconfig` in the install prefix after a first build lists them, and the `Requires:` lines of each give the order. Then no list of libraries, defines or system libraries is needed for most projects; see [above](#taking-the-exports-from-the-pc-files). Abseil, for instance, needs `pkg-config = ["absl_strings"]` where `libs` would name more than a hundred libraries.
- Without `.pc` files, the warning that names the installed libraries lists them in alphabetical order, which is not link order. A project with several libraries needs them in order: a library before the libraries it needs.
- A project that defines macros for its users, such as spdlog with `SPDLOG_COMPILED_LIB` and `SPDLOG_FMT_EXTERNAL`, lists them as `INTERFACE_COMPILE_DEFINITIONS` in `lib/cmake/<name>/*Targets.cmake`, and its system libraries as `INTERFACE_LINK_LIBRARIES`. fracht does not read these files: without a `.pc` file, put the defines into `defines` and the libraries into `system-libs` of `[exports]`, with `[target.'cfg(…)'.exports]` for libraries that exist on one system only, such as `rt`.
- `version` must be SemVer: `20260817.0` becomes `20260817.0.0`, `2026-12-08` becomes `2026.12.8`.
- A library of headers only needs no CMake. Leave out `system = "cmake"` and `sources`, and name the header directory with `include-dirs` under `[build]`; under `[exports]` it is an error.
- Check the recipe from its own directory first, as a `path` dependency of a small program, before you publish it: published versions cannot change.

### What fracht sets

| Setting | Value |
|---|---|
| `CMAKE_C_COMPILER`, `CMAKE_CXX_COMPILER`, `CMAKE_AR` | The compiler and archiver fracht found. |
| `CMAKE_CXX_STANDARD`, `CMAKE_CXX_STANDARD_REQUIRED`, `CMAKE_CXX_EXTENSIONS` | The level of the `cxx-std` of the package you build, which applies to the whole build, `ON`, and `ON` for a package in the GNU dialect, else `OFF`. Not set if that package has no `cxx-std`. |
| `CMAKE_CXX_FLAGS` | The `-std=` flag, which CMake older than 3.1 needs, followed by the exported flags described below. |
| `CMAKE_C_FLAGS` | The `-std=` flag of the recipe's own `c-std`, if it has one, followed by the exported flags. |
| `CMAKE_C_STANDARD_LIBRARIES`, `CMAKE_CXX_STANDARD_LIBRARIES` | The exported link flags, if there are any. CMake appends them to every link command. |
| `CMAKE_BUILD_TYPE` | Always `Release`. |
| `CMAKE_C_FLAGS_RELEASE`, `CMAKE_CXX_FLAGS_RELEASE` | The flags of the profile: `-O0 -g` for dev, `-O2 -DNDEBUG` for release, followed by the profile's `defines` as `-D<define>` and its `flags`. |
| `CMAKE_EXE_LINKER_FLAGS_RELEASE`, `CMAKE_SHARED_LINKER_FLAGS_RELEASE`, `CMAKE_MODULE_LINKER_FLAGS_RELEASE` | The profile's `link-flags`, if there are any, for what the project links itself. |
| `CMAKE_INSTALL_LIBDIR` | `lib` |
| `BUILD_SHARED_LIBS` | `OFF`, or `ON` for a package that [`[libraries]`]({{< relref "reference/manifest.md#libraries" >}}) makes shared |
| `CMAKE_POSITION_INDEPENDENT_CODE` | `ON` if any package of the build is shared, else not set. An option may set it. |
| `CMAKE_INSTALL_RPATH_USE_LINK_PATH` | `ON` for a shared package, so that its installed libraries find the shared libraries they link. An option may set it. |
| `BUILD_TESTING` | `OFF` |
| `FETCHCONTENT_FULLY_DISCONNECTED` | `ON` |

The build type is always Release because many projects derive library file names from it. The profile's flags carry what the profile asks for.

These settings are fracht's: the toolchain file forces them into CMake's cache, and `-DCMAKE_TOOLCHAIN_FILE`, `-DCMAKE_INSTALL_PREFIX` and `-DCMAKE_BUILD_TYPE` come after the options on CMake's command line. An option with one of these names is an error that says what to use instead:

```text
error: /home/you/greet/Fracht.toml: TOML parse error at line 10, column 13
   |
10 | options = { CMAKE_BUILD_TYPE = "Debug" }
   |             ^^^^^^^^^^^^^^^^
`CMAKE_BUILD_TYPE` is set by fracht and cannot be an option
  the build type is always Release, and the flags of the profile say how to compile; use [profile.dev] or [profile.release]
```

The settings that keep a build hermetic, described below, are defaults that an option can change.

The exported flags are the `exports.flags` of every package the CMake package depends on, directly or not, deepest first, followed by its own. The exported link flags are the `exports.link-flags` of the package and of everything it depends on, in link order. They are in the toolchain file and not in the targets that `find_package` provides, so they apply to every target of the project. CMake removes repeated flags from a target's options and would break pairs such as `-include config.h`; the strings of the toolchain file reach the compiler as written. Each entry stays one argument, as in a native build: fracht quotes an entry that has spaces, quotes or other characters a shell would read, and writes a `$` of a compile flag so that Make and Ninja pass it on. The same holds for the profile's lists, for [`${package-dir}`]({{< relref "reference/manifest.md#placeholders" >}}) in a directory whose name has a space, and for the defines, include directories and libraries of the package files that `find_package` reads, where a `;` stays part of its entry.

The `[build]` keys `sources`, `include-dirs`, `private-include-dirs`, `defines`, `flags` and `link-flags` have no effect on a CMake build and are an error. Set CMake options in `[build.cmake]` instead, and put what the users of the package need into `[exports]`.

The build does not download anything at configure time. A project that uses `FetchContent` needs its dependencies provided as fracht dependencies.

CMake builds are hermetic. Packages, libraries and headers are searched only among the recipe's dependencies, not on the machine. `CMAKE_PREFIX_PATH` and `CMAKE_FIND_ROOT_PATH` are the install prefixes of the dependencies, and the `CMAKE_FIND_ROOT_PATH_MODE_*` settings are `ONLY`. Package registries of CMake are off. A recipe can relax this through `options`:

```toml
[build.cmake]
options = { CMAKE_FIND_ROOT_PATH_MODE_LIBRARY = "BOTH" }
```

### Finding dependencies from CMake

A dependency that CMake built is found through its installed package files. Its target names are those the upstream project defines, which may differ from `<name>::<name>`.

A dependency that fracht built, native or recipe, has a package file that fracht writes. `find_package(<name>)` provides:

- the imported target `<name>::<name>`, with the include directories, defines, libraries and `system-libs` of the package and its dependencies. Their exported flags and link flags are in the toolchain file instead;
- the variables `<name>_INCLUDE_DIRS` and `<name>_LIBRARIES`.

```cmake
find_package(base REQUIRED)
target_link_libraries(mylib PRIVATE base::base)
```

### System dependencies

A CMake package that has [system dependencies]({{< relref "reference/manifest.md#system-dependencies" >}}), its own or those of its dependencies, gets two more things in the toolchain file. The prefixes of the modules are added to `CMAKE_PREFIX_PATH` and `CMAKE_FIND_ROOT_PATH`: the `prefix` variable of each `.pc` file, or the directory above its `lib/pkgconfig`. `ENV{PKG_CONFIG_PATH}` is set to the directories of the `.pc` files fracht read. So `pkg_check_modules` and `find_package` in the CMake project find the same libraries.

fracht does not add the flags of the system dependencies to the CMake project's own compile lines; the project finds them itself. Packages that depend on the CMake package get the flags as usual.

### The cmake program

fracht looks for `cmake` only when a package in the build needs it. `CMAKE` names another program. `minimum` in `[build.cmake]` makes fracht check the version first. Without `minimum`, fracht takes it from the first `cmake_minimum_required(VERSION <min>[...<max>] …)` call of the top-level `CMakeLists.txt` (the one `source-dir` names): the command in any case, over several lines, comments and quoted text ignored, and `<min>` of `3.15...3.31`. An old CMake would stop with its own message there, for a range even "CMake 3.15...3.31 or higher is required", which does not say what to do. A file that fracht cannot read a plain version from, such as `VERSION ${v}`, changes nothing.

```text
error: package `greet` is built with CMake and needs version 3.20 or newer, but /usr/bin/cmake is 3.10.2
  put a newer cmake first in PATH
```

CMake steps run one at a time. `-j N` sets `CMAKE_BUILD_PARALLEL_LEVEL`, which CMake 3.12 and newer read. fracht shows CMake's output only when the step fails or with `-v`. A CMake package whose source can change, such as a path dependency or a vendored one, is built again when any file in its source directory changes.

## Limits

- A CMake build runs the upstream project's own code with your permissions; see [What a dependency can run]({{< relref "guide/dependencies.md#what-a-dependency-can-run" >}}).
- Patches apply strictly, without fuzz, and cannot rename files or change binary files; see [Patches](#patches). Archives are tar or zip, in the formats under [`[source]`](#source).
- Only static libraries are used, unless [`[libraries]`]({{< relref "reference/manifest.md#libraries" >}}) of the root package makes the package shared; then only shared ones.
- Without `pkg-config`, the names in `exports.libs` must match the installed libraries. fracht does not discover them; a project that installs no `.pc` files has them listed by hand.
- fracht does not control a CMake project's tests and options beyond the table above. Switch them off with `options`.

See [Limitations]({{< relref "reference/limitations.md" >}}).
