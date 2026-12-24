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

## On macOS

A bundle for macOS is made the same way. A program that uses Homebrew's brotli, `[system-dependencies] libbrotlidec = "1"`, gives:

```text
build/release/bundle
├── bin/app
└── lib
    ├── libbrotlicommon.1.dylib
    └── libbrotlidec.1.dylib
```

Homebrew's libraries load each other by absolute names such as `/opt/homebrew/opt/brotli/lib/libbrotlidec.1.dylib`, which a run path does not change. fracht changes the copies in the bundle so that each file loads the others relative to itself, `@loader_path/../lib/libbrotlidec.1.dylib` in `bin/app`, removes their absolute run paths, and signs them anew ad hoc. It needs `install_name_tool` and `codesign` for that, which come with the Xcode command line tools; `fracht doctor` shows them. The note names the libraries of macOS and the oldest macOS the bundle starts on:

```text
note: the bundle leaves these libraries to the machine it runs on: libSystem.B.dylib, libc++.1.dylib
  they belong to macOS; the bundle starts on macOS 15.0 and later, which bin/app was built for (-mmacosx-version-min)
```

The version is the newest that a program or library of the bundle was built for. Homebrew builds for the macOS it runs on, so a bundle of its libraries starts on that macOS and later ones. This was tried with Homebrew's libraries on Apple silicon, and with shared zlib 1.3.1 and fmt 11.0.2 that Conan 1.66.0 and Conan 2.35.0 installed: the bundle was copied to another directory, the build directory and the Conan home were not there, and the program started with `env -i` and `DYLD_PRINT_LIBRARIES=1` loaded both libraries from the bundle and everything else from `/usr/lib`.

A program that loads a framework outside macOS, such as Homebrew's Qt (`QtCore.framework`), gets the frameworks in a directory `Frameworks/` beside `bin/` and `lib/`, as an application has them in `Contents/Frameworks`:

```text
build/release/bundle
├── Frameworks
│   ├── QtCore.framework
│   │   ├── QtCore -> Versions/Current/QtCore
│   │   ├── Resources -> Versions/Current/Resources
│   │   └── Versions
│   │       ├── A
│   │       │   ├── QtCore
│   │       │   └── Resources/Info.plist
│   │       └── Current -> A
│   └── QtGui.framework
│       └── …
├── bin/app
└── lib
    └── libpng16.16.dylib
```

A framework that a framework loads is bundled too, as are the libraries a framework loads, and the frameworks that a copied plugin loads. Of each framework fracht copies the binary of the version that is loaded and `Resources` of that version, which holds the `Info.plist` that signing needs, and makes the links `Versions/Current`, `<Name>` and `Resources` again inside the bundle. `Headers`, debug variants and what else the directory holds stay behind. Each framework is signed anew as a directory, ad hoc, so that `codesign --verify --deep --strict` passes on it. The note says "frameworks" with the libraries: `Bundled build/release/bundle: 1 program, 1 shared library, 2 frameworks`. See [`fracht bundle`]({{< relref "commands/fracht-bundle.md#frameworks" >}}) for the rules.

Copy the bundle to another Mac with `scp -r` or `rsync` and start it there. A bundle that reaches the other Mac through a browser or a mail is in quarantine, and Gatekeeper refuses to start it: sign it with a Developer ID and notarize it before you hand it out, or have the user run `xattr -dr com.apple.quarantine` on it. See [`fracht bundle`]({{< relref "commands/fracht-bundle.md#macos" >}}).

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

A directory that only one system has goes under `[[target.'cfg(…)'.bundle.copy]]`, a variable that differs by system under `[target.'cfg(…)'.bundle.env]`, and `[target.'cfg(…)'.run.env]` does the same for `fracht run`; the tables that hold for the target of the build are added to the unconditional ones. See [`[target]`]({{< relref "reference/manifest.md#target" >}}).

## A Qt program and its plugins

This is the pattern for a program that loads plugins, such as Qt's. It was run with Qt's offscreen platform plugin, in containers of x86_64 Linux, with these installs of Qt:

| Conan | Qt, shared | Compiler | System |
|---|---|---|---|
| 1.66.0 | 5.15.14, also static | GCC 11.4.0 | Ubuntu 22.04 |
| 1.66.0 | 6.7.3 | GCC 11.4.0 (the profile says GCC 9, the newest that ConanCenter has a Qt 6 binary for) | Ubuntu 22.04 |
| 2.36.0 | 6.12.1 | GCC 13.3.0 | Ubuntu 24.04 |

In each, `fracht build`, `fracht run` and `fracht test` worked, `fracht bundle --release` wrote a bundle, and its start script ran in a fresh container of the same Ubuntu with the libraries the note of `fracht bundle` lists and neither Conan, Qt nor fracht. The programs were a widget made from a `.ui` file, a resource compiled by `rcc`, and a googletest test that uses a Qt class; see [Generating code]({{< relref "guide/generating-code.md#qt-moc-uic-and-rcc" >}}) for the `[[generate]]` tables. ConanCenter's binaries for Conan 2 had to be installed with `*:shared=True`, as below.

Qt finds its platform plugin through `QT_PLUGIN_PATH`, which the recipe of Qt 6 sets in the run environment for `fracht run`, with Conan 1 and Conan 2 alike. The plugins are files that the program opens with `dlopen`, so fracht does not see them as libraries of the program. Copy them, and fracht bundles the libraries they need:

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

