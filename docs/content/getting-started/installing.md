---
title: Installing
weight: 10
---
There are no published releases yet. You build cpak yourself.

## From source

You need a Rust toolchain. The repository pins one in `rust-toolchain.toml`
(channel `1.100.1`, with `clippy` and `rustfmt`, and the two musl targets
below), so `rustup` picks it up by itself.

```
$ cargo build --release
```

This produces two programs in `target/release/`:

- `cpak`, the build tool;
- `cpak-registry`, the registry server (see
  [The registry server]({{< relref "registries/server.md" >}})).

Copy `cpak` anywhere on your `PATH`.

At run time cpak needs a C++ compiler (GCC or Clang) on the machine. CMake,
git, clang-format and clang-tidy are needed only for the features that use
them; `cpak doctor` shows what is found
([Compiler and standard]({{< relref "guide/compiler.md" >}})).

## Static binaries for Linux

`cargo xtask dist` builds fully static binaries for `i686-unknown-linux-musl`
and `x86_64-unknown-linux-musl`. It runs the build inside a Docker container,
so it needs Docker. The result is in `target/dist/<target>/`: `cpak`,
`cpak-registry` and the test executables in `tests/`. The command checks that
each `cpak` is really a static executable for the expected machine type.

A static musl binary does not depend on the C library of the machine. These
binaries are what runs on old systems such as CentOS 6;
see [CentOS 6]({{< relref "old-systems/centos6.md" >}}).

## Where cpak keeps its files

Everything cpak stores for the user lives in one directory, `~/.cpak`, or the
directory named by `CPAK_HOME`. See
[Build output and caches]({{< relref "guide/build-output.md" >}}).
