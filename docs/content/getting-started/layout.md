---
title: Package layout
weight: 30
---
A native package has a fixed layout. There is no list of source files in
`Cpak.toml`.

| Path | Role |
|---|---|
| `include/` | Public headers. Dependents get this directory on their include path. |
| `src/` | Sources of the library, and private headers. |
| `src/main.cpp` | Makes the package an executable. Also `main.cc` or `main.cxx`. |
| `tests/` | Test sources. Built only by `cpak test`. |

All three directories must exist; `cpak new` and `cpak init` create them.
Sources have the extension `.cpp`, `.cc`, `.cxx` or `.c`. Everything in `src/`
except `src/main.*` goes into the package's static library
(`build/dev/lib/lib<name>.a`); `src/main.cpp` is compiled separately and linked
with that library. A `main.cpp` in a subdirectory of `src/` is ordinary library
code. A package with headers only has no library.

New files are found on the next build. Nothing in `Cpak.toml` changes when
you add, rename or remove a file.

Packages that wrap someone else's code (recipes) are exempt from this layout;
see [Recipes]({{< relref "guide/recipes.md" >}}).

## Include rule

A package includes its own headers with quotes and the headers of
dependencies with angle brackets. cpak puts the package's own `include/` and
`src/` on the path with `-iquote`, which only applies to `#include "..."`, and
puts dependency headers on the path with `-isystem`, which also silences their
warnings.

```cpp
#include "hello/hello.hpp"   // own header
#include <fmt/core.h>        // header of a dependency
```

If your code writes an own header with angle brackets, cpak stops before
compiling and says what to write:

```
error: headers of the package itself must be included with quotes
  src/main.cpp:1: write #include "hello/hello.hpp" instead of <hello/hello.hpp>
```

## Warnings

The package's own sources are compiled with `-Wall -Wextra`. Sources of
dependencies are compiled with `-w`, because warnings in someone else's code
are not yours to fix.
