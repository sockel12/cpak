---
title: Environment variables
weight: 30
---
Variables cpak reads. An empty value counts as not set, except where noted.

| Variable | Meaning |
|---|---|
| `CPAK_HOME` | The home directory of cpak (settings, caches, templates). Default: `$HOME/.cpak`. If neither is set, cpak stops. |
| `HOME` | Used for the default of `CPAK_HOME`. |
| `CPAK_OFFLINE` | Any non-empty value acts like `--offline` on every command that has it. |
| `CXX` | The C++ compiler: a name searched in `PATH`, or a path. Default: the first of `c++`, `g++`, `clang++` in `PATH`. Must exist. |
| `CC` | The C compiler, for `.c` files and CMake. Default: the sibling of the C++ driver, else `cc`, `gcc`, `clang`. |
| `AR` | The archiver. Default: `ar` next to the compiler, else in `PATH`. |
| `PATH` | Where tools are looked for. |
| `CMAKE` | The `cmake` program, for packages built with CMake. |
| `CLANG_FORMAT` | The `clang-format` program for `cpak fmt`. |
| `CLANG_TIDY` | The `clang-tidy` program for `cpak tidy`. |
| `CLANG_APPLY_REPLACEMENTS` | The `clang-apply-replacements` program for `cpak tidy --fix`. |
| `CPAK_REGISTRY_<NAME>_TOKEN` | The token of the registry `<NAME>` (upper case; every character other than a letter or digit becomes `_`), instead of `credentials.toml`. |
| `SSL_CERT_FILE` | PEM bundle of trusted certificate authorities, if `ca-bundle` is not set in `config.toml`. Replaces the built-in roots. |
| `ALL_PROXY`, `HTTPS_PROXY`, `HTTP_PROXY`, `NO_PROXY` (also lower case) | Read by the HTTP library when `proxy` is not set in `config.toml`. Taken from the library's documentation, not tested. |
| `NO_COLOR` | If set, no colour in messages. Colour is used only when standard error is a terminal and `TERM` is not `dumb`. |
| `TERM` | `dumb` switches colour off. |

Variables of `cpak-registry`:

| Variable | Meaning |
|---|---|
| `CPAK_REGISTRY_TOKEN` | One more accepted token, besides those in `--token-file`. |

Variables cpak sets for the programs it starts:

| Variable | For | Value |
|---|---|---|
| `CMAKE_BUILD_PARALLEL_LEVEL` | CMake steps | the number of jobs (`-j`) |
| `GIT_TERMINAL_PROMPT` | `git` | `0`: git never asks for credentials in the middle of a build |

Variables of the developer tools: `CPAK_TEST_KEEP=1` keeps the sandboxes of
the end-to-end tests, and `CPAK_TEST_BIN_DIR` names a directory with prebuilt
binaries for them ([Development]({{< relref "development/testing.md" >}})).
`cargo xtask` uses `CARGO` to find cargo.
