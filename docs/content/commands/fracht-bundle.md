---
title: fracht bundle
weight: 6
summary: Build the programs and write them with the shared libraries they load into a directory.
---
Build the programs and write them with the shared libraries they load into `build/<profile>/bundle`.

## Synopsis

```text
fracht bundle [OPTIONS]
```

## Description

`fracht bundle` builds like [`fracht build`]({{< relref "commands/fracht-build.md" >}}), the programs only and no tests, and writes `build/<profile>/bundle/`. With `--target <triple>` that is `build/target/<triple>/<profile>/bundle/`. The directory is emptied first, so it holds exactly the current bundle; fracht deletes nothing outside it. The profile is `dev`, as for `fracht build`; the bundle one ships is `--release`.

The bundle holds:

| Path | Contents |
|---|---|
| `bin/<program>` | Every program of the package: those of `src/main.*`, `src/bin/` and `[[bin]]`. |
| `lib/<soname>` | The shared libraries the programs load that are not the system's, copied as files, links followed, under the name in their `DT_SONAME`, or under the name the program needs when the `DT_SONAME` is not a plain file name, such as one with `/` or `..`. |
| | What the [`[[bundle.copy]]`]({{< relref "reference/manifest.md#bundlecopy" >}}) entries of the packages of the build copy. |
| `<program>` | A start script per program, only if some package of the build has [`[bundle.env]`]({{< relref "reference/manifest.md#bundleenv" >}}). |

A package without a program has nothing to bundle, and the command fails:

```text
error: package `app` has no program to bundle
  add src/main.cpp or src/bin/<name>.cpp to get one; Fracht.toml needs no change
```

### Which libraries

fracht reads the dynamic section of the programs itself, ELF files of 32 and 64 bit and both byte orders; it needs no `readelf`, `ldd` or `patchelf`. A library that a program needs (`DT_NEEDED`) is bundled if it is found

1. in a directory that fracht linked a run path for, which are the directories of the packages built as [shared libraries]({{< relref "guide/shared-libraries.md" >}}) and those of the shared libraries of [`[system-dependencies]`]({{< relref "reference/manifest.md#run-paths" >}}), or then
2. in a directory of `LD_LIBRARY_PATH` of the run environment that fracht computed for `fracht run`, the one that [`[conan]`]({{< relref "reference/manifest.md#the-run-environment" >}}) generated with [`[run.env]`]({{< relref "reference/manifest.md#runenv" >}}) over it. Only the directories that Conan's scripts themselves name count, as they name them in a known environment: what a shell happens to have in `LD_LIBRARY_PATH` never ends up in a bundle, and a shell that sourced `conanrun.sh` before gives the same bundle as one that did not. Or then
3. in the run path of the library that needs it: `DT_RUNPATH`, or `DT_RPATH` if it has none, with `$ORIGIN` resolved. System library directories in it are skipped.

The second place finds a library that `fracht run` loads only because the run environment names its directory: one that another library needs, but that no `.pc` file names and no run path points to. Libraries found are followed in turn. A name that is found in none of these is the system's: it is not bundled and is listed after bundling. The libraries of glibc and musl and their loaders (`libc.so.6`, `libm.so.6`, `libpthread`, `libdl`, `librt`, `ld-linux…` and so on) are never bundled, even if found. Nothing is guessed from `/usr/lib`. A library of another processor or class that is found first is passed over, as the loader does. Nothing in this is specific to Conan: it works for every system dependency whose shared library is outside the system's own directories.

fracht reads the ELF files among the files that `[[bundle.copy]]` copies too, and bundles the libraries they need in the same way, into `lib/`. A library that only such a file needs is found by the program only through `LD_LIBRARY_PATH`; see [`[bundle.env]`]({{< relref "reference/manifest.md#bundleenv" >}}).

### The second link

The program in the bundle is linked a second time, into `build/<profile>/bundle-bin/<program>`, and copied from there to `bin/`. The link is a step of the build with its own record: it runs again only when its inputs change, and is shown as `Linking app for the bundle`. The program in `build/<profile>/bin/` is unchanged, so `fracht run`, `fracht test` and debuggers keep working through the absolute run paths.

