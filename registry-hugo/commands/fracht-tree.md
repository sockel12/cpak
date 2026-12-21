# fracht tree

> Show the package's dependencies as a tree.

Show the package's dependencies as a tree.

## Synopsis

```text
fracht tree [OPTIONS]
```

## Description

`fracht tree` prints the dependencies that `fracht test` builds as a tree. The text in parentheses is the source of each package: a registry name, a directory, a URL, `url#commit` for git, or `vendor`. `[dev]` marks development dependencies, `[tests]` a dependency that only the tests switch on. `features:` lists the [features](https://sockel12.github.io/fracht/reference/manifest.md#features) that are on for a package in `fracht build`, if any are; `with tests:` follows where `fracht test` builds it with others.

```text
http 1.0.0 features: default, tls
├── zip 1.3.1 (default) features: default, fast; with tests: default, fast, small
├── openssl 3.0.0 (default)
└── mock 1.0.0 (default) [dev]
    └── zip 1.3.1 (default) features: default, fast; with tests: default, fast, small
```

`--features`, `--all-features` and `--no-default-features` choose the features of the package as for `fracht build`. An optional dependency that no feature switches on is not shown.

The command may write `Fracht.lock`.

## Options

| Option | Description |
|---|---|
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--features <FEATURES>` | Switch on these [features](https://sockel12.github.io/fracht/reference/manifest.md#features) of the package, separated by commas or spaces. May be given more than once. |
| `--all-features` | Switch on every feature of the package. |
| `--no-default-features` | Leave the package's `default` feature off. |
| `--offline` | Use only what is already on this machine; never touch the network. |
| `-v, --verbose` | Show the commands that are run. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview](https://sockel12.github.io/fracht/commands/index.md).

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

- [`fracht add`](https://sockel12.github.io/fracht/commands/fracht-add.md)
- [`fracht update`](https://sockel12.github.io/fracht/commands/fracht-update.md)
- [Dependencies](https://sockel12.github.io/fracht/guide/dependencies.md)
