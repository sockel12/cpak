# Formatting and linting

> fmt, tidy and the [tools] table.

This page covers `fracht fmt`, `fracht tidy` and required tool versions. Both commands run programs from the machine: clang-format and clang-tidy.

## Format

```console
$ fracht fmt
     Formatted 4 files
$ fracht fmt --check
     Checked 4 files; none needs formatting
```

`fracht fmt` formats every C and C++ source (`.c`, `.cc`, `.cpp`, `.cxx`, `.c++`, `.C`, `.CPP`) and header (`.h`, `.hh`, `.hpp`, `.hxx`, `.h++`, `.ipp`, `.inl`, `.tpp`) below `include/`, `src/` and `tests/`. The style comes from the package's `.clang-format`. New packages get one with LLVM style, 4 spaces and 100 columns.

`--check` changes nothing. It lists the files that need formatting, one per line, and fails with `N of M files need formatting; fracht fmt formats them`.

## Lint

```console
$ fracht tidy
$ fracht tidy src/main.cpp
$ fracht tidy --fix
```

`fracht tidy` runs clang-tidy on every source file the package compiles, tests included. It does not check dependencies. Headers are checked through the sources that include them, and naming a header on the command line is an error. The checks come from the package's `.clang-tidy`. New packages get one that enables `bugprone-*`, `performance-*` and most of `readability-*`, and reports findings as warnings, which do not make `fracht tidy` fail. Add `WarningsAsErrors: '*'` to `.clang-tidy` to make it fail on any finding.

With `--fix`, fracht applies the fixes clang-tidy suggests, using `clang-apply-replacements`. `fracht tidy` accepts `--release`, `--locked` and `--offline` like `fracht build`, because it needs the dependency graph.

## Finding the tools

| Tool | Environment variable | Default |
|---|---|---|
| clang-format | `CLANG_FORMAT` | `clang-format` in `PATH` |
| clang-tidy | `CLANG_TIDY` | `clang-tidy` in `PATH` |
| clang-apply-replacements | `CLANG_APPLY_REPLACEMENTS` | `clang-apply-replacements` in `PATH` |

A name is searched in `PATH`; a path is used as it is. A missing tool is an error that names the variable to set.

## Required versions

```toml
[tools]
clang-format = ">=18, <19"
clang-tidy = "18"
```

Keys are program names: `clang-format`, `clang-tidy`, `clang-apply-replacements`, `cmake` and `git`; any other key is an error. Values are version requirements as for dependencies. A command fails if the tool does not satisfy its requirement:

```text
error: clang-format 19.1.0 does not satisfy the requirement `>=18, <19` in Fracht.toml
```

| Key | Enforced by |
|---|---|
| `clang-format` | `fracht fmt` |
| `clang-tidy` | `fracht tidy` |
| `clang-apply-replacements` | `fracht tidy --fix` |
| `cmake` | Any build that uses CMake |
| `git` | Nothing. `fracht doctor` reports it. |

Only the `[tools]` of the package you build count. `fracht doctor` checks every key.

## See also

- [`fracht fmt`](https://sockel12.github.io/fracht/commands/fracht-fmt.md), [`fracht tidy`](https://sockel12.github.io/fracht/commands/fracht-tidy.md)
- [Continuous integration](https://sockel12.github.io/fracht/guide/continuous-integration.md)
