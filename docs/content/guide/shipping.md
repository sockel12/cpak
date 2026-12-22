---
title: Shipping a program
weight: 96
summary: From a program that runs with fracht run to a directory that starts on another machine.
---
This page walks from a program that works under `fracht run` to a bundle that starts on another machine. `fracht run` finds the shared libraries of a program through absolute run paths of the build machine, and gives it the variables of [`[conan]`]({{< relref "reference/manifest.md#the-run-environment" >}}) and [`[run.env]`]({{< relref "reference/manifest.md#runenv" >}}). A bundle has neither, so everything the program needs goes into the bundle.

## Libraries from Conan

A package has `[conan]` and lists a library under `[system-dependencies]`:

```toml
[package]
name = "app"
version = "0.1.0"
cxx-std = "17"

[conan]
conanfile = "conanfile.txt"

[system-dependencies]
zlib = "1"
```

`fracht run` works: the program is linked with run paths into Conan's cache. To ship it, build a release bundle:

```console
$ fracht bundle --release
```

fracht links the program a second time for the bundle and writes `build/release/bundle/`:

```text
build/release/bundle
├── bin/app
└── lib/libz.so.1
```

The program in `bin/` finds `lib/` through a run path relative to itself, wherever the bundle is. Copy the directory to a machine without Conan and start it:

```console
$ scp -r build/release/bundle other:/opt/app
$ ssh other /opt/app/bin/app
```

The libraries of the system, glibc, `libstdc++` and the like, are not in the bundle. fracht lists them after bundling:

```text
note: the bundle leaves these libraries to the machine it runs on: libc.so.6, libgcc_s.so.1, libm.so.6, libstdc++.so.6
  they belong to the system; build the bundle on the oldest system it must run on, since a program built against a newer glibc does not start on an older one
```

A bundle of a program that uses Qt still needs the machine's OpenGL and X libraries, which the note lists as the machine's (`libGL.so.1`, `libX11.so.6` and others). On Debian and Ubuntu they come from packages such as `libgl1`, `libopengl0`, `libglx0` and `libx11-6`, `libxkbcommon0` and `libfontconfig1`. A machine without a display can run the program with `QT_QPA_PLATFORM=offscreen`; the libraries must be there all the same.

Build on the oldest system the bundle must run on; see [Portable binaries]({{< relref "guide/portable-binaries.md" >}}) and [Old systems]({{< relref "reference/old-systems.md" >}}). A program linked with `link = "static"` loads no library, and its bundle has no `lib/`.

## A directory a dependency needs

A package `ourmod`, a dependency, reads its configuration from the directory named by `OUR_MODULE_PATH`. For `fracht run` it sets the variable itself, to a directory of its own sources:

```toml
[run.env]
OUR_MODULE_PATH = "${package-dir}/modules"
```

`${package-dir}` is the directory of the package that declares the table, wherever fracht keeps its sources. `fracht test` sets it too; compilers and other build steps never see it.

The bundle has no such directory. Copy it in and name its place in the bundle:

```toml
[[bundle.copy]]
from = "modules"
to = "share/our-module"

[bundle.env]
OUR_MODULE_PATH = "${bundle-dir}/share/our-module"
```

`from` is relative to the package that declares the entry. Because `[bundle.env]` exists, the bundle now has a start script `app` next to `bin/`. It finds the directory of the bundle, even through a symbolic link, sets `OUR_MODULE_PATH` and starts `bin/app` with the arguments. Start the program through it:

```console
$ /opt/app/app --input data.txt
```

If a variable that `fracht run` sets is missing from the bundle, fracht says so:

```text
note: `fracht run` gives the programs variables that the bundle does not set:
  OUR_MODULE_PATH, from [run.env] of package `ourmod`
  if a program needs one, copy what it names with [[bundle.copy]] and set it under [bundle.env]
```

## A Qt program and its plugins

This is the pattern for a program that loads plugins, such as Qt's. It was run on Linux with a shared Qt 6 that Conan 2 installed and Qt's offscreen platform plugin, not with Conan 1.

Qt finds its platform plugin through `QT_PLUGIN_PATH`, which the run environment of Conan sets for `fracht run`. The plugins are files that the program opens with `dlopen`, so fracht does not see them as libraries of the program. Copy them, and fracht bundles the libraries they need:

```toml
[[bundle.copy]]
from = "${env:QT_PLUGIN_PATH}/platforms"
to = "plugins/platforms"

[bundle.env]
QT_PLUGIN_PATH = "${bundle-dir}/plugins"
LD_LIBRARY_PATH = "${bundle-dir}/lib"
```

`${env:QT_PLUGIN_PATH}` is a variable of the run environment that fracht computed, not of your shell. If it holds several directories, the first is used and fracht says so. A library that only a plugin needs is not found through the run path of the program. fracht puts it into `lib/` and notes it; `LD_LIBRARY_PATH` in `[bundle.env]` is what makes the plugin find it:

```text
note: lib/ holds libraries that only copied files load: libQt6XcbQpa.so.6
  a library loaded later, such as a plugin, finds them only through LD_LIBRARY_PATH; set it under [bundle.env]: LD_LIBRARY_PATH = "${bundle-dir}/lib"
```

The start script never sets `LD_LIBRARY_PATH` on its own.

## Before you ship

- A bundle holds the libraries it was built with. Qt is LGPL, and other libraries have their own licenses: they may require, for the LGPL for example, that users can replace the library and that notices are given. fracht does not check this.
- On macOS only programs that load no shared library outside the system can be bundled so far; see [Limitations]({{< relref "reference/limitations.md#bundles" >}}).
- Each `fracht bundle` empties `build/<profile>/bundle/` and writes it again.

## See also

- [`fracht bundle`]({{< relref "commands/fracht-bundle.md" >}})
- [`[run.env]`]({{< relref "reference/manifest.md#runenv" >}}), [`[bundle]`]({{< relref "reference/manifest.md#bundle" >}})
- [Portable binaries]({{< relref "guide/portable-binaries.md" >}})
