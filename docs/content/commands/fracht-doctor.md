---
title: fracht doctor
weight: 19
summary: Show the compiler and tools found on this machine and what is wrong with them.
---
Show the compiler and tools found on this machine and what is wrong with them.

## Synopsis

```text
fracht doctor [OPTIONS]
```

## Description

`fracht doctor` shows the compiler, the tools and, inside a package, the package, with what is wrong and hints. It exits with 1 if something keeps fracht from working: no compiler, an unsupported `cxx-std` or `c-std`, an unreadable manifest, a tool that does not satisfy a `[tools]` requirement, a system dependency that is missing or does not fit, a tool of a `[[generate]]` step that is not found, or a `[conan]` table that cannot be installed, such as one without Conan. A tool that is only missing is not a problem.

The compiler part names the compiler's target, such as `x86_64-pc-linux-gnu`, and in the line `cfg` the facts that the conditions of [`[target.'cfg(…)']` tables]({{< relref "reference/manifest.md#target" >}}) are evaluated against, such as `os = "linux", arch = "x86_64", compiler = "gcc", unix`. A target fracht does not recognize gets a hint. The line `standards` shows the C++ standards of the C++ compiler, and below them the C standards of the C compiler. For a target of macOS, two more lines show `install_name_tool` and `codesign`, which [`fracht bundle`]({{< relref "commands/fracht-bundle.md#macos" >}}) needs to change the libraries of a bundle, next to the compiler or in `PATH`; one that is missing is not a problem:

```text
  ar                 /usr/bin/ar
  install_name_tool  /usr/bin/install_name_tool
  codesign           /usr/bin/codesign
```

If variables are set that a compiler, linker, CMake or make would read to decide how to build, such as `CFLAGS` or `CPATH`, a part `Environment` names them, without their values, because fracht does not pass them to a build (see [Passed to a build]({{< relref "reference/environment-variables.md#passed-to-a-build" >}})). They are not a problem. Without such variables the part is left out.

```text
Environment
  CFLAGS, CPATH: set, but builds do not get them
    flags belong in the profile or the manifest; see https://sockel12.github.io/fracht/reference/environment-variables.html#passed-to-a-build
```

With `--target <triple>`, the compiler part shows the cross compiler that `fracht build --target <triple>` would use, or why there is none.

In the package part, each [system dependency]({{< relref "reference/manifest.md#system-dependencies" >}}) gets a row, as it applies to the compiler's target with the default features; without a compiler, only the unconditional ones:

```text
system   zlib ^1.2: found 1.3.1 at /usr/lib/x86_64-linux-gnu/pkgconfig/zlib.pc
system   boost-filesystem >=1.80: found boost_filesystem 1.86.0 at /opt/conan/boost_filesystem.pc
system   png *: not usable; see Problems
```

Each [`[[generate]]`]({{< relref "reference/manifest.md#generate" >}}) step of the package gets a row with the program that runs, or, for `${bin:…}`, the [build-dependency]({{< relref "reference/manifest.md#build-dependencies" >}}) that fracht builds it from. A tool that is not found is a problem, as for `fracht build`:

```text
generate  moc: /usr/lib/qt6/libexec/moc
generate  resources: not found; see Problems
generate  schema: built from package `schemac`
```

With [`[conan]`]({{< relref "reference/manifest.md#conan" >}}), a row says whether what Conan installed is current; Conan's program and version are under Tools. doctor does not run Conan, and searches the `.pc` files of the last install first:

```text
conan    conanfile.txt with profile gcc11: installed and current in /home/me/app/build/conan
conan    conanfile.txt: not installed yet; `fracht build` runs conan install
conan    conanfile.txt: out of date; `fracht build` runs conan install again
```

An install whose proof is missing from fracht's home, such as `build/conan/` or `build/target/<triple>/conan/` that a checkout brought along, counts as not installed yet; see [When Conan runs again]({{< relref "reference/manifest.md#when-conan-runs-again" >}}).

The module is named when it is not the key. A system dependency that is not usable is a problem: its message, as `fracht build` prints it without `error: `, is under Problems, and the exit code is 1.

The command also works outside a package, where it skips the package part.

In a [workspace]({{< relref "reference/workspaces.md" >}}), `fracht doctor` adds a `Workspace` section with the top manifest and the members, and examines the member it runs in, with the `[conan]` of the top, which its builds use; at a top without `[package]`, no package.

## Options

| Option | Description |
|---|---|
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--target <TRIPLE>` | Show the cross compiler for this target, `<TRIPLE>-g++`, instead of the native one. |
| `-v, --verbose` | Show the commands that are run. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview]({{< relref "commands/_index.md" >}}).

## Examples

```console
$ fracht doctor
```

Prints the findings.

```console
$ fracht -C ../app doctor
```

Checks the package in `../app`.

```console
$ fracht doctor --target aarch64-linux-gnu
```

Shows the cross compiler for `aarch64-linux-gnu`.

## See also

- [Compiler and standard]({{< relref "reference/compiler-and-standard.md" >}})
- [Environment variables]({{< relref "reference/environment-variables.md" >}})
- [Formatting and linting]({{< relref "guide/formatting-and-linting.md" >}})
