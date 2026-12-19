---
title: fracht tree
weight: 8
summary: Show the package's dependencies as a tree.
---
Show the package's dependencies as a tree.

## Synopsis

```text
fracht tree [OPTIONS]
```

## Description

`fracht tree` prints the resolved dependencies of the package as a tree. The text in parentheses is the source of each package: a registry name, a directory, a URL, `url#commit` for git, or `vendor`. `[dev]` marks development dependencies.

The command may write `Fracht.lock`.

## Options

| Option | Description |
|---|---|
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--offline` | Use only what is already on this machine; never touch the network. |
| `-v, --verbose` | Show the commands that are run. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview]({{< relref "commands/_index.md" >}}).

## Examples

```console
$ fracht tree
```

Prints the dependency tree.

```console
$ fracht tree --offline
```

Prints it from cached data only.

## See also

- [`fracht add`]({{< relref "commands/fracht-add.md" >}})
- [`fracht update`]({{< relref "commands/fracht-update.md" >}})
- [Dependencies]({{< relref "guide/dependencies.md" >}})
