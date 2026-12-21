# Installation

> Get the fracht binary and check the machine.

This page covers getting the `fracht` binary and the programs it needs on the machine.

## Release archive

Download the archive for your platform from the project's release page, and its `SHA256SUMS` file.

| Target | Platform |
|---|---|
| `i686-unknown-linux-musl` | Linux, 32-bit x86, static |
| `x86_64-unknown-linux-musl` | Linux, 64-bit x86, static |
| `aarch64-unknown-linux-musl` | Linux, 64-bit Arm, static |
| `aarch64-apple-darwin` | macOS on Apple silicon |
| `x86_64-apple-darwin` | macOS on Intel |

The archives are named `fracht-<version>-<target>.tar.gz`. Each holds `fracht`, `fracht-registry` and the license files. The `i686` binary has every command except the language server, [`fracht lsp`](https://sockel12.github.io/fracht/commands/fracht-lsp.md#where-it-is-available).

```console
$ sha256sum -c --ignore-missing SHA256SUMS
$ tar xzf fracht-<version>-<target>.tar.gz
```

To check that an archive was built by the project's release workflow, and from which commit, use the GitHub CLI. Releases up to 0.1.1 have no such record.

```console
$ gh attestation verify fracht-<version>-<target>.tar.gz --repo sockel12/fracht
```

Copy `fracht` to a directory on your `PATH`. The Linux binaries are static and need nothing from the system's C library. The macOS binaries are not notarized.

## Build from source

You need Rust 1.92 or newer. With `rustup`, the repository's `rust-toolchain.toml` selects the version the releases are built with.

```console
$ cargo build --release
```

The programs `fracht` and `fracht-registry` are written to `target/release/`.

## What the machine needs

fracht needs a C++ compiler: GCC, Clang or Apple Clang. It looks for `c++`, `g++` and `clang++` in `PATH`, or uses `CXX`. See [Compiler and standard](https://sockel12.github.io/fracht/reference/compiler-and-standard.md).

These programs are needed only by the features that use them:

| Program | Needed for |
|---|---|
| `clang-format` | [`fracht fmt`](https://sockel12.github.io/fracht/commands/fracht-fmt.md) |
| `clang-tidy`, `clang-apply-replacements` | [`fracht tidy`](https://sockel12.github.io/fracht/commands/fracht-tidy.md), and `--fix` for the second |
| `cmake` | Packages built with CMake |
| `git` | `git` dependencies |

Run `fracht doctor` to see what fracht found and what is missing.

```console
$ fracht doctor
```

fracht keeps its caches, settings and templates in `~/.fracht`. Set `FRACHT_HOME` to use another directory. See [Build output and caches](https://sockel12.github.io/fracht/reference/build-output.md).
