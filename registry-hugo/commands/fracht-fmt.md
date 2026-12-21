# fracht fmt

> Format the package's sources with clang-format.

Format the package's sources with clang-format.

## Synopsis

```text
fracht fmt [OPTIONS]
```

## Description

`fracht fmt` runs clang-format on every C and C++ source (`.c`, `.cc`, `.cpp`, `.cxx`, `.c++`, `.C`, `.CPP`) and header (`.h`, `.hh`, `.hpp`, `.hxx`, `.h++`, `.ipp`, `.inl`, `.tpp`) below `include/`, `src/` and `tests/`, and on those of them that a `[[bin]]` names elsewhere. The style comes from the package's `.clang-format`. Files left out of the build with `exclude` in `[build]` are formatted too.

With `--check`, the command changes nothing, lists the files that need formatting and fails if there are any.

## Options

| Option | Description |
|---|---|
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--check` | Change nothing; list the files that need formatting and fail if there are any. |
| `-j, --jobs <N>` | Number of parallel jobs; defaults to the number of CPUs. |
| `-v, --verbose` | Show the commands that are run. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview](https://sockel12.github.io/fracht/commands/index.md).

## Examples

```console
$ fracht fmt
```

Formats the sources in place.

```console
$ fracht fmt --check
```

Lists files that need formatting and fails if there are any.

## See also

- [`fracht tidy`](https://sockel12.github.io/fracht/commands/fracht-tidy.md)
- [Formatting and linting](https://sockel12.github.io/fracht/guide/formatting-and-linting.md)
