---
title: fracht add
weight: 9
summary: Add a dependency to Fracht.toml.
---
Add a dependency to Fracht.toml.

## Synopsis

```text
fracht add [OPTIONS] <PACKAGE>
```

## Description

`fracht add` adds a dependency to `[dependencies]`, or to `[dev-dependencies]` with `--dev`, resolves the dependencies and writes `Fracht.lock`. If resolution fails, the manifest is restored.

`PACKAGE` is a name or `name@requirement`. Without a requirement, fracht writes the newest version that is not yanked, not a pre-release and does not need a newer C++ standard than your package.

`--path`, `--git` and `--url` select another source. They exclude each other, and `--registry` combines with none of them. `--git` needs exactly one of `--tag`, `--rev` or `--branch`. `--url` needs `--sha256`.

## Options

| Option | Description |
|---|---|
| `<PACKAGE>` | Package to add, optionally with a requirement: fmt or fmt@10.2 |
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--dev` | Add to [dev-dependencies]: needed for the tests only. |
| `--registry <NAME>` | Take the package from this registry instead of the default one. |
| `-v, --verbose` | Show the commands that are run. |
| `--path <DIR>` | Take the package from a directory. |
| `--git <URL>` | Take the package from a git repository; needs --tag, --rev or --branch. |
| `--tag <TAG>` | Git tag to use with `--git`. |
| `--rev <REV>` | Git commit to use with `--git`. |
| `--branch <BRANCH>` | Git branch to use with `--git`; the commit it points to now is locked. |
| `--url <URL>` | Take the package from an archive; needs --sha256. |
| `--sha256 <HEX>` | SHA-256 of the archive, as 64 hexadecimal digits. Required with `--url`. |
| `--offline` | Use only what is already on this machine; never touch the network. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview]({{< relref "commands/_index.md" >}}).

## Examples

```console
$ fracht add fmt@10.2
```

Adds `fmt` with the requirement `10.2`.

```console
$ fracht add googletest-extras --dev
```

Adds a development dependency.

```console
$ fracht add mylib --path ../mylib
```

Adds a directory dependency.

```console
$ fracht add mylib --git https://example.com/mylib.git --tag v1.2.0
```

Adds a git dependency at a tag.

## See also

- [`fracht remove`]({{< relref "commands/fracht-remove.md" >}})
- [`fracht update`]({{< relref "commands/fracht-update.md" >}})
- [Dependencies]({{< relref "guide/dependencies.md" >}})
- [Specifying dependencies]({{< relref "reference/specifying-dependencies.md" >}})
