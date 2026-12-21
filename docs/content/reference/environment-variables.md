---
title: Environment variables
weight: 70
summary: Variables fracht reads and sets.
---
This page lists the environment variables fracht reads. An empty value counts as not set.

## Read by fracht

| Variable | Meaning |
|---|---|
| `FRACHT_HOME` | The home directory for settings, caches and templates. Default: `$HOME/.fracht`. If neither is set, fracht stops. A relative path is taken from the directory fracht was started in, after `-C`. |
| `HOME` | Used for the default of `FRACHT_HOME`. |
| `FRACHT_OFFLINE` | Any non-empty value acts like `--offline` on every command that has it. |
| `CXX` | The C++ compiler: a name searched in `PATH`, or a path. Must exist. May be followed by arguments, as in `ccache g++` or `clang++ -stdlib=libc++`; see [Compiler and standard]({{< relref "reference/compiler-and-standard.md#finding-the-compiler" >}}). Default: the first of `c++`, `g++`, `clang++` in `PATH`. |
| `CC` | The C compiler, for `.c` files and CMake. May be followed by arguments, as `CXX`. Default: the sibling of the C++ driver, else `cc`, `gcc`, `clang`. |
| `AR` | The archiver. Default: the one that belongs to the compiler, else `ar` in `PATH`; see [Compiler and standard]({{< relref "reference/compiler-and-standard.md" >}}). |
| `CMAKE` | The `cmake` program, for packages built with CMake. |
| `CLANG_FORMAT` | The `clang-format` program. |
| `CLANG_TIDY` | The `clang-tidy` program. |
| `CLANG_APPLY_REPLACEMENTS` | The `clang-apply-replacements` program. |
| `CONAN` | The `conan` program, for packages with [`[conan]`]({{< relref "reference/manifest.md#conan" >}}). |
| `CONAN_HOME`, `CONAN_USER_HOME` | Where Conan 2 and Conan 1 keep their profiles, read to see whether the profile of `[conan]` changed. Conan itself gets them as part of fracht's whole environment. |
| `PATH` | Where fracht looks for programs. |
| `PKG_CONFIG_PATH` | Directories with `.pc` files for [`[system-dependencies]`]({{< relref "reference/manifest.md#where-the-files-are-searched" >}}), separated by `:`, searched first, after the files of `[conan]`. fracht reads the files itself and does not run `pkg-config`. |
| `PKG_CONFIG_LIBDIR` | The directories searched after `PKG_CONFIG_PATH`, instead of the built-in ones. Set and empty: none. |
| `FRACHT_REGISTRY_<NAME>_TOKEN` | The token of registry `<NAME>`, instead of `credentials.toml`. `<NAME>` is upper case, and every character that is not a letter or digit becomes `_`. |
| `FRACHT_REGISTRY_<NAME>_INDEX` | The index that the credentials of registry `<NAME>` may go to; only its origin counts. Like `index` in `credentials.toml`, which wins if both are set. Needed when only a package's `.fracht/config.toml` defines the registry. |
| `SSL_CERT_FILE` | PEM bundle of trusted certificate authorities, if `ca-bundle` is not set. Replaces the built-in roots. |
| `ALL_PROXY`, `HTTPS_PROXY`, `HTTP_PROXY`, `NO_PROXY` | Proxy settings, also in lower case, used when `proxy` is not set in `config.toml`. |
| `NO_COLOR` | If set to a value that is not empty, messages use no color. Color is used only when standard error is a terminal and `TERM` is not `dumb`. |
| `TERM` | `dumb` switches color off. |

## Read by fracht-registry

| Variable | Meaning |
|---|---|
| `FRACHT_REGISTRY_TOKEN` | One more accepted token, besides those in `--token-file`. |

## Set by fracht

fracht sets these for the programs it starts.

| Variable | For | Value |
|---|---|---|
| `CMAKE_BUILD_PARALLEL_LEVEL` | CMake steps | The number of jobs (`-j`). |
| `GIT_TERMINAL_PROMPT` | `git` | `0`. git never asks for credentials during a build. |
| `PKG_CONFIG_PATH` | CMake steps | The directories of the `.pc` files fracht read, in the toolchain file. |
| What Conan's run environment sets, such as `LD_LIBRARY_PATH`, `PATH` or `QT_PLUGIN_PATH` | Programs and test programs that `fracht run` and `fracht test` start, in a package with `[conan]` | The values after sourcing the run environment Conan generated; see [the run environment]({{< relref "reference/manifest.md#the-run-environment" >}}). |
| `LC_MESSAGES` | Compilers, linkers, CMake, clang-tidy and the other clang tools | `C`, so that their messages are in English, which fracht reads and keeps. If `LC_ALL` is set to something other than `C` or `POSIX`, fracht removes it and gives its value to every other category (`LC_CTYPE`, `LC_COLLATE`, …), so only the language of messages changes; `LANGUAGE` is then ignored by GNU gettext. |
