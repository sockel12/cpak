---
title: fracht metadata
weight: 7
summary: Print the package, its programs and its test programs as JSON.
---
Print the package, its programs and its test programs as JSON.

## Synopsis

```text
fracht metadata [OPTIONS]
```

## Description

`fracht metadata` prints one JSON object on standard output, followed by a newline, for editors and other tools. It reads `Fracht.toml`, the package's files and `Fracht.lock`, and nothing else: it does not look for a compiler, does not use the network, and writes nothing, neither `build/` nor `Fracht.lock` nor the home directory.

In a [workspace]({{< relref "reference/workspaces.md" >}}), `fracht metadata` describes the member it runs in, or the one `-p` names; `build.directory` is then `build/<profile>/<member>` below the top, and `compile-commands` the top's. `dependencies` lists what the member's own graph reaches, other members it depends on included, not every package of the workspace's `Fracht.lock`; to know that, `fracht metadata` reads the dependencies' sources on the machine, as `fracht run --offline --locked` would, and leaves out `dependencies` with a warning when they are not there. At the top of a workspace that is no package, it describes the workspace only.

A manifest that cannot be read, or files that the [layout rules]({{< relref "guide/package-layout.md" >}}) cannot arrange, such as two `src/main.*`, are an error, printed to standard error as by every command; standard output then stays empty. The include rule and the directories `include/`, `src/` and `tests/` are left to `fracht build`. An unreadable `Fracht.lock` is only a warning: the output leaves out `dependencies`.

```json
{
  "format": 1,
  "fracht": "0.6.1",
  "package": {
    "name": "hello",
    "version": "0.1.0",
    "directory": "/home/you/hello",
    "manifest": "/home/you/hello/Fracht.toml",
    "cxx-std": "17"
  },
  "build": {
    "profile": "dev",
    "directory": "/home/you/hello/build/dev",
    "compile-commands": "/home/you/hello/build/compile_commands.json"
  },
  "programs": [
    {
      "name": "hello",
      "path": "/home/you/hello/build/dev/bin/hello",
      "sources": ["src/main.cpp"]
    }
  ],
  "tests": [
    {
      "name": "hello",
      "path": "/home/you/hello/build/dev/bin/hello-tests",
      "sources": ["tests/hello_test.cpp"],
      "googletest": true
    }
  ],
  "dependencies": [
    { "name": "googletest", "version": "1.18.0", "source": "builtin" }
  ]
}
```

Keys are in kebab-case. A key whose value is unknown or not set is left out; no value is `null`. Paths are absolute, except `sources`. Lists keep their order from one run to the next.

## Format

`format` is `1`. It is raised when a key changes its meaning or disappears. New keys do not raise it, so a reader should ignore keys it does not know.

