---
title: Compiler and standard
weight: 30
summary: How fracht finds the compiler and applies cxx-std.
---
This page covers how fracht finds the compiler, archiver and C compiler, how `cxx-std` is applied, and what `fracht doctor` reports.

## Finding the compiler

fracht uses the first match:

1. `CXX`, if set and not empty. A name is searched in `PATH`; a path is used as it is. A `CXX` that does not exist is an error.
2. The first of `c++`, `g++` and `clang++` in `PATH`.

As in make, `CXX` and `CC` may hold a command with arguments, such as `ccache g++` or `clang++ -stdlib=libc++`. If the whole value names a program, as a path with spaces in it may, it is that program. Otherwise the value is split at whitespace: the first word is the program, and the others are arguments that come before everything fracht adds. They are part of every compile and link command, of the commands that identify the compiler, of `compile_commands.json`, and of the compiler's identity, so changing them rebuilds everything; CMake receives them as part of `CMAKE_CXX_COMPILER` and `CMAKE_C_COMPILER`. Quoting is not understood: an argument cannot contain a space.

The C compiler for `.c` files comes from `CC`. Otherwise it is the sibling of the C++ driver (`g++` gives `gcc`, `clang++-18` gives `clang-18`, and a cross prefix is kept), else `cc`, `gcc` or `clang` in `PATH`. With a launcher such as `CXX="ccache g++"`, the same launcher runs the sibling, `ccache gcc`; other arguments of `CXX` do not carry over to the C compiler. The archiver comes from `AR`. Otherwise it is the one that belongs to the compiler: for a Clang that is not Apple's, `llvm-ar` next to it (`clang++-18` gives `llvm-ar-18`, then `llvm-ar`); for a cross GCC such as `arm-linux-gnueabihf-g++`, `arm-linux-gnueabihf-ar` and then `arm-linux-gnueabihf-gcc-ar` next to it. With a launcher, the compiler is the program it launches, looked for in `PATH` if it has no directory. Then comes `ar` next to the compiler, then `<prefix>ar` and `ar` in `PATH`. Apple Clang and a GCC without a prefix, such as the system's, get `ar` next to them as before. `fracht doctor` shows the archiver it found.

fracht recognizes GCC, Clang and Apple Clang. Any other program is rejected as not behaving like a C++ compiler. It finds the supported standards by asking the compiler which `-std=` flags it accepts.

fracht also asks the compiler for its target with `-dumpmachine`, such as `x86_64-pc-linux-gnu` or `arm64-apple-darwin25.1.0`. The operating system and processor in it, together with the kind of compiler (`gcc`, or `clang` for Clang and Apple Clang), decide which [`[target.'cfg(…)']` tables]({{< relref "reference/manifest.md#target" >}}) of the package and its dependencies apply. The target is that of the compiler, not of the machine fracht runs on.

## cxx-std

`cxx-std` in `[package]` is the oldest C++ standard the package compiles with. Valid values are `"98"`, `"11"`, `"14"`, `"17"`, `"20"`, `"23"` and `"26"`. fracht compiles the package and every dependency with `-std=c++<N>`.

If the compiler does not accept the standard, fracht stops:

```text
error: GCC 4.4.7 (/usr/bin/g++) does not support C++17, which this package requires
  the newest standard it accepts is C++11, and that only partially
  set CXX to a newer compiler or lower `cxx-std` in the manifest
```

## Draft standards

A compiler released before a standard was final knows it only under a draft name. GCC 4.4 to 4.6 accept `-std=c++0x` but not `-std=c++11`. fracht tries the final name first, then the draft names `c++0x`, `c++1y`, `c++1z`, `c++2a`, `c++2b` and `c++2c`. If only the draft name works, the build goes ahead with a warning:

```text
warning: GCC 4.4.7 knows C++11 only as a draft (-std=c++0x); parts of the standard may be missing
  a dependency written for the finished standard may not compile; an older release of it can be chosen with a range such as "~1.8"
```

## Dependencies and the standard

Each version of a dependency has its own `cxx-std`. When your package is set to C++14, versions that need C++17 are passed over, and an older version is used if the requirement allows it. If none is left, the error names the version and the standard it needs. The built-in googletest follows the same rule; see [Testing]({{< relref "guide/testing.md" >}}).

## Linking

`[profile.dev]` and `[profile.release]` have a `link` key: `dynamic` (default), `static-runtime` or `static`. See [the manifest]({{< relref "reference/manifest.md" >}}).

## doctor

```console
$ fracht doctor
fracht 0.1.0
  platform  aarch64 macos
  home      /home/you/.fracht

Compiler
  c++        /usr/bin/c++
  identity   Apple Clang 21.0.0
  target     arm64-apple-darwin27.2.0
  cfg        os = "macos", arch = "aarch64", compiler = "clang", unix
  standards  C++98, C++11, C++14, C++17, C++20, C++23, C++26
  cc         /usr/bin/cc
  ar         /usr/bin/ar

Tools
  clang-format              23.1.4  /opt/homebrew/bin/clang-format
  clang-tidy                not found; `fracht tidy` needs it
  clang-apply-replacements  not found; `fracht tidy --fix` needs it
  cmake                     4.4.4   /opt/homebrew/bin/cmake
  git                       2.54.0  /usr/bin/git

Package
  name     hello
  version  0.1.0
  cxx-std  C++17, supported by Apple Clang 21.0.0
```

Inside a package, `fracht doctor` also reports the package, whether the compiler supports its `cxx-std`, and whether the tools meet the `[tools]` requirements. It exits with 1 if there is a problem: no compiler, an unsupported standard, an unreadable manifest, or a tool that does not satisfy a `[tools]` requirement. A tool that is merely missing is not a problem.

The `cfg` line shows what the conditions of `[target.'cfg(…)']` tables are evaluated against: `os`, `arch` and `compiler`, and `unix` or `windows` where one of them holds. A part of the target that fracht does not know is shown as `os unknown` or `arch unknown`.

`fracht doctor` also prints hints:

- With a GCC outside `/usr/bin`, the `--query-driver` argument clangd needs.
- With a target whose system or processor fracht does not recognize, that conditions on it in `[target.'cfg(…)']` tables never hold and only their negations do.
- On Linux kernels older than 3.17 with fewer than 200 bits of entropy, a warning that HTTPS downloads can block. See [Old systems]({{< relref "reference/old-systems.md" >}}).
