---
title: fracht vendor
weight: 13
summary: Copy the sources of all dependencies into vendor/.
---
Copy the sources of all dependencies into vendor/.

## Synopsis

```text
fracht vendor [OPTIONS]
```

## Description

`fracht vendor` copies the sources of every dependency that comes from a registry, a URL or git into `vendor/<name>-<version>/`. Path dependencies and the built-in googletest are not copied. It takes everything in `Fracht.lock`, also the [optional dependencies]({{< relref "reference/manifest.md#optional-dependencies" >}}) that only some features switch on.

For a [recipe]({{< relref "reference/recipes.md" >}}), the copy also holds the code that `[source]` names in `upstream/`, with the recipe's patches applied, so a build with `--offline` needs neither the download nor the patches again; fracht does not apply the patches to `upstream/` a second time.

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

Without the network, the build fails, and the error lists the same packages. This happens after `fracht update` or `fracht add`, after editing a vendored file, and with copies that have no `.fracht-vendored` file. `fracht vendor` copies these packages again; copies that match are left as they are. When every copy matches, it says so:

```console
$ fracht vendor
note: every dependency from a registry, a URL or git is already vendored in vendor/
```

A copy of a version that `Fracht.lock` no longer names, as after an update, is removed when it has a `.fracht-vendored` file. A directory without one was not made by `fracht vendor` and stays, with a warning:

```console
$ fracht vendor
     Removed vendor/a-1.2.0, which Fracht.lock no longer names
warning: vendor/mine is not named by Fracht.lock, but `fracht vendor` did not copy it there, so it stays; remove it if nothing needs it
```

In a [workspace]({{< relref "reference/workspaces.md" >}}), `fracht vendor` writes one `vendor/` at the top with what every member needs.

## Options

| Option | Description |
|---|---|
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--offline` | Use only what is already on this machine; never touch the network. |
| `-v, --verbose` | Show the commands that are run. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview]({{< relref "commands/_index.md" >}}).

## Examples

```console
$ fracht vendor
```

Copies the dependency sources into `vendor/`.

## See also

- [`fracht fetch`]({{< relref "commands/fracht-fetch.md" >}})
- [Offline builds]({{< relref "guide/offline.md" >}})
