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
| `PATH` | Where fracht looks for programs: the compiler, the archiver, Conan, CMake, git, clang-format and clang-tidy, and the tools of `[[generate]]` steps. Only its absolute directories are searched; an empty or relative entry, which a shell takes as the current directory, is skipped, so that no program of the project's directory is found by name. |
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
| What Conan's run environment sets, such as `LD_LIBRARY_PATH`, `PATH` or `QT_PLUGIN_PATH` | Programs and test programs that `fracht run` and `fracht test` start, and the tools of `[[generate]]` steps, in a package with `[conan]` | The values after Conan's scripts are applied to fracht's own environment as a shell would apply them: a variable they set has Conan's value even if the shell set another; a list such as `PATH` has Conan's directories in front of the shell's. See [the run environment]({{< relref "reference/manifest.md#the-run-environment" >}}). |
| What Conan's build environment sets, such as `PATH` with the programs of `[tool_requires]` | The tools of `[[generate]]` steps, in a package with `[conan]`; nothing else | Applied after the run environment, so its values win; see [the build environment]({{< relref "reference/manifest.md#the-build-environment" >}}). |
| What `[run.env]` of the packages sets | Programs and test programs that `fracht run` and `fracht test` start | The values of [`[run.env]`]({{< relref "reference/manifest.md#runenv" >}}), added after Conan's run environment, except a variable already set in fracht's own environment. |
| `LC_MESSAGES` | Compilers, linkers, CMake, clang-tidy and the other clang tools | `C`, so that their messages are in English, which fracht reads and keeps. If `LC_ALL` is set to something other than `C` or `POSIX`, fracht removes it and gives its value to every other category (`LC_CTYPE`, `LC_COLLATE`, …), so only the language of messages changes; `LANGUAGE` is then ignored by GNU gettext. |

## Passed to a build

The compilers, the archiver, the linker and CMake run with only these variables of fracht's environment, also while fracht finds out what the compiler can do. The tools of [`[[generate]]`]({{< relref "reference/manifest.md#generate" >}}) steps get the same, and, in a package with `[conan]`, what Conan's run and build environments set over them; compilers, the archiver, the linker and CMake never get Conan's environments.

| Variable | Why |
|---|---|
| `PATH`, `LD_LIBRARY_PATH` | Where the tools find the programs and libraries they need, and CMake finds `make`. |
| `HOME`, `TMPDIR`, `TMP`, `TEMP` | Where the tools keep their files. |
| `LANG`, `LC_*` | The language of messages, changed as above. |
| `SOURCE_DATE_EPOCH` | The time GCC and Clang give `__DATE__` and `__TIME__`, for reproducible builds. It says what time it is, not how to build, so changing it rebuilds nothing. |
| `LLVM_PROFILE_FILE` | Where a tool built with coverage instrumentation writes its profile. |
| `CCACHE_*`, `SCCACHE_*`, `DISTCC_*` | The settings of a compiler launcher that `CC` or `CXX` names. |
| `SDKROOT`, `DEVELOPER_DIR` | On macOS, the SDK and the Xcode that `/usr/bin/cc` and its kin use. |
| `SYSTEMROOT`, `WINDIR`, `COMSPEC`, `PATHEXT` | What a program needs to start on Windows. |

Everything else stays out, because it would change what a build produces without the build noticing: `CFLAGS`, `CXXFLAGS`, `CPPFLAGS`, `LDFLAGS`, `CPATH`, `LIBRARY_PATH`, `MACOSX_DEPLOYMENT_TARGET`, `MAKEFLAGS`, `DESTDIR`, the `CMAKE_*` variables that CMake reads, and the rest. Flags belong in the [profile]({{< relref "reference/manifest.md#profiledev-and-profilerelease" >}}) or the manifest. `CC`, `CXX` and `AR` reach CMake through its toolchain file. `PKG_CONFIG_PATH` and `PKG_CONFIG_LIBDIR` are read by fracht for [`[system-dependencies]`]({{< relref "reference/manifest.md#system-dependencies" >}}); a CMake step gets the directories of the files fracht read, not the variables. [`fracht doctor`]({{< relref "commands/fracht-doctor.md" >}}) names the variables of this kind that are set.

The programs of `fracht run` and `fracht test`, clang-format, clang-tidy and git get the whole environment.
