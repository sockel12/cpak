---
title: fracht clean
weight: 6
summary: Remove the build directory.
---
Remove the build directory.

## Synopsis

```text
fracht clean [OPTIONS]
```

## Description

`fracht clean` removes the `build/` directory of the package. It does not remove `Fracht.lock` or `vendor/`.

## Options

| Option | Description |
|---|---|
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `-v, --verbose` | Show the commands that are run. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview]({{< relref "commands/_index.md" >}}).

## Examples

```console
$ fracht clean
```

Removes `build/`.

```console
$ fracht clean -C ../other
```

Removes `build/` of the package in `../other`.

## See also

- [`fracht build`]({{< relref "commands/fracht-build.md" >}})
- [Build output and caches]({{< relref "reference/build-output.md" >}})
