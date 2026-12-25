---
title: The manifest
weight: 10
summary: Every table and key of Fracht.toml.
---
`Fracht.toml` describes a package. Only `[package]` is required. Unknown tables and keys are errors that name the line.

```toml
[package]
name = "app"
version = "0.1.0"
cxx-std = "17"

[dependencies]
fmt = "10"

[dev-dependencies]
googletest = "1"
```

Tables: `[package]`, `[workspace]`, `[workspace.package]`, `[workspace.dependencies]`, `[dependencies]`, `[dev-dependencies]`, `[build-dependencies]`, `[system-dependencies]`, `[conan]`, `[libraries]`, `[run.env]`, `[bundle]`, `[profile.dev]`, `[profile.release]`, `[tools]`, `[build]`, `[build.cmake]`, `[build.test]`, `[exports]`, `[features]`, `[target.'cfg(…)']`, `[source]`, `[patch]`, `[override]`, and the arrays of tables `[[bin]]`, `[[test]]` and `[[generate]]`.

## [package]

| Key | Type | Default | Meaning |
|---|---|---|---|
| `name` | string | required | Lowercase ASCII letters, digits, `-` and `_`. Starts with a letter. At most 64 characters. |
| `version` | string | required | A SemVer 2.0 version, such as `"1.4.2"` or `"2.0.0-rc.1"`. |
| `cxx-std` | string | required for C++ sources | The oldest C++ standard the package compiles with: `"98"`, `"11"`, `"14"`, `"17"`, `"20"`, `"23"` or `"26"`, or `"gnu98"` … `"gnu26"` for the GNU dialect. `"03"` means `"98"`. |
| `c-std` | string | required for C sources | The standard of the package's C sources: `"90"`, `"99"`, `"11"`, `"17"`, `"23"`, or `"gnu90"`, `"gnu99"`, `"gnu11"`, `"gnu17"`, `"gnu23"` for the GNU dialect. |
| `description` | string | none | Free text. No command uses it yet. |
| `license` | string | none | Free text, by convention an SPDX expression such as `MIT`. `fracht new` and `fracht init` write it. No other command uses it. |
| `upstream-version` | string | none | The upstream version of a recipe when it is not valid SemVer, such as `1.1.1w`. No command uses it yet. |
| `library` | string | `"static"` | How the package's own code is built when [`[libraries]`](#libraries) of the root package, or of the top of its workspace, does not name it: `"static"` or `"shared"`. See [Shared libraries]({{< relref "guide/shared-libraries.md" >}}). |

`cxx-std` is a string. A package that compiles a C++ file needs it: the sources of its library and programs and, for the package you build, its tests. fracht compiles the package and all its dependencies with the level of the `cxx-std` of the package you build, such as C++20. Packages that depend on it need at least this level. The dialect is each package's own: with `cxx-std = "gnu17"`, the package's C++ sources are compiled with `-std=gnu++<level>`, and other packages are not affected. Other spellings, such as `"gnu++17"` or `"c++17"`, are errors that name the right one.

`c-std` is a string. A package that compiles a `.c` file needs it. fracht compiles each package's C files with that package's own `c-std`, as `-std=c99` or `-std=gnu99`; it plays no part in choosing versions. Other spellings, such as `"c99"`, `"89"` or `"18"`, are errors that name the right one.

A package of headers only, and one that CMake builds, needs neither. See [Compiler and standard]({{< relref "reference/compiler-and-standard.md" >}}).

```toml
[package]
name = "cjson"
version = "1.7.18"
c-std = "99"
```

## [dependencies] and [dev-dependencies]

Both tables map a package name to a dependency. `[dev-dependencies]` are used only to build the package's tests. They are not passed on to dependents and not listed when the package is published. A dependency under `[dependencies]` may be [optional](#optional-dependencies), and any dependency may ask for [features](#features-of-dependencies) of the package it names.

```toml
[dependencies]
fmt = "10.2"
mylib = { path = "../mylib" }
```