The second link line is the first one with each absolute `-Wl,-rpath,<dir>` replaced by:

- `-Wl,-rpath,$ORIGIN/../lib`,
- one `-Wl,-rpath-link,<dir>` per directory of the run paths of the first link, and
- `-Wl,--no-as-needed` followed by the path of every library bundled for that program, which are those it loads directly or through other bundled libraries.

`$ORIGIN/../lib` lets the program find its libraries wherever the bundle is. But a run path of a program applies only to the libraries that the program itself names, and a library that only another library needs is looked for in the run path of that library, which for a library built by a package manager may point to where it was built, Conan's cache for example. Naming every bundled library on the link line makes each one a library of the program, so the loader has it loaded before it is looked for. No library is changed.

A program linked with `link = "static"` loads no library: the bundle has no `lib/`, and the program is not linked again. A program whose link has no run paths and that loads no library outside the system's is copied as built.

### Systems

Bundling shared libraries works for ELF files, so on Linux. On macOS a program that loads only the system's libraries can be bundled; it is copied as built. A program that is no ELF file and is linked with shared libraries of system dependencies is an error:

```text
error: cannot bundle /home/me/app/build/dev/bin/app: it is no ELF file, and fracht bundles shared libraries for Linux only so far
  it is linked with shared libraries from /opt/homebrew/opt/zlib/lib; on this system a bundle can hold only programs that load no shared library but the system's
```

The libraries of glibc and of the system are never bundled. A program built against a newer glibc does not start on an older one, so build the bundle on the oldest system it must run on; see [Portable binaries]({{< relref "guide/portable-binaries.md" >}}) and [Old systems]({{< relref "reference/old-systems.md" >}}).

Shipping libraries such as Qt, which is LGPL, carries obligations, for the LGPL for example that users can replace the library and that notices are given. fracht does not check them.

### Output

The paths are relative to the current directory:

```text
     Linking app for the bundle
    Finished dev profile in 0.36s
     Bundled build/dev/bundle: 1 program, 3 shared libraries, 4 copied files, 1 start script
note: the bundle leaves these libraries to the machine it runs on: libc.so.6, libgcc_s.so.1, libm.so.6, libstdc++.so.6
  they belong to the system; build the bundle on the oldest system it must run on, since a program built against a newer glibc does not start on an older one
```

The parts "copied files" and "start script" are left out when there are none. Further notes:

Libraries that only copied files load, left out when `[bundle.env]` sets `LD_LIBRARY_PATH`:

```text
note: lib/ holds libraries that only copied files load: libQt6XcbQpa.so.6
  a library loaded later, such as a plugin, finds them only through LD_LIBRARY_PATH; set it under [bundle.env]: LD_LIBRARY_PATH = "${bundle-dir}/lib"
```

Variables that `fracht run` sets and the bundle does not:

```text
note: `fracht run` gives the programs variables that the bundle does not set:
  OUR_MODULE_PATH, from [run.env] of package `ourmod`
  QT_PLUGIN_PATH, from the run environment of [conan]
  if a program needs one, copy what it names with [[bundle.copy]] and set it under [bundle.env]
```

The list holds every variable that `fracht run` would set from [`[run.env]`]({{< relref "reference/manifest.md#runenv" >}}) or from Conan's run environment and that no `[bundle.env]` sets, except the search paths of programs and libraries (`PATH`, `LD_LIBRARY_PATH`, `DYLD_*`), which the bundle handles itself. Variables of Conan's run environment are never copied into the bundle by themselves: they point into Conan's cache.

A `${env:NAME}` that holds several directories copies from the first:

```text
note: `QT_PLUGIN_PATH` names several directories; [[bundle.copy]] of package `app` copies `${env:QT_PLUGIN_PATH}/platforms` from the first, /root/.conan2/p/qt…/p/plugins/platforms
```

### Errors of copying

The errors of `[[bundle.copy]]` that can be found only after the build:

