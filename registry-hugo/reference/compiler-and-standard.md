# Compiler and standard

> How fracht finds the compiler and applies cxx-std and c-std.

This page covers how fracht finds the compiler, archiver and C compiler, how `cxx-std` and `c-std` are applied, and what `fracht doctor` reports.

## Finding the compiler

fracht uses the first match:

1. `CXX`, if set and not empty. A name is searched in `PATH`; a path is used as it is. A `CXX` that does not exist is an error.
2. The first of `c++`, `g++` and `clang++` in `PATH`; with [`--target`](https://sockel12.github.io/fracht/reference/compiler-and-standard.md#cross-compiling), the first of `<triple>-g++`, `<triple>-c++` and `<triple>-clang++`.

As in make, `CXX` and `CC` may hold a command with arguments, such as `ccache g++` or `clang++ -stdlib=libc++`. If the whole value names a program, as a path with spaces in it may, it is that program. Otherwise the value is split at whitespace: the first word is the program, and the others are arguments that come before everything fracht adds. They are part of every compile and link command, of the commands that identify the compiler, of `compile_commands.json`, and of the compiler's identity, so changing them rebuilds everything; CMake receives them as part of `CMAKE_CXX_COMPILER` and `CMAKE_C_COMPILER`. Quoting is not understood: an argument cannot contain a space.

The C compiler for `.c` files comes from `CC`. Otherwise it is the sibling of the C++ driver (`g++` gives `gcc`, `clang++-18` gives `clang-18`, and a cross prefix is kept), else `cc`, `gcc` or `clang` in `PATH`; with `--target`, `<triple>-gcc`, `<triple>-cc` or `<triple>-clang` instead. With a launcher such as `CXX="ccache g++"`, the same launcher runs the sibling, `ccache gcc`; other arguments of `CXX` do not carry over to the C compiler. The archiver comes from `AR`. Otherwise it is the one that belongs to the compiler: for a Clang that is not Apple's, `llvm-ar` next to it (`clang++-18` gives `llvm-ar-18`, then `llvm-ar`); for a cross GCC such as `arm-linux-gnueabihf-g++`, `arm-linux-gnueabihf-ar` and then `arm-linux-gnueabihf-gcc-ar` next to it. With a launcher, the compiler is the program it launches, looked for in `PATH` if it has no directory. Then comes `ar` next to the compiler, then `<prefix>ar` and `ar` in `PATH`. Apple Clang and a GCC without a prefix, such as the system's, get `ar` next to them as before. `fracht doctor` shows the archiver it found.

fracht recognizes GCC, Clang and Apple Clang. Any other program is rejected as not behaving like a C++ compiler. It finds the supported standards by asking the compiler which `-std=` flags it accepts: the C++ compiler for `cxx-std`, the C compiler for each `c-std` the build needs.

fracht also asks the compiler for its target with `-dumpmachine`, such as `x86_64-pc-linux-gnu` or `arm64-apple-darwin25.1.0`. The operating system and processor in it, together with the kind of compiler (`gcc`, or `clang` for Clang and Apple Clang), decide which [`[target.'cfg(…)']` tables](https://sockel12.github.io/fracht/reference/manifest.md#target) of the package and its dependencies apply. The target is that of the compiler, not of the machine fracht runs on.

A build that compiles no C++, such as a program in C, needs no C++ compiler. If none is found, the C compiler, found by the same rules as `CC` above, stands in for it: its target decides the `[target]` tables, and its siblings the archiver. If anything of the build is compiled as C++ after all, including a package that CMake builds, the build stops with the error about the missing C++ compiler.

## Cross compiling

`--target <triple>` on `build`, `run`, `test`, `compdb`, `tidy` and `doctor` builds with the compiler for that target instead of the native one:

```console
$ fracht build --release --target aarch64-linux-gnu
```

The C++ compiler is the first of `aarch64-linux-gnu-g++`, `aarch64-linux-gnu-c++` and `aarch64-linux-gnu-clang++` in `PATH`. The C compiler and the archiver follow from it as above. `CXX`, `CC` and `AR` still take precedence, launchers included:

```console
$ CXX="ccache x86_64-linux-musl-g++" fracht build --target x86_64-linux-musl
```

Whichever compiler it is, its `-dumpmachine` must name the processor and operating system of the triple. Spellings differ: `x86_64-linux-musl`, `x86_64-unknown-linux-musl` and `x86_64-alpine-linux-musl` are the same target, and so are `arm64` and `aarch64`. If the triple names a C library, with a last part that starts with `musl` or `gnu` as in `x86_64-linux-musl` or `arm-linux-gnueabihf`, the compiler's triple must name the same one; a Linux compiler whose triple names none, such as `x86_64-redhat-linux`, counts as glibc. A triple without that part, such as `x86_64-linux`, accepts either. The same holds for the C compiler where it stands in for a missing C++ compiler. A compiler for another target is an error:

```text
error: /usr/bin/g++ builds for `x86_64-pc-linux-gnu`, not for the target `aarch64-linux-gnu`
  it reports `x86_64-pc-linux-gnu` for -dumpmachine, whose processor or operating system differs; set CXX to a compiler for `aarch64-linux-gnu`, or unset it to look for aarch64-linux-gnu-g++ in PATH
```

For a compiler of another C library:

```text
error: /usr/bin/g++ builds for `x86_64-pc-linux-gnu`, not for the target `x86_64-linux-musl`
  it reports `x86_64-pc-linux-gnu` for -dumpmachine, which builds for glibc, while `x86_64-linux-musl` names musl; set CXX to a compiler for `x86_64-linux-musl`, or unset it to look for x86_64-linux-musl-g++ in PATH
```

Without a compiler:

```text
error: no C++ compiler for the target `aarch64-linux-gnu` found
  looked for aarch64-linux-gnu-g++, aarch64-linux-gnu-c++ and aarch64-linux-gnu-clang++ in PATH; install a cross compiler for it, put its directory into PATH, or set CXX to name the compiler directly
```

The triple, as written, names the build directory: `build/target/<triple>/<profile>/`; see [Build output](https://sockel12.github.io/fracht/reference/build-output.md). `[target.'cfg(…)']` tables follow the compiler's target as always. The triple may contain letters, digits, `-`, `_` and `.`, and starts with a letter or digit.

`fracht run` and `fracht test` run what they built. If this machine cannot execute it, the error says so:

```text
error: cannot run /home/you/app/build/target/aarch64-linux-gnu/dev/bin/app: Exec format error (os error 8)
  it was built for aarch64-linux-gnu and cannot run on this machine; copy it to a machine of that target and run it there
```

The same note follows a program that the system cannot load because it needs a dynamic loader that is not installed, such as musl's on a glibc system, and, where the system hands an unknown file to `/bin/sh` as macOS does, a program that ends with exit status 126. A machine with an emulator registered for the processor runs the program.

To build programs that run on any Linux, see [Portable binaries](https://sockel12.github.io/fracht/guide/portable-binaries.md).

## cxx-std

`cxx-std` in `[package]` is the oldest C++ standard the package compiles with. Valid values are `"98"`, `"11"`, `"14"`, `"17"`, `"20"`, `"23"` and `"26"`, and `"gnu98"` to `"gnu26"` for the GNU dialect.

The level is the root's, the dialect each package's. The package you build decides the level of the whole build: every package is compiled with its number, such as 20. Each package decides its own dialect: a package with `cxx-std = "gnu17"` has its C++ sources compiled with `-std=gnu++20` in a build at C++20, while the root's sources, with `cxx-std = "20"`, get `-std=c++20`. The root's tests and programs follow the root's dialect; the built-in googletest is strict. A dependency's headers are compiled as part of each source that includes them, in the dialect of the package of that source: a header that needs a GNU extension breaks a dependent that compiles strictly. For choosing versions only the level counts; `gnu17` needs C++17 exactly as `17` does.

A package that compiles a C++ file needs `cxx-std`: a file of its library or programs, or of its tests when it is the package you build. Otherwise it is an error that names the file:

```text
error: package `cjson` has the C++ source tests/cjson_test.cpp, but no C++ standard
  add cxx-std = "17" to [package] in its Fracht.toml, or the oldest standard the code compiles with
```

A package without C++ sources, such as a program in C, needs no `cxx-std`. If it has none and a dependency is compiled as C++, there is no standard for the build, and fracht stops. The built-in googletest is C++, so a package whose tests use it has C++ test sources and a `cxx-std`.

```text
error: package `googletest` is compiled as C++ and needs C++17, but package `cjson` names no C++ standard, and the whole build uses the C++ standard of `cjson`
  add cxx-std = "17" to [package] in the Fracht.toml of `cjson`
```

If the compiler does not accept the standard, fracht stops:

```text
error: GCC 4.4.7 (/usr/bin/g++) does not support C++17, which this package requires
  the newest standard it accepts is C++11, and that only partially
  set CXX to a newer compiler or lower `cxx-std` in the manifest
```

## Draft standards

A compiler released before a standard was final knows it only under a draft name. GCC 4.4 to 4.6 accept `-std=c++0x` but not `-std=c++11`. fracht tries the final name first, then the draft names `c++0x`, `c++1y`, `c++1z`, `c++2a`, `c++2b` and `c++2c`, and for the GNU dialect `gnu++0x` to `gnu++2c`, which GCC and Clang accept in the same releases. The GNU dialect is asked for only if a package that compiles C++ uses it. If only the draft name works, the build goes ahead with a warning:

```text
warning: GCC 4.4.7 knows C++11 only as a draft (-std=c++0x); parts of the standard may be missing
  a dependency written for the finished standard may not compile; an older release of it can be chosen with a range such as "~1.8"
```

For the GNU dialect the warning names it: `GCC 4.4.7 knows GNU C++11 only as a draft (-std=gnu++0x)`.

## Dependencies and the standard

Each version of a dependency has its own `cxx-std`. When your package is set to C++14, versions that need C++17 are passed over, and an older version is used if the requirement allows it. If none is left, the error names the version and the standard it needs. The built-in googletest follows the same rule; see [Testing](https://sockel12.github.io/fracht/guide/testing.md).

A dependency counts as needing its `cxx-std` if its library or programs have C++ sources, or if it compiles no library, as a package of headers may be C++. A library in C whose only C++ is its tests needs no C++ standard of the packages that use it, and fits any. A package without `cxx-std` takes versions that need any standard; whether they build is decided when they are compiled.

## c-std

`c-std` in `[package]` is the standard of the package's C sources. Valid values are `"90"`, `"99"`, `"11"`, `"17"` and `"23"` for strict ISO C, and `"gnu90"`, `"gnu99"`, `"gnu11"`, `"gnu17"` and `"gnu23"` for the GNU dialect. A package that compiles a `.c` file needs it; otherwise the error names the file:

```text
error: package `cjson` has the C source src/cjson.c, but no C standard
  add c-std = "11" to [package] in its Fracht.toml, or the standard the code is written for: 90, 99, 11, 17, 23, or gnu90, gnu99, gnu11, gnu17, gnu23 for the GNU dialect
```

Unlike `cxx-std`, `c-std` applies to the package alone: each package's C files are compiled with its own `-std=`, a dependency's with the dependency's. It does not affect which versions are chosen. Strict ISO C hides functions that the C standard does not define, such as POSIX `strdup`, unless the code defines a feature macro such as `_POSIX_C_SOURCE`; code written for the compiler's default needs the GNU dialect.

The flag fracht passes is the final name if the C compiler accepts it, else the draft name: `c9x`, `c1x` and `c2x` (`gnu9x`, `gnu1x`, `gnu2x`). C90 is passed as `-std=c89` (`gnu89`), which GCC before 4.5 knows and every other compiler accepts as well. A draft name gives the same kind of warning as for C++:

```text
warning: GCC 4.6.4 knows C11 only as a draft (-std=c1x); parts of the standard may be missing
  package `cjson` asks for it with `c-std`; an older standard avoids the draft
```

If the C compiler accepts neither, fracht stops:

```text
error: GCC 4.4.7 (/usr/bin/gcc) does not support C11, which package `cjson` requires
  the newest C standard it accepts is C99
  set CC to a newer compiler or lower `c-std` in the manifest of `cjson`
```

| Compiler | C99 | C11 | C17 | C23 |
|---|---|---|---|---|
| GCC | every version | 4.7 (draft from 4.6) | 8 | 14 (draft from 9) |
| Clang | every version | 3.1 (draft 3.0) | 6 | 18 (draft from 9) |

Only the standards that packages compiling C ask for are probed, each once per build.

## Linking

`[profile.dev]` and `[profile.release]` have a `link` key: `dynamic` (default), `static-runtime` or `static`. See [the manifest](https://sockel12.github.io/fracht/reference/manifest.md).

## doctor

`fracht doctor --target <triple>` shows the cross compiler for that target instead of the native one.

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
             C90, C99, C11, C17, C23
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

The second line of `standards` lists the C standards of the C compiler, with its name in front if it is another compiler than the C++ one.

Inside a package, `fracht doctor` also reports the package, whether the compiler supports its `cxx-std` and the C compiler its `c-std`, and whether the tools meet the `[tools]` requirements. It exits with 1 if there is a problem: no compiler, an unsupported `cxx-std` or `c-std`, an unreadable manifest, or a tool that does not satisfy a `[tools]` requirement. A tool that is merely missing is not a problem.

The `cfg` line shows what the conditions of `[target.'cfg(…)']` tables are evaluated against: `os`, `arch` and `compiler`, and `unix` or `windows` where one of them holds. A part of the target that fracht does not know is shown as `os unknown` or `arch unknown`.

`fracht doctor` also prints hints:

- With a GCC outside `/usr/bin`, the `--query-driver` argument clangd needs.
- With a target whose system or processor fracht does not recognize, that conditions on it in `[target.'cfg(…)']` tables never hold and only their negations do.
- On Linux kernels older than 3.17 with fewer than 200 bits of entropy, a warning that HTTPS downloads can block. See [Old systems](https://sockel12.github.io/fracht/reference/old-systems.md).
