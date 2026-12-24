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
| `lib/<soname>` | The shared libraries the programs load that are not the system's, copied as files, links followed, under the name in their `DT_SONAME`, or under the name the program needs when the `DT_SONAME` is not a plain file name, such as one with `/` or `..`. On macOS under the last part of their install name, such as `libz.1.dylib`; see [macOS](#macos). |
| `Frameworks/<Name>.framework/…` | On macOS, the frameworks outside macOS that the programs and the files copied by `[[bundle.copy]]` load: the binary and `Resources` of the version that is loaded, with the links that make the directory a framework; see [Frameworks](#frameworks). |
| | What the [`[[bundle.copy]]`]({{< relref "reference/manifest.md#bundlecopy" >}}) entries of the packages of the build copy. |
| `<program>` | A start script per program, only if some package of the build has [`[bundle.env]`]({{< relref "reference/manifest.md#bundleenv" >}}). |

A package without a program has nothing to bundle, and the command fails:

```text
error: package `app` has no program to bundle
  add src/main.cpp or src/bin/<name>.cpp to get one; Fracht.toml needs no change
```

### Which libraries

This section is about Linux and the other systems of ELF files; [macOS](#macos) has its own. fracht reads the dynamic section of the programs itself, ELF files of 32 and 64 bit and both byte orders; it needs no `readelf`, `ldd` or `patchelf`. A library that a program needs (`DT_NEEDED`) is bundled if it is found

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

`$ORIGIN/../lib` lets the program find its libraries wherever the bundle is. But a run path of a program applies only to the libraries that the program itself names, and a library that only another library needs is looked for in the run path of that library, which for a library built by a package manager may point to where it was built, Conan's cache for example. Naming every bundled library on the link line makes each one a library of the program, so the loader has it loaded before it is looked for. On Linux no library is changed.

A program linked with `link = "static"` loads no library: the bundle has no `lib/`, and the program is not linked again. A program whose link has no run paths and that loads no library outside the system's is copied as built.

### macOS

For a target of macOS, fracht reads the Mach-O files of the programs itself: 64-bit files and universal ones, of which it reads the code for the processor of the target. A library that a file loads, normally, weakly, lazily or re-exported, is looked for as dyld looks for it when `fracht run` starts the program:

1. by the last part of its name in a directory of `DYLD_LIBRARY_PATH` of the run environment, as for `LD_LIBRARY_PATH` above;
2. then by the name itself: an absolute install name as it is, `@rpath/…` in the run paths (`LC_RPATH`) of the file and of the files that loaded it, which is how a framework with an `@rpath/` install name is found too, since the program has a run path to the directory of its frameworks, `@loader_path/…` beside the file and `@executable_path/…` beside the program.

A file of another processor is passed over. A library of macOS, any name below `/usr/lib/`, `/System/` or `/Library/Apple/`, is never bundled; macOS keeps them in its shared cache, not as files. A weak library found nowhere is left to the machine and named in the note. Any other library found nowhere is an error, since the program starts on no Mac without it:

```text
error: cannot bundle: /Users/me/app/build/dev/bin/app loads @rpath/libgone.dylib, which is found nowhere
  fracht looked for /opt/homebrew/lib/libgone.dylib; it is no library of macOS, so the program starts neither here nor on another Mac without it: install it, or link with it where it is
```

A library is bundled as `lib/<name>`, the last part of its install name: Homebrew's `/opt/homebrew/opt/zlib/lib/libz.1.dylib` is `lib/libz.1.dylib`, whichever link to it the program was linked with, and the file is copied, not the link. A framework outside macOS, such as `QtCore.framework`, is bundled as a directory of its own; see [Frameworks](#frameworks).

The program is linked a second time as on Linux, with `-Wl,-rpath,@executable_path/../lib -Wl,-headerpad_max_install_names` in place of its absolute run paths. A library of a package manager loads others by absolute names, which a run path does not change, so fracht then changes the copies in the bundle, never the originals, with `install_name_tool`:

- every name by which a file loads a library of `lib/` becomes one relative to that file: `@loader_path/../lib/libz.1.dylib` in `bin/app`, `@loader_path/libz.1.dylib` in `lib/libpng16.16.dylib`, `@loader_path/../../lib/libz.1.dylib` in a file copied to `plugins/platforms/`. It holds whoever loads the file, a plugin opened with `dlopen` too;
- every absolute run path is removed, also the one that `fracht run` needs for the frameworks of a system dependency, so that no library is looked for outside the bundle, also not in a Homebrew of the other Mac or where it was built;
- a library's install name becomes `@rpath/<name>`, and a framework's `@rpath/<Name>.framework/Versions/<version>/<Name>`.

A changed file loses its signature, and Apple silicon runs no code without one, so fracht signs each changed file anew, ad hoc, with `codesign --force --sign -`. Both tools come with the Xcode command line tools, as the compiler does; fracht looks for them next to the compiler and then in `PATH`, and [`fracht doctor`]({{< relref "commands/fracht-doctor.md" >}}) shows where. A bundle that needs no change, such as that of a program that loads only the system's libraries, needs neither. Without them:

```text
error: cannot bundle for macOS: install_name_tool is neither next to the compiler /usr/bin/c++ nor in PATH
  fracht changes the libraries in the bundle with install_name_tool and signs them with codesign; both come with the Xcode command line tools: xcode-select --install
```

Both are also needed for a bundle with a framework, since each framework is signed.

The files that `[[bundle.copy]]` copies are changed the same way if they are Mach-O files for the target, so a plugin finds the libraries that only it loads without `DYLD_LIBRARY_PATH`. The start script never sets `DYLD_LIBRARY_PATH`: macOS removes the variable before it starts a program of the system such as `/bin/sh` or `/usr/bin/env`, a program with the hardened runtime ignores it, and it would change where every program started from the bundle finds its libraries.

#### Frameworks

A framework is a directory `<Name>.framework` with the binary at `Versions/<version>/<Name>`, the link `Versions/Current` to the version, links `<Name>` and `Resources` through it, and `Resources` with the `Info.plist`, `Headers` and more. A file names it as `…/QtCore.framework/Versions/A/QtCore` or `…/QtCore.framework/QtCore`, by an absolute path, `@rpath/`, `@loader_path/` or `@executable_path/`, and fracht finds it as it finds a library. A name through `Versions/Current` or through the link `<Name>` leads to the same framework as the name of the version, and the framework is bundled once, under the version its link leads to. A framework without `Versions`, as iOS has them, is bundled with its binary and its `Info.plist` and `Resources` at the top.

A framework of macOS, any below `/System/` or `/Library/Apple/`, is never bundled and is listed in the note with the libraries of macOS. A framework found nowhere is an error as a library is, and a weak one is left to the machine. A name that is no framework binary, such as `QtCore.framework/Headers/QtCore`, or a link `QtCore.framework/QtCore` that leads to another framework, is an error.

The frameworks are in `Frameworks/` beside `bin/` and `lib/`, not in `lib/`: `lib/` holds files and has one flat layout, and a framework is a directory that macOS expects under that name, as an application has `Contents/Frameworks`. Every file that loads a framework gets a name relative to itself, as for a library: `@loader_path/../Frameworks/QtCore.framework/Versions/A/QtCore` in `bin/app`, `@loader_path/../../Frameworks/…` in a plugin in `plugins/platforms/`, `@loader_path/../../../QtCore.framework/Versions/A/QtCore` in `QtGui`. No run path is involved, so a copied file finds it however it is loaded.

Of each framework fracht copies

- the binary of the version that is loaded, and everything below `Resources` of that version except `*.prl` and `*.dSYM`: `Info.plist` is what code signing of a framework needs, and the framework may read the rest at run time;
- the links `Versions/Current` to the version, `<Name>` to `Versions/Current/<Name>` and `Resources` to `Versions/Current/Resources`, made again as links inside the bundle, and the links inside `Resources` that point to something inside `Resources`.

`Headers`, `Helpers`, `PlugIns`, `XPCServices`, `Libraries`, other versions, debug variants such as `QtCore_debug` and `.dSYM` directories are left out. A link that leads out of the copied part is not followed and not copied, and a note says which:

```text
note: the framework QtCore.framework has a symbolic link that fracht does not copy: Versions/A/Resources/outside.txt -> ../../../../../secret.txt
  a link is copied only if it points to something inside the copied part of the framework, its binary and its `Resources`
```

The binary is changed as a library is, and then each framework is signed as a directory with `codesign --force --sign - <bundle>/Frameworks/<Name>.framework`, which signs the version that `Versions/Current` names and seals `Resources` with it. `codesign --verify --deep --strict` passes on the result. A framework without `Resources/Info.plist` fails there, and the error says so. The frameworks that the libraries a framework loads, and those of copied plugins, need are found in the same walk. fracht does not read `qt.conf` or any other file of the application: a Qt program that looks for its plugins and frameworks by `qt.conf` or `QT_PLUGIN_PATH` still needs [`[[bundle.copy]]`]({{< relref "reference/manifest.md#bundlecopy" >}}) and [`[bundle.env]`]({{< relref "reference/manifest.md#bundleenv" >}}) for them.

The note lists the libraries of macOS that the bundle leaves to the machine, and the oldest macOS it starts on: the newest of what the programs and libraries were built for.

```text
note: the bundle leaves these libraries to the machine it runs on: libSystem.B.dylib, libc++.1.dylib
  they belong to macOS; the bundle starts on macOS 14.0 and later, which lib/libz.1.dylib was built for (-mmacosx-version-min)
```

A library built by Homebrew is built for the macOS it was installed on. To ship to older ones, build the program and its libraries with `-mmacosx-version-min=<version>` in `flags` and `link-flags` of the [profile]({{< relref "reference/manifest.md#profiledev-and-profilerelease" >}}), and the libraries likewise, as Conan does with `os.version`.

A bundle is signed ad hoc only: it runs on the Mac it was built on and on others from a directory copied with `cp`, `scp` or `rsync`. A bundle downloaded with a browser or mailed gets the quarantine attribute, and Gatekeeper refuses to start it; to ship to other people, sign the files with a Developer ID (`codesign --sign "Developer ID Application: …" --options runtime`), notarize them with `xcrun notarytool` and staple the ticket, or let the user remove the attribute with `xattr -dr com.apple.quarantine <bundle>`.

### Systems

Bundling shared libraries works for ELF files, so on Linux and the other systems that use them, and for Mach-O files on macOS. For any other target, a program that is neither and is linked with shared libraries of system dependencies is an error:

```text
error: cannot bundle C:\app\build\dev\bin\app.exe: it is no ELF file, and fracht bundles shared libraries of ELF files, for Linux, and of Mach-O files, for macOS, only
  it is linked with shared libraries from C:\deps\lib; for this target a bundle can hold only programs that load no shared library but the system's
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

Libraries that only copied files load, left out when `[bundle.env]` sets `LD_LIBRARY_PATH`, and on macOS, where the copies are changed to find them:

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

Runs the bundle from another place; with `[bundle.env]`, start `/opt/app/app` instead. On macOS, `cp -R` the same way.

## See also

- [Shipping a program]({{< relref "guide/shipping.md" >}})
- [`[run.env]`]({{< relref "reference/manifest.md#runenv" >}}), [`[bundle]`]({{< relref "reference/manifest.md#bundle" >}})
- [`fracht build`]({{< relref "commands/fracht-build.md" >}})
- [Portable binaries]({{< relref "guide/portable-binaries.md" >}})
