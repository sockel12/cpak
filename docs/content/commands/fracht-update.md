---
title: fracht update
weight: 11
summary: Move dependencies to the newest versions the requirements allow.
---
Move dependencies to the newest versions the requirements allow.

## Synopsis

```text
fracht update [OPTIONS] [PACKAGES]...
```

## Description

`fracht update` forgets the locked versions of the named packages, or of all dependencies if none is named, and resolves to the newest versions the requirements allow. A git dependency on a branch moves to the branch's newest commit. The command prints what changed compared with `Fracht.lock`, also when only the commit of a git dependency changed, and works even if `Fracht.lock` no longer fits `Fracht.toml`. A name that is not a dependency is an error.

In a [workspace]({{< relref "reference/workspaces.md" >}}), `fracht update` updates the one `Fracht.lock` of all members.

## Options

| Option | Description |
|---|---|
| `[PACKAGES]...` | Packages to update; all if none is given |
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--offline` | Use only what is already on this machine; never touch the network. |
| `-v, --verbose` | Show the commands that are run. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview]({{< relref "commands/_index.md" >}}).

## Examples

```console
$ fracht update
```

Updates every dependency.

```console
$ fracht update fmt zlib
```

Updates two dependencies.

## See also

- [`fracht add`]({{< relref "commands/fracht-add.md" >}})
- [`fracht tree`]({{< relref "commands/fracht-tree.md" >}})
- [Dependencies]({{< relref "guide/dependencies.md" >}})
