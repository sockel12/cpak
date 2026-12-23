---
title: Package layout
weight: 20
summary: The fixed layout and the include rule.
---
A package has a fixed layout. There is no list of source files in `Fracht.toml`; fracht builds what is there, except for the files that `exclude` in `[build]` leaves out. Programs outside `src/` and further test programs are named with `[[bin]]` and `[[test]]`.

| Path | Role |
|---|---|
| `include/` | Public headers. Packages that depend on this one get the directory on their include path. |
| `src/` | Library sources and private headers. |
| `src/main.cpp` | Makes the package a program. `main.cc`, `main.cxx`, `main.c++`, `main.C`, `main.CPP` and, for a program in C, `main.c` also work. |
| `src/bin/` | Further programs, one per file or directory. |
| `tests/` | Test sources and their helpers. Built only by `fracht test`. Test sources find headers here with quotes. |

All three directories must exist. `fracht new` and `fracht init` create them.

Sources end in `.cpp`, `.cc`, `.cxx`, `.c++`, `.C` or `.CPP`, which are compiled as C++ with the standard of `cxx-std`, or in `.c`, which is compiled as C with the standard of `c-std`. A package needs the key of each language it has sources in; see [the manifest]({{< relref "reference/manifest.md#package" >}}). The case counts, as for GCC: `.C` is C++, `.c` is C, and `.Cpp` is no source. New files are found on the next build, and the manifest does not change when you add, rename or remove one. Names that start with `.` are skipped, and so are symbolic links that lead nowhere, out of the package, back into a directory they are in, or to a directory that another link already led to. A directory and one link to it are both read, so the files below it count twice; of two links to one directory, the first by name counts.

A link that leads out of a package of yours, the package itself, a member of its workspace or a path dependency, is named in a note by the commands that compile or check sources, such as `build`, `test`, `compdb` and `tidy`; `fracht fmt` warns about it in words of its own:

```text
note: `src/common` of package `app` is a symbolic link that leads out of the package and is not followed; the files behind it are not compiled
  move them into the package, or make them a package of their own that `app` uses with `{ path = "…" }`
```

Share such code as a package of its own, used with `{ path = "…" }` from each package that needs it.

## What is built

- Everything in `src/` except `src/main.*` and `src/bin/` goes into the static library `build/dev/lib/lib<name>.a`.
- `src/main.cpp` is compiled separately and linked with the library into `build/dev/bin/<name>`. Two main sources, such as `src/main.c` next to `src/main.cpp`, or `src/main.c` next to `src/main.C` on a file system that tells case apart, are an error that names both; `exclude` can leave one out.
- A program whose sources and libraries, those of its dependencies included, are all C is linked with the C compiler, without the C++ runtime. Any C++ source, or a dependency that CMake builds, makes the C++ compiler link it.
- A `main.cpp` in a subdirectory of `src/` other than `src/bin/` is ordinary library code.
- Everything in `tests/` is linked with the library and the dependencies, including `[dev-dependencies]`, into `build/dev/bin/<name>-tests`. They are compiled with the macro `FRACHT_BIN_<NAME>` for each program of the package, which holds the program's path; see [Testing]({{< relref "guide/testing.md#testing-a-program-of-the-package" >}}).
- A package with headers only has no library. A package with programs only has none either.

## Programs

A package can have several programs. The common cases need no entry in `Fracht.toml`:

```text
app/
├── Fracht.toml
├── include/app/app.hpp
├── src/
│   ├── app.cpp              library
│   ├── main.cpp             program app
│   └── bin/
│       ├── zip.cpp          program zip
│       └── pack/            program pack
│           ├── main.cpp
│           ├── util.hpp
│           └── util.cpp
└── tests/
    └── app_test.cpp         test program app-tests
```

