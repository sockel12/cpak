---
title: fracht publish
weight: 15
summary: Upload this package to a registry.
---
Upload this package to a registry.

## Synopsis

```text
fracht publish [OPTIONS]
```

## Description

`fracht publish` packs the package and uploads it to a registry. It does not build or test the package. `--dry-run` does everything except the upload.

The registry needs a token. A registry with a publish API receives the archive through it. Otherwise fracht writes the archive and the index file itself. Versions are immutable; publishing an existing version fails.

In a [workspace]({{< relref "reference/workspaces.md" >}}), `fracht publish` publishes the member it runs in, or the one `-p` names, packed as by `fracht package`.

## Options

| Option | Description |
|---|---|
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--registry <NAME>` | The registry to publish to, as named in config.toml [default: default]. |
| `--dry-run` | Do everything except the upload. |
| `-v, --verbose` | Show the commands that are run. |
| `--offline` | Use only what is already on this machine; never touch the network. |
| `-p, --package <MEMBER>` | In a [workspace]({{< relref "reference/workspaces.md" >}}), the member to publish; by default the member the command runs in. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview]({{< relref "commands/_index.md" >}}).

## Examples

```console
$ fracht publish
```

Publishes to the registry `default`.

```console
$ fracht publish --registry company
```

Publishes to the registry `company`.

```console
$ fracht publish --dry-run
```

Checks everything and skips the upload.

## See also

- [`fracht package`]({{< relref "commands/fracht-package.md" >}})
- [`fracht yank`]({{< relref "commands/fracht-yank.md" >}})
- [Publishing]({{< relref "guide/publishing.md" >}})
- [Configuration]({{< relref "reference/configuration.md" >}})
