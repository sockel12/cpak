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

For a package in the fixed layout, the archive holds `Fracht.toml`, `include/`, `src/` (with `src/bin/`), `tests/`, the top-level `LICENSE`, `COPYING`, `NOTICE` and `README` files, every file a `[[bin]]` pattern matches, and every file that the `for-each` or `inputs` of a [`[[generate]]`]({{< relref "reference/manifest.md#generate" >}}) step matches, with the step's tool if it is a file of the package, also outside those directories. What the steps write is not packed; they run again where the package is built. Files left out of the build with `exclude` in `[build]` are still packaged.

A package that CMake builds, or that names its `sources` under `[build]`, gets every file in its directory, apart from what the rules below leave out. A recipe, a package with `[source]`, gets only `Fracht.toml` and the documents named above; its code is downloaded from where `[source]` points.

These rules apply to every package:

- Hidden files and directories, whose names start with a dot, are never packaged; nor are `build/`, `vendor/`, `upstream/` and `Fracht.lock` at the top of the package. A package whose CMake project lies below `build/`, as `source-dir = "build/cmake"` says, keeps `build/` apart from what fracht writes there: `dev/`, `release/`, `package/`, `compile_commands.json` and `.lock`.
- Inside a git work tree, only files that git does not ignore are packaged: files git tracks, and files it does not track but `.gitignore` does not name either, which is what `git ls-files --cached --others --exclude-standard` lists. A build directory such as `cmake-build-debug/` or a file such as `secrets.env` stays out once `.gitignore` names it. Outside a git work tree, or where git cannot be run, only the first rule applies, and in the second case a note says so.
- A symbolic link is packaged as the file or directory it points to, which must lie inside the package. A link to anything outside the package, a link that points nowhere, a link to a directory that contains it, and a link to a directory that another link already led to are errors that name the link. One link to a directory of the package packs a copy of it.
- A file that anyone may run is packaged with mode 0755, any other file with 0644. Unpacking makes such a file executable again and takes nothing else from the mode.

Run `fracht package --list` to see the result before publishing.

All `[dependencies]` must come from registries.

In a [workspace]({{< relref "reference/workspaces.md" >}}), `fracht package` packs the member it runs in, or the one `-p` names, into `build/package/` at the top. The packed `Fracht.toml` has the values the member takes from the workspace written out, and no `[workspace]`.

## Options

| Option | Description |
|---|---|
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--list` | Only print the files that would be packaged. |
| `--index-line` | Also print the line that describes this version in a registry's index. |
| `-v, --verbose` | Show the commands that are run. |
| `-p, --package <MEMBER>` | In a [workspace]({{< relref "reference/workspaces.md" >}}), the member to package; by default the member the command runs in. |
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
