# fracht publish

> Upload this package to a registry.

Upload this package to a registry.

## Synopsis

```text
fracht publish [OPTIONS]
```

## Description

`fracht publish` packs the package and uploads it to a registry. It does not build or test the package. `--dry-run` does everything except the upload.

The registry needs a token. A registry with a publish API receives the archive through it. Otherwise fracht writes the archive and the index file itself. Versions are immutable; publishing an existing version fails.

## Options

| Option | Description |
|---|---|
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--registry <NAME>` | The registry to publish to, as named in config.toml [default: default]. |
| `--dry-run` | Do everything except the upload. |
| `-v, --verbose` | Show the commands that are run. |
| `--offline` | Use only what is already on this machine; never touch the network. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview](https://sockel12.github.io/fracht/commands/index.md).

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

- [`fracht package`](https://sockel12.github.io/fracht/commands/fracht-package.md)
- [`fracht yank`](https://sockel12.github.io/fracht/commands/fracht-yank.md)
- [Publishing](https://sockel12.github.io/fracht/guide/publishing.md)
- [Configuration](https://sockel12.github.io/fracht/reference/configuration.md)
