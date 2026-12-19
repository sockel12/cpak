---
title: fracht vendor
weight: 13
summary: Copy the sources of all dependencies into vendor/.
---
Copy the sources of all dependencies into vendor/.

## Synopsis

```text
fracht vendor [OPTIONS]
```

## Description

`fracht vendor` copies the sources of every dependency that comes from a registry, a URL or git into `vendor/<name>-<version>/`. Path dependencies and the built-in googletest are not copied.

Builds use `vendor/` for a package when `Fracht.lock` records its version. Commit `vendor/` together with `Fracht.lock`.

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
$ fracht vendor
```

Copies the dependency sources into `vendor/`.

## See also

- [`fracht fetch`]({{< relref "commands/fracht-fetch.md" >}})
- [Offline builds]({{< relref "guide/offline.md" >}})