| Key | Value |
|---|---|
| `format` | The version of this format, a number. |
| `fracht` | The version of fracht, such as `0.6.1`. |
| `package.name` | The package's name. |
| `package.version` | The package's version. |
| `package.directory` | The directory of `Fracht.toml`. |
| `package.manifest` | The path of `Fracht.toml`. |
| `package.cxx-std` | `cxx-std` as the manifest spells it, such as `17` or `gnu17`. Left out if the manifest has none. |
| `package.c-std` | `c-std` as the manifest spells it, such as `11` or `gnu11`. Left out if the manifest has none. |
| `package.library` | How the package's own code is built, if it has any: `kind` is `static` or `shared`, `reason` says what decided it (`listed` in [`[libraries]`]({{< relref "reference/manifest.md#libraries" >}}), the package's `own` `library`, the `default` under `[libraries]`, or `unset`), and `path` is the file a build with the same `--release` and `--target` writes, such as `build/dev/lib/libapp.a`, or `build/dev/lib/libapp.so.0.1` for a shared package: the library its programs load. They find it through their run path, so a debugger that starts them needs no `LD_LIBRARY_PATH` for it. The test programs may load another one, built in `build/dev/test/lib/` when the tests switch on other features. Left out for a package with no library sources. |
| `package.features` | The [`[features]`]({{< relref "reference/manifest.md#features" >}}) table as the manifest writes it: each feature with the entries it lists, such as `"tls"`, `"dep:openssl"` or `"curl/ssl"`. Left out if the package declares none. |
| `build.profile` | `dev`, or `release` with `--release`. |
| `build.target` | The triple given with `--target`. Left out without `--target`: then the target is the compiler's, which this command does not ask. |
| `build.directory` | The [output directory]({{< relref "reference/build-output.md" >}}) of that profile and target: `build/<profile>`, or `build/target/<triple>/<profile>`. |
| `build.compile-commands` | The path of `build/compile_commands.json`. It may not exist yet. |
| `build.features` | The features that are on with the same `--features`, `--all-features` and `--no-default-features`, sorted, including those that others list and, in a workspace, those that other members ask for; without `Fracht.lock` or the sources on this machine, only the package's own. Left out if the package declares none. |
| `programs` | The programs, in the order `fracht run` lists them: the one of `src/main.*` first, then those of `src/bin/` by name, then those of `[[bin]]` in the order of the manifest. Empty if there are none. |
| `programs[].name` | What `fracht run --bin <name>` takes. The program of `src/main.*` has the package's name. |
| `programs[].path` | Where a build with the same `--release` and `--target` puts the program. The file may not exist yet. |
| `programs[].sources` | Its source files, relative to `package.directory`, with `/`. |
| `tests` | The test programs, in the order `fracht test` runs them: the default one first, if `tests/` has sources that no `[[test]]` claims, then those of `[[test]]` in the order of the manifest. Empty if there are none. |
| `tests[].name` | What `fracht test --test <name>` takes. The default test program has the package's name. |
| `tests[].path` | Where `fracht test` with the same `--release` and `--target` puts the test program. The file may not exist yet. |
| `tests[].sources` | Its source files, relative to `package.directory`, with `/`. |
| `tests[].googletest` | `true` if `fracht test` passes its filter to this program as `--gtest_filter`: `googletest` is one of the package's `[dependencies]` or `[dev-dependencies]`. |
| `dependencies` | The packages `Fracht.lock` records, by name, dependencies of dependencies and build-dependencies included. Left out if there is no `Fracht.lock`, if it cannot be read, or if it lacks a dependency that the manifest names or records a version that the manifest's requirement does not accept; a build would then change it. An empty list if the manifest has no dependencies. |
| `dependencies[].name` | The package's name. |
| `dependencies[].version` | The version that `Fracht.lock` records. |
| `system-dependencies` | The [system dependencies]({{< relref "reference/manifest.md#system-dependencies" >}}) of the package, conditional ones included, each checked on this machine, for the host or for the triple of `--target`. Left out if the package has none. |
| `system-dependencies[].name` | The key. |
| `system-dependencies[].version` | The requirement as normalized, such as `^1` for `"1"`. |
| `system-dependencies[].pkg-config` | The module names that are tried, in order. |
| `system-dependencies[].target` | The condition of the `[target.'cfg(…)'.system-dependencies]` table. Left out for an entry of `[system-dependencies]`. |
| `system-dependencies[].found` | Present when the entry is usable: `module`, `version` (if the file has one) and `file`. |
| `system-dependencies[].problem` | Present when it is not: the message, as `fracht build` prints it. |
| `run-environment` | The variables, by name, that `fracht run` and `fracht test` give programs and test programs on top of fracht's own environment: with [`[conan]`]({{< relref "reference/manifest.md#conan" >}}), every variable that the run environment of the last install sets, with the value it has once Conan's scripts are applied to the environment `fracht metadata` runs in, also if that environment already had the same value; then the [`[run.env]`]({{< relref "reference/manifest.md#runenv" >}}) of the packages the programs are built from, merged as `fracht run` merges them, without a variable of `[run.env]` that is set in the environment `fracht metadata` runs in. Which variables Conan's scripts set does not depend on whether the shell sourced them before. Conan's build environment is not part of it. Left out if there are none. A debugger that starts a program itself can set them. |
| `generate` | The [`[[generate]]`]({{< relref "reference/manifest.md#generate" >}}) steps of the package, in the order of the manifest, for a build with the same `--release` and `--target`. Left out if there are none. The steps of dependencies are not listed. |
| `generate[].name` | The step's `name`. |
| `generate[].tool` | `tool` as the manifest writes it. |
| `generate[].program` | Present when the tool was found: the program a build would run, searched for in the `PATH` the tool runs with: with [`[conan]`]({{< relref "reference/manifest.md#the-build-environment" >}}) and an install, the directories of Conan's build and run environments first, then the `PATH` of `fracht metadata`. |
| `generate[].built-from` | Present when the tool is `${bin:…}`: the [build-dependency]({{< relref "reference/manifest.md#build-dependencies" >}}) that fracht builds it from. `program` is then left out: the program exists only once a build made it. |
| `generate[].problem` | Present when it was not: the message, as `fracht build` prints it. |
| `generate[].directory` | The step's directory, `build/<profile>/generated/<package>/<name>`. |
| `generate[].outputs` | The files the step writes in the next build, sorted. They may not exist yet. |
| `generate[].public` | `true` when the step has [`public = true`]({{< relref "reference/manifest.md#public-headers" >}}); left out otherwise. |
| `workspace` | Present in a [workspace]({{< relref "reference/workspaces.md" >}}): the workspace the package is a member of. At a top without `[package]`, the output has only `format`, `fracht` and `workspace`. |
| `workspace.directory` | The directory of the top `Fracht.toml`. |
| `workspace.manifest` | The path of the top `Fracht.toml`. |
| `workspace.build-directory` | The one `build/` of the workspace. |
| `workspace.compile-commands` | The path of the one `build/compile_commands.json`. |
| `workspace.members` | The members, sorted by directory: `name` and `directory` of each. |
| `dependencies[].library` | `kind` and `reason`, as for `package.library`, for a dependency that may compile code, without `path`. Left out when the sources of the dependencies are not on this machine, and for header-only packages. |
| `dependencies[].targets` | The conditions, as written, such as `cfg(windows)`, in file order, of a package that the root package declares only in target tables, in `[target.'cfg(…)'.dependencies]`, `[target.'cfg(…)'.dev-dependencies]` or `[target.'cfg(…)'.build-dependencies]`. Left out for a package that is declared unconditionally anywhere, and for packages that only another package's conditional dependency reaches. |
| `dependencies[].on-target` | Present with `targets`: `true` if one of the conditions holds for the target that `fracht metadata` is asked for, `--target` or this machine. A `compiler` condition uses the compiler usual for that system. |
| `dependencies[].source` | `source` as `Fracht.lock` spells it: `builtin`, the name of a registry, `url+<url>` or `git+<url>`. Left out for a path dependency. |

