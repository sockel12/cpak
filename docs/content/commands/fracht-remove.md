---
title: fracht remove
weight: 10
summary: Remove a dependency from Fracht.toml.
---
Remove a dependency from Fracht.toml.

## Synopsis

```text
fracht remove [OPTIONS] <PACKAGE>
```

## Description

`fracht remove` removes a dependency from whichever table holds it, then resolves again and updates `Fracht.lock`. It also removes the entries of [`[features]`]({{< relref "reference/manifest.md#features" >}}) that name the dependency, `dep:<name>` and `<name>/<feature>`, and says which features it changed; a feature left empty stays, as `name = []`.

## Options

| Option | Description |
|---|---|
| `<PACKAGE>` | Name of the dependency to remove. |
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--offline` | Use only what is already on this machine; never touch the network. |
| `-v, --verbose` | Show the commands that are run. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview]({{< relref "commands/_index.md" >}}).

## Examples

```console
$ fracht remove fmt
```

Removes `fmt`.

## See also

- [`fracht add`]({{< relref "commands/fracht-add.md" >}})
- [Dependencies]({{< relref "guide/dependencies.md" >}})
