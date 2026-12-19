---
title: Testing
weight: 30
---
`cpak test` builds every file in `tests/` into one executable,
`build/dev/bin/<name>-tests`, links it with the package's library and its
dependencies including `[dev-dependencies]`, and runs it. The exit code is
the exit code of the test program.

New projects have `googletest = "1"` under `[dev-dependencies]`. googletest is
built into the cpak executable, so it needs no registry and no network.

```
$ cpak test
...
     Running build/dev/bin/hello-tests
Running main() from gmock_main.cc
[==========] Running 1 test from 1 test suite.
[ RUN      ] Greeting.NamesThePackage
[       OK ] Greeting.NamesThePackage (0 ms)
[  PASSED  ] 1 test.
```

Tests use `#include <gtest/gtest.h>` (angle brackets, because googletest is a
dependency) and need no `main`: the library comes with `gmock_main`.

## Which googletest

cpak contains four googletest versions and picks the newest one that the
package's `cxx-std` allows, with the rules for every dependency
([Compiler and standard]({{< relref "guide/compiler.md" >}})):

| `cxx-std` | googletest |
|---|---|
| 98 | 1.8.1 |
| 11 | 1.12.1 |
| 14 | 1.16.0 |
| 17 or newer | 1.18.0 |

With a draft-standard compiler such as GCC 4.4.7 (`-std=c++0x`), the choice
matters. With `cxx-std = "98"` it gets googletest 1.8.1, which works. With
`cxx-std = "11"` the resolver picks 1.12.1 because the project's standard
allows it, and 1.12.1 does not compile with that compiler. Pin the older
release:

```toml
[dev-dependencies]
googletest = "~1.8"
```

`"1.8"` alone means `^1.8` and would still select 1.12.1; the tilde is
needed. The embedded 1.8.1 exports the define `GTEST_LANG_CXX11=0`, because
it would otherwise take a draft `-std=c++0x` for full C++11 and fail to
compile.

googletest is compiled once per compiler, standard and profile and kept in
`~/.cpak/built/`; all projects share it
([Build output and caches]({{< relref "guide/build-output.md" >}})). It is linked
statically into the test executable. It is compiled with `-w`.

## Filtering

```
$ cpak test Greeting            # runs every test whose name contains "Greeting"
$ cpak test 'Greeting.*'        # googletest filter syntax is passed on unchanged
$ cpak test -- --gtest_repeat=10
```

A plain word becomes `--gtest_filter=*word*`. A filter containing `*`, `?`, `:`
or `-` is passed as given. Everything after `--` goes to the test program.
`--release` builds and runs the tests with the release profile.

If `tests/` has no source file, `cpak test` says the package has no tests and
what to add.
