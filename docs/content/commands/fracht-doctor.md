---
title: fracht doctor
weight: 19
summary: Show the compiler and tools found on this machine and what is wrong with them.
---
Show the compiler and tools found on this machine and what is wrong with them.

## Synopsis

```text
fracht doctor [OPTIONS]
```

## Description

`fracht doctor` shows the compiler, the tools and, inside a package, the package, with what is wrong and hints. It exits with 1 if something keeps fracht from working: no compiler, an unsupported `cxx-std`, an unreadable manifest, or a tool that does not satisfy a `[tools]` requirement. A tool that is only missing is not a problem.

The command also works outside a package, where it skips the package part.

## Options

| Option | Description |
|---|---|
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `-v, --verbose` | Show the commands that are run. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview]({{< relref "commands/_index.md" >}}).

## Examples

```console
$ fracht doctor
```

Prints the findings.

```console
$ fracht -C ../app doctor
```

Checks the package in `../app`.

## See also

- [Compiler and standard]({{< relref "reference/compiler-and-standard.md" >}})
- [Formatting and linting]({{< relref "guide/formatting-and-linting.md" >}})
