---
title: fracht clean
weight: 6
summary: Remove the build output.
---
Remove the build output.

## Synopsis

```text
fracht clean [OPTIONS]
```

## Description

`fracht clean` removes what fracht wrote into the `build/` directory of the package, the outputs of [`[[generate]]`]({{< relref "reference/manifest.md#generate" >}}) steps included: `dev/`, `release/`, `target/`, `package/`, `conan/`, `compile_commands.json` and `.lock`. Without `conan/`, the next build runs `conan install` again for [`[conan]`]({{< relref "reference/manifest.md#conan" >}}). Then it removes `build/` if it is empty. Anything else below `build/` is kept, such as a CMake project that `source-dir` names. It does not remove `Fracht.lock` or `vendor/`.

If a build of the package is running, `clean` waits for it to finish. If `build` is a symbolic link that leads out of the package, `clean` leaves it alone and prints a warning. If it is a file, `clean` stops with an error and changes nothing.

In a [workspace]({{< relref "reference/workspaces.md" >}}), `fracht clean` cleans the one `build/` at the top, from any member.

## Options

| Option | Description |
|---|---|
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `-v, --verbose` | Show the commands that are run. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview]({{< relref "commands/_index.md" >}}).

## Examples

```console
$ fracht clean
```

Removes the build output and `build/` with it, unless it holds files of yours.

```console
$ fracht clean -C ../other
```

Removes the build output of the package in `../other`.

## See also

- [`fracht build`]({{< relref "commands/fracht-build.md" >}})
- [Build output and caches]({{< relref "reference/build-output.md" >}})
