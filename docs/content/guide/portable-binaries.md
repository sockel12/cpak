---
title: Portable binaries
weight: 95
summary: Static programs with musl that run on any Linux of their processor.
---
This page covers building a program that runs on any Linux of its processor, old systems such as CentOS 6 included.

## What ties a program to a system

A program built with the system's compiler is linked against the C library of the build machine, glibc, and the C++ runtime, `libstdc++` and `libgcc_s`, as shared libraries. It runs only where these libraries exist in versions at least as new as those it was built with. A program built on a current distribution does not start on an older one.

The `link` setting of a [profile]({{< relref "reference/manifest.md#profiledev-and-profilerelease" >}}) decides how much is linked into the program. `"static-runtime"` copies the C++ runtime into it, and the program still needs the system's glibc. `"static"` copies everything, but not with glibc in full: a static glibc program that looks up host names or users, with `getaddrinfo` or `getpwnam`, still needs the shared libraries of the glibc it was linked with at run time, and the linker warns about it. The C library made for static linking is musl.

## musl

[musl](https://musl.libc.org/) is a C library for Linux. It is not a C++ standard library: a compiler that builds for a musl target brings its own `libstdc++`, built against musl. What a C++ program needs is therefore a compiler for the musl target, such as `x86_64-linux-musl-g++`.

A program linked statically with musl needs nothing from the system but the kernel. It runs on any Linux of its processor whose kernel provides the system calls it makes, whatever C library the system has, or none.

## Getting a compiler

- **Alpine Linux.** Alpine's system compiler builds for musl (`x86_64-alpine-linux-musl`). In an Alpine container, `apk add g++` gives everything; build there without `--target`, as on any system.
- **musl-cross-make.** [musl-cross-make](https://github.com/richfelker/musl-cross-make) builds a GCC cross compiler for a musl target from source: set `TARGET`, for example to `x86_64-linux-musl`, in `config.mak`, then run `make` and `make install`. A GCC cross compiler is [installed with the target as prefix](https://gcc.gnu.org/install/configure.html), as `x86_64-linux-musl-g++`. Building GCC takes a while.
- **Prebuilt toolchains.** Third parties publish compilers built with musl-cross-make or similar. A compiler builds every program you ship, so before using one, know who built it and check the download against a checksum that its builder publishes.
- **musl-tools.** Debian and Ubuntu's `musl-tools` provides `musl-gcc` (and on Ubuntu 24.04 `<arch>-linux-musl-gcc`), a wrapper around the system's GCC that compiles C against musl. It has no C++ library and cannot compile C++. For a package that compiles only C, it is enough; see below.

## Building

Link the release profile statically:

```toml
[profile.release]
link = "static"
```

Build for the musl target:

```console
$ fracht build --release --target x86_64-linux-musl
   Compiling hello src/hello.cpp
   Compiling hello src/main.cpp
   Archiving libhello.a
     Linking hello
    Finished release profile for x86_64-linux-musl in 2.91s
```

fracht finds the compiler as `x86_64-linux-musl-g++` in `PATH`, or takes the one `CXX` names; see [Compiler and standard]({{< relref "reference/compiler-and-standard.md#cross-compiling" >}}). The program is `build/target/x86_64-linux-musl/release/bin/hello`. `file` shows that it is static:

```console
$ file build/target/x86_64-linux-musl/release/bin/hello
build/target/x86_64-linux-musl/release/bin/hello: ELF 64-bit LSB pie executable, x86-64, version 1 (SYSV), static-pie linked, ...
```

A compiler that makes position-independent programs by default, as Alpine's GCC does, gives `static-pie linked`; others give `statically linked`. A program that `file` calls `dynamically linked` names an interpreter such as `/lib/ld-musl-x86_64.so.1`, which other systems lack: a profile without `link = "static"` builds such a program.

In Alpine, leave out `--target`: the system compiler is the musl compiler, and the program is `build/release/bin/hello`.

A package that compiles no C++ needs no C++ compiler. With `musl-tools` installed and no C++ compiler, `CC=musl-gcc fracht build --release` builds a static C program into `build/release/`. `--target x86_64-linux-musl` refuses the wrapper, because it reports the system's GNU triple for `-dumpmachine`.

## What a static musl program gives up

A static program cannot load shared libraries: `dlopen` fails with `Dynamic loading not supported`, so plugins are out. musl looks up users, groups and host names only in `/etc/passwd`, `/etc/group`, `/etc/hosts` and DNS, and asks a running `nscd` for users and groups; it has no NSS modules, so sources configured in `/etc/nsswitch.conf`, such as LDAP, are not consulted. musl's `malloc` is slower than glibc's, by far when many threads allocate at once; a program that allocates heavily from several threads may need an allocator of its own.

musl is under the MIT license. A static C++ program contains `libstdc++` and `libgcc`, which are under the GPL with the [GCC Runtime Library Exception](https://www.gnu.org/licenses/gcc-exception-3.1.html); it allows distributing a program compiled with GCC under terms of your choice.

## Libraries of the system

A program that uses a shared library through a [system dependency]({{< relref "reference/manifest.md#system-dependencies" >}}) carries an absolute run path to the directory of the library, or on macOS of the framework, so it starts without `LD_LIBRARY_PATH`. The path is that of the build machine; on a machine where the library is elsewhere or missing, the program does not start. Link with `link = "static"` to leave the run paths out, if the libraries come as static libraries.

## Old systems

On [CentOS 6]({{< relref "reference/old-systems.md" >}}), a static musl program does not use the system's glibc 2.12. Build it on a current machine with a current compiler and copy the file. What it needs of the kernel, 2.6.32 there, depends on the program and its libraries; run its tests on such a kernel before relying on it.
