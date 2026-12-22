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

`fracht remove` removes a dependency from whichever of `[dependencies]`, `[dev-dependencies]` and `[build-dependencies]` holds it, then resolves again and updates `Fracht.lock`. It also removes the entries of [`[features]`]({{< relref "reference/manifest.md#features" >}}) that name the dependency, `dep:<name>` and `<name>/<feature>`, and says which features it changed; a feature left empty stays, as `name = []`.

In a [workspace]({{< relref "reference/workspaces.md" >}}), `fracht remove` edits the member it runs in, or the one `-p` names; `[workspace.dependencies]` stays as it is.

## Options

| Option | Description |
|---|---|
| `<PACKAGE>` | Name of the dependency to remove. |
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--offline` | Use only what is already on this machine; never touch the network. |
| `-v, --verbose` | Show the commands that are run. |
| `-p, --package <MEMBER>` | In a [workspace]({{< relref "reference/workspaces.md" >}}), the member to remove the dependency from; by default the member the command runs in. |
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
