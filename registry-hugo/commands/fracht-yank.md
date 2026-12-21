# fracht yank

> Take a published version out of circulation without deleting it.

Take a published version out of circulation without deleting it.

## Synopsis

```text
fracht yank [OPTIONS] <VERSION>
```

## Description

`fracht yank` marks a published version as yanked. New resolutions pass it over. Projects whose `Fracht.lock` names it keep building. Nothing is deleted. `--undo` takes the mark back.

Run the command inside the package, or pass `--package` to name the package from anywhere. The project settings in `.fracht/config.toml` apply only inside a package. The registry's token is required.

## Options

| Option | Description |
|---|---|
| `<VERSION>` | The version to take out of circulation |
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--package <NAME>` | The package, if not the one in this directory. |
| `--undo` | Put the version back into circulation. |
| `-v, --verbose` | Show the commands that are run. |
| `--registry <NAME>` | The registry the version is in, as named in config.toml [default: default]. |
| `--offline` | Use only what is already on this machine; never touch the network. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview](https://sockel12.github.io/fracht/commands/index.md).

## Examples

```console
$ fracht yank 0.1.0
```

Yanks version 0.1.0 of the package in this directory.

```console
$ fracht yank 0.1.0 --undo
```

Takes the mark back.

```console
$ fracht yank 1.2.0 --package fmt --registry company
```

Yanks a package from outside it.

## See also

- [`fracht publish`](https://sockel12.github.io/fracht/commands/fracht-publish.md)
- [Publishing](https://sockel12.github.io/fracht/guide/publishing.md)
