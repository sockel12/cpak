---
title: First project
weight: 20
---
## Create

```
$ cpak new hello
     Created application `hello` in /home/you/hello
```

`cpak new <path>` creates the directory. The package name is the directory
name unless `--name` is given; the name rules are on the
[Cpak.toml page]({{< relref "reference/manifest.md" >}}). `--lib` creates a
library without `src/main.cpp`. `--cxx-std 11` picks the C++ standard.
Without it cpak uses 17, or the newest standard the compiler knows if that is
older than 17, and says so.

`--license` sets the licence named in the manifest, for example
`--license "MIT OR Apache-2.0"`, or `--license LicenseRef-Proprietary` for
code that is not open. Without it the manifest says `MIT`. Change or remove
that line if it does not fit your project; cpak writes no licence file.

`cpak init [path]` does the same in an existing directory (default `.`) and
only adds the files that are missing:

```
$ cpak init
     Created application `ex`; added .clang-format, .clang-tidy, .gitignore, Cpak.toml, ...
$ cpak init
note: `ex` already has every file of the template; nothing was changed
```

## What is generated

```
hello/
├── .clang-format
├── .clang-tidy
├── .gitignore            (contains /build)
├── Cpak.toml
├── include/hello/hello.hpp
├── src/hello.cpp
├── src/main.cpp          (not with --lib)
└── tests/hello_test.cpp
```

`Cpak.toml`:

```toml
[package]
name = "hello"
version = "0.1.0"
cxx-std = "17"
license = "MIT"

[dependencies]

[dev-dependencies]
googletest = "1"
```

`include/hello/hello.hpp` and `src/hello.cpp` define `hello::greeting()`,
`src/main.cpp` prints it, and `tests/hello_test.cpp` is a googletest test. You
can change all of it, or use your own [template]({{< relref "guide/templates.md" >}}).

## Build, run, test

```
$ cpak build
   Compiling hello src/main.cpp
   Compiling hello src/hello.cpp
   Archiving libhello.a
     Linking hello
    Finished dev profile in 0.57s
$ cpak run
    Finished dev profile in 0.01s
     Running build/dev/bin/hello
Hello from hello!
$ cpak test
   Compiling googletest googlemock/src/gmock-all.cc
   ...
   Compiling hello tests/hello_test.cpp
     Linking hello-tests
    Finished dev profile in 2.54s
     Running build/dev/bin/hello-tests
Running main() from gmock_main.cc
[==========] Running 1 test from 1 test suite.
...
[  PASSED  ] 1 test.
```

- `cpak build` compiles the package and its dependencies. `--release`
  builds with optimisation into `build/release`; `-j N` sets the number of
  parallel jobs; `--dry-run` prints the commands instead of running them.
- `cpak run [-- args]` builds and runs `build/dev/bin/<name>`. The exit code
  of the program is the exit code of `cpak run`. A package without
  `src/main.cpp` has no program, and the command says so.
- `cpak test [FILTER] [-- args]` builds and runs `build/dev/bin/<name>-tests`.
  See [Testing]({{< relref "guide/testing.md" >}}).
- `cpak clean` removes the `build/` directory of the package.

Every command accepts `-C <dir>` to run as if started in that directory and
`-v` to print the commands that are run. cpak looks for `Cpak.toml` in the
current directory and its parents.

The first `cpak test` compiles googletest; it is cached, so later builds and
other projects reuse it.
