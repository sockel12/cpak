# fracht vendor

> Copy the sources of all dependencies into vendor/.

Copy the sources of all dependencies into vendor/.

## Synopsis

```text
fracht vendor [OPTIONS]
```

## Description

`fracht vendor` copies the sources of every dependency that comes from a registry, a URL or git into `vendor/<name>-<version>/`. Path dependencies and the built-in googletest are not copied. It takes everything in `Fracht.lock`, also the [optional dependencies](https://sockel12.github.io/fracht/reference/manifest.md#optional-dependencies) that only some features switch on.

Builds use `vendor/` for a package when `Fracht.lock` records its version. Commit `vendor/` together with `Fracht.lock`.

`fracht vendor` also writes a file `.fracht-vendored` into each copy. It records the source and checksum that `Fracht.lock` names for the package, and a checksum of the files it copied: their paths, executable bits and contents. The checksum of the downloaded archive cannot be checked again from the copy, because packing the files again does not give the same bytes for an archive that another tool made, and a git dependency has no archive. A build uses a copy only while `Fracht.lock` still names that source and checksum and the files are unchanged.

When `vendor/` exists but does not hold a package that `Fracht.lock` records, or holds a copy that does not match, the package is taken from its source instead, and every command that loads the dependencies warns:

```console
$ fracht build
warning: vendor/ is out of date, so these packages were taken from their sources:
  a 1.3.0: vendor/ has no copy of it
  b 1.1.0: the files in vendor/b-1.1.0 differ from the ones `fracht vendor` copied there
  run `fracht vendor` to bring vendor/ up to date, and commit it together with Fracht.lock
```

Without the network, the build fails, and the error lists the same packages. This happens after `fracht update` or `fracht add`, after editing a vendored file, and with copies that have no `.fracht-vendored` file. `fracht vendor` copies these packages again; copies that match are left as they are.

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
$ fracht vendor
```

Copies the dependency sources into `vendor/`.

## See also

- [`fracht fetch`](https://sockel12.github.io/fracht/commands/fracht-fetch.md)
- [Offline builds](https://sockel12.github.io/fracht/guide/offline.md)
