---
title: Package layout
weight: 20
summary: The fixed layout and the include rule.
---
A package has a fixed layout. There is no list of source files in `Fracht.toml`; fracht builds what is there, except for the files that `exclude` in `[build]` leaves out.

| Path | Role |
|---|---|
| `include/` | Public headers. Packages that depend on this one get the directory on their include path. |
| `src/` | Library sources and private headers. |
| `src/main.cpp` | Makes the package a program. `main.cc` and `main.cxx` also work. |
| `tests/` | Test sources. Built only by `fracht test`. |

All three directories must exist. `fracht new` and `fracht init` create them.

Sources end in `.cpp`, `.cc`, `.cxx` or `.c`. New files are found on the next build, and the manifest does not change when you add, rename or remove one.

## What is built

- Everything in `src/` except `src/main.*` goes into the static library `build/dev/lib/lib<name>.a`.
- `src/main.cpp` is compiled separately and linked with the library into `build/dev/bin/<name>`.
- A `main.cpp` in a subdirectory of `src/` is ordinary library code.
- Everything in `tests/` is linked with the library and the dependencies, including `[dev-dependencies]`, into `build/dev/bin/<name>-tests`.
- A package with headers only has no library.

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

fracht puts `include/` and `src/` on the include path for quoted includes only, and the headers of dependencies as system headers. An own header in angle brackets is an error, reported before compiling:

```text
error: headers of the package itself must be included with quotes
  src/main.cpp:1: write #include "hello/hello.hpp" instead of <hello/hello.hpp>
```

The headers in `include/` and the sources in `src/` are checked by every command that builds the package. The sources in `tests/` are checked by the commands that compile them: `fracht test` and `fracht tidy`. `fracht package` and `fracht publish` check them as well.

## Warnings

The package's own sources are compiled with `-Wall -Wextra`. Dependencies are compiled with `-w`.

## Other layouts

Packages that wrap someone else's code do not follow this layout. See [Recipes]({{< relref "reference/recipes.md" >}}).