The start script never sets `LD_LIBRARY_PATH` on its own. On macOS no variable is needed for this: fracht changes the copied plugins to load the libraries of `lib/` relative to themselves, and no note appears.

In all three runs, on Linux, the offscreen plugin also started from `bin/viewer` without the two variables, because Qt finds `plugins/` beside `lib/`; the variables are for plugins whose libraries only they load, and for other platform plugins, which were not run.

The machine that runs the bundle needs the libraries the note of `fracht bundle` lists as the machine's. For Qt 6 on Ubuntu that included `libopengl0` as well as `libgl1`: without it the offscreen plugin was found but not loaded, and Qt said only `Could not load the Qt platform plugin "offscreen"`; `QT_DEBUG_PLUGINS=1` names the missing library.

### Qt 5 from Conan 1

The recipe of `qt/5.15.14` for Conan 1 sets no `QT_PLUGIN_PATH`: Qt 5 finds its `plugins/` directory from where `libQt5Core` is, and the run environment only holds `PATH` with the directory of `moc`, `uic` and `rcc`. `${env:QT_PLUGIN_PATH}` is then an error, as for any variable nothing sets:

```text
error: [[bundle.copy]] of package `viewer` copies from `${env:QT_PLUGIN_PATH}/platforms`, but no program that fracht starts gets `QT_PLUGIN_PATH`
```

A `conanfile.txt` can have Conan copy the plugins next to its other files, with `[imports]`, and `from` is then a path inside the package:

```ini
[imports]
plugins/platforms, *.so -> ./plugins/platforms
```

```toml
[[bundle.copy]]
from = "build/conan/plugins/platforms"
to = "plugins/platforms"
```

The bundle started with `QT_PLUGIN_PATH` and `LD_LIBRARY_PATH` set under `[bundle.env]` as above, and without. Conan 2 has no `[imports]`; there a `conanfile.py` has to copy the files in its `generate()` or name the directory in a variable of its own.

### What ConanCenter's Qt binary needs

For Conan 1, ConanCenter has binaries of Qt for x86_64 Linux only, with GCC 5, 7, 9 or 11 for `qt/5.15.14` and GCC 9 for `qt/6.7.3`, made some time ago. The recipe's ranges resolve to newer versions of Qt's dependencies today, so Conan says `Missing prebuilt package`. The conanfile that installed the shared `qt/5.15.14` had to name every dependency version of the binary, found with `conan search qt/5.15.14@ -r conancenter` and its table, and two of them by recipe revision as well, with `CONAN_REVISIONS_ENABLED=1` in the environment, because newer revisions of `fontconfig` and `util-linux-libuuid` changed their package ids:

```ini
[requires]
qt/5.15.14
zlib/1.3.1
openssl/3.2.2
libpng/1.6.43
sqlite3/3.46.0
expat/2.6.2
fontconfig/2.15.0#ac453610775da6db513638c3cd7b6ee6
util-linux-libuuid/2.39.2#339f80aea7e5cf507b5b9839a128909f
# ... and the other 21 packages of `conan search`, each at the version of the binary

[options]
qt:shared=True

[imports]
plugins/platforms, *.so -> ./plugins/platforms
```

`qt/6.7.3` needed the versions of its dependencies named the same way, without revisions. With Conan 2, `qt/6.12.1:*` needed `sqlite3/3.54.1` and `zlib/1.4`, and every package shared:

```ini
[requires]
qt/6.12.1
sqlite3/3.54.1
zlib/1.4

[options]
*:shared=True
```

Conan 1 also needs the profile to say `compiler.libcxx=libstdc++11` and a `[conf]` with `tools.system.package_manager:mode=install` for `opengl/system`, which installed the X and OpenGL development packages with `apt-get` in the build container. All three installs worked with the same `Fracht.toml` apart from the profile name and the Qt major version in `[system-dependencies]` and in the tools of `[[generate]]`.

### Static Qt

With `qt:shared=False`, Conan 1 gave a static `qt/5.15.14`; a bundle of the program holds `bin/viewer` and nothing else. A static Qt has no platform plugin on the disk: the program links one, which needs `Q_IMPORT_PLUGIN(QXcbIntegrationPlugin)` in its sources and the module under `[system-dependencies]`:

```toml
[system-dependencies]
Qt5Core = "5"
Qt5Gui = "5"
Qt5Widgets = "5"
qtQXcbIntegrationPlugin = "*"
```

It ran with `QT_QPA_PLATFORM=xcb` under `xvfb-run`, both from the build directory and from the bundle in a fresh container. The offscreen plugin of a static Qt was not run: Conan writes no `.pc` file for it, and linking `libqoffscreen.a` by hand with `[build] link-flags` failed on the order of Qt's static support libraries.

## Before you ship

- A bundle holds the libraries it was built with. Qt is LGPL, and other libraries have their own licenses: they may require, for the LGPL for example, that users can replace the library and that notices are given. fracht does not check this.
- A bundle for macOS is signed ad hoc, which does for copying it to other Macs but not for downloads; see [On macOS](#on-macos) and [Limitations]({{< relref "reference/limitations.md#bundles" >}}).
- Each `fracht bundle` empties `build/<profile>/bundle/` and writes it again.

## See also

- [`fracht bundle`]({{< relref "commands/fracht-bundle.md" >}})
- [`[run.env]`]({{< relref "reference/manifest.md#runenv" >}}), [`[bundle]`]({{< relref "reference/manifest.md#bundle" >}})
- [Portable binaries]({{< relref "guide/portable-binaries.md" >}})