The forms of a dependency, the rules for combining keys and the choice of versions are in [Specifying dependencies]({{< relref "reference/specifying-dependencies.md" >}}). In a member of a workspace, `fmt = { workspace = true }` takes the dependency from `[workspace.dependencies]`; see [Workspaces]({{< relref "reference/workspaces.md#the-workspacedependencies-table" >}}). For some systems only, write the dependency under `[target.'cfg(…)'.dependencies]` or `[target.'cfg(…)'.dev-dependencies]`; see [Conditional dependencies](#conditional-dependencies).

## [build-dependencies]

The packages whose programs [`[[generate]]`](#generate) steps run. A step names a program of one as `${bin:<package>}`, in `tool` or in `args`; see [Placeholders of [[generate]]](#placeholders-of-generate).

```toml
[build-dependencies]
schemac = { path = "../tools/schemac" }
protoc-gen-x = "1.4"

[[generate]]
name = "schema"
tool = "${bin:schemac}"
for-each = "schemas/*.schema"
args = ["${input}", "-o", "${output}"]
outputs = ["${stem}.hpp"]
```

An entry has the forms of `[dependencies]`: a version, `path`, `git`, `url`, `registry`, `features`, `default-features` and, in a member of a workspace, `{ workspace = true }`. `optional` is an error. A build-dependency is never linked and gives the package nothing to include: its programs only run in the steps. A package may be under both `[dependencies]` and `[build-dependencies]`; it is then linked and its programs run.

- fracht builds every program of a build-dependency, with the dependencies it has, before the steps that run them. It builds them for the machine that builds, with the profile of the build. Without `--target`, it uses the compiler of the build, and a package that the tool and the program both use, alike, is built once. With `--target`, it uses the compiler that it finds without `--target`, from `PATH`; `CXX`, `CC` and `AR` name the target's compiler and are not used.
- A build-dependency's own steps run too, and the build-dependencies they name are built before it.
- `Fracht.lock` holds the build-dependencies of every package of the build, those of dependencies included, with the other packages: one version of each package for the whole build. `fracht fetch`, `fracht vendor`, `fracht update` and `--offline` treat them as any other package.
- The package itself cannot be a build-dependency: its steps run before it is compiled. A program of a package under `[dependencies]` only is no tool either; add the package under `[build-dependencies]` too.
- A build-dependency is listed when the package is published; see [Registry protocol]({{< relref "reference/registry-protocol.md" >}}).
- `[target.'cfg(…)'.build-dependencies]` makes a build-dependency conditional; see [Conditional dependencies](#conditional-dependencies). Its condition is evaluated for the system the dependent package is built for, like that of a `[[target.'cfg(…)'.generate]]` step. The tool itself, and its own dependencies, are built for the machine that builds, and the conditions of the tool's own dependencies are evaluated for that machine. Cargo evaluates the condition of a build-dependency for the host instead.

The tools run with the environment of every tool of a step; `[run.env]` of the build-dependency does not apply. Where a tool is linked with shared libraries, it finds them through the run paths it is linked with.

## [patch]

Where packages of the graph come from instead of where their dependents say, by name: a `path`, `git` with `tag`, `rev` or `branch`, `url` with `sha256`, or `version` with `registry`. It applies to every package of the graph that depends on the package, directly or not, and the version it brings must satisfy every requirement on it. Only the top manifest's `[patch]` counts: of the package you build or the top of its workspace. See [Patching and overriding]({{< relref "reference/specifying-dependencies.md#patching-and-overriding" >}}).

```toml
[patch]
fmt = { path = "../my-fmt" }
```

## [override]

A version requirement, by package name, that replaces every requirement on the package in the graph, the package's own included. Only the top manifest's `[override]` counts. See [Patching and overriding]({{< relref "reference/specifying-dependencies.md#patching-and-overriding" >}}).

```toml
[override]
fmt = "11.0.2"
```

## [workspace]

`[workspace]`, `[workspace.package]` and `[workspace.dependencies]` make the manifest the top of a workspace. They are described in [Workspaces]({{< relref "reference/workspaces.md" >}}). In a member, `version`, `license`, `cxx-std` and `c-std` under `[package]` may be `{ workspace = true }`.

## [system-dependencies]

Libraries that are already on the machine and are described by pkg-config files (`.pc`). To use one in a package, see [Using a library that is already installed]({{< relref "guide/dependencies.md#using-a-library-that-is-already-installed" >}}).

```toml
[system-dependencies]
zlib = ">=1.2"
Qt6Widgets = "6"
boost-filesystem = { version = ">=1.80", pkg-config = ["boost-filesystem", "boost_filesystem"] }
```

The key is the pkg-config module name: the file name without `.pc`, `zlib` for `zlib.pc`. The value is a version requirement in the [usual syntax]({{< relref "reference/specifying-dependencies.md" >}}), or a table:

| Key | Type | Default | Meaning |
|---|---|---|---|
| `version` | string | required | The version requirement. |
| `pkg-config` | list of strings | the key | Module names to try instead of the key, in order. The first one found wins. Only these names are tried, not the key. An empty list is an error. |

`pkg-config` is for a library that has another name where it comes from: Conan 1 writes `boost_filesystem.pc`, Conan 2 `boost-filesystem.pc`.

A module name is an error if it is empty, contains white space, starts with `-`, contains `/` or `\`, or contains `,`, `<`, `>`, `=` or `!`. A name with `.pc` is refused too:

```text
`zlib.pc` names the file; a pkg-config module is named without `.pc`, so write `zlib`
```

### How the files are read

fracht reads the `.pc` files itself. It does not run `pkg-config` and needs no such program, so system dependencies work on CentOS 6 and in bare containers, and the result does not depend on which implementation is installed.

The files may use variables and `${var}` expansion, the predefined `pcfiledir` and `pc_sysrootdir` (which is `/`), the fields `Name`, `Version`, `Requires`, `Requires.private`, `Cflags`, `Libs` and `Libs.private`, `#` comments, `\` line continuation and shell-like quoting in flags; Conan writes `-L"${libdir}"`. A version constraint in `Requires` (`foo >= 1.2`) may use `<`, `<=`, `=`, `!=`, `>=` and `>`. Other fields are ignored. A broken file is an error that names the file and the line:

```text
error: /usr/lib/pkgconfig/x.pc, line 2: `nonsense` is neither a variable such as `prefix=/usr` nor a field such as `Libs: -lz`
  the file was read for system dependency `zlib` of package `app`; correct the file, or take its directory out of PKG_CONFIG_PATH
```

A file that cannot be read gives `cannot read <path>: <reason>` and a line that names the system dependency and the package. A `.pc` file must be a regular file of at most 256 KiB, and a value may be at most 64 KiB long once its variables are expanded, so that a few lines whose variables each hold two others cannot expand into gigabytes:

```text
error: /home/me/sys/pc/bomb.pc, line 15: variable `v14` would be longer than 64 KiB once its variables are expanded, the most fracht accepts; correct the file
  the file was read for system dependency `bomb` of package `app`; correct the file, or take its directory out of PKG_CONFIG_PATH
```

### Where the files are searched

In this order:

1. With [`[conan]`](#conan), the directory of the `.pc` files Conan generated, so that the package's own statement wins over an environment activated in the shell.
2. The directories of `PKG_CONFIG_PATH`, separated by `:`, from fracht's own environment.
3. The directories of `PKG_CONFIG_LIBDIR`, if it is set. If it is set and empty, only `PKG_CONFIG_PATH` is searched. If it is not set, the built-in directories.

The built-in directories on Linux are `/usr/local/lib/<multiarch>/pkgconfig`, `/usr/local/lib64/pkgconfig` (64-bit targets only), `/usr/local/lib/pkgconfig` and `/usr/local/share/pkgconfig`, then the same below `/usr`. `<multiarch>` is Debian's name for the architecture: `x86_64-linux-gnu`, `i386-linux-gnu`, `aarch64-linux-gnu` or `arm-linux-gnueabihf`. FreeBSD adds `/usr/local/libdata/pkgconfig` first and `/usr/libdata/pkgconfig` last. On macOS they are `/opt/homebrew/lib/pkgconfig`, `/opt/homebrew/share/pkgconfig`, `/usr/local/lib/pkgconfig`, `/usr/local/share/pkgconfig` and `/usr/lib/pkgconfig`. Homebrew's keg-only formulae, such as `openssl@3`, are not there; add `$(brew --prefix openssl@3)/lib/pkgconfig` to `PKG_CONFIG_PATH`. On Windows there are none. The list is chosen for the target of the compiler, its architecture, and not by asking a program.

`Requires:` chains are followed through the same directories. A module that is missing, or a cycle, is an error that shows the chain.

### Versions

The requirement is checked against the leading numbers of the file's `Version:`, padded to three: `1.2.11` is 1.2.11, `6.5` is 6.5.0, `3.0.2g` is 3.0.2 and `1.2.3.4` is 1.2.3. A version that does not start with a number, such as `cci.20210118`, satisfies only `"*"`. A constraint in `Requires:` compares all leading numbers.

### Errors

`fracht build`, `run` and `test` print these as `error: …` and stop before compiling anything. A module that is not found:

```text
error: system dependency `zlib` of package `app` was not found
  looked for zlib.pc in:
    /usr/local/lib/x86_64-linux-gnu/pkgconfig
    /usr/local/lib64/pkgconfig
    /usr/local/lib/pkgconfig
    /usr/local/share/pkgconfig
    /usr/lib/x86_64-linux-gnu/pkgconfig
    /usr/lib64/pkgconfig
    /usr/lib/pkgconfig
    /usr/share/pkgconfig
  install the development package of the library, which has zlib.pc, or add the directory of zlib.pc to PKG_CONFIG_PATH
```

With `pkg-config` alternatives the line says `looked for boost-filesystem.pc or boost_filesystem.pc in:`. If no directory is searched at all, the list is `    no directory at all`.

A version that does not fit:

```text
error: system dependency `zlib` of package `app` needs version >=1.3, but /usr/lib/x86_64-linux-gnu/pkgconfig/zlib.pc has version 1.2.11
  install a version that fits and add the directory of its .pc file to PKG_CONFIG_PATH, or change the requirement under [system-dependencies]
```

Where that applies, it says `has the version `cci.20210118`, which does not start with a number` or `has no version` instead of `has version …`.

A module in a `Requires:` chain that is missing:

```text
error: `Qt6Gui` was not found, which system dependency `Qt6Widgets` of package `app` requires: Qt6Widgets -> Qt6Gui (named in /opt/qt/lib/pkgconfig/Qt6Widgets.pc)
  looked for Qt6Gui.pc in:
    /opt/qt/lib/pkgconfig
    …
  install the development package that has Qt6Gui.pc, or add its directory to PKG_CONFIG_PATH
```

A version in a chain that does not fit:

```text
error: system dependency `widgets` of package `app` requires `core >= 6.6`: widgets -> gui -> core (named in /pc/gui.pc)
  but /pc/core.pc has version 6.5.1; install a version of core that fits, or add the directory of its .pc file to PKG_CONFIG_PATH
```

A cycle:

```text
error: the .pc files of system dependency `a` of package `app` require each other in a circle: a -> b -> a
  correct the `Requires:` lines of these files
```

### Compiling

The `-I` and `-isystem` directories of `Cflags:` become `-isystem`, except the compiler's default directories `/usr/include` and `/usr/local/include`, which are dropped: passed as `-isystem` they would break `#include_next` in libstdc++. `-D` and other compile flags are kept in order. `-std=` is dropped, because the package decides its standard. The `Cflags:` of `Requires.private` modules count too, as in pkg-config.

These flags reach the package that declares the system dependency and every package that depends on it, like its exported include directories: after the include directories of the dependencies and before the exported defines.

### Linking

Every program and test program gets, after fracht's own static libraries and in this order, the exported link flags and the link mode flags, the flags of the system dependencies, and `system-libs` of [`[exports]`](#exports). The flags of the system dependencies are:

- `-F` directories of `Libs:`, each once, with the `-framework <Name>` pairs kept as written. A directory of the system's frameworks (`/System/Library/Frameworks`, `/Library/Frameworks`, those of an SDK) is kept but gets no run path.
- `-L` directories, each once at its first place. A default linker directory such as `/usr/lib`, `/usr/lib64`, `/lib` or `/usr/lib/<multiarch>` is dropped.
- Then `-l` libraries, `-pthread`, `-framework X` and plain paths to libraries or object files, in dependency order: the libraries of a module come before those of the modules it requires, and the packages in link order. A duplicate keeps its last place.

Run paths in the file (`-Wl,-rpath,…`, `-Wl,-R…`, `-R…`, `-Wl,-rpath -Wl,<dir>`) are dropped. Conan 1 writes absolute ones even for static libraries. fracht decides run paths itself.

`Libs.private` and `Requires.private` are linked when the profile links fully static (`link = "static"` under [`[profile.*]`](#profiledev-and-profilerelease)), or when the directories of the module, its `-L` directories and then the linker's default ones, hold only a static library (`lib<name>.a` and no `.so`, `.dylib` or `.tbd`) for one of its `-l` names.

### Run paths

For every program and test program that it links, fracht adds one `-Wl,-rpath,<dir>` for each directory that is not a default linker directory and holds a shared library that the link uses: one found for a `-l`, or given as a path to a `.so` or `.dylib`. On macOS the rule covers frameworks too: for every `-framework <Name>` of the link, the first `-F<dir>` of the same `Libs:` that holds `<Name>.framework`, unless it is a directory of the system's frameworks, gets one `-Wl,-rpath,<dir>`, once however many frameworks it holds. A framework whose install name starts with `@rpath/`, as vendors ship them, needs it. `fracht run`, `fracht test` and a debugger then start the program without `LD_LIBRARY_PATH` or `DYLD_LIBRARY_PATH`, on macOS too. A fully static link (`link = "static"`) gets none.

`fracht bundle` links the program in the bundle with a run path relative to the program instead, and on macOS changes the copies of the libraries to load each other relative to themselves; see [`fracht bundle`]({{< relref "commands/fracht-bundle.md" >}}).

The run paths are absolute paths of the build machine. See [Portable binaries]({{< relref "guide/portable-binaries.md#libraries-of-the-system" >}}).

### Rebuilds

The flags are part of every command line, and fracht records command lines. A changed `.pc` file that changes the flags recompiles and relinks what it affects. The library files that the link uses, the `.so` or `.a` found for a `-l` and plain paths, are inputs of the link: a replaced `libz.a` relinks.

### Not in the lockfile

System dependencies are a property of the machine, not of the package's sources. Two machines that build the same `Fracht.lock` may have different versions installed. `Fracht.lock` does not record them; fracht checks the requirement under `[system-dependencies]` on every build.

### Conditions and publishing

`[target.'cfg(…)'.system-dependencies]` adds entries where its condition holds, and replaces an entry of the same name in `[system-dependencies]`; later tables replace earlier ones, in file order. `cfg(feature = "gui")` works, so a [feature](#features) can switch a system dependency on:

```toml
[target.'cfg(feature = "gui")'.system-dependencies]
Qt6Widgets = "6"
```

There is no `optional = true` for a system dependency; use such a table. There is no `[dev-system-dependencies]`.

`fracht package` and `fracht publish` keep `Fracht.toml` as written. The registry index does not list system dependencies, because they are not resolved like packages. A package with system dependencies that is used as a dependency has them checked and used on the machine that builds it.

With `--target`, the built-in directories are those of the target's architecture, plus `/usr/lib/pkgconfig` and `/usr/share/pkgconfig`, which on most systems hold files of the host. Set `PKG_CONFIG_LIBDIR`, and `PKG_CONFIG_PATH`, to the target's directories for a cross build.

For a package built with CMake, see [Recipes]({{< relref "reference/recipes.md#system-dependencies" >}}).

## [conan]

Has [Conan](https://conan.io/) install libraries for the package's `[system-dependencies]`. To start, see [Libraries from Conan]({{< relref "guide/dependencies.md#libraries-from-conan" >}}).

```toml
[conan]
conanfile = "conanfile.txt"
profile = "gcc11"
```

| Key | Type | Default | Meaning |
|---|---|---|---|
| `conanfile` | string | required | A `conanfile.txt` or `conanfile.py`, relative to the package root. It is used as it is. |
| `profile` | string | Conan's default | The Conan profile of the machine the program runs on (Conan's host profile), by name or path, passed to Conan as written. A relative path is relative to the package root. An empty string is an error. |
| `build-profile` | string | the value of `profile` | The Conan profile of the machine that builds (Conan's build profile, `-pr:b`), by name or path, with the same rules as `profile`. If it is not written, `profile` is also the build profile. Without `profile` too, Conan's own defaults apply. |

For a build on the machine the program runs on, `profile` is enough. For a cross build, `profile` describes the target and `build-profile` the machine that builds: Conan builds the programs of `[tool_requires]` for it, so that a `[[generate]]` step can run them. See [Cross builds with Conan]({{< relref "guide/dependencies.md#cross-builds-with-conan" >}}).

Only the root package's `[conan]` is used: the one of the package a command runs in, or in a [workspace]({{< relref "reference/workspaces.md" >}}) that of its top. In a dependency the table is not used; for a path dependency `fracht build` notes it, once per command, naming the top's `Fracht.toml` in a workspace:

```text
note: [conan] of package `low` is not used: only the [conan] of the package that a command runs in installs anything
  have the [conan] of `app` install what `low` needs under [system-dependencies]
```

The profiles can differ by system: `[target.'cfg(…)'.conan]` replaces `profile` or `build-profile` where its condition holds, so that a build for another processor, such as with `--target`, installs with its own; see [`[target]`](#target) and [Cross builds with Conan]({{< relref "guide/dependencies.md#cross-builds-with-conan" >}}). The install is recorded with the profiles that held. A build without `--target` installs into `build/conan/`, and a build with `--target <triple>` into `build/target/<triple>/conan/`, so each target keeps its own install and switching between them installs nothing again.

`[conan]` only says where libraries come from. A package still names what it uses under [`[system-dependencies]`](#system-dependencies), and the directory of the files Conan generated is searched [first](#where-the-files-are-searched).

### Conan's version

fracht runs the program that `CONAN` names, or else `conan` in `PATH`, and asks it `conan --version`. Conan 1.x and 2.x are known:

| | Conan 1.x | Conan 2.x |
|---|---|---|
| Output option | `-if`, and `-of` with the same directory from 1.45 | `-of` |
| Generators added | `pkg_config`, `virtualenv`, `VirtualRunEnv`, `VirtualBuildEnv` | `PkgConfigDeps`, `VirtualRunEnv`, `VirtualBuildEnv` |
| Run environment read | `environment.sh.env`, then `conanrun.sh` | `conanrun.sh` |
| Build environment read | `conanbuild.sh` | `conanbuild.sh` |
| Profiles looked for in | `$CONAN_USER_HOME/.conan/profiles`, else `~/.conan/profiles` | `$CONAN_HOME/profiles`, else `~/.conan2/profiles` |
| `profile` only | `-pr <profile>`: Conan's one-profile mode, in which the one profile describes both machines | `-pr:h <profile> -pr:b <profile>` |
| `build-profile` only | `-pr:b <build-profile>` | `-pr:b <build-profile>` |
| Both | `-pr:h <profile> -pr:b <build-profile>` | `-pr:h <profile> -pr:b <build-profile>` |
| `build-profile` needs | Conan 1.24 or newer | any 2.x |

With neither key, fracht passes no profile and Conan takes its `default` profile for both machines. In Conan 2 a `profile` alone is passed for both machines, so that a machine without a `default` profile works. fracht used to pass only `-pr`, which Conan 2 reads as the host profile, taking `default` for the build machine. Conan 1 keeps its one-profile mode for a `profile` alone, because `-pr:b` switches Conan 1 to its two-profile mode, which handles the build requirements of recipes in another way; fracht passes `-pr:b` there only for a `build-profile`. In Conan 1's two-profile mode the generators of `virtualenv`, `VirtualRunEnv` and `VirtualBuildEnv` write the same files fracht reads, in the same place, and the programs of `[build_requires]` are in `environment.sh.env`.

Conan 1's `virtualenv` holds what recipes set with `env_info`, the way of Conan 1 recipes; `VirtualRunEnv` holds what they set with `runenv_info`, and the library and program directories of the packages. `VirtualBuildEnv` holds the program directories of the packages under `[tool_requires]` (`[build_requires]` in Conan 1) and what their recipes set with `buildenv_info`; Conan 1's legacy `virtualbuildenv` holds compiler flags instead, and is not used.

Without Conan:

```text
error: package `app` has [conan], but conan not found
  looked for `conan` in PATH; set CONAN to point to it
```

In a workspace the message names the top, `the workspace in /home/me/shop has [conan], but conan not found`. With a `CONAN` that does not exist:

```text
error: package `app` has [conan], but CONAN is set to `/nonexistent`, which does not exist
  set CONAN to a program that exists, or unset it to use the one in PATH
```

Another major version:

```text
error: /usr/local/bin/conan is Conan 3.0.1, which fracht cannot drive
  fracht drives Conan 1.x and 2.x; install one of them, or set CONAN to one
```

A program that does not print `Conan version <version>`:

```text
error: /usr/local/bin/conan does not tell its version, so fracht cannot tell how to drive it
  `/usr/local/bin/conan --version` should print `Conan version <version>`; fracht drives Conan 1.x and 2.x, set CONAN to one of them
```

A conanfile that is not there:

```text
error: `conanfile` under [conan] is `deps/conanfile.py`, which does not exist
  looked for /home/me/app/deps/conanfile.py; create it, or correct the path, which is relative to the package root
```

### The install

`fracht build`, `run`, `test`, `compdb` and `fetch` run, in the package root, before they look for system dependencies:

```console
conan install conanfile.txt -of /home/me/app/build/conan -g PkgConfigDeps -g VirtualRunEnv -g VirtualBuildEnv -pr:h gcc11 -pr:b gcc11
```

(Conan 1: `-if`, its generators and `-pr gcc11`; see the table above for the profile options.) fracht adds no settings, options or `--build`: the conanfile and the profile decide everything, also whether a library is static or shared. Conan gets fracht's whole environment, with its own configuration (`CONAN_HOME`, `CONAN_USER_HOME`, proxies, credentials), not the short list that build steps get. Its output goes to standard error while it runs, after a line `Installing conanfile.txt with profile gcc11 (Conan 2.35.0)`; `--verbose` shows the command line too.

A failed install shows Conan's messages and then:

```text
error: conan install failed (exit status: 1); its messages are above
  the command was, in /home/me/app: /usr/local/bin/conan install conanfile.txt -of /home/me/app/build/conan -g PkgConfigDeps -g VirtualRunEnv -g VirtualBuildEnv
  if Conan names a missing binary, build it once with that command and `--build=missing`; Conan keeps it in its cache
```

Nothing is compiled, and the next command runs Conan again.

A `conanfile.py` with `layout()`, such as `basic_layout` or `cmake_layout`, works: its folders are rooted in the output directory, and fracht takes the directory below `build/conan/` that holds `conanrun.sh`, wherever the layout puts it, also a `self.folders.generators` of the recipe. Conan 2 does that with `-of`. Conan 1 puts the generated files of such a recipe into the package's source tree unless it is given `-of` besides `-if`, which fracht does from Conan 1.45, the first version that knows `-of`; with an older Conan 1 a `layout()` is not supported: its `runenv_info` and `buildenv_info` do not arrive, and the programs of `tool_requires` are not found.

### When Conan runs again

After an install that succeeded, fracht writes `fracht-install.json` into the Conan directory (`build/conan/`, or `build/target/<triple>/conan/` with `--target`) with the Conan program, its version, the command line, and a SHA-256 digest of each file Conan reads: the conanfile, the profile and the build profile (each where Conan looks for it: relative to the package root, then in Conan's profiles directory) and every profile they include, and `conan.lock` next to the conanfile. Conan's `default` profile is read, and watched, when `profile` is not set, as the profile of the machine the program runs on; it is not watched for the build machine when `build-profile` is not written, because then Conan takes `default` for both. Adding, changing or removing `profile` or `build-profile` changes the command line, and so installs again. Each file that is not there is recorded as missing, so that one that appears counts as a change.

A profile's `include(name)` lines, those before its first `[section]`, are followed, and the profiles they include in turn, the way Conan finds them in both versions: an absolute path as it is; a name starting with `./` or `..` relative to the directory of the including file; any other name in Conan's profiles directory, else relative to the including file's directory. fracht records every place Conan may look, so an included profile that appears, or changes, installs again; touching a file without changing it does not. A cycle, or an include that is not there, does not stop fracht: it records the files it found, and Conan reports its own error when it runs. An include that holds a Jinja expression (`{{ profile_dir }}/base`, `{% … %}`) or, in Conan 1, a variable (`$BASE`) is not followed, because fracht does not evaluate profiles; neither is a Jinja `{% include %}`. Editing a profile that only such an include names does not install again; run `fracht clean`.

fracht also keeps a proof of the install in its home directory, outside the project, in `conan/` below [`FRACHT_HOME`]({{< relref "reference/environment-variables.md" >}}), one file per output directory: the digest of the record and of every script that Conan generated next to `conanrun.sh` (`conanrun.sh`, `conanbuild.sh`, the scripts they source and, with Conan 1, `environment.sh.env`), but not the `deactivate` scripts, which sourcing the others writes anew. A record, or scripts, that a checkout brings along in `build/conan/`, or a script changed after the install, do not match a proof, so fracht never sources a script that it has not seen Conan write on this machine. An install without a matching proof counts as no install: the next command that may run Conan installs again, and `fracht metadata`, `fracht doctor`, `fracht tree` and every command with `--offline` treat it as not installed and source nothing. Conan therefore installs once more after an upgrade from a fracht without proofs, in a new home directory, as on a CI machine, and in a project moved to another directory. A home directory that cannot be written stops the command after Conan finished:

```text
error: Conan installed into /home/me/app/build/conan, but fracht cannot record that in its home: cannot write /home/me/.fracht/conan/…json: Permission denied (os error 13)
  fracht sources the scripts Conan generated only once it has recorded them there; make /home/me/.fracht/conan writable, or set FRACHT_HOME to a directory that is
```

The next command compares that record with what is there now, without starting Conan. If nothing changed, Conan does not run at all, also when a file's modification time changed but not its contents. (`fracht doctor` does start `conan --version`, as it does for every tool it reports.) If anything did, Conan runs again. A change of Conan itself, of its remotes, or of its cache is not seen; run [`fracht clean`]({{< relref "commands/fracht-clean.md" >}}), which removes `build/conan/` and the `conan/` of every target with the rest of the build output.

With `--offline`, Conan is never started, because it may download. An install that is current is used; one that is out of date is an error, and so is a build where Conan has installed nothing yet, after `fracht clean` for example:

```text
error: what Conan installed in /home/me/app/build/conan is out of date, and --offline runs nothing that may download
  run `fracht fetch`, or the command without --offline, where the network is available
error: Conan has installed nothing in /home/me/app/build/conan yet, and --offline runs nothing that may download
  run `fracht fetch`, or the command without --offline, where the network is available
```

[`fracht fetch`]({{< relref "commands/fracht-fetch.md" >}}) runs the install, so a later `--offline` build has it.

### The run environment

Conan's `VirtualRunEnv` (and in Conan 1 `virtualenv`) write what the installed packages need at run time: `PATH`, `LD_LIBRARY_PATH`, `DYLD_LIBRARY_PATH` and what recipes set, such as `QT_PLUGIN_PATH`. The programs that `fracht run` and `fracht test` start get these variables, by one rule:

1. Conan's scripts are applied to fracht's own environment as a shell would apply them: they set some variables, which then have Conan's value even if the shell had another, and put directories in front of others, such as `PATH` and `LD_LIBRARY_PATH`, which keep the shell's directories behind Conan's.
2. [`[run.env]`](#runenv) then adds its variables, except those already set in fracht's own environment.

Variables the scripts remove are not removed. fracht drops empty entries, and entries that an earlier one repeats, from `PATH`, `LD_LIBRARY_PATH`, `DYLD_LIBRARY_PATH`, `DYLD_FALLBACK_LIBRARY_PATH` and `DYLD_FRAMEWORK_PATH`, because an empty entry means the current directory, and leaves out one of them that is left empty and was not set before; Conan 1 leaves such an entry when `LD_LIBRARY_PATH` was not set.

Which variables the scripts set does not depend on the shell: `/bin/sh` sources them once in a known environment, with nothing but `PATH=/usr/bin:/bin`, to learn their names, and once in fracht's own environment for the values. A list that the scripts put their entries in front of, such as `FONTCONFIG_PATH`, does not repeat them behind, where a shell that sourced the scripts before has them already. So a shell that already sourced `conanrun.sh` gives the same variables, with the same values, as one that did not. Both happen in one start of `/bin/sh`, at most once per command, and only for a command that needs the variables.

Compilers, linkers, CMake and the archiver never get them. The tools of [`[[generate]]`](#generate) steps do, with the build environment; see the next section.

[`fracht metadata`]({{< relref "commands/fracht-metadata.md" >}}) lists them under `run-environment`, for a debugger that starts a program itself. A file that cannot be sourced is an error:

```text
error: cannot read the environments that Conan generated: /bin/sh could not source /home/me/app/build/conan/conanrun.sh (exit status: 2):
…
  run `fracht clean` to have Conan generate them again
```

### The build environment

Conan's `VirtualBuildEnv` writes `conanbuild.sh`: the program directories of the packages under `[tool_requires]` in front of `PATH`, the library directories those programs need, and what their recipes set for building. The tool of every [`[[generate]]`](#generate) step, a dependency's included, runs with:

1. what compilers get (see [Passed to a build]({{< relref "reference/environment-variables.md#passed-to-a-build" >}})),
2. with the run environment and then the build environment applied to it, as above. The build environment comes second, so for a variable that both set, its value wins, and its directories come first in `PATH`: in a cross build, the tools of `[tool_requires]` run on the build machine, while a package under `[requires]` may bring programs of the same name for the target.

So `moc` from Conan's shared Qt finds its libraries, and `tool = "protoc"` finds `protoc` of `[tool_requires]`, with nothing exported in the shell:

```ini
# conanfile.txt
[requires]
qt/6.12.1
[tool_requires]
protobuf/5.27.0
```

`[run.env]` is not part of it: it is for the package's programs, not for tools. Compilers, linkers, CMake and the archiver get neither environment.

What Conan's scripts set, learnt in the known environment, is part of each step's fingerprint: an install that changes it runs the steps again; what the shell holds does not. A build without `[[generate]]` steps does not source the scripts.

Without an install, as with no `[conan]`, the tools run with what compilers get alone. A tool given by name that is not found, while `[conan]` has no current install, gets this hint after the error:

```text
  Conan has not installed what [conan] names yet, and the tools of its build environment are searched for first once it has; run `fracht fetch` to install it
```

## [libraries]

Which packages of the build are shared libraries instead of static ones. Only the root package's table counts: that of the package a command runs in, or in a [workspace]({{< relref "reference/workspaces.md" >}}) that of its top, for every member. To start, see [Shared libraries]({{< relref "guide/shared-libraries.md" >}}).

```toml
[libraries]
default = "static"                     # "static" (default) or "shared"
shared = ["ourmodule", "geometry"]     # built as lib<name>.so
static = ["zlib"]                      # exceptions when default = "shared"
```

| Key | Type | Default | Meaning |
|---|---|---|---|
| `default` | string | `"static"` | How a package that neither list names, and whose own [`library`](#package) says nothing, is built: `"static"` or `"shared"`. |
| `shared` | list of package names | `[]` | Packages built as shared libraries. |
| `static` | list of package names | `[]` | Packages built as static libraries, whatever their own `library` or `default` says. |

A library of a package can also say how it wants to be built, in its own `[package]`:

```toml
[package]
name = "plugin-api"
version = "1.0.0"
library = "shared"      # its default when the root says nothing
```

For each package of the build fracht takes, in this order: the root's `shared` or `static` list, if one names it; the package's own `library`; the root's `default`; else static. The built-in googletest is shared only if `shared` names it. `fracht tree` shows each shared package with the reason, and [`fracht metadata`]({{< relref "commands/fracht-metadata.md" >}}) lists `library` for the package and its dependencies.

### What a shared package is

- A shared package is `lib<name>.so.<major>`, such as `libgeometry.so.1` for version 1.4.2, in the `lib/` directory where its static library would be (see [Build output]({{< relref "reference/build-output.md" >}})). Below version 1.0.0, where a minor version breaks compatibility, it is `lib<name>.so.0.<minor>`, and below 0.1.0 `lib<name>.so.0.0.<patch>`. That name is also its soname, the name programs load it by, so there is one file and no symbolic link. On macOS it is `lib<name>.<major>.dylib` with the install name `@rpath/lib<name>.<major>.dylib`.
- It holds every object of the package, not only those another package uses, and it is linked against what it depends on: other shared packages, the static libraries of packages it reaches through static packages only, its system dependencies and the exported `link-flags` and `system-libs` of these packages, with a run path to each directory of a shared library among them. On Linux it is linked with `-Wl,--no-undefined`, so that a symbol it needs and nothing provides is an error when the library is built, not when a program loads it; with a sanitizer (`-fsanitize…`) in the profile's `flags` or `link-flags` it is left out, because Clang links the runtimes of sanitizers into programs only.
- Symbols have the default visibility: the sources need no export macros and no change.
- A program or another shared library links the shared libraries of everything it depends on by path, in link order with the static ones, and gets a run path to their directories. `fracht run`, `fracht test` and a debugger start the program without `LD_LIBRARY_PATH`. The static libraries inside a shared library are not linked again.
- Once any package of the build is shared, every package is compiled with `-fPIC`, because a static library may end up in a shared one. A package built from sources that cannot change then gets another directory below `build/<profile>/deps/`, so switching back and forth builds each form once.
- A package [that CMake builds](#buildcmake) and that is shared is configured with `BUILD_SHARED_LIBS=ON`; with any shared package in the build, every CMake package gets `CMAKE_POSITION_INDEPENDENT_CODE=ON`. fracht then links `lib<name>.so` (`.dylib` on macOS) of each name in `libs` under [`[exports]`](#exports).
- A package of headers only has nothing to build and stays as it is.
- If the root package itself is shared, its programs and test programs link its shared library and no static library of its dependencies, which are inside it. They can call only what the shared library took from those static libraries, the object files it uses; another function of them is an `undefined reference` when the program is linked. Make that dependency shared too. See [When the package itself is shared]({{< relref "guide/shared-libraries.md#when-the-package-itself-is-shared" >}}).

[`fracht bundle`]({{< relref "commands/fracht-bundle.md" >}}) copies the shared packages that a program loads into `lib/` of the bundle, under their sonames, on macOS under their file names, as it does the shared libraries of the system.

### What is refused

A static package whose code two images of one program would link in. An image is a file that is loaded when the program runs: the program itself and each shared library. A static package goes into every image that reaches it through static packages only; in two, its code and its global variables would exist twice. fracht refuses that before compiling and names what to write:

```text
error: package `zlib` is a static library that both the programs of `app` and the shared library of `geometry` would link in, so its code and its global variables would exist twice in one running program
  build `zlib` as a shared library too: add it to `shared` under [libraries]: shared = ["geometry", "zlib"]
```

Where `static` names the package, the advice is to remove it from `static` instead. The test programs are checked as well, with their dev-dependencies; the message then names the test programs of the package.

A profile that links fully static, `link = "static"`, or with the static C++ runtime, `link = "static-runtime"`, together with a shared package:

```text
error: package `geometry` is built as a shared library (named in `shared` under [libraries]), but [profile.release] has `link = "static"`, and a fully static program loads no shared library
  remove `geometry` from `shared` under [libraries], or set `link = "dynamic"` under [profile.release]
```

```text
error: package `geometry` is built as a shared library (named in `shared` under [libraries]), but [profile.release] has `link = "static-runtime"`, which would give each shared library a C++ runtime of its own
  remove `geometry` from `shared` under [libraries], or set `link = "dynamic"` under [profile.release]; `fracht bundle` then ships the C++ runtime with the program
```

The text in parentheses says why the package is shared: the root's `shared` list, the package's own `library`, or the root's `default`. The advice follows it: for the latter two it is to add the package to `static` under `[libraries]`.

A target other than Linux and macOS:

```text
error: package `geometry` is built as a shared library (named in `shared` under [libraries]), but fracht builds shared libraries of packages for Linux and macOS only so far, and this build is for x86_64-w64-mingw32
  remove `geometry` from `shared` under [libraries]
```

The same name in both lists is an error when the manifest is read:

```text
`zlib` is in both `shared` and `static` under [libraries]; a package is built one way, so remove it from one of the lists
```

A shared package that CMake builds, whose project builds a static library anyway:

```text
error: package `greet` is built as a shared library, but its CMake project installed libgreet.a and no libgreet.so: it builds a static library even with BUILD_SHARED_LIBS on
  add `greet` to `static` under [libraries], or have its CMakeLists.txt build `greet` with add_library(greet SHARED …) or without a type
```

A static library of the system that was not compiled with `-fPIC` cannot go into a shared library. The linker says so, and fracht shows its message under the failed step, such as `relocation R_X86_64_PC32 against symbol … can not be used when making a shared object; recompile with -fPIC`. Have that library built position-independent, or use its shared form.

### What is only warned about

A name in `shared` or `static` that is no package of the build, because it is misspelt, or because a feature or a [`[target]`](#target) table leaves the package out of this build:

```text
warning: `geometri` under [libraries] is no package of this build, so it changes nothing
  correct the name; a package that a feature or a [target] table leaves out is not built
```

A package of headers only in `shared`:

```text
warning: package `headers` is named in `shared` under [libraries], but it has no code of its own, only headers, so it stays a package of headers
  remove it from `shared`; what its headers call is linked as its dependencies are
```

In a workspace the advice names the top's `Fracht.toml`, such as `add it to \`shared\` under [libraries] of /src/shop/Fracht.toml: shared = ["core", "text"]`. A name counts as known when it is a package of any member's build, whether or not the command builds that member: a member that does not use `core` gets no warning about `core`. A name that no member's build has is warned about once per command, as `` `nosuch` under [libraries] is no package of any member of the workspace ``.

`[libraries]` in a dependency is not used. For a path dependency `fracht build` notes it; for a member of a workspace it is the warning about tables that only the top sets instead:

```text
note: [libraries] of package `geometry` is not used: only the [libraries] of the package that a command runs in decides
  name the packages in the [libraries] of `app`, or give `geometry` its own `library = "shared"` under [package]
```

## [run.env]

Environment variables for the programs that [`fracht run`]({{< relref "commands/fracht-run.md" >}}) starts and the test programs that [`fracht test`]({{< relref "commands/fracht-test.md" >}}) starts. Compilers, linkers, CMake and other build steps never get them; they get only the variables listed in [Environment variables]({{< relref "reference/environment-variables.md#passed-to-a-build" >}}). Any package may declare the table.

```toml
[run.env]
OUR_MODULE_PATH = "${package-dir}/modules"
```

A key is the name of an environment variable: letters, digits and `_`, not starting with a digit. Anything else is an error when the manifest is read, with the message:

```text
`MY-VAR` is not the name of an environment variable; use letters, digits and `_`, not starting with a digit, such as `MY_DATA_DIR`
```

A value is text. Its only placeholder is `${package-dir}`, the absolute directory of the package that declares the table; for a registry or git dependency that is where fracht keeps its sources. `$$` is a `$` of its own, and a `$` that is not followed by `{` or `$` stays as it is. There is no other expansion: `$HOME` in a value is the text `$HOME`. Any other `${…}` is an error when the manifest is read:

```text
unknown placeholder `${HOME}` in "${HOME}"; the only placeholder under [run.env] is `${package-dir}`, the directory of the package that declares it; write `$$` for a `$` of its own
```

`[target.'cfg(…)'.run.env]` adds variables or replaces those of the same name where its condition holds; see [`[target]`](#target).

```toml
[target.'cfg(os = "macos")'.run.env]
OUR_MODULE_PATH = "${package-dir}/modules/mac"
```

The tables of the packages that a program is built from are merged. `fracht run` merges those of the packages of the build; `fracht test` those of the tests, dev-dependencies included. The value of a package wins over the values of the packages it depends on, directly or not. Two packages of which neither depends on the other may set a variable only to the same value; otherwise:

```text
error: packages `mod` and `other` both set `MOD_LEVEL` under [run.env], to different values, and neither depends on the other
  `mod` sets "3", `other` sets "4"; set `MOD_LEVEL` under [run.env] of a package that depends on both, whose value wins
```

When a program starts, [the run environment]({{< relref "reference/manifest.md#the-run-environment" >}}) that Conan generated is applied to fracht's own environment first, as a shell would apply it; `[run.env]` then adds its variables, except those already set in fracht's own environment. So a variable of `[run.env]` wins over one of the same name that Conan sets, unless the shell sets it: then the shell's value stays, or Conan's, if Conan sets it too.

[`fracht metadata`]({{< relref "commands/fracht-metadata.md" >}}) lists the variables under `run-environment`, by the same rule: a variable of `[run.env]` that is set in the environment `fracht metadata` runs in is left out. It merges the `[run.env]` of the dependencies as `fracht run` does if their sources are on the machine; otherwise it lists the root's alone and warns.

## [bundle]

What [`fracht bundle`]({{< relref "commands/fracht-bundle.md" >}}) adds to the bundle besides the programs and their libraries. Any package may declare `[[bundle.copy]]` and `[bundle.env]`. Both can also be written for some systems or features only, as `[[target.'cfg(…)'.bundle.copy]]` and `[target.'cfg(…)'.bundle.env]`: the entries of the tables that hold are added after the unconditional ones, and a variable replaces the one of the same name; see [`[target]`](#target).

### [[bundle.copy]]

An array of tables, each copying a file or directory into the bundle. The entries of every package of the build are copied, those of the root package first and then the others in the order of the dependency graph.

```toml
[[bundle.copy]]
from = "config"
to = "share/our-module/config"

[[bundle.copy]]
from = "${env:QT_PLUGIN_PATH}/platforms"
to = "plugins/platforms"
```

| Key | Type | Meaning |
|---|---|---|
| `from` | string | A path inside the declaring package: relative, with `/`, without `..`. Or `${env:NAME}` at its very start, optionally followed by `/` and a relative path. |
| `to` | string | The path of the copy in the bundle: relative, without `..`, and not the bundle itself. For a file it is the path of the file, for a directory the directory whose contents are those of `from`. |

`NAME` must be a variable of the run environment that fracht computed for `fracht run`: the merged [`[run.env]`](#runenv) and the run environment that Conan generated. A variable of the user's shell does not count, so that a dependency cannot copy `$HOME` into something that gets shipped. If the variable holds a list of directories separated by `:`, the first non-empty one is used and `fracht bundle` says so.

The entries of a dependency, one that is neither the package you bundle nor a member of its workspace, copy only what lies inside the dependency's own directory once symbolic links are resolved; anything else is an error of [`fracht bundle`]({{< relref "commands/fracht-bundle.md#errors-of-copying" >}}) that names the package, the entry and where it leads. Your own entries copy from anywhere.

These errors are found when the manifest is read:

```text
`a/${env:X}` has a placeholder that is not at its start; `from` is a path inside the package, or starts with `${env:NAME}`, a variable of the run environment
```

```text
in `${env:X}y`, `${env:X}` must be followed by `/` and a path, or by nothing
```

```text
`.` is the bundle itself; name a file or directory inside it, such as `share/app`
```

```text
`../y` leaves the bundle through `..`
```

A path in `from` that leaves the package is an error as for other relative paths, such as `` `../x` leaves the package through `..` ``. More than one placeholder is an error too.

A directory is copied whole, hidden files included, in sorted order. A symbolic link inside it is copied as the file or directory it leads to, if that is inside the copied directory; one that leads out is an error. Files keep whether they are executable. Errors that [`fracht bundle`]({{< relref "commands/fracht-bundle.md#errors-of-copying" >}}) finds after the build are a source that does not exist, a link that leads out, and two entries that would write different things to one path.

### [bundle.env]

Variables that the bundled program needs, relative to wherever the bundle is.

```toml
[bundle.env]
OUR_MODULE_PATH = "${bundle-dir}/share/our-module"
QT_PLUGIN_PATH = "${bundle-dir}/plugins"
```

Keys are as for [`[run.env]`](#runenv). A value is text with the placeholder `${bundle-dir}`, the directory of the bundle when the start script runs, and `$$` for a `$`. The tables of the packages are merged as for `[run.env]`, and a conflict gives the same message with `[bundle.env]`.

If any package of the build has `[bundle.env]`, the bundle gets one start script per program at its root, named as the program. It is a POSIX `sh` script, which runs under dash, under bash as `sh` and under the `sh` of CentOS 6. It finds the directory of the bundle even when it is started through a symbolic link, sets the variables, and replaces itself with `bin/<program>` and its arguments, so the exit status and the signals are those of the program. The values are set as written, whatever the environment had; unlike `[run.env]`, the value of the shell does not win. They are single-quoted in the script, so no value can run code. For `app` with `APP_DATA = "${bundle-dir}/share/app"` the script is:

```sh
#!/bin/sh
fracht_self=$0
while [ -h "$fracht_self" ]; do
  fracht_link=$(readlink "$fracht_self") || exit 1
  case $fracht_link in
    /*) fracht_self=$fracht_link ;;
    *) fracht_self=$(dirname "$fracht_self")/$fracht_link ;;
  esac
done
fracht_bundle_dir=$(cd -P "$(dirname "$fracht_self")" && pwd) || exit 1
set -- "$fracht_bundle_dir"/'bin/app' "$@"
export \
  APP_DATA="$fracht_bundle_dir"'/share/app'
exec "$@"
```

The script never sets `LD_LIBRARY_PATH` on its own. A program finds its libraries through its run path, but on Linux not those that only a library opened later, such as a plugin, needs; set `LD_LIBRARY_PATH = "${bundle-dir}/lib"` here for them. On macOS that is not needed, since fracht changes the copied files to find them. Without `[bundle.env]` there is no script, and `bin/<program>` is started directly.

## [profile.dev] and [profile.release]

Settings of the two build profiles. `fracht build` uses `dev`; `--release` uses `release`. Both tables and all keys are optional.

| Key | Type | dev | release | Meaning |
|---|---|---|---|---|
| `opt-level` | `0`, `1`, `2`, `3` or `"s"` | `0` | `2` | Passes `-O0`, `-O1`, `-O2`, `-O3` or `-Os`. Any level above 0 also defines `NDEBUG`. |
| `debug` | bool | `true` | `false` | Adds `-g`. |
| `link` | string | `"dynamic"` | `"dynamic"` | `"dynamic"` links as usual. `"static-runtime"` adds `-static-libstdc++ -static-libgcc`, for GNU toolchains such as GCC on Linux; on macOS it is an error, because there is no static C++ runtime to link. `"static"` adds `-static` and works reliably only with musl. |
| `defines` | list of strings | `[]` | `[]` | Macros for compiling every package of the build, such as `"_GLIBCXX_ASSERTIONS"`. |
| `flags` | list of strings | `[]` | `[]` | Compiler flags for every package of the build. |
| `link-flags` | list of strings | `[]` | `[]` | Linker flags for every program and test program. |

```toml
[profile.release]
opt-level = 3
link = "static-runtime"
```

`link` and `link-flags` apply when the programs and test programs are linked. The other keys apply to every package in the build, dependencies included. Only the profiles of the package you build count; those of its dependencies are ignored. Profiles cannot be made conditional with a [target table](#target), and their lists take no [placeholders](#placeholders): an entry reaches the compiler exactly as written.

A sanitizer or a checking standard library has to reach every package, or the parts of the program disagree about the layout of their objects. That is what the profile's lists are for:

```toml
[profile.dev]
defines = ["_GLIBCXX_ASSERTIONS"]
flags = ["-fsanitize=address", "-fno-omit-frame-pointer"]
link-flags = ["-fsanitize=address"]
```

Every setting of the profile, these lists included, is part of the name of a dependency's build directory (see [Build output]({{< relref "reference/build-output.md#dependencies" >}})), so a changed profile builds the dependencies again in a directory of their own instead of mixing objects built with and without the sanitizer. A package that CMake builds gets them through its toolchain file; see [Recipes]({{< relref "reference/recipes.md" >}}). Where the lists go on a command line is described under [Order of flags](#order-of-flags).

## [tools]

Version requirements for external programs, keyed by program name.

```toml
[tools]
clang-format = ">=18, <19"
```

`clang-format`, `clang-tidy`, `clang-apply-replacements`, `cmake` and `conan` are enforced; `conan` only when Conan is run, not when its install is current. `git` is not. Any other key is an error that lists these six. See [Formatting and linting]({{< relref "guide/formatting-and-linting.md" >}}).

## [build]

Controls how a package is compiled. Every key is optional.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `system` | `"native"` or `"cmake"` | `"native"` | `"cmake"` builds the package with CMake. |
| `sources` | list of strings | none | Source files, relative to the package or, for a recipe, to the downloaded code. Entries may contain `*` and `**`. Setting it ends the fixed layout. An empty entry, an absolute path, a path with `\` or one that leaves the package through `..` is an error, here and in `exclude`, `include-dirs` and `private-include-dirs`. |
| `exclude` | list of strings | `[]` | Source files not to compile, as paths or patterns like those of `sources`. Applies to the fixed layout and to `sources`. Not for `system = "cmake"`. |
| `include-dirs` | list of strings | `["include"]` | Public include directories that dependents get. Only for a package that names its `sources`, and for a recipe. |
| `private-include-dirs` | list of strings | `[]` | Include directories used only to compile this package. Only for a package that names its `sources`, and for a recipe that does. |
| `defines` | list of strings | `[]` | Macros for compiling this package, such as `"FOO"` or `"FOO=1"`. Not for `system = "cmake"`. Takes [placeholders](#placeholders). |
| `flags` | list of strings | `[]` | Extra compiler flags for every compile command of this package. Not for `system = "cmake"`. Takes placeholders. |
| `link-flags` | list of strings | `[]` | Extra linker flags, used only when this package is the root and its program or test program is linked. A dependency's `[build] link-flags` are ignored; see `link-flags` in [`[exports]`](#exports). Only for the fixed layout, since only it has programs. Takes placeholders. |

A package has the fixed layout when it has no `[source]` table, `system` is `"native"` and `sources` is not set. In that case `include/` is its public include directory and `src/` its private one, and `include-dirs` and `private-include-dirs` are an error:

```text
`include-dirs` under [build] is for recipes, which name their `sources`; this package uses the fixed layout
```

Packages without the fixed layout pass their include directories with `-I`.

Any key that cannot have an effect for the kind of package is an error that says why and where the setting belongs. These are:

| Package | Keys that are an error |
|---|---|
| Fixed layout | `[build] include-dirs`, `private-include-dirs`; `[build.cmake] options`, `minimum`; `[exports] libs`, `pkg-config`, `include-dirs` |
| Names its `sources`, or a recipe | `[build] link-flags`; `[build.cmake] options`, `minimum`; `[exports] libs`, `pkg-config`, `include-dirs` |
| Recipe without `sources` | as above, and `[build] defines`, `flags`, `private-include-dirs` |
| `system = "cmake"` | `[build] sources`, `include-dirs`, `private-include-dirs`, `defines`, `flags`, `link-flags`, `exclude` |

The same holds for these keys in [target tables](#target). For example:

```text
`flags` under [build] has no effect, because CMake builds this package
  set it in the CMake project, or through an option of the project under `options` in [build.cmake]; what the package and its users need belongs in [exports]
```

### Leaving files out

`exclude` takes files out of what fracht compiles: in the fixed layout out of `src/` and `tests/`, otherwise out of what `sources` names. It does not end the fixed layout.

```toml
[build]
exclude = ["src/legacy/**", "tests/slow_test.cpp"]
```

- Entries are relative to the package root, or for a recipe to the downloaded code, and use `/`. An entry without `*` names one file. In a pattern, `*` matches part of one file or directory name and `**` any number of directories.
- Only files that would otherwise be compiled can be excluded. An entry that matches none of them is an error that names it, so that a typo does not go unnoticed:

  ```text
  error: `exclude` under [build] of package `app` has the pattern `src/legasy/**`, which matches none of its sources
  ```

- An absolute path, a path with `\` or one that leaves the package through `..` is an error.
- Excluded files are not compiled, not in `build/compile_commands.json`, not checked by `fracht tidy` and not checked for the [include rule]({{< relref "guide/package-layout.md#include-rule" >}}). They are still formatted by `fracht fmt` and still part of the archive that `fracht package` and `fracht publish` make.

### [build.cmake]

| Key | Type | Default | Meaning |
|---|---|---|---|
| `options` | table of strings | `{}` | Cache entries, passed to CMake as `-D<name>=<value>`. A name has letters, digits, `_`, `.`, `+` and `-`, starts with a letter or `_` and has no `:<type>`. The names fracht sets itself are an error; see [What fracht sets]({{< relref "reference/recipes.md#what-fracht-sets" >}}). Needs `system = "cmake"`. |
| `minimum` | string | none | The oldest CMake that can build the package: one to three numbers separated by dots, such as `"3.10"`; anything else is an error. Missing numbers count as 0. fracht refuses an older `cmake` and names the one it found. Needs `system = "cmake"`. |
| `source-dir` | string | `"."` | The directory with the project's top-level `CMakeLists.txt`, relative to the package root or, for a recipe, to the downloaded code. It must lie inside it: an absolute path or `..` is an error. It may lie below `build/`, as in `build/cmake`, but not in `build/dev`, `build/release` or `build/package`, which fracht writes. Needs `system = "cmake"`. |

```toml
[build.cmake]
minimum = "3.5"
options = { FMT_DOC = "OFF", CMAKE_POSITION_INDEPENDENT_CODE = "ON" }
```

If `source-dir` has no `CMakeLists.txt`, the build stops before running CMake and names the directory it looked in. See [Recipes]({{< relref "reference/recipes.md" >}}) for an example.

### [build.test]

Settings for compiling the package's own test sources: every file of the default test program and of each [`[[test]]`](#bin-and-test). They do not reach the library, the programs or any other package. Besides these, the test sources get `FRACHT_BIN_<NAME>`, the path of each program of the package; see [Testing a program of the package]({{< relref "guide/testing.md#testing-a-program-of-the-package" >}}).

```toml
[build.test]
defines = ["APP_TEST_DATA=\"${package-dir}/tests/data\""]
flags = ["-Wno-unused-parameter"]
```

| Key | Type | Default | Meaning |
|---|---|---|---|
| `defines` | list of strings | `[]` | Macros for the test sources, after those of `[build]`. Takes [placeholders](#placeholders). |
| `flags` | list of strings | `[]` | Compiler flags for the test sources, after those of `[build]`. Takes placeholders. |

`[build.test]` needs the fixed layout, as `[[test]]` does: in a recipe, in a package with `sources` under `[build]` and in one that CMake builds it is an error. A change to it compiles the test sources again and nothing else. The test sources also find headers in `tests/` with quotes; see [Testing]({{< relref "guide/testing.md#helpers-and-test-data" >}}).

### Placeholders

The `defines`, `flags` and `link-flags` of `[build]` and `[exports]`, the `defines` and `flags` of `[build.test]` and the same lists in [target tables](#target) can name facts about the package:

| Placeholder | Becomes | Example |
|---|---|---|
| `${name}` | The `name` of the package. | `app` |
| `${version}` | The `version` of the package, as written in `[package]`. | `1.4.2` |
| `${package-dir}` | The absolute path of the directory with the package's `Fracht.toml`. | `/home/you/app` |
| `$$` | A single `$`. | `$` |

```toml
[build]
defines = ["APP_VERSION=\"${version}\""]
```

```cpp
std::cout << "app " << APP_VERSION << '\n';
```

- The facts are those of the package whose manifest contains the entry. `[exports] defines = ["LIB_VERSION=\"${version}\""]` gives every package that uses the library the library's version, not its own.
- `${package-dir}` is where the manifest lies: the project, the directory of a path dependency, a vendored copy in `vendor/`, or the unpacked sources of a registry, `url` or `git` package in the [home directory]({{< relref "reference/build-output.md#the-home-directory" >}}). For a recipe it is the directory of the recipe, not of the downloaded code.
- An unknown placeholder such as `${package_dir}`, or a `${` without its `}`, is an error that names the known ones. It is reported when the manifest is read, also for a target table that does not hold on this system, and by commands that need no compiler, such as `fracht package`:

  ```text
  unknown placeholder `${package_dir}` in "APP_DIR=${package_dir}"; the placeholders are `${name}`, `${version}` and `${package-dir}`; write `$$` for a `$` of its own
  ```
- A `$` that is not followed by `{` or `$` stays as it is, so `"-Wl,-rpath,$ORIGIN"` needs no escaping.
- fracht starts the compiler without a shell. An entry is one argument, quotes and spaces included, on the command line and in `build/compile_commands.json`. Write the quotes of a string macro into the entry, as above, and nothing else. An empty entry in `defines`, `flags` or `link-flags`, in any table including the profiles, is an error that names the list, because an empty `-D` would take the next argument as the macro.
- The archive that `fracht package` makes keeps the placeholders as written; they are replaced where the package is built.

`${package-dir}` puts an absolute path into the compiler's command line and, if the code uses the macro, into the program. Such a program differs between two machines and between two directories on one machine, and it points to a directory that may not exist where the program runs. Use it for tests and tools that run where they were built, not for paths a shipped program reads.

### Relative paths in flags

Flags reach the compiler as written, and the compiler resolves a relative path in them against the directory it runs in. A package's sources are compiled in the package's root (for a recipe, in its downloaded code), each package in its own; every link runs in the root of the package you build. So a relative path means something else wherever a flag travels:

- `[exports] flags` of a dependency are also used to compile its users, in their directories: `"-include", "config.hpp"` finds the user's file, not the library's.
- `[exports] link-flags` are used in the link of the package you build: `"-L", "prebuilt"` looks in its directory.
- `[build] flags` are used only in the package's own directory, so `"-iquote", "tests"` there works in a path dependency too.

Write such paths with `${package-dir}`, which is always the declaring package's directory:

```toml
[exports]
flags = ["-include", "${package-dir}/include/lib/config.hpp"]
link-flags = ["-L${package-dir}/prebuilt", "-lextra"]
```

### Order of flags

A compile command lists, in this order:

1. the standard, such as `-std=c++17` (not for C), and the profile's optimization flags: `-O0 -g`, or `-O2 -DNDEBUG`;
2. `-Wall -Wextra` for the package you build and for a member of its workspace that it uses, `-w` for any other dependency;
3. the package's own include directories with `-iquote`, `include/` then `src/`, and for a test source `tests/` after them;
4. the include directories of the dependencies with `-isystem`;
5. the defines: the profile's `defines`, the exported defines of the dependencies, deepest first, the package's own `[exports] defines`, `[build] defines`, then for a test source `[build.test] defines`;
6. `-pthread`, if a package of the build has `"pthread"` in `system-libs`;
7. the profile's `flags`;
8. the exported flags of the dependencies, deepest first, then the package's own `[exports] flags`;
9. `[build] flags`, then for a test source `[build.test] flags`;
10. `-MD -MF <file> -c <source> -o <object>`.

Where two flags contradict each other the compiler takes the later one, so a package's own flags override the profile's and what it inherits, and the test settings override those of `[build]`. Defines follow the same rule: a macro defined twice with different values gives a warning, and the later definition counts, so `[build] defines = ["SPDLOG_ACTIVE_LEVEL=0"]` overrides the value a dependency exports. A profile define comes first and is overridden by any package that defines the same macro.

A link command lists the objects and libraries, the exported `link-flags` in link order, the profile's `link-flags`, the root's `[build] link-flags`, the flags of the profile's `link` setting and the `system-libs`; see [`[exports]`](#exports).

## [[bin]] and [[test]]

Programs and test programs besides those the [package layout]({{< relref "guide/package-layout.md#programs" >}}) gives without a manifest entry. `src/main.cpp` and `src/bin/` need no `[[bin]]`. A `[[bin]]` is for a program whose sources lie elsewhere, a `[[test]]` for a second test program.

```toml
[[bin]]
name = "pe_pack"
sources = ["tools/pack/**"]

[[test]]
name = "long"
sources = ["tests/long/**"]
```

| Key | Type | Meaning |
|---|---|---|
| `name` | string | Required. The rules of a package name apply. Unique among the `[[bin]]` tables, or among the `[[test]]` tables. |
| `sources` | list of strings | Required, at least one entry. Paths or patterns relative to the package root, like those of `exclude` in [`[build]`](#build). |

Both need the fixed layout: in a recipe, in a package with `sources` under `[build]` and in one that CMake builds they are an error.

A `[[bin]]`:

- builds `build/<profile>/bin/<name>` from the `.c`, `.cc`, `.cpp`, `.cxx`, `.c++`, `.C` and `.CPP` files that its patterns match. They may lie anywhere in the package, such as in `tools/`, except in `tests/`.
- takes the files it names out of the library, if they are in `src/`.
- compiles its files like those of `src/`: with `-Wall -Wextra`, with `include/` and `src/` on the include path for quoted includes, and under the [include rule]({{< relref "guide/package-layout.md#include-rule" >}}).
- links the package's library and its `[dependencies]`.

A `[[test]]`:

- takes the files of `tests/` that its patterns match. Every pattern must lie below `tests/`.
- builds them into `build/<profile>/bin/<package>-<name>-tests`, linked with the library, the `[dependencies]` and the `[dev-dependencies]`.
- leaves the rest of `tests/` to the default test program `<package>-tests`. If the `[[test]]` tables take every file, there is no default test program.

`exclude` in `[build]` applies first. Every pattern of `sources` must match at least one source file that `exclude` leaves in. These are errors that name both sides:

| Error | Example |
|---|---|
| A pattern that matches no file | ``[[bin]] `pe_pack` has the pattern `tool/pack/**`, which matches none of the package's source files`` |
| A file that two programs claim | ``tools/pack/main.cpp belongs to [[bin]] `pe_pack` and to [[bin]] `tool` `` |
| Two programs with one name | ``two programs are named `app`: the program `app` of src/main.cpp and [[bin]] `app` `` |
| A `[[test]]` named like the package | ``[[test]] `app` has the name of the package`` |
| A program named like a test program | ``the program `app-tests` of src/bin/app-tests.cpp and the default test program `app` both have the output file build/<profile>/bin/app-tests`` |
| A `[[test]]` pattern outside `tests/` | ``[[test]] `long` has the pattern `slow/**`, which is not below tests/`` |
| A `[[bin]]` file in `tests/` | ``[[bin]] `tool` names tests/tool.cpp, but tests/ holds test sources`` |

A `[[bin]]` may have the package's name if there is no `src/main.cpp`. A `[[test]]` may not: `fracht test --test <package>` selects the default test program.

Only the programs and test programs of the package you build are built. Those of dependencies are not, whether they come from `src/main.cpp`, `src/bin/` or `[[bin]]`. `fracht package` packs the files a `[[bin]]` names, also those outside `include/`, `src/` and `tests/`, of any kind: write `tools/pack/**` rather than `tools/pack/*.cpp` to pack the headers next to the sources too.

## [[generate]]

A step that runs a program to write sources or headers before the package is compiled, such as Qt's `moc` and `rcc` or `protoc`. The guide page [Generating code]({{< relref "guide/generating-code.md" >}}) shows whole examples.

```toml
# runs once per matching file
[[generate]]
name = "moc"
tool = "${pkg-config:Qt6Core:libexecdir}/moc"   # or a plain name: "moc"
for-each = "include/**/*.hpp"
containing = ["Q_OBJECT", "Q_GADGET"]
args = ["${input}", "-o", "${output}"]
outputs = ["moc_${stem}.cpp"]

# runs once
[[generate]]
name = "resources"
tool = "rcc"
inputs = ["resources/app.qrc", "resources/**"]
args = ["resources/app.qrc", "-o", "${output}"]
outputs = ["qrc_app.cpp"]
```

| Key | Type | Meaning |
|---|---|---|
| `name` | string | Required. The rules of a package name apply. Unique among the `[[generate]]` tables. Names the step in messages and its directory. |
| `tool` | string | Required. The program that runs. A plain name, such as `"moc"`, is searched for in the `PATH` the tool runs with: with [`[conan]`](#the-build-environment), the directories of Conan's build and run environments first, then fracht's own `PATH`. A value with a `/` or a placeholder is a file, relative to the package directory unless it is absolute. `"${bin:<package>}"` alone is a program that fracht builds from [`[build-dependencies]`](#build-dependencies). |
| `for-each` | string | A pattern relative to the package directory, like those of `exclude` in [`[build]`](#build). The tool runs once for each file it matches. |
| `containing` | list of strings | With `for-each` only. The tool runs only for the files that hold one of these words as a whole identifier, such as `Q_OBJECT`; a comment or a string counts too. |
| `inputs` | list of strings | Paths or patterns relative to the package directory. The tool runs once for all of them. |
| `args` | list of strings | The arguments, one per entry. There is no shell: no quoting, no `*`, no `>` and no `&&`. |
| `outputs` | list of strings | Required, at least one entry. The files the tool writes, relative to the step's directory. |
| `public` | boolean | Default `false`. With `true`, the step's directory and the directories of its headers are on the include path of the packages that use this package, as its `include/` and [`[exports]`](#exports) directories are, so a user can `#include <message.pb.h>`. See [Where outputs go](#where-outputs-go). |

A step can be limited to some systems or features by writing it as `[[target.'cfg(…)'.generate]]`; see [`[target]`](#target).

A step has either `for-each` or `inputs`; the key tells the two forms apart. With `for-each`, a pattern that matches no file is an error, but `containing` may choose none of them, and then the step does not run. With `inputs`, each entry must match at least one file; `inputs = []` is allowed for a tool that reads nothing of the package.

### Placeholders of [[generate]]

| Placeholder | In | Stands for |
|---|---|---|
| `${input}` | `args`, with `for-each` | The file of the run, relative to the package directory, such as `include/app/window.hpp`. |
| `${stem}` | `args`, `outputs`, with `for-each` | The file name of the run without its last extension, such as `window`. |
| `${output}` | `args` | The absolute path of the first output. |
| `${output:<n>}` | `args` | The absolute path of output `<n>`, counted from 1. |
| `${output-dir}` | `args` | The absolute path of the step's directory, for tools that are told a directory, such as `protoc --cpp_out`. |
| `${depfile}` | `args` | The absolute path of a file for the tool to write the files it read into, as rules of make. See [Dependency files](#dependency-files). |
| `${package-dir}` | `tool`, `args` | The absolute path of the package directory. |
| `${bin:<package>}` | `tool`, `args` | The absolute path of the program named like `<package>`, which fracht builds from that build-dependency. In `tool` it stands alone. |
| `${bin:<package>:<program>}` | `tool`, `args` | The same for the program `<program>` of the build-dependency, from `src/bin/` or a `[[bin]]`. |
| `${pkg-config:<module>:<variable>}` | `tool` | A variable of the module's `.pc` file, such as `libexecdir` of `Qt6Core`. The module must be a key of `[system-dependencies]`, or of a `[target.'cfg(…)'.system-dependencies]` table; fracht reads the `.pc` file it found for it. |

`$$` stands for a `$` of its own. A placeholder that is unknown or not allowed where it stands is an error that names it and the line.

`<package>` of `${bin:…}` must be a key of `[build-dependencies]` of the same manifest, and the program must be one of its programs: `src/main.cpp`, a file of `src/bin/` or a `[[bin]]`.

### Where outputs go

The outputs of a step go to `build/<profile>/generated/<package>/<name>/`, the step's directory; those of a dependency go to its directory below `build/<profile>/deps/`. With `for-each`, the outputs of a file are in the directory of that file, relative to the package: `include/app/window.hpp` gives `generated/app/moc/include/app/moc_window.cpp`. That is where `protoc` writes with `--cpp_out=${output-dir}`.

- An output that ends like a source, `.cpp`, `.cc`, `.c` and the others of the [package layout]({{< relref "guide/package-layout.md" >}}), is compiled into the package's library with the flags of `src/`. A package of headers only gets a library this way.
- Any other output is a header. The step's directory and the directory of the header are on the package's own include path, after `include/` and `src/`, so `#include "resources.hpp"` and `#include "app/window.pb.h"` find it. Generated headers are the package's own unless the step has `public = true`.
- `fracht package` leaves the outputs out, packs the files that `for-each` and `inputs` match, and the tool's file if it lies in the package. The step runs again where the package is built.

### When a step runs

The steps run before anything is compiled, also for `fracht compdb` and `fracht tidy`, so that `compile_commands.json` names files that exist. A step runs again when one of these changes:

- the tool: its path, size or modification time. A program that fracht builds from a build-dependency, as tool or in `args`, counts by its contents instead: a tool built again to the same bytes runs no step again.
- what Conan's scripts set, with [`[conan]`](#the-build-environment).
- the arguments, with the placeholders filled in.
- the inputs: the file of a `for-each` run, or the files `inputs` match, by size and modification time, and the set of files a pattern matches.
- the files the tool reported having read, when the step's `args` use [`${depfile}`](#dependency-files).

A file that `for-each` no longer chooses, and a step that is removed, take their outputs with them. A source that includes a generated header is compiled again when the header changes.

A tool that also reads files it is not told about, such as a header that a `.proto` file imports, does not run again when they change, unless it reports them in a dependency file: list them in `inputs`, or use `inputs` instead of `for-each`.

The tool runs in the package directory, with the variables that compilers get (see [Passed to a build]({{< relref "reference/environment-variables.md#passed-to-a-build" >}})) and, with [`[conan]`](#the-build-environment), Conan's run and build environments over them. It must write every output; a step whose tool fails, or does not write an output, stops the build. A tool that is not found is an error before anything runs.

All packages run their steps, dependencies from a registry or git included; see [What a dependency can run]({{< relref "guide/dependencies.md#what-a-dependency-can-run" >}}).

### Public headers

A step with `public = true` makes the headers it writes part of the package's interface. The step's directory and the directory of each header it writes are on the include path of every package that uses this package, directly or through other packages, with `-isystem` like the package's `include/`; the headers of a step without it stay private. A package that includes one is compiled after the step has run, whichever package the step belongs to, and again when the header changes. The same holds for the test programs of a package that uses it, and for a package built with CMake that uses it: the directories are in the description of the package that CMake finds, and CMake is configured and run again when the step ran. `compile_commands.json` shows the directories in the compile line of each source that uses them. [`fracht metadata`]({{< relref "commands/fracht-metadata.md" >}}) says `"public": true` for the step.

```toml
[[generate]]
name = "proto"
tool = "protoc"
for-each = "proto/*.proto"
args = ["--cpp_out=${output-dir}", "--dependency_out=${depfile}", "${input}"]
outputs = ["${stem}.pb.h", "${stem}.pb.cc"]
public = true
```

`fracht package` packs no generated file, so a user of the package builds the step again on its side: it needs the tool, as for a private step.

### Dependency files

A step whose `args` use `${depfile}` gets the path of a file that fracht names, below `.depfiles/` in the step's directory, one for each run of a `for-each` step. The tool writes there the files it read, as a rule of make, as Ninja, CMake (`DEPFILE`) and Meson (`depfile:`) have it:

```make
proto/m.pb.h proto/m.pb.cc: proto/m.proto \
  proto/types.proto
```

After a successful run fracht reads the file and counts the files it lists as further inputs of that run: when one changes or is removed, the run happens again, and an untouched build runs nothing. Several targets and rules, `\` before a line end, `\ ` for a space in a path, `\#` for a `#`, `$$` for a `$` and lines of `#` comments are understood. Relative paths lie relative to the package directory, where the tool runs; paths outside the package are watched like the others. The step's own outputs and the depfile are not inputs. A step that uses `${depfile}` may not have an output below `.depfiles/`.

A tool that wrote no file, a file that is not a rule of make, and a file that lists a file that does not exist stop the build; the message names the file and, for a broken one, the line. `${depfile}` is allowed in `args` only. `fracht build --dry-run -v` shows the path.

### Errors of [[generate]]

| Error | Example |
|---|---|
| Both forms or neither | ``[[generate]] `moc` has both `for-each` and `inputs` `` |
| `containing` without `for-each` | `` `containing` of [[generate]] `resources` chooses among the files of `for-each`, but the step has `inputs` `` |
| No outputs | ``[[generate]] `moc` lists no `outputs` `` |
| `${input}` or `${stem}` with `inputs` | ``"${input}" in `args` of [[generate]] `resources` stands for the file of one run, but the step has `inputs` and runs once for all of them`` |
| An output beyond the list | ``"${output:3}" in `args` of [[generate]] `protoc` names output 3, but `outputs` lists 2`` |
| An unknown placeholder | ``unknown placeholder `${file}` in "${file}"; the placeholders of `args` are …`` |
| An output that leaves the directory | ``the output `../x.cpp` leaves the step's own directory or has an empty part`` |
| Two tables with one name | ``two [[generate]] tables are named `moc` `` |
| `${depfile}` outside `args` | ``` `${depfile}` in "${depfile}.h" cannot stand in `outputs`; the placeholder of `outputs` is `${stem}` ``` |
| An output in `.depfiles` | ``the output `.depfiles/x.h` lies in `.depfiles`, where fracht puts the file that `${depfile}` stands for`` |
| A tool that wrote no dependency file | ``Generating app proto proto/m.proto failed (it wrote no dependency file)`` |
| A dependency file that is no rule | ``its dependency file …/m.proto.d is not valid: line 2 is "this is no rule", which has no `:` after the targets`` |
| A listed file that does not exist | ``its dependency file lists …/nothing.inc, which does not exist`` |
| A module that is not declared | `` `tool` of [[generate]] `moc` reads pkg-config module `Qt6Core`, which is not under [system-dependencies] `` |
| A package that CMake builds | ``[[generate]] `moc` is in a package that CMake builds`` |
| `${bin:…}` with other text in `tool` | `` `tool` of [[generate]] `schema` is "bin/${bin:schemac}", but a program that fracht builds stands alone in `tool` `` |
| `${bin:…}` of the package itself | `` `${bin:app}` in `tool` of [[generate]] `schema` names the package itself `` |
| `${bin:…}` of a package that is no build-dependency | `` `${bin:schemac}` in `tool` of [[generate]] `schema` names `schemac`, which is under [dependencies], not under [build-dependencies] `` |
| `${bin:…}` of a program the package does not have | `` `${bin:schemac:nope}` of [[generate]] `schema` in package `app` names the program `nope` of `schemac` 0.1.0, which has no such program `` |
| An optional build-dependency | `` `gen` under [build-dependencies] is optional, but only [dependencies] can be `` |
| A pattern without a file | `` `for-each` of [[generate]] `moc` in package `app` is `inlude/**/*.hpp`, which matches no file `` |
| An entry of `inputs` without a file | `` `inputs` of [[generate]] `resources` in package `app` has the entry `resources/app.qrc`, which matches no file `` |
| Two runs with one output | ``[[generate]] `moc` in package `app` would write include/moc_a.cpp for include/a.hpp and again for include/a.hxx`` |
| A tool not in `PATH` | ``tool `moc` of [[generate]] `moc` in package `app` was not found`` |
| A tool file that does not exist | ``tool of [[generate]] `moc` in package `app` was not found: /usr/lib/qt6/libexec/moc does not exist`` |
| A variable the `.pc` file does not set | `` `tool` of [[generate]] `moc` in package `app` reads the variable `libexecdir` of /usr/lib/pkgconfig/Qt6Core.pc, which does not set it `` |

A step that is up to date prints again what its tool printed when it last ran, under a `Fresh` line, as the warnings of a compile are; the tool does not run again:

```text
       Fresh app resources
Detected locale "C" with character encoding "ANSI_X3.4-1968", which is not UTF-8.
    Finished dev profile in 0.02s
```

A tool that is a file of the package and has no executable mode fails with advice:

```text
error: Generating app moc include/app/window.hpp failed (cannot run /home/me/app/tools/moc.sh: Permission denied (os error 13))
  the file is not executable; run `chmod +x /home/me/app/tools/moc.sh`, and commit the change: git records a file's mode
```

A failing tool stops the build. fracht shows what the tool printed, a note with the command line and the directory, and an error that names the package, the step and the file:

```text
note: Generating app moc include/app/window.hpp ran `/usr/bin/moc include/app/window.hpp -o /home/me/app/build/dev/generated/app/moc/include/app/moc_window.cpp` in /home/me/app
error: Generating app moc include/app/window.hpp failed (exit status: 1)
```

`[[generate]]` needs a package that fracht builds: in a package with `system = "cmake"` it is an error, since CMake's own build runs the generators there.

## [exports]

What dependents get besides headers and library.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `defines` | list of strings | `[]` | Macros defined when compiling this package and everything that depends on it. Takes [placeholders](#placeholders). |
| `flags` | list of strings | `[]` | Compiler flags for this package and everything that depends on it, directly or through other packages. Takes placeholders. |
| `link-flags` | list of strings | `[]` | Linker flags for every program and test program that contains this package. Takes placeholders. |
| `system-libs` | list of strings | `[]` | System libraries to link, as `-l<name>`. `"pthread"` becomes `-pthread` for compiling and linking. |
| `libs` | list of strings | `[]` | CMake builds only, an error otherwise. The libraries the build installs into `lib/`, without `lib` and `.a` (or `.so`, `.dylib` for a [shared](#libraries) package), in link order. A name that is empty, starts with `-`, or contains whitespace, `/`, `\` or `..` is an error. |
| `pkg-config` | list of strings | `[]` | CMake builds only, an error otherwise. Modules of the `.pc` files that the build installs, such as `["spdlog"]`, read from the install prefix after the build. The libraries in link order, the defines, the include directories and the system libraries come from them and from the modules of the prefix they require; `libs`, `defines` and `system-libs` beside them are added. A module that the prefix does not have is an error. See [Recipes]({{< relref "reference/recipes.md#taking-the-exports-from-the-pc-files" >}}). |
| `include-dirs` | list of strings | `["include"]` | CMake builds only, an error otherwise. Include directories below the install prefix. They must lie below it, as paths in `[build]` must lie inside the package. |

```toml
[exports]
defines = ["GUI_STATIC"]
flags = ["-ffp-contract=off"]
link-flags = ["-framework", "Cocoa", "-framework", "IOKit"]
system-libs = ["dl", "m"]
```

fracht passes `flags` and `link-flags` to the compiler as written, one entry per argument. A flag and its value are two entries, as in `"-framework", "Cocoa"`. fracht does not check, sort or merge them, and they are specific to the compiler: GCC and Clang accept the same flags for most purposes, but not for all.

A compile command gets the exported flags of the package's dependencies, deepest dependency first, then the package's own `exports.flags`, then its `[build] flags`. The later flag wins where two contradict each other, so a package can override what it inherits. The whole order is under [Order of flags](#order-of-flags).

A link command lists the objects and the libraries of the program's packages, each package before its dependencies; a [shared library](#libraries) stands for the static libraries inside it. The exported `link-flags` follow, in the same order of packages, each package's list once. Then come the profile's `link-flags`, the root's `[build] link-flags`, the flags of the profile's `link` setting and the `system-libs` as `-l<name>`. The `system-libs` keep the order they are written in, and the packages come in the same order as their libraries, each before its dependencies. A library that several packages name is linked once, at its last place, so that it follows every library that needs it: write `["ssl", "crypto"]`, not the other way round. Two packages that export the same flags both have them on the command line.

The exports of a `[dev-dependencies]` package apply only to compiling and linking the tests.

`[build] link-flags` and `[exports] link-flags` differ in who gets them:

- `[build] link-flags` are for the program of the package you are building. A package's `[build] link-flags` are ignored when it is a dependency.
- `[exports] link-flags` are for every program that contains the package, including its own. A library that needs a framework or a linker switch puts it here, so its users do not have to.

`system-libs` takes library names only. An entry that is empty, contains whitespace, starts with `-` or contains `/` or `\` is an error. Anything that is not `-l<name>` belongs in `link-flags`:

```text
the entry "framework Cocoa" of `exports.system-libs` contains whitespace; it takes library names such as "m", which become -l<name>
  put other linker arguments into `exports.link-flags`, one argument per entry, such as link-flags = ["-framework", "Cocoa"]
```

`build/compile_commands.json` shows the exported flags as they are used. For what a package built with CMake gets, see [Recipes]({{< relref "reference/recipes.md" >}}).

## [features]

Named options of the package. A feature switches on other features of the package, [optional dependencies](#optional-dependencies), features of dependencies, and the [target tables](#target) whose condition names it with `cfg(feature = "…")`; fracht defines no macro for it. The syntax is Cargo's.

```toml
[features]
default  = ["tls"]
tls      = ["dep:openssl", "curl/ssl"]
compress = ["zlib/simd"]
full     = ["tls", "compress"]

[dependencies]
openssl = { version = "3", optional = true }
curl    = "8"
zlib    = { version = "1.3", optional = true, default-features = false }

[target.'cfg(feature = "tls")'.exports]
defines = ["HTTP_TLS"]

[target.'cfg(not(feature = "tls"))'.build]
exclude = ["src/tls/**"]
```

Each key is a feature. Its value lists what it switches on as well:

| Entry | Switches on |
|---|---|
| `"tls"` | the feature `tls` of this package |
| `"dep:openssl"` | the optional dependency `openssl` |
| `"curl/ssl"` | the feature `ssl` of the dependency `curl`; if `curl` is optional, `curl` too |

- `default` is the feature that is on unless the command line says `--no-default-features`, and with it what it lists. A package without `default` has no feature on by default.
- A feature name has lowercase ASCII letters, digits, `-` and `_`, starts with a letter or a digit and has at most 64 characters.
- An entry must name a declared feature, or a dependency under `[dependencies]`; `dep:` must name an optional one. Mistakes are errors that say what exists:

  ```text
  the feature `full` under [features] lists `zip`, which is not a feature of this package
    its features are `compress`, `default`, `full` and `tls`; list only features declared under [features]
  ```

  ```text
  the feature `tls` under [features] lists `dep:curl`, but `curl` is not optional
    it is always on; add `optional = true` to it under [dependencies], or remove `dep:curl`
  ```

The package you build gets the features of `--features`, `--all-features` and `--no-default-features`, and in a workspace also those the other members ask of it; see [`fracht build`]({{< relref "commands/fracht-build.md" >}}). `--features` with a name the package does not declare is an error that lists the declared ones, reported before anything is downloaded; in a package without `[features]`, `--features` is an error and the other two flags change nothing.

### Features of dependencies

A dependency asks for features of the package it names with `features`, and leaves its `default` feature off with `default-features = false`:

```toml
[dependencies]
curl = { version = "8", features = ["http2"], default-features = false }
```

A program cannot link one library built in two ways, so every package is built with one set of features per build: the union of what everything that uses it asks for, plus `default` unless every user says `default-features = false`. In a workspace that is everything all members ask for, whichever members a command builds; see [Features in a workspace]({{< relref "reference/workspaces.md#features-in-a-workspace" >}}). Write features so that they only add: switching one on must never take away what code that does not ask for it relies on. `default-features = false` on a package without `default` changes nothing, as in Cargo, so that a dependency may drop its `default` in a later version.

A version that does not declare a feature asked of it is not chosen. If no version that matches declares it, that is an error:

```text
error: no combination of versions satisfies every requirement
Because app depends on curl ^8 with feature `http3` and curl 8.4.0 does not declare the feature `http3` (its features are `default`, `http2` and `ssl`), the dependencies of app cannot be satisfied.
```

`fracht build` and `fracht run` build what the package's `[dependencies]` reach; `fracht test` adds what its `[dev-dependencies]` reach and ask for. A package that the tests need with more features, or on top of a dependency that differs, is built a second time for the tests, so that the program and the test programs each get what they ask for and neither build undoes the other; see [Build output]({{< relref "reference/build-output.md#features" >}}).

### Optional dependencies

A dependency with `optional = true` is built only if a feature that is on switches it on, with `dep:<name>` or `<name>/<feature>`. There is no feature named after it unless you declare one.

```toml
[features]
tls = ["dep:openssl"]

[dependencies]
openssl = { version = "3", optional = true }
```

- An optional dependency that no feature switches on is an error, and so is `optional` under `[dev-dependencies]`.
- `Fracht.lock` holds an optional dependency of the package you build even while no feature switches it on: the lockfile is resolved as if every feature of that package were on, with the dev-dependencies, so that `--features` never changes it. Of a dependency's optional dependencies, it holds those that a feature somebody asks for switches on. Versions do not depend on features.
- Only what a build needs is downloaded; `fracht fetch` and `fracht vendor` take everything in `Fracht.lock`. A `git` or `url` dependency is the exception, as fracht needs its manifest to lock it: it is cloned or downloaded when it enters `Fracht.lock`, and later builds take it from the cache in `~/.fracht`, also with `--offline`. An optional `git` or `url` dependency of a dependency that no feature switches on is neither locked nor fetched.
- A package built with CMake finds with `find_package` only the dependencies that are switched on.

## [target]

Settings for some systems or [features](#features) only. A table such as `[target.'cfg(…)'.build]` adds to, or replaces entries of, the table of the same name where its condition holds; [What can be conditional](#what-can-be-conditional) lists the tables. The syntax is Cargo's.

```toml
[target.'cfg(os = "macos")'.exports]
link-flags = ["-framework", "Cocoa", "-framework", "IOKit"]

[target.'cfg(os = "linux")'.exports]
system-libs = ["dl", "m"]

[target.'cfg(windows)'.build]
defines = ["NOMINMAX"]

[target.'cfg(not(windows))'.build]
exclude = ["src/**/*_win32.cpp"]

[target.'cfg(all(os = "linux", arch = "x86_64"))'.build]
flags = ["-msse4.2"]

[target.'cfg(compiler = "gcc")'.build]
flags = ["-Wno-maybe-uninitialized"]

[target.'cfg(os = "macos")'.run.env]
MY_DATA_DIR = "${package-dir}/data/mac"
```

### Conditions

The key of a target table is `cfg(` followed by one condition and `)`, in quotes because of the parentheses. Spaces and line breaks between the parts are free.

| Condition | Holds when |
|---|---|
| `os = "<value>"` | the target system is that one |
| `arch = "<value>"` | the target processor is that one |
| `compiler = "<value>"` | the compiler is of that kind |
| `feature = "<name>"` | the [feature](#features) of that name is on for the package |
| `unix` | the target system is Linux, macOS or FreeBSD |
| `windows` | the target system is Windows, the same as `os = "windows"` |
| `all(<condition>, …)` | every condition in the list holds; `all()` always holds |
| `any(<condition>, …)` | at least one condition in the list holds; `any()` never holds |
| `not(<condition>)` | the one condition does not hold |

Conditions nest up to 64 levels of `all`, `any` and `not`, the items of a list are separated by commas, and a comma after the last item is allowed.

| Key | Values |
|---|---|
| `os` | `"linux"`, `"macos"`, `"windows"`, `"freebsd"` |
| `arch` | `"x86"`, `"x86_64"`, `"arm"`, `"aarch64"` |
| `compiler` | `"gcc"`, `"clang"`, `"msvc"` |
| `feature` | the features the package declares under [`[features]`](#features) |

The keys and values are a closed set and are written in lowercase. Anything else is an error that lists the choices, so that a typo cannot make a table silently never apply:

```text
error: /home/you/app/Fracht.toml: TOML parse error at line 12, column 9
   |
12 | [target.'cfg(os = "macOS")'.exports]
   |         ^^^^^^^^^^^^^^^^^^^
unknown value "macOS" for `os`; the values are "linux", "macos", "windows" and "freebsd"
```

A `feature` the package does not declare is an error as well, also in a dependency:

```text
[target.'cfg(feature = "compres")'] names the feature `compres`, which this package does not declare, so the table would never apply
  its features are `compress`, `default`, `full` and `tls`; correct the name or declare the feature under [features]
```

`compiler = "clang"` includes Apple Clang. `"msvc"` is accepted, but fracht cannot drive Visual C++ yet, so it never holds. A target triple as the key, as in Cargo's `[target.x86_64-pc-linux-gnu]`, is an error.

### What a condition is evaluated against

`feature` is evaluated against the features that are on for the package in this build. `os`, `arch` and `compiler` describe the system the compiler builds for, not the system fracht runs on. fracht asks the compiler with `-dumpmachine` and reads the operating system and processor from the answer, so a cross compiler set with `CXX` gets the tables of its target. `compiler` is the kind of compiler fracht detected. [`fracht doctor`]({{< relref "commands/fracht-doctor.md" >}}) shows these facts in its `cfg` line.

| `-dumpmachine` prints, for example | `os` | `arch` |
|---|---|---|
| `x86_64-linux-gnu`, `x86_64-pc-linux-gnu`, `x86_64-redhat-linux` | `linux` | `x86_64` |
| `i686-redhat-linux`, `i386-linux-gnu`, `i686-linux-musl` | `linux` | `x86` |
| `aarch64-linux-gnu`, `aarch64-unknown-linux-musl` | `linux` | `aarch64` |
| `arm-linux-gnueabihf`, `armv7l-unknown-linux-gnueabihf` | `linux` | `arm` |
| `arm64-apple-darwin25.1.0`, `x86_64-apple-darwin23.6.0` | `macos` | `aarch64`, `x86_64` |
| `x86_64-w64-mingw32`, `i686-w64-mingw32`, `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc` | `windows` | `x86_64`, `x86`, `aarch64` |
| `x86_64-unknown-freebsd14.1`, `amd64-portbld-freebsd14.1` | `freebsd` | `x86_64` |

A system or processor outside the table, such as RISC-V, NetBSD or Android, is unknown. On an unknown system `os = "…"`, `unix` and `windows` never hold, so only a negation such as `not(windows)` does; the same goes for an unknown processor and `arch`. `fracht doctor` points out a target it did not recognize.

One compiler builds the package and all its dependencies, so the target tables of every package, including packages from a registry, are evaluated for the same target.

### What can be conditional

| Table | Keys |
|---|---|
| `[target.'cfg(…)'.build]` | `defines`, `flags`, `link-flags`, `exclude`, `sources` |
| `[target.'cfg(…)'.build.cmake]` | `options` |
| `[target.'cfg(…)'.build.test]` | `defines`, `flags` |
| `[target.'cfg(…)'.exports]` | `defines`, `flags`, `link-flags`, `system-libs`, `libs`, `pkg-config` |
| `[target.'cfg(…)'.system-dependencies]` | The entries of [`[system-dependencies]`](#system-dependencies). |
| `[target.'cfg(…)'.run.env]` | The variables of [`[run.env]`](#runenv). |
| `[target.'cfg(…)'.bundle.env]` | The variables of [`[bundle.env]`](#bundleenv). |
| `[[target.'cfg(…)'.bundle.copy]]` | The entries of [`[[bundle.copy]]`](#bundlecopy). |
| `[[target.'cfg(…)'.generate]]` | The steps of [`[[generate]]`](#generate). |
| `[target.'cfg(…)'.conan]` | `profile` and `build-profile` of [`[conan]`](#conan). |
| `[target.'cfg(…)'.dependencies]` | The entries of [`[dependencies]`](#dependencies-and-dev-dependencies); see [Conditional dependencies](#conditional-dependencies). |
| `[target.'cfg(…)'.dev-dependencies]` | The entries of [`[dev-dependencies]`](#dependencies-and-dev-dependencies). |
| `[target.'cfg(…)'.build-dependencies]` | The entries of [`[build-dependencies]`](#build-dependencies). |

The keys mean what they mean in the table of the same name, and are checked the same way. [Placeholders](#placeholders) are replaced after the tables that hold have been added. One example for each of the five before the dependency tables:

```toml
[run.env]
MY_DATA_DIR = "${package-dir}/data"

[target.'cfg(os = "macos")'.run.env]
MY_DATA_DIR = "${package-dir}/data/mac"

[target.'cfg(feature = "gui")'.run.env]
QT_QPA_PLATFORM = "offscreen"

[target.'cfg(os = "linux")'.bundle.env]
MY_DATA_DIR = "${bundle-dir}/share/data"

[[target.'cfg(os = "linux")'.bundle.copy]]
from = "assets/linux"
to = "share/assets"

[[target.'cfg(os = "macos")'.generate]]
name = "plist"
tool = "tools/make-plist"
inputs = ["Info.plist.in"]
args = ["Info.plist.in", "-o", "${output}"]
outputs = ["Info.plist.h"]

[conan]
conanfile = "conanfile.txt"
profile = "profiles/default"

[target.'cfg(arch = "aarch64")'.conan]
profile = "profiles/aarch64"
build-profile = "profiles/x86_64"
```

Every other key or table is an error that says it cannot be made conditional, among them `system`, `include-dirs`, `minimum`, `source-dir`, `[profile]` and, under `conan`, `conanfile`:

```text
`profile` cannot be made conditional; [target.'cfg(…)'] takes `build`, `exports`, `system-dependencies`, `run`, `bundle`, `generate`, `conan`, `dependencies`, `dev-dependencies` and `build-dependencies`
```

How the tables combine:

- A list is appended to the unconditional list, then the lists of the other tables that hold. The tables count in the order in which their `cfg(…)` first appears in the file. So in `flags` the unconditional entries come first, and a later table can override an earlier one, as a compiler takes the last of two contradicting flags.
- An entry in `[target.'cfg(…)'.system-dependencies]` replaces the entry of the same name in `[system-dependencies]`. Where several tables that hold name the same entry, the one later in the file wins.
- An option in `[target.'cfg(…)'.build.cmake] options` replaces the option of the same name in `[build.cmake]`. Where several tables that hold set the same option, the one later in the file wins.
- A variable under `[target.'cfg(…)'.run.env]` or `[target.'cfg(…)'.bundle.env]` is added to the unconditional table, or replaces the variable of the same name. Where several tables that hold set the same variable, the one later in the file wins. [`[run.env]`](#runenv) of the packages of a build still merge as they do; each package's tables are read with that package's own features.
- `[[target.'cfg(…)'.bundle.copy]]` entries are added to the unconditional ones, after them, in the order of the tables. `[bundle]` has no other keys.
- A step under `[[target.'cfg(…)'.generate]]` exists only where its condition holds, after the unconditional steps. The names of the steps are unique across the package, the conditional ones included, also when their conditions exclude each other: the same name under two conditions is an error that names both tables. A step with a `feature` condition follows the features that are on for its package. The tools that the steps run, `${bin:…}` of [`[build-dependencies]`](#build-dependencies), are resolved and locked on every system, but a tool is built only where a step that runs it exists, directly or through another tool: a tool that only a step of a table that does not hold needs is not built. Every step is checked when the manifest is read, on every system, and each input pattern of a step is matched against the files of the package whether or not its table holds.
- `profile` and `build-profile` under `[target.'cfg(…)'.conan]` replace the key of the same name of `[conan]`; where several tables that hold set one, the later wins. `conanfile` cannot be conditional, and `[conan]` with its `conanfile` has to be there unconditionally, otherwise the table is an error. As for `[conan]`, only the root manifest's tables count. The profiles that hold are the ones that the [install](#the-install), the record of [When Conan runs again](#when-conan-runs-again) and the status line `Installing … with profile … and build profile …` use, so `--target` and a build for the machine itself each install with their own. In a manifest that has no `[package]`, the top of a workspace, a `[target.'cfg(…)'.conan]` table is the only target table, and its condition cannot name a `feature`.
- `exclude` patterns apply only where their table holds, but every pattern of the manifest, in every target table, must match a file that would be compiled on some system. A typo in the Windows table shows on Linux too. The [include rule]({{< relref "guide/package-layout.md#include-rule" >}}) also covers the files that only a target table leaves out.
- The dependency tables are described under [Conditional dependencies](#conditional-dependencies).
- A program or test program is not built on a system where a target table leaves out all of its sources. That is how a package has a tool for one system only:

  ```toml
  [target.'cfg(not(windows))'.build]
  exclude = ["src/bin/regedit.cpp"]
  ```
- `sources` adds to the `sources` of `[build]` and needs them; in the fixed layout it is an error. Each entry must match a file whether or not its table holds.
- For a package built with CMake, `exclude` is an error as in `[build]`, and `defines`, `flags`, `link-flags` and `sources` are ignored as they are in `[build]`. `options` and the `[exports]` keys apply.

A condition under `[target.'cfg(…)'.conan]` is read before the build, so fracht asks the compiler for its target first, and only if such a table exists. `fracht metadata` asks for none: it reads `run-environment`, `generate` and the Conan install for the target of `--target`, or for this machine without it, and a condition on `compiler` for the compiler usual for that system, Clang on macOS and FreeBSD and GCC elsewhere.

Commands that need no compiler, such as `fracht package` and `fracht publish`, read target tables as data. The `exclude` and `sources` of every table count for them, whatever features are on. They and every other command check each condition when the manifest is read. A changed table that holds rebuilds what its lists reach, because the lists are part of the command lines; a changed table that does not hold rebuilds nothing.

### Conditional dependencies

`[target.'cfg(…)'.dependencies]`, `[target.'cfg(…)'.dev-dependencies]` and `[target.'cfg(…)'.build-dependencies]` declare dependencies for some systems only. An entry has the forms of the table of the same name without `target`.

```toml
[dependencies]
fmt = "10"

[target.'cfg(os = "linux")'.dependencies]
epoll = "1"

[target.'cfg(windows)'.dev-dependencies]
winmock = "2"

[target.'cfg(unix)'.build-dependencies]
schemac = "1.4"
```

- A conditional dependency is locked everywhere and built where its condition holds. Resolution takes every target table on every system, so `Fracht.lock` is the same on every machine and for every `--target`; its format does not change.
- Fetching for a build, compiling, linking, include directories, features and `[[generate]]` tools happen only where the condition holds for the target of the build: the compiler's target, or the triple of `--target`. A package that is reached only through dependencies whose conditions do not hold is neither downloaded, compiled nor linked, but stays in `Fracht.lock`.
- The condition of a `build-dependencies` entry is evaluated for the system its dependent is built for, as for [`[[generate]]`](#generate) steps. The tool itself and its own dependencies are built for the machine that builds, and the conditions of the tool's own dependencies are evaluated for that machine. Cargo evaluates these tables for the host. A build with `--target` asks for the compiler of this machine only if a build-dependency holds for the target.
- The conditions are those of [Conditions](#conditions), except `feature`: a dependency cannot depend on a feature. `compiler` works; a build asks the compiler first, if a conditional dependency exists.
- A dependency may be named in `[dependencies]` and in target tables, or in several target tables, of one kind, if every entry names the same source and the same version requirement and agrees on `optional`. Only `features` and `default-features` may differ. Where several entries hold, their features are united, and `default-features = false` takes effect only if every entry that holds says so. Anything else is an error that names both tables.
- `{ workspace = true }` works in target tables. [`[patch]`](#patch) and [`[override]`](#override) apply to conditional dependencies as to others.
- In a manifest without `[package]`, the top of a workspace, a dependency table under `[target]` is an error, as `[dependencies]` is there.
- A package that is published carries the condition of each dependency in its line of the index; see [Registry protocol]({{< relref "reference/registry-protocol.md" >}}).

```text
error: /home/you/app/Fracht.toml: `net` is under [dependencies] and under [target.'cfg(windows)'.dependencies] with another version requirement
  every entry of one dependency names the same source and version requirement and agrees on `optional`; only `features` and `default-features` may differ, and where several entries apply their features add up
```

`cfg(feature = "…")` is refused for dependency tables:

```text
`cfg(feature = "tls")` names the feature `tls`, but a dependency cannot depend on a feature
  write the dependency with `optional = true` under [dependencies] and list `dep:<name>` in the feature `tls` under [features]
```

[`fracht tree`]({{< relref "commands/fracht-tree.md" >}}) and [`fracht metadata`]({{< relref "commands/fracht-metadata.md" >}}) show which dependencies are conditional.

## [source]

Makes the package a recipe for code someone else maintains. See [Recipes]({{< relref "reference/recipes.md" >}}).

| Key | Type | Meaning |
|---|---|---|
| `url` | string | Where to download the code: a `.tar`, `.tar.gz`, `.tar.xz`, `.tar.bz2`, `.tar.zst` or `.zip` file, recognized by its content. |
| `sha256` | string | SHA-256 of the file, 64 hexadecimal digits. Required. |
| `strip-prefix` | string | The leading directory in the archive to drop, such as `fmt-10.2.1`. Without it, a single wrapping directory is dropped automatically. |

A recipe with neither `build.sources` nor `system = "cmake"` provides headers only.
