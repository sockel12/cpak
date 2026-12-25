---
title: fracht fetch
weight: 12
summary: Download everything the package needs, for building offline later.
---
Download everything the package needs, for building offline later.

## Synopsis

```text
fracht fetch [OPTIONS]
```

## Description

`fracht fetch` resolves the dependencies and downloads all of them into `~/.fracht`, so that later builds can run with `--offline`. It takes everything in `Fracht.lock`, also the [optional dependencies]({{< relref "reference/manifest.md#optional-dependencies" >}}) that only some features switch on, so that a build with any `--features` works offline. It also takes the dependencies of every system, every condition of a [conditional dependency]({{< relref "reference/manifest.md#conditional-dependencies" >}}) counting as holding, so that `fracht build --offline --target <triple>` works for any target. In a package with [`[conan]`]({{< relref "reference/manifest.md#conan" >}}), it also runs `conan install` if the conanfile or the profile changed since the last install, because a build with `--offline` does not start Conan. It installs for the build without `--target`; for another target, run the build once with `--target` while the network is there.

In a [workspace]({{< relref "reference/workspaces.md" >}}), `fracht fetch` downloads what every member needs.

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
$ fracht fetch
```

Downloads everything the package needs.

```console
$ fracht build --offline
```

Builds afterwards without network access.

## See also

- [`fracht vendor`]({{< relref "commands/fracht-vendor.md" >}})
- [Offline builds]({{< relref "guide/offline.md" >}})
