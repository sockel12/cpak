---
title: Formatting and linting
weight: 40
---
`cpak fmt` and `cpak tidy` run clang-format and clang-tidy on the package's
own files. They are not built into cpak; they are looked for on the machine.

## fmt

```
$ cpak fmt            # rewrites files in place
     Formatted 4 files
$ cpak fmt --check    # changes nothing
     Checked 4 files; none needs formatting
```

`cpak fmt` formats every `.c`, `.cc`, `.cpp`, `.cxx`, `.h`, `.hh`, `.hpp`,
`.hxx`, `.ipp`, `.inl` and `.tpp` file below `include/`, `src/` and `tests/`,
in parallel (`-j N`). The style comes from the `.clang-format` file in the
project; new projects get one (LLVM style, 4 spaces, 100 columns).

`--check` prints the paths of the files that need formatting, one per line,
and exits with an error: "N of M files need formatting; `cpak fmt` formats
them".

## tidy

```
$ cpak tidy
     Checked src/hello.cpp
     Checked src/main.cpp
     Checked tests/hello_test.cpp
$ cpak tidy src/main.cpp      # only some files
$ cpak tidy --fix             # apply the suggested fixes
```

`cpak tidy` writes `build/compile_commands.json` and runs clang-tidy on every
source file that is compiled for the package (including tests), `-j N` at a
time. It does not check files of dependencies. Headers are checked through
the sources that include them, and naming a header on the command line is an
error. The checks come from the project's `.clang-tidy`; new projects get one
enabling `bugprone-*`, `performance-*` and most of `readability-*`.

With `--fix`, clang-tidy writes its fixes to files in `build/` and
`clang-apply-replacements` applies them once at the end. If clang-tidy
suggested nothing it says so. `tidy` accepts `--release`, `--locked` and
`--offline` like `build`, because it needs the dependency graph.

If a GCC builds the package, cpak passes `-Wno-unknown-warning-option` to
clang-tidy, so that it does not complain about GCC-only warning flags.

## Finding the tools and checking versions

| Tool | Environment variable | Default |
|---|---|---|
| clang-format | `CLANG_FORMAT` | `clang-format` in `PATH` |
| clang-tidy | `CLANG_TIDY` | `clang-tidy` in `PATH` |
| clang-apply-replacements | `CLANG_APPLY_REPLACEMENTS` | `clang-apply-replacements` in `PATH` |

A name is searched in `PATH`, a path is taken as it is. If the variable names
something that does not exist, the command stops. If the tool is missing it
says so and names the variable to set.

A project can require versions of the tools in `Cpak.toml`:

```toml
[tools]
clang-format = ">=18, <19"
clang-tidy = "18"
```

Keys are program names; values are version requirements as for dependencies.
`fmt` and `tidy` check `clang-format`, `clang-tidy` and
`clang-apply-replacements`. `cpak doctor` reports on every key. A requirement for `cmake` is also
enforced when a package of the dependency graph is built with CMake: the
build fails with "package `X` is built with CMake, but cmake FOUND does not
satisfy the requirement `REQ` in Cpak.toml ...". Only the root package's
`[tools]` counts. A requirement for `git` is not enforced by any command
(the CMake version a recipe needs is set with `minimum` in `[build.cmake]`). The
version is read from the number after the word "version" in the output of
`--version`. If the tool is too old or too new, the command fails with
"clang-format 19.1.0 does not satisfy the requirement `>=18, <19` in Cpak.toml".
`cpak doctor` shows the same.
