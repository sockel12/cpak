# fracht fetch

> Download everything the package needs, for building offline later.

Download everything the package needs, for building offline later.

## Synopsis

```text
fracht fetch [OPTIONS]
```

## Description

`fracht fetch` resolves the dependencies and downloads all of them into `~/.fracht`, so that later builds can run with `--offline`. It takes everything in `Fracht.lock`, also the [optional dependencies](https://sockel12.github.io/fracht/reference/manifest.md#optional-dependencies) that only some features switch on, so that a build with any `--features` works offline.

## Options

| Option | Description |
|---|---|
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--offline` | Use only what is already on this machine; never touch the network. |
| `-v, --verbose` | Show the commands that are run. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview](https://sockel12.github.io/fracht/commands/index.md).

## Examples

```console
$ fracht fetch
```

Downloads everything the package needs.

```console
$ fracht build --offline
```

Builds afterwards without network access.

## See also

- [`fracht vendor`](https://sockel12.github.io/fracht/commands/fracht-vendor.md)
- [Offline builds](https://sockel12.github.io/fracht/guide/offline.md)
