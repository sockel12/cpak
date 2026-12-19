---
title: Compiler and standard
weight: 20
---
## cxx-std

`cxx-std` in `[package]` is the oldest C++ standard the package compiles
with. Valid values are `"98"`, `"11"`, `"14"`, `"17"`, `"20"`, `"23"`, `"26"`
(`"03"` is read as `"98"`). cpak compiles the whole package, and every
dependency, with that standard: `-std=c++17` and so on.

If the compiler does not accept the standard, cpak stops:

```
error: GCC 4.4.7 (/usr/bin/g++) does not support C++17, which this package requires
  the newest standard it accepts is C++11, and that only partially
  set CXX to a newer compiler or lower `cxx-std` in the manifest
```

## Draft standards

Compilers released before a standard was final know it only under a draft
name: GCC 4.4.7 accepts `-std=c++0x` but not `-std=c++11`. cpak tries the
final name first and then the draft name (`c++0x`, `c++1y`, `c++1z`, `c++2a`,
`c++2b`, `c++2c`). If only the draft name works, the build goes ahead with a
warning:

```
warning: GCC 4.4.7 knows C++11 only as a draft (-std=c++0x); parts of the standard may be missing
  a dependency written for the finished standard may not compile; an older release of it can be chosen with a range such as "~1.8"
```

## Dependencies and the standard

A dependency version has its own `cxx-std`, the oldest standard it needs. When
your package is set to C++14, versions that need C++17 are passed over and an
older version is used if the requirement allows it. If none is left, the
error says which version needs which standard.
[Dependencies]({{< relref "guide/dependencies.md" >}}) shows the message.
The built-in googletest relies on this
([Testing]({{< relref "guide/testing.md" >}})).

## How the compiler is found

1. `CXX`, if set and not empty: a name searched in `PATH`, or a path. If it
   does not exist, cpak stops with "CXX is set to `...`, which does not
   exist".
2. Otherwise the first of `c++`, `g++`, `clang++` found in `PATH`.

The C compiler for `.c` files comes from `CC`, else the sibling of the C++
driver (`g++` gives `gcc`, `clang++-18` gives `clang-18`, a cross prefix is
kept), else `cc`, `gcc` or `clang` in `PATH`. The archiver comes from `AR`,
else `ar` next to the compiler, else `ar` in `PATH`.

cpak identifies the compiler by letting it preprocess a small probe, not by
parsing `--version`. It recognises GCC, Clang and Apple Clang. Anything else
is rejected as "does not behave like a C++ compiler". It finds the supported
standards by asking the compiler whether it accepts each `-std=` flag.

## Linking

`[profile.dev]` and `[profile.release]` have a `link` key:
`dynamic` (default), `static-runtime` (adds `-static-libstdc++
-static-libgcc`) or `static` (adds `-static`; reliable only with musl).
See [Cpak.toml]({{< relref "reference/manifest.md" >}}).

## doctor

`cpak doctor` shows what cpak found, and fails (exit code 1) if something keeps
it from working:

```
$ cpak doctor
cpak 0.1.0
  platform  aarch64 macos
  home      /home/you/.cpak

Compiler
  c++        /usr/bin/c++
  identity   Apple Clang 21.0.0
  target     arm64-apple-darwin27.2.0
  standards  C++98, C++11, C++14, C++17, C++20, C++23, C++26
  cc         /usr/bin/cc
  ar         /usr/bin/ar

Tools
  clang-format              23.1.4  /opt/homebrew/bin/clang-format
  clang-tidy                23.1.7  /opt/homebrew/opt/llvm/bin/clang-tidy
  clang-apply-replacements  not found; `cpak tidy --fix` needs it
  cmake                     4.4.4   /opt/homebrew/bin/cmake
  git                       2.54.0  /usr/bin/git

Package
  name     hello
  version  0.1.0
  cxx-std  C++17, supported by Apple Clang 21.0.0
```

Inside a package directory it also shows the package, whether the compiler
supports its `cxx-std`, and whether the tools satisfy the `[tools]`
requirements. A tool that is merely missing is not a problem; a missing
compiler, an unsupported standard, an unreadable manifest or a tool that does
not satisfy a `[tools]` requirement is. `doctor` also prints hints:

- On Linux kernels older than 3.17 with fewer than 200 bits of entropy it
  warns that HTTPS downloads can block ([CentOS 6]({{< relref "old-systems/centos6.md" >}})).
- With a GCC outside `/usr/bin` it prints the `--query-driver` argument that
  clangd needs ([Editor integration]({{< relref "guide/editor.md" >}})).
