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

`fracht remove` removes a dependency from whichever of `[dependencies]`, `[dev-dependencies]` and `[build-dependencies]` holds it, then resolves again and updates `Fracht.lock`. With `--target <CFG>` it removes the dependency from the three tables of `[target.'<CFG>']` only; without it, only from `[dependencies]`, `[dev-dependencies]` and `[build-dependencies]`. A dependency that is only in a target table is an error that names the table and the command that removes it. A dependency table of a target table that the removal leaves empty is removed with it. It also removes the entries of [`[features]`]({{< relref "reference/manifest.md#features" >}}) that name the dependency, `dep:<name>` and `<name>/<feature>`, once it is no longer under `[dependencies]` or any `[target.'…'.dependencies]`, and says which features it changed; a feature left empty stays, as `name = []`.

In a [workspace]({{< relref "reference/workspaces.md" >}}), `fracht remove` edits the member it runs in, or the one `-p` names; `[workspace.dependencies]` stays as it is.

## Options

| Option | Description |
|---|---|
| `<PACKAGE>` | Name of the dependency to remove. |
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--target <CFG>` | Remove from the [target tables]({{< relref "reference/manifest.md#conditional-dependencies" >}}) of this condition, such as `'cfg(os = "linux")'`. |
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

```console
$ fracht remove epoll
error: `epoll` is not under [dependencies], [dev-dependencies] or [build-dependencies]
  it is under [target.'cfg(os = "linux")'.dependencies]; to remove it from there, run `fracht remove epoll --target 'cfg(os = "linux")'`
```

## See also

- [`fracht add`]({{< relref "commands/fracht-add.md" >}})
- [Dependencies]({{< relref "guide/dependencies.md" >}})
