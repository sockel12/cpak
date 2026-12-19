---
title: CentOS 6 and kernel 2.6.32
weight: 10
---
The oldest host cpak is built to support is CentOS 6 with kernel 2.6.32 (32
bit x86 included). Rust itself supports kernels from 3.2, so cpak does not
rely on that promise; it relies on a static binary and on checks of its own.

## The binary

Use the static `i686-unknown-linux-musl` binary from `cargo xtask dist`
([Installing]({{< relref "getting-started/installing.md" >}})). It needs no
libraries of the machine, so the old glibc does not matter. The `x86_64` one
does the same on 64-bit machines. `cpak-registry` is built the same way.

## What the repository checks

- `cpak self-test` (a hidden command) exercises the operating system
  facilities cpak uses and prints one line per check: `threads`,
  `parallelism`, `process`, `filesystem`, `file-lock`, `hashing`, `time` and
  `https` (a TLS round trip with a server inside the process, so no network
  is needed). It ends with `self-test: PASS` or `FAIL`. Run it first on a new
  old machine.
- `cargo xtask centos6` has two steps. First it runs the i686 binaries, the
  self-test and the test executables of the repository in an `i386/centos:6`
  container. This checks the old userland; a container uses the kernel of
  its host. Then it builds the image `cpak-centos6-gcc` from
  `docker/centos6-gcc.Dockerfile` (CentOS 6 i386 with GCC 4.4.7 from the
  CentOS vault; the first build needs network access). In that image it runs
  `cpak new`, `cpak test` and `cpak run` for a default project (C++98 is
  chosen automatically), and `cpak test` for a project created with
  `--cxx-std 11` and `googletest = "~1.8"`.
- `cargo xtask kernel-smoke` boots the CentOS 6.10 kernel (2.6.32) in QEMU,
  with the i686 binaries as its whole userland, and runs the same checks
  there. It reports `all checks passed on kernel 2.6.32...` or fails.

Both need Docker (`kernel-smoke` can use a local `qemu-system-i386` instead)
and the output of `cargo xtask dist`. The repository does not record whether
they were run for a given version; run them before relying on a build. See
[Development]({{< relref "development/_index.md" >}}).

The other tests of cpak simulate GCC 4.4.7 with a fake compiler that answers
like it. `cpak build --release`, `cpak tree` and `cpak doctor` with the real
GCC 4.4.7 in the `cpak-centos6-gcc` image were tried once by hand, not by an
automatic test.

## Old compilers

GCC 4.4.7 knows C++98 and, as a draft called `-std=c++0x`, part of C++11.
cpak handles that:

- a package with `cxx-std = "98"` builds and its tests run;
- a package with `cxx-std = "11"` builds with the warning that GCC knows
  C++11 only as a draft ([Compiler and standard]({{< relref "guide/compiler.md" >}}));
- C++14 and newer fail with "does not support C++14 ... the newest standard it
  accepts is C++11, and that only partially";
- `cpak new` sets the standard to the newest one the compiler knows fully,
  so a new project builds. On such a machine that is C++98, and cpak says so
  and how to change it.
- googletest: for `cxx-std = "98"` cpak uses googletest 1.8.1, which works.
  For 11 the resolver picks googletest 1.12.1, which does not compile with
  the draft C++11 of GCC 4.4.7. Pin the older release in the manifest with
  `[dev-dependencies] googletest = "~1.8"`; the tilde is needed, because
  `"1.8"` means `^1.8` and would still select 1.12.1
  ([Testing]({{< relref "guide/testing.md" >}})). A test program that uses
  C++11 features needs `cxx-std = "11"` and this pin.

Dependencies that need a newer standard than your package are passed over, so
an old project gets the old versions of libraries that support it.

## HTTPS and entropy

Kernels before 3.17 have no `getrandom()` system call. The TLS library then
reads `/dev/random`, which blocks while the kernel's entropy pool is low.
On a freshly booted or virtual machine, downloads over HTTPS can wait for a
long time. `cpak doctor` warns when the kernel is older than 3.17 and the pool
holds fewer than 200 bits:

```
Hints
  HTTPS downloads can block until the kernel has gathered entropy; its pool holds 52 bits
    kernel 2.6.32-754.el6.x86_64 has no getrandom(), so TLS reads /dev/random, which waits while the pool is low
    wait for it to fill, or run an entropy daemon such as rngd or haveged
```

## CMake and clang tools

- CentOS 6 ships CMake 2.8.12, which is too old for most libraries. cpak
  supports old CMake in what it generates (the `-std=` flag goes into
  `CMAKE_CXX_FLAGS` because CMake before 3.1 ignores `CMAKE_CXX_STANDARD`),
  but a recipe's upstream project decides what it needs; recipes can state
  it with `minimum` in `[build.cmake]` ([Recipes and CMake]({{< relref "guide/recipes.md" >}})).
  Put a newer `cmake` first in `PATH`, or set `CMAKE`.
- clang-format and clang-tidy are usually not available. `cpak fmt` and
  `cpak tidy` then stop with an error: "clang-format not found", and on the
  next line "looked for `clang-format` in PATH; set CLANG_FORMAT to point to
  it". Everything else works without them.
- git on CentOS 6 is 1.7.1, which cannot write compressed archives; cpak
  asks git for plain tar for this reason.

## Working offline

If the machine cannot reach the registry or the network is slow, prepare on
another machine and copy the result:

1. `cpak fetch` there fills `~/.cpak`; or `cpak vendor` copies the sources of
   all dependencies into `vendor/` in the project.
2. Copy the project (with `vendor/` and `Cpak.lock`) to the old machine and
   build with `--offline` or `CPAK_OFFLINE=1`. With `vendor/` no download and
   no registry configuration is needed; googletest is built in.

Packages from `vendor/` are built inside the project's `build/` directory,
not in the shared cache.
