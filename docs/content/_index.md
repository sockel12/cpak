---
title: cpak
---
cpak is a package manager and build tool for C++ in the style of Cargo. A
package is a directory with a `Cpak.toml` and a fixed layout of `include/`,
`src/` and `tests/`. cpak finds the sources, compiles them with the C++
compiler of the machine, resolves and downloads dependencies from registries,
and runs the tests with a built-in googletest.

What it does:

- builds executables and static libraries without a build script, from the
  files that are there;
- resolves dependencies by version, writes `Cpak.lock`, and uses exactly one
  version of every package;
- takes dependencies from registries, directories, git repositories and
  archive URLs, and packages other people's CMake or plain C++ projects as
  recipes;
- formats and checks code with clang-format and clang-tidy, and writes
  `compile_commands.json` for editors;
- publishes to a registry that is a plain directory, the `cpak-registry`
  server, or (untested) other hosts;
- runs on very old Linux machines (CentOS 6, kernel 2.6.32) as a static
  binary, and drives old compilers such as GCC 4.4.7.

The name "cpak" is a working name. Every user-visible name is kept in
`crates/cpak-core/src/brand.rs`.

## Quick start

```
$ cpak new hello
$ cd hello
$ cpak build
$ cpak run
Hello from hello!
$ cpak test
$ cpak add fmt@10     # needs a registry, see Registries
$ cpak build --release
$ cpak doctor
```

Continue with [Installing]({{< relref "getting-started/installing.md" >}}) and
[First project]({{< relref "getting-started/first-project.md" >}}). What cpak
cannot do is listed on [Limitations]({{< relref "reference/limitations.md" >}}).
