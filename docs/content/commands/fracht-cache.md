---
title: fracht cache
weight: 20
summary: Remove the downloads and unpacked sources in the home directory.
---
Remove the downloads and unpacked sources in the home directory.

## Synopsis

```text
fracht cache clean [OPTIONS]
```

## Description

`fracht cache clean` removes everything in the home directory that fracht can download or make again:

| Path | Contents |
|---|---|
| `registry/` | Copies of index files and downloaded archives. |
| `src/` | Unpacked sources, including the built-in googletest. |
| `git/` | Bare clones of git repositories. |
| `built/` | Builds of dependencies, left by older versions of fracht. |

It does not touch `config.toml`, `credentials.toml`, `templates/` or any other file or directory. The home directory is `~/.fracht`, or the directory named by `FRACHT_HOME`. If that is your own home directory or the root of the file system, the command refuses, also with `--dry-run`, because a `src/` or `git/` there is most likely not fracht's.

The command works outside a package and needs no network. It prints how much it removed, counted as the sizes of the files. A directory that does not exist is skipped. A directory that is a symbolic link is unlinked, and what it points to stays.

The next build of a package downloads and unpacks again what it needs, so it needs the network unless the package has a `vendor/` directory. It also compiles the dependencies again in most cases, because the unpacked sources are new files. The `build/` directories of packages are not touched; [`fracht clean`]({{< relref "commands/fracht-clean.md" >}}) removes those.

Do not run it while a build is running. A build that loses its sources fails, and works again when repeated.

## Options

| Option | Description |
|---|---|
| `--dry-run` | Show what would be removed without removing it. |
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `-v, --verbose` | Show the commands that are run. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview]({{< relref "commands/_index.md" >}}).

## Examples

```console
$ fracht cache clean --dry-run
Would remove 48.3 MiB from /home/you/.fracht: registry, src, git
```

Shows what `fracht cache clean` would remove.

```console
$ fracht cache clean
     Removed 48.3 MiB from /home/you/.fracht: registry, src, git
```

Removes the downloads, the unpacked sources and the git clones.

```console
$ fracht cache clean
note: there is nothing to remove in /home/you/.fracht
```

## See also

- [`fracht clean`]({{< relref "commands/fracht-clean.md" >}})
- [`fracht fetch`]({{< relref "commands/fracht-fetch.md" >}})
- [Build output and caches]({{< relref "reference/build-output.md" >}})
