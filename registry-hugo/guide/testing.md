# Testing

> fracht test and the built-in googletest.

This page covers writing and running tests with the built-in googletest.

```console
$ fracht test
$ fracht test Greeting
$ fracht test 'Greeting.*'
$ fracht test -- --gtest_repeat=10
```

`fracht test` builds every source in `tests/` into one program, `build/dev/bin/<name>-tests`, links it with the package's library and its dependencies including `[dev-dependencies]`, and runs it. The exit code is that of the test program.

## Several test programs

Tests that are slow, or that need to be run apart, can get a test program of their own with `[[test]]`:

```toml
[[test]]
name = "long"
sources = ["tests/long/**"]
```

The files it names leave the default test program and form `build/dev/bin/<name>-long-tests`. `fracht test` runs every test program, the default one first, and fails after all of them have run if one failed. `fracht test --test long` runs only that one; `fracht test --test <name>` with the package's name runs only the default one. See [`fracht test`](https://sockel12.github.io/fracht/commands/fracht-test.md).

## Writing tests

New packages list `googletest = "1"` under `[dev-dependencies]`. googletest is part of fracht, so it needs no registry and no network.

```cpp
#include "hello/hello.hpp"

#include <gtest/gtest.h>

TEST(Greeting, NamesThePackage) {
    EXPECT_EQ("Hello from hello!", hello::greeting());
}
```

Include the package's own headers with quotes and `<gtest/gtest.h>` with angle brackets. Tests need no `main`; the googletest library provides `gmock_main`.

## Helpers and test data

Test sources find headers in `tests/` with quotes, after `include/` and `src/`. Helpers shared by several tests go there, such as `tests/support/temp_dir.hpp`:

```cpp
#include "support/temp_dir.hpp"
```

A header in `tests/` is not compiled on its own and not seen by the library, the programs or packages that depend on this one. This holds for every test program, including those of `[[test]]`.

`[build.test]` sets macros and flags for the test sources only. With the [placeholder](https://sockel12.github.io/fracht/reference/manifest.md#placeholders) `${package-dir}`, a test knows where its data lies, wherever the package is and from whatever directory the test program is started:

```toml
[build.test]
defines = ["APP_TEST_DATA=\"${package-dir}/tests/data\""]
flags = ["-Wno-unused-parameter"]
```

```cpp
std::ifstream in(std::string(APP_TEST_DATA) + "/greeting.txt");
```

A change in `[build.test]` compiles the tests again, not the library. See [`[build.test]`](https://sockel12.github.io/fracht/reference/manifest.md#buildtest).

## Filters

| Argument | Runs |
|---|---|
| `Greeting` | Tests whose name contains `Greeting`. fracht passes `--gtest_filter=*Greeting*`. |
| `'Greeting.*'` | A googletest filter. A filter containing `*`, `?`, `:` or `-` is passed as given. |
| `-- <args>` | Everything after `--` goes to every test program that runs. |

The filter becomes `--gtest_filter` only when `googletest` is one of the package's `[dependencies]` or `[dev-dependencies]`. With another test framework, such as Catch2 from a registry, fracht passes the filter unchanged as the first argument of the test program, so it works as that framework's test spec: `fracht test '[parse]'` runs the Catch2 tests tagged `[parse]`.

`--release` builds and runs the tests with the release profile. If `tests/` contains no source file, `fracht test` says so.

## Versions of googletest

fracht contains four versions of googletest and uses the newest one your package's `cxx-std` allows:

| `cxx-std` | googletest |
|---|---|
| `98` | 1.8.1 |
| `11` | 1.12.1 |
| `14` | 1.16.0 |
| `17` or newer | 1.18.0 |

On a compiler that knows C++11 only as a draft (GCC 4.4 to 4.6, `-std=c++0x`), 1.12.1 does not compile. Pin the older release:

```toml
[dev-dependencies]
googletest = "~1.8"
```

The tilde matters: `"1.8"` means `^1.8` and still selects 1.12.1. See [Old systems](https://sockel12.github.io/fracht/reference/old-systems.md).

googletest is compiled in the package's `build/` directory, once per profile. Its source is unpacked once into `~/.fracht` and shared by all packages.

## See also

- [`fracht test`](https://sockel12.github.io/fracht/commands/fracht-test.md)
- [Compiler and standard](https://sockel12.github.io/fracht/reference/compiler-and-standard.md)
