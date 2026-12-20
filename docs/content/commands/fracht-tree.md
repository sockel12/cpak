---
title: fracht tree
weight: 8
summary: Show the package's dependencies as a tree.
---
Show the package's dependencies as a tree.

## Synopsis

```text
fracht tree [OPTIONS]
```

## Description

`fracht tree` prints the resolved dependencies of the package as a tree. The text in parentheses is the source of each package: a registry name, a directory, a URL, `url#commit` for git, or `vendor`. `[dev]` marks development dependencies. `features:` lists the [features]({{< relref "reference/manifest.md#features" >}}) that are on for a package, if any are.

```text
http 1.0.0 features: default, tls
└── zip 1.3.1 (default) features: default, fast
```

`--features`, `--all-features` and `--no-default-features` choose the features of the package as for `fracht build`. A dependency is shown with its default features.

The command may write `Fracht.lock`.

## Options

| Option | Description |
|---|---|
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--features <FEATURES>` | Switch on these [features]({{< relref "reference/manifest.md#features" >}}) of the package, separated by commas or spaces. May be given more than once. |
| `--all-features` | Switch on every feature of the package. |
| `--no-default-features` | Leave the package's `default` feature off. |
| `--offline` | Use only what is already on this machine; never touch the network. |
| `-v, --verbose` | Show the commands that are run. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview]({{< relref "commands/_index.md" >}}).

## Examples

```console
$ fracht tree
```

Prints the dependency tree.

```console
$ fracht tree --offline
```

Prints it from cached data only.

## See also

- [`fracht add`]({{< relref "commands/fracht-add.md" >}})
- [`fracht update`]({{< relref "commands/fracht-update.md" >}})
- [Dependencies]({{< relref "guide/dependencies.md" >}})
