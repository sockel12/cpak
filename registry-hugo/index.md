# fracht

> A package manager and build tool for C++ in the style of Cargo.

fracht builds C++ packages, resolves their dependencies and runs their tests. A package is a directory with a `Fracht.toml` and the fixed layout `include/`, `src/` and `tests/`. There is no build script and no list of source files.

```console
$ fracht new hello
$ cd hello
$ fracht build
$ fracht run
Hello from hello!
$ fracht test
```

fracht uses the C++ compiler of the machine, one version of every dependency, and a built-in googletest. It takes dependencies from registries, directories, git repositories and archives, and packages other projects, including CMake projects, as recipes. It runs as a static binary on old Linux systems such as CentOS 6.

To start, read [Installation](https://sockel12.github.io/fracht/getting-started/installation.md) and [First steps](https://sockel12.github.io/fracht/getting-started/first-steps.md). For the limits of the current version, see [Limitations](https://sockel12.github.io/fracht/reference/limitations.md). Coding agents start with [fracht for agents](https://sockel12.github.io/fracht/getting-started/for-agents.md).

## Sections

- [Getting started](https://sockel12.github.io/fracht/getting-started/index.md): Install fracht and build a first package.
- [Guide](https://sockel12.github.io/fracht/guide/index.md): A tutorial for everyday work with packages. Read in order.
- [Reference](https://sockel12.github.io/fracht/reference/index.md): Manifest keys, settings, variables and registry formats. Look things up here.
- [Commands](https://sockel12.github.io/fracht/commands/index.md): One page for every fracht command.
- [Contributing](https://sockel12.github.io/fracht/contributing/index.md): For people who change fracht itself.