```text
error: [[bundle.copy]] of package `mod` copies from `${env:NOWHERE}`, but no program that fracht starts gets `NOWHERE`
  name a variable of [run.env] or of the run environment that `fracht metadata` lists under `run-environment`, or copy from a path inside the package
```

```text
error: [[bundle.copy]] of package `mod` copies from `missing`, which does not exist
  looked for /home/me/mod/missing
```

```text
error: [[bundle.copy]] of package `mod` copies /home/me/mod/modules/out, a symbolic link to ../../app/config, which leads out of `${env:MOD_PATH}`
  fracht copies a link only as what it points to inside what is copied; copy that with an entry of its own
```

An entry of a dependency, from a registry, git, a URL or a path outside the workspace, copies only what lies inside the dependency's own directory, with every symbolic link resolved, that of `from` itself and those above it included. The entries of the package you bundle and of the members of its workspace copy from anywhere, such as Qt's plugins from Conan's cache through `${env:QT_PLUGIN_PATH}`:

```text
error: [[bundle.copy]] of package `mod` copies from `${env:LOOT}`, which is /home/me/secret, outside the package's directory /home/me/mod
  a dependency's entries may copy only what lies inside its own directory; if the bundle needs it, copy it with an entry of your own package
```

Two entries that would write different files to one path:

```text
error: two different files would be `etc/app/app.conf` in the bundle: /home/me/app/config/app.conf from `config` of package `app` and /home/me/mod/modules/a.txt from `modules/a.txt` of package `mod`
  give one of them another `to` under [[bundle.copy]]
```

Two entries that write the same file with the same content are fine. Nothing is written outside the bundle, whoever names the path; a path that is not inside it is an error that names what would be written there:

```text
error: the library /home/me/sys/libfoo.so would be `lib/../escaped` in the bundle, which is not a path inside it
  a path in the bundle is relative and has no empty part, `.` or `..`; rename what gives it that name
```

A path that would be a file and a directory:

```text
error: `bin/app` in the bundle would be a file, the program `app`, and a directory for /home/me/mod/modules/a.txt from `modules` of package `mod`
  give one of them another `to` under [[bundle.copy]]
```

In a [workspace]({{< relref "reference/workspaces.md" >}}), `fracht bundle` bundles one member: the one it runs in, or the one `-p` names. Its bundle is `build/<profile>/<member>/bundle/`.

## Options

| Option | Description |
|---|---|
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--release` | Build with optimizations, into build/release. |
| `-v, --verbose` | Show the commands that are run. |
| `-j, --jobs <N>` | Number of parallel jobs; defaults to the number of CPUs. |
| `--locked` | Fail if Fracht.lock would have to change. |
| `--target <TRIPLE>` | Build for this target with its cross compiler `<TRIPLE>-g++`, into `build/target/<TRIPLE>`. |
| `--features <FEATURES>` | Switch on these [features]({{< relref "reference/manifest.md#features" >}}) of the package, separated by commas or spaces. May be given more than once. |
| `--all-features` | Switch on every feature of the package. |
| `--no-default-features` | Leave the package's `default` feature off. |
| `--offline` | Use only what is already on this machine; never touch the network. |
| `-p, --package <NAME>` | In a [workspace]({{< relref "reference/workspaces.md" >}}), act on this member; may be given more than once. |
| `--workspace` | In a workspace, act on every member. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview]({{< relref "commands/_index.md" >}}).

## Examples

```console
$ fracht bundle --release
```

Builds the programs with optimizations and writes `build/release/bundle/`.

```console
$ fracht bundle --release --locked --offline
```

The same without changing the lockfile or touching the network.

```console
$ cp -r build/release/bundle /opt/app && /opt/app/bin/app
```

Runs the bundle from another place; with `[bundle.env]`, start `/opt/app/app` instead.

## See also

- [Shipping a program]({{< relref "guide/shipping.md" >}})
- [`[run.env]`]({{< relref "reference/manifest.md#runenv" >}}), [`[bundle]`]({{< relref "reference/manifest.md#bundle" >}})
- [`fracht build`]({{< relref "commands/fracht-build.md" >}})
- [Portable binaries]({{< relref "guide/portable-binaries.md" >}})
