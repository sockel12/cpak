# fracht remove

> Remove a dependency from Fracht.toml.

Remove a dependency from Fracht.toml.

## Synopsis

```text
fracht remove [OPTIONS] <PACKAGE>
```

## Description

`fracht remove` removes a dependency from whichever table holds it, then resolves again and updates `Fracht.lock`.

## Options

| Option | Description |
|---|---|
| `<PACKAGE>` | Name of the dependency to remove. |
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--offline` | Use only what is already on this machine; never touch the network. |
| `-v, --verbose` | Show the commands that are run. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview](https://sockel12.github.io/fracht/commands/index.md).

## Examples

```console
$ fracht remove fmt
```

Removes `fmt`.

## See also

- [`fracht add`](https://sockel12.github.io/fracht/commands/fracht-add.md)
- [Dependencies](https://sockel12.github.io/fracht/guide/dependencies.md)
