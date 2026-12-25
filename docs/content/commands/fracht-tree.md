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

`fracht tree` prints the dependencies that `fracht test` builds as a tree. The text in parentheses is the source of each package: a registry name, a directory, a URL, `url#commit` for git, or `vendor`. `[dev]` marks development dependencies, `[tests]` a dependency that only the tests switch on, `[build]` a [build-dependency]({{< relref "reference/manifest.md#build-dependencies" >}}), with the dependencies of its own build below it. `features:` lists the [features]({{< relref "reference/manifest.md#features" >}}) that are on for a package in `fracht build`, if any are; `with tests:` follows where `fracht test` builds it with others. `shared library:` marks a package that is built as a [shared library]({{< relref "guide/shared-libraries.md" >}}) and says what decided it, such as ``named in `shared` under [libraries]``; a package without it is built as a static library, or has no code of its own.

```text
http 1.0.0 features: default, tls
├── zip 1.3.1 (default) features: default, fast; with tests: default, fast, small
│   └── zlib 1.3.1 (default)
├── openssl 3.0.0 (default)
│   └── zlib 1.3.1 (default)
└── mock 1.0.0 (default) [dev]
    └── zip 1.3.1 (default) features: default, fast; with tests: default, fast, small (*)

(*) the dependencies of this package are listed above
```

A package that several others depend on is printed with its dependencies where it first appears. Where it appears again, and has dependencies, its line ends in `(*)` and its dependencies are left out; a last line explains the mark. The tree stays as short as the number of packages, however many paths lead to them.

`--features`, `--all-features` and `--no-default-features` choose the features of the package as for `fracht build`. An optional dependency that no feature switches on is not shown.

A dependency that only [target tables]({{< relref "reference/manifest.md#conditional-dependencies" >}}) declare is marked with its condition, several conditions joined with ` or `; the marks combine with the others, such as `mock 1.0.0 (default) [dev] [cfg(unix)]`. One whose condition does not hold for the target is still listed, with its locked version, marked `not for this target` and not expanded. An optional conditional dependency whose condition does not hold is shown only if an active feature switches it on. Without `--target`, the tree is that of a build on this machine; a condition on `compiler` uses the compiler usual for the system, Clang on macOS and FreeBSD and GCC elsewhere.

```text
app 0.1.0
├── epoll 1.0.0 (default) [cfg(os = "linux")]
├── fmt 10.2.1 (default)
└── winsock 2.0.0 [cfg(windows), not for this target]
```

The command may write `Fracht.lock`.

In a [workspace]({{< relref "reference/workspaces.md" >}}), `fracht tree` shows a tree for each member selected: at the top every member, in a member's directory that member, or those `-p` names.

## Options

| Option | Description |
|---|---|
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--features <FEATURES>` | Switch on these [features]({{< relref "reference/manifest.md#features" >}}) of the package, separated by commas or spaces. May be given more than once. |
| `--all-features` | Switch on every feature of the package. |
| `--no-default-features` | Leave the package's `default` feature off. |
| `--target <TRIPLE>` | Show the dependencies of a build for this target triple. |
| `--offline` | Use only what is already on this machine; never touch the network. |
| `-v, --verbose` | Show the commands that are run. |
| `-p, --package <NAME>` | In a [workspace]({{< relref "reference/workspaces.md" >}}), act on this member; may be given more than once. |
| `--workspace` | In a workspace, act on every member. |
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

```console
$ fracht tree --target x86_64-pc-linux-gnu
```

Prints the tree of a build for that target; conditional dependencies show which hold.

## See also

- [`fracht add`]({{< relref "commands/fracht-add.md" >}})
- [`fracht update`]({{< relref "commands/fracht-update.md" >}})
- [Dependencies]({{< relref "guide/dependencies.md" >}})
