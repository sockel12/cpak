---
title: fracht package
weight: 14
summary: Create the archive a registry stores for this package.
---
Create the archive a registry stores for this package.

## Synopsis

```text
fracht package [OPTIONS]
```

## Description

`fracht package` writes `build/package/<name>-<version>.fracht`, the archive a registry stores. `--list` prints the files that would be packaged and writes nothing. `--index-line` also prints the line that describes the version in a registry's index.

For a package in the fixed layout, the archive holds `Fracht.toml`, `include/`, `src/` (with `src/bin/`), `tests/`, the top-level `LICENSE`, `COPYING`, `NOTICE` and `README` files, and every file a `[[bin]]` pattern matches, also outside those directories. Files left out of the build with `exclude` in `[build]` are still packaged.

All `[dependencies]` must come from registries.

## Options

| Option | Description |
|---|---|
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--list` | Only print the files that would be packaged. |
| `--index-line` | Also print the line that describes this version in a registry's index. |
| `-v, --verbose` | Show the commands that are run. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview]({{< relref "commands/_index.md" >}}).

## Examples

```console
$ fracht package --list
```

Prints the files of the archive.

```console
$ fracht package
```

Writes the archive.

```console
$ fracht package --index-line
```

Writes the archive and prints its index line.

## See also

- [`fracht publish`]({{< relref "commands/fracht-publish.md" >}})
- [Publishing]({{< relref "guide/publishing.md" >}})
- [Registry protocol]({{< relref "reference/registry-protocol.md" >}})
