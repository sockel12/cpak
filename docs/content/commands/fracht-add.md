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

`fracht add` adds a dependency to `[dependencies]`, to `[dev-dependencies]` with `--dev`, or to [`[build-dependencies]`]({{< relref "reference/manifest.md#build-dependencies" >}}) with `--build`, resolves the dependencies and writes `Fracht.lock`. With `--target <CFG>`, it adds to `[target.'<CFG>'.dependencies]`, `.dev-dependencies` with `--dev` or `.build-dependencies` with `--build`, and writes the key as a TOML literal string. If resolution fails, the manifest is restored.

If the dependency is already there, fracht says `Updated` and changes only the keys the command line names: `features`, `registry`, `optional` and `default-features` that it does not name stay, in the inline form and in a `[dependencies.<name>]` table. The file's comments, layout and line endings (LF or CRLF) are kept. A new `--path`, `--git`, `--url` or `--registry` replaces the old source.

`PACKAGE` is a name or `name@requirement`. Without a requirement, fracht writes the newest version that is not yanked, not a pre-release and does not need a newer C++ standard than your package.

`--path`, `--git` and `--url` select another source. They exclude each other, and `--registry` combines with none of them. `--git` needs exactly one of `--tag`, `--rev` or `--branch`. `--url` needs `--sha256`.

`--features` and `--no-default-features` write [`features` and `default-features = false`]({{< relref "reference/manifest.md#features-of-dependencies" >}}); a feature the package does not declare fails the resolution, and the manifest is restored. `--optional` makes the dependency [optional]({{< relref "reference/manifest.md#optional-dependencies" >}}) and, unless a feature already lists `dep:<name>`, adds a feature named after it that switches it on. If a feature of that name already exists, `--optional` refuses and changes nothing: add `dep:<name>` to a feature of your choice by hand.

In a [workspace]({{< relref "reference/workspaces.md" >}}), `fracht add` edits the member it runs in, or the one `-p` names, and resolves the whole workspace. Without a version or source, a dependency that `[workspace.dependencies]` has is written as `name = { workspace = true }`.

## Options

| Option | Description |
|---|---|
| `<PACKAGE>` | Package to add, optionally with a requirement: fmt or fmt@10.2 |
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--dev` | Add to [dev-dependencies]: needed for the tests only. |
| `--build` | Add to [build-dependencies]: a package whose programs [[generate]] steps run. Not with `--dev` or `--build`. |
| `--target <CFG>` | Add to the [target table]({{< relref "reference/manifest.md#conditional-dependencies" >}}) `[target.'<CFG>'.…]`, such as `'cfg(os = "linux")'`, so that the dependency is built only where the condition holds. |
| `--registry <NAME>` | Take the package from this registry instead of the default one. |
| `-v, --verbose` | Show the commands that are run. |
| `--path <DIR>` | Take the package from a directory. |
| `--git <URL>` | Take the package from a git repository; needs --tag, --rev or --branch. |
| `--tag <TAG>` | Git tag to use with `--git`. |
| `--rev <REV>` | Git commit to use with `--git`. |
| `--branch <BRANCH>` | Git branch to use with `--git`; the commit it points to now is locked. |
| `--url <URL>` | Take the package from an archive; needs --sha256. |
| `--sha256 <HEX>` | SHA-256 of the archive, as 64 hexadecimal digits. Required with `--url`. |
| `--features <FEATURES>` | Features of the package to switch on, separated by commas or spaces. May be given more than once. |
| `--no-default-features` | Leave the package's `default` feature off. |
| `--optional` | Switch the package on only through a feature, which is added with its name. Not with `--dev`. |
| `--offline` | Use only what is already on this machine; never touch the network. |
| `-p, --package <MEMBER>` | In a [workspace]({{< relref "reference/workspaces.md" >}}), the member to add the dependency to; by default the member the command runs in. |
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

```console
$ fracht add openssl@3 --optional
       Added openssl to [dependencies]
note: the feature `openssl` under [features] switches it on: `fracht build --features openssl`
```

Adds `openssl = { version = "3", optional = true }` and the feature `openssl = ["dep:openssl"]`.

```console
$ fracht add curl --features http2 --no-default-features
```

Adds `curl = { version = "…", features = ["http2"], default-features = false }`.

```console
$ fracht add epoll --target 'cfg(os = "linux")'
       Added epoll to [target.'cfg(os = "linux")'.dependencies]
```

Adds `epoll = "1.0.0"` under that table:

```toml
[target.'cfg(os = "linux")'.dependencies]
epoll = "1.0.0"
```

## See also

- [`fracht remove`]({{< relref "commands/fracht-remove.md" >}})
- [`fracht update`]({{< relref "commands/fracht-update.md" >}})
- [Dependencies]({{< relref "guide/dependencies.md" >}})
- [Specifying dependencies]({{< relref "reference/specifying-dependencies.md" >}})
