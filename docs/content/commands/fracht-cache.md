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

It does not touch `config.toml`, `credentials.toml`, `templates/` or any other file or directory. The home directory is `~/.fracht`, or the directory named by `FRACHT_HOME`.

fracht removes only directories it can tell are its own. When it creates one of the directories above, it writes a file `.fracht-cache` into it, and `fracht cache clean` removes a directory only if that file is there. Directories that fracht 0.1 created have no such file. fracht recognizes them by their contents, which no project of yours has: `registry/` holds one directory per registry with nothing but `config.json`, `index/` and `archives/`; `src/` holds nothing but unpacked sources, each a package whose `Fracht.toml` names the version its directory is named after or a directory named after a checksum or commit; `git/` holds bare repositories named by 16 hexadecimal digits; `built/` holds directories named `<name>-<version>-<16 hexadecimal digits>`. An empty directory counts as fracht's, since removing it loses nothing. Such a directory is removed, and the next command that uses it writes `.fracht-cache` into it. Any other directory is left alone with a warning, which says how to delete it by hand if it is fracht's after all.

The command refuses to run, also with `--dry-run`, if the home directory is your own home directory or the root of the file system, if it holds a `Fracht.toml` or lies inside a directory that does, or if it holds `.git`. Any of these means that `FRACHT_HOME` names a project, not a directory of fracht's.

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

```console
$ FRACHT_HOME=. fracht cache clean
error: refusing to clean .: it holds Fracht.toml, not fracht's
  FRACHT_HOME should name a directory of its own such as ~/.fracht; check what it is set to
```

## See also

- [`fracht clean`]({{< relref "commands/fracht-clean.md" >}})
- [`fracht fetch`]({{< relref "commands/fracht-fetch.md" >}})
- [Build output and caches]({{< relref "reference/build-output.md" >}})