```json
{ "name": "winsock", "version": "2.0.0", "source": "default", "targets": ["cfg(windows)"], "on-target": false }
```

`sources` are the files compiled on every system: `exclude` under `[build]` applies, `exclude` under a [`[target.'cfg(…)']`]({{< relref "reference/manifest.md#target" >}}) table does not, since whether it applies depends on the compiler's target. A program whose files such a table leaves out entirely is still listed.

A system dependency looks like this:

```json
"system-dependencies": [
  {
    "name": "zlib",
    "version": ">=1.2",
    "pkg-config": ["zlib"],
    "found": { "module": "zlib", "version": "1.3.1", "file": "/usr/lib/x86_64-linux-gnu/pkgconfig/zlib.pc" }
  }
]
```

Checking system dependencies reads `.pc` files. It still looks for no compiler and writes nothing, with one exception: with [`[conan]`]({{< relref "reference/manifest.md#conan" >}}), it does not run Conan: it searches the `.pc` files of the last install first and reads its run and build environments through one start of `/bin/sh`, and Conan's scripts then write their `deactivate_conan*.sh` into `build/conan/`. The scripts it sources are `conanrun.sh` and `conanbuild.sh` (and with Conan 1 `environment.sh.env`) in `build/conan/` of the project, or of the top of its workspace (`build/target/<triple>/conan/` with `--target`), and they are sourced only if fracht's home holds the proof that fracht ran that install and the scripts are those Conan wrote then; see [When Conan runs again]({{< relref "reference/manifest.md#when-conan-runs-again" >}}). Scripts that a checkout brings along are not sourced: without a proof, `fracht metadata` reports no Conan environment, as when Conan has not installed yet. Environments that cannot be read are a warning, and the output leaves out `run-environment`.

The `[target.'cfg(…)']` tables of `[run.env]`, `[[generate]]` and `[conan]` are read for the target of `--target`, or for this machine without it, since the command asks for no compiler; a condition on `compiler` is read for the compiler usual on that system, Clang on macOS and FreeBSD and GCC elsewhere. `run-environment` and `generate` list what applies there. The format does not change.

For the `[run.env]` of dependencies, `fracht metadata` reads the graph from `Fracht.lock` and the sources already on the machine, as `fracht run --offline --locked` would; it never downloads anything and never changes `Fracht.lock`. If that is not possible, because `Fracht.lock` is missing or a dependency's sources are not on the machine, `run-environment` has the root's `[run.env]` only, and a warning says so:

```text
warning: Fracht.lock is missing
  `run-environment` has the [run.env] of `app` only, not that of its dependencies; run `fracht fetch` to have them
```

Apart from that, `fracht metadata` does not resolve dependencies, so `dependencies` can be out of date in ways that only a resolution shows, such as a package that the manifest no longer needs and `Fracht.lock` still records. `fracht build` brings `Fracht.lock` up to date.

## Options

| Option | Description |
|---|---|
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--release` | Give the paths of the release build, in build/release. |
| `--target <TRIPLE>` | Give the paths of a build for this target, in `build/target/<TRIPLE>`. It must be a triple that `fracht build --target` accepts; its compiler is not looked for. |
| `--features <FEATURES>` | Switch on these [features]({{< relref "reference/manifest.md#features" >}}) of the package, separated by commas or spaces. May be given more than once. |
| `--all-features` | Switch on every feature of the package. |
| `--no-default-features` | Leave the package's `default` feature off. |
| `-v, --verbose` | Show the commands that are run. |
| `-p, --package <MEMBER>` | In a [workspace]({{< relref "reference/workspaces.md" >}}), the member to describe; by default the member the command runs in. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview]({{< relref "commands/_index.md" >}}).

## Examples

```console
$ fracht metadata
```

Prints the package with the paths of the dev build.

```console
$ fracht metadata --release --target x86_64-linux-musl
```

Prints the paths of the release build for `x86_64-linux-musl`.

## See also

- [`fracht test`]({{< relref "commands/fracht-test.md" >}})
- [`fracht compdb`]({{< relref "commands/fracht-compdb.md" >}})
- [Build output and caches]({{< relref "reference/build-output.md" >}})
