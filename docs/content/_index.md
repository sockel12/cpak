---
title: fracht
summary: A package manager and build tool for C++ in the style of Cargo.
---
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

To start, read [Installation]({{< relref "getting-started/installation.md" >}}) and [First steps]({{< relref "getting-started/first-steps.md" >}}). For the limits of the current version, see [Limitations]({{< relref "reference/limitations.md" >}}). Coding agents start with [fracht for agents]({{< relref "getting-started/for-agents.md" >}}).
