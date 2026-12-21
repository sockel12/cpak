# First steps

> Create, build, run and test a package.

This page creates a package, builds it, runs it and runs its test.

## Create a package

```console
$ fracht new hello
     Created application `hello` in /home/you/hello
$ cd hello
```

The package contains a library, a program and a test:

```text
hello/
├── .clang-format
├── .clang-tidy
├── .gitignore
├── Fracht.toml
├── include/hello/hello.hpp
├── src/hello.cpp
├── src/main.cpp
└── tests/hello_test.cpp
```

`Fracht.toml` describes the package:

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

## Build

```console
$ fracht build
   Compiling hello src/main.cpp
   Compiling hello src/hello.cpp
   Archiving libhello.a
     Linking hello
    Finished dev profile
```

fracht compiles every source file in `src/`, archives the library and links the program. A second `fracht build` compiles nothing. Output goes to `build/`.

## Run

```console
$ fracht run
     Running build/dev/bin/hello
Hello from hello!
```

`fracht run` builds first if needed. Arguments after `--` go to the program.

## Test

```console
$ fracht test
   Compiling googletest googlemock/src/gmock-all.cc
   ...
   Compiling hello tests/hello_test.cpp
     Linking hello-tests
    Finished dev profile
     Running build/dev/bin/hello-tests
Running main() from gmock_main.cc
[==========] Running 1 test from 1 test suite.
...
[  PASSED  ] 1 test.
```

The first `fracht test` compiles googletest into `build/`, like every dependency. Later builds of the package reuse it until `fracht clean`.

## Next

- [Creating a package](https://sockel12.github.io/fracht/guide/creating-a-package.md) covers the options of `fracht new` and `fracht init`.
- [Dependencies](https://sockel12.github.io/fracht/guide/dependencies.md) shows how to add libraries.
- [Commands](https://sockel12.github.io/fracht/commands/index.md) lists every command.
