# Old systems

> Using fracht on CentOS 6, kernel 2.6.32 and GCC 4.4.7.

This page covers running fracht on CentOS 6 with kernel 2.6.32, and building with GCC 4.4.7.

## The binary

Use the static `i686-unknown-linux-musl` binary from the release archive. It needs nothing from the machine's C library, so the old glibc does not matter. On 64-bit machines the `x86_64-unknown-linux-musl` binary works the same way. `fracht-registry` is built the same way. The i686 binary has every command except [`fracht lsp`](https://sockel12.github.io/fracht/commands/fracht-lsp.md#where-it-is-available), the language server, which is supported from CentOS 7 (kernel 3.10) on and tested on that kernel; the x86_64 binary contains it, but on CentOS 6 it is neither supported nor tested. See [Installation](https://sockel12.github.io/fracht/getting-started/installation.md).

## Programs for CentOS 6

A program built on a current system needs its newer glibc and C++ runtime and does not start on CentOS 6. A program linked statically with musl needs neither; see [Portable binaries](https://sockel12.github.io/fracht/guide/portable-binaries.md). Build it on a current machine and copy it.

## GCC 4.4.7

GCC 4.4.7 knows C++98, and C++11 only as the draft `-std=c++0x`.

| `cxx-std` | Result |
|---|---|
| `"98"` | Builds, and the tests run. |
| `"11"` | Builds with a warning that GCC knows C++11 only as a draft. |
| `"14"` and newer | Fails: the newest standard it accepts is C++11, and that only partially. |

`fracht new` sets `cxx-std` to the newest standard the compiler knows completely. On this compiler that is C++98, and fracht says so.

googletest 1.12.1 does not compile with the draft C++11 of GCC 4.4. For a project with `cxx-std = "11"`, pin the older release:

```toml
[dev-dependencies]
googletest = "~1.8"
```

The tilde matters: `"1.8"` means `^1.8` and still selects 1.12.1. With `cxx-std = "98"`, fracht picks googletest 1.8.1 and no pin is needed. A test program that uses C++11 features needs `cxx-std = "11"` and the pin.

For C, GCC 4.4.7 knows C90 and C99 in both dialects, and not C11: `c-std = "11"` fails, and `"99"` or `"gnu99"` work.

Dependencies that need a newer standard than your package are passed over, so an old package gets the old versions of libraries that support it.

## HTTPS and entropy

Kernels before 3.17 have no `getrandom()`. The TLS library reads `/dev/random` instead, which blocks while the kernel's entropy pool is low. On a freshly booted or virtual machine, downloads over HTTPS can wait for a long time. `fracht doctor` warns when the kernel is older than 3.17 and the pool holds fewer than 200 bits:

```text
Hints
  HTTPS downloads can block until the kernel has gathered entropy; its pool holds 52 bits
    kernel 2.6.32-754.el6.x86_64 has no getrandom(), so TLS reads /dev/random, which waits while the pool is low
    wait for it to fill, or run an entropy daemon such as rngd or haveged
```

## CMake and clang tools

- CentOS 6 ships CMake 2.8.12, which is too old for most recipes. Put a newer `cmake` first in `PATH`, or set `CMAKE`. A recipe states the version it needs with `minimum` in `[build.cmake]`.
- clang-format and clang-tidy are usually not available. `fracht fmt` and `fracht tidy` then fail with `clang-format not found` and a hint to set `CLANG_FORMAT`. Everything else works without them.

## Offline preparation

If the machine cannot reach the registry, or the network is slow, prepare on another machine:

1. Run `fracht vendor` in the package.
2. Copy the package, including `vendor/` and `Fracht.lock`, to the old machine.
3. Build with `--offline` or `FRACHT_OFFLINE=1`.

With `vendor/`, no download and no registry configuration is needed. googletest is built in. See [Offline builds](https://sockel12.github.io/fracht/guide/offline.md).