- `src/main.cpp` makes the program named after the package.
- `src/bin/<name>.cpp` makes the program `<name>` from one file, as do `.cc`, `.cxx` and `.c`.
- `src/bin/<name>/` makes the program `<name>` from every source below it. One of them has `main`.
- File and directory names in `src/bin/` follow the rules of package names. `src/bin/x.cpp` and `src/bin/x/` together are an error, as is a program with the name of another.

Every program is linked with the package's library and its `[dependencies]` into `build/dev/bin/<name>`. A program's sources are compiled like those of `src/`, so `src/bin/pack/main.cpp` can include `"util.hpp"` from its own directory and `"app/app.hpp"` from `include/`.

Programs whose sources lie outside `src/`, such as in `tools/`, and further test programs are declared with [`[[bin]]` and `[[test]]`]({{< relref "reference/manifest.md#bin-and-test" >}}):

```toml
[[bin]]
name = "pe_pack"
sources = ["tools/pack/**"]

[[test]]
name = "long"
sources = ["tests/long/**"]
```

fracht looks for the files of a `[[bin]]` only in the directory its pattern names before the first `*`, here `tools/pack/`. A pattern such as `"*.cpp"` makes it look through the whole package, except `build/`, `vendor/` and the directories of the layout.

`fracht build` builds the library and every program. `fracht run --bin <name>` runs one; with only one program, `fracht run` runs it. `fracht test` builds and runs every test program. Only the package you build gets its programs built: the programs of dependencies are not compiled.

## Leaving files out

Files that belong to the package but must not be compiled, such as the sources of another platform or old code kept for reference, can stay where they are. `exclude` in `[build]` names them, as paths or patterns relative to the package root:

```toml
[build]
exclude = ["src/legacy/**", "tests/slow_test.cpp"]
```

The package keeps the fixed layout. Excluded files are not compiled and not checked, but `fracht fmt` formats them and `fracht package` includes them. Each entry must match a file that would otherwise be compiled. See [the manifest]({{< relref "reference/manifest.md#leaving-files-out" >}}).

Sources for one system only stay in `src/` too. A [target table]({{< relref "reference/manifest.md#target" >}}) leaves them out on the other systems:

```toml
[target.'cfg(windows)'.build]
exclude = ["src/os_posix.cpp"]

[target.'cfg(not(windows))'.build]
exclude = ["src/os_win32.cpp"]
```

## Include rule

Include the package's own headers with quotes. Include the headers of dependencies with angle brackets.

```cpp
#include "hello/hello.hpp"   // own header
#include <fmt/core.h>        // header of a dependency
```

fracht puts `include/` and `src/`, and for test sources also `tests/`, on the include path for quoted includes only, and the headers of dependencies as system headers. An own header in angle brackets is an error, reported before compiling:

```text
error: headers of the package itself must be included with quotes
  src/main.cpp:1: write #include "hello/hello.hpp" instead of <hello/hello.hpp>
```

The check skips comments and `#if 0` blocks, but does no other preprocessing: an include under `#ifdef` counts whether or not the macro is defined.

Name an own header after a path no system or dependency header has, which `include/<package>/` makes sure of. A header such as `include/string.h` takes the name of the system's `<string.h>`, and `include/config.h` may take that of a dependency's. `#include <string.h>` then counts as an own header in angle brackets, and the package cannot reach the other header at all.

The headers in `include/`, the sources in `src/` and the sources of every `[[bin]]` are checked by every command that builds the package. The sources in `tests/` are checked by the commands that compile them: `fracht test` and `fracht tidy`. `fracht package` and `fracht publish` check them as well.

## Warnings

The package's own sources are compiled with `-Wall -Wextra`, and so are those of another member of its [workspace]({{< relref "reference/workspaces.md#members-that-use-each-other" >}}) that it uses. Dependencies are compiled with `-w`, and so is a [recipe]({{< relref "reference/recipes.md" >}}) that you build in its own directory, because its code is someone else's.

## Other layouts

Packages that wrap someone else's code do not follow this layout. See [Recipes]({{< relref "reference/recipes.md" >}}).
