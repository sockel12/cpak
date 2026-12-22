---
title: fracht fmt
weight: 17
summary: Format the package's sources with clang-format.
---
Format the package's sources with clang-format.

## Synopsis

```text
fracht fmt [OPTIONS]
```

## Description

`fracht fmt` runs clang-format on every C and C++ source (`.c`, `.cc`, `.cpp`, `.cxx`, `.c++`, `.C`, `.CPP`) and header (`.h`, `.hh`, `.hpp`, `.hxx`, `.h++`, `.ipp`, `.inl`, `.tpp`) below `include/`, `src/` and `tests/`, and on those of them that a `[[bin]]` names elsewhere. The style comes from the package's `.clang-format`. Files left out of the build with `exclude` in `[build]` are formatted too.

A symbolic link that stays inside the package is followed. One that leads out of it is not: clang-format never sees what it leads to, as the build does not compile it, and fracht warns:

```text
warning: src/shared leads out of the package, so fracht fmt left what it leads to alone
  format that code where it lives
```

With `--check`, the command changes nothing, lists the files that need formatting and fails if there are any.

In a [workspace]({{< relref "reference/workspaces.md" >}}), `fracht fmt` at the top formats every member, and in a member's directory that member; `-p <name>` picks members. The files `--check` lists are relative to the top when it covers several members.

## Options

| Option | Description |
|---|---|
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--check` | Change nothing; list the files that need formatting and fail if there are any. |
| `-j, --jobs <N>` | Number of parallel jobs; defaults to the number of CPUs. |
| `-v, --verbose` | Show the commands that are run. |
| `-p, --package <NAME>` | In a [workspace]({{< relref "reference/workspaces.md" >}}), act on this member; may be given more than once. |
| `--workspace` | In a workspace, act on every member. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview]({{< relref "commands/_index.md" >}}).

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

- [`fracht tidy`]({{< relref "commands/fracht-tidy.md" >}})
- [Formatting and linting]({{< relref "guide/formatting-and-linting.md" >}})
