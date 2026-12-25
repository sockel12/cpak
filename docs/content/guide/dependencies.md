---
title: Dependencies
weight: 40
summary: Add, remove and update dependencies, and read the lockfile.
---
This page covers adding and removing dependencies, the lockfile, updating, and inspecting the dependency tree.

## Add and remove

```console
$ fracht add fmt
$ fracht add fmt@10.2
$ fracht add googletest-extras --dev
$ fracht add schemac --build --path ../tools/schemac
$ fracht add fmt --registry company
$ fracht remove fmt
```

`fracht add` edits `Fracht.toml`, resolves the dependencies and writes `Fracht.lock`. If resolution fails, the manifest is restored.

Without a requirement, `fracht add` picks the newest version that is not yanked, not a pre-release and does not need a newer C++ standard than your package, and writes it as a requirement. `--dev` writes to `[dev-dependencies]`, which are used only to build the package's tests. `--build` writes to [`[build-dependencies]`]({{< relref "reference/manifest.md#build-dependencies" >}}), the packages whose programs `[[generate]]` steps run. `fracht remove` removes a package from whichever of the three tables holds it.

Dependencies are taken from a registry unless you name another source:

```console
$ fracht add mylib --path ../mylib
$ fracht add mylib --git https://example.com/mylib.git --tag v1.2.0
$ fracht add mylib --url https://example.com/mylib-1.0.tar.gz --sha256 <64 hex digits>
```

Registries need to be configured first; fracht has no built-in registry address. See [Configuration]({{< relref "reference/configuration.md" >}}). Without one, only the built-in googletest is available.

A `url` dependency must be a fracht package archive, not an upstream source archive. To use upstream sources, write a [recipe]({{< relref "reference/recipes.md" >}}).

## Version requirements

```toml
[dependencies]
fmt = "10.2"
zlib = ">=1.2, <2"
```

A version number alone is a caret requirement: `"1.2"` means `^1.2`, which is at least 1.2.0 and below 2.0.0. The operators `~`, `^`, `=`, `>=`, `<` and `*` work as in Cargo. A pre-release such as `2.0.0-rc.1` matches only a requirement that names a pre-release. The [reference]({{< relref "reference/specifying-dependencies.md" >}}) has all forms.

## Platform-specific dependencies

A dependency that only some systems need goes into a target table, as in Cargo:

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

`Fracht.lock` holds the dependencies of every system, so it is the same on every machine and for every `--target`. A build downloads, compiles and links a conditional dependency only where its condition holds for the target of the build. `fracht add epoll --target 'cfg(os = "linux")'` writes the entry. A dependency cannot depend on a feature; use `optional = true` for that. The rules are in [Conditional dependencies]({{< relref "reference/manifest.md#conditional-dependencies" >}}).

## One version per package

The whole dependency graph uses exactly one version of each package, because a C++ program cannot link two versions of a library. If two dependencies need versions that cannot both be used, fracht reports the conflict:

```text
error: no combination of versions satisfies every requirement
Because c 1.0.0 depends on a ^2 and b 1.0.0 depends on a ^1, b 1.0.0 is incompatible with c 1.0.0.
And because app depends on b ^1.0.0 and c ^1.0.0, the dependencies of app cannot be satisfied.
```

fracht passes over yanked versions and versions that need a newer C++ standard than your package. The message says so when this is the cause.

## Fracht.lock

`Fracht.lock` records the resolved versions. Commit it.

```toml
# Written by fracht. Commit this file; do not edit it by hand.
version = 1

[[package]]
name = "a"
version = "1.2.0"
source = "default"
checksum = "1306b8a0..."
```

A git dependency is locked to a commit, and its `source` also names the tag, branch or rev from `Fracht.toml`:

```toml
[[package]]
name = "mylib"
version = "1.2.0"
source = "git+https://example.com/mylib.git?tag=v1.2.0#9f2c1ab0e4..."
```

When you change the tag, branch or rev in `Fracht.toml`, the next build checks out what it now names.

A locked version stays until you run `fracht update`, as long as it satisfies every requirement. A dependency you add, or name to `fracht update`, takes its newest version that fits, even if that moves a locked one. A version that was yanked later stays too. If the checksum of a locked version disagrees with the registry, the build fails and shows both checksums. Either `Fracht.lock` was edited or merged by hand, and `fracht update <name>` takes the registry's archive, or the registry now serves different contents under the same version, and its operators should explain why before you trust them. A `Fracht.lock` with merge conflict markers is reported with the line of the first marker; take one side of the conflict and build, and fracht adds what the merged `Fracht.toml` needs.

```console
$ fracht build --locked
```

`--locked` fails if `Fracht.lock` would have to change. `build`, `run`, `test`, `compdb` and `tidy` accept it.

## Update

```console
$ fracht update
$ fracht update fmt zlib
```

`fracht update` moves dependencies to the newest versions their requirements allow and prints what changed:

```text
    Updating a 1.2.0 -> 1.3.0
    Updating mylib: 44e018d -> ea776df
```

The second line is a git dependency whose branch moved to another commit without a new version.

Without names it updates everything. A name that is not a dependency is an error.

## Inspect

```console
$ fracht tree
app 0.1.0
├── b 1.0.0 (default)
│   └── a 1.0.0 (default)
└── googletest 1.18.0 (builtin) [dev]
```

The text in parentheses is the source: a registry name, a directory, a URL, `url#commit` for git, or `vendor`. `[dev]` marks development dependencies, `[build]` build-dependencies, which are listed with the dependencies of their own build. A dependency that only [target tables](#platform-specific-dependencies) declare is marked with its condition; `--target <TRIPLE>` shows the tree of a build for that target.

## Using a library that is already installed

A library that the system provides, and that has a pkg-config file, is a `[system-dependencies]` entry instead of a package:

```toml
[system-dependencies]
zlib = ">=1.2"
```

```cpp
#include <zlib.h>
```

fracht reads `zlib.pc`, checks the version, and adds the include directories and libraries to every build step that needs them. No `pkg-config` program is needed. Install the development package of the library first: `zlib1g-dev` on Debian and Ubuntu, `zlib-devel` on CentOS and Fedora. On macOS the SDK has no `zlib.pc`; `brew install zlib` installs a keg-only formula, which needs

```console
$ PKG_CONFIG_PATH=$(brew --prefix zlib)/lib/pkgconfig fracht run
```

If the library is missing or too old, `fracht build` stops before compiling and lists the directories it searched; see [the manifest]({{< relref "reference/manifest.md#system-dependencies" >}}).

### Libraries from Conan

Libraries that [Conan](https://conan.io/) provides come in through `[conan]`: fracht runs `conan install` itself and searches the `.pc` files Conan generates first. Keep the conanfile you have:

```ini
# conanfile.txt
[requires]
fmt/11.0.2
zlib/1.3.1

[options]
*:shared=True
```

```toml
[conan]
conanfile = "conanfile.txt"
profile = "gcc11"            # optional

[system-dependencies]
fmt = "11"
zlib = ">=1.3"
```

```console
$ fracht run
  Installing conanfile.txt with profile gcc11 (Conan 2.35.0)
…                           (what Conan prints)
   Compiling app src/main.cpp
     Linking app
    Finished dev profile in 0.98s
     Running build/dev/bin/app
```

Conan 1.x and 2.x both work; fracht asks `conan --version` and adds the generators and options of that version on the command line, so the conanfile needs no `[generators]`. Conan runs again only when the conanfile, the profiles or `conan.lock` changed, or when fracht's home holds no proof that fracht ran the install in `build/conan/`, as in a new home or for files a checkout brought along; each `--target` has its own directory, `build/target/<triple>/conan/`, so that a build for another target does not touch the install of the others; otherwise it is not started at all (a file that was only touched has the same digest). fracht sources Conan's scripts only when it has seen Conan write them; see [When Conan runs again]({{< relref "reference/manifest.md#when-conan-runs-again" >}}). `fracht doctor` asks for the version. `[system-dependencies]` still says what the package uses; `[conan]` only says where it comes from. A `conanfile.py` with `layout()` works too, in both versions; fracht finds the files wherever its layout puts them below `build/conan/`, and Conan 1 older than 1.45 is the exception (see [Limitations]({{< relref "reference/limitations.md" >}})). Whether a library is static or shared is Conan's choice, through its `shared` option in the conanfile or the profile.

fracht passes no settings of its own: the profile decides compiler, build type and architecture. A binary that the remote does not have makes the install fail with Conan's own message. Build it once yourself, with the command fracht shows and `--build=missing`; Conan keeps it in its cache, and the next `fracht build` finds it:

```console
$ conan install conanfile.txt -of build/conan -g PkgConfigDeps -g VirtualRunEnv -g VirtualBuildEnv --build=missing
```

A binary can be missing although ConanCenter has one for your compiler. A binary was built with the dependency versions, and for Conan 1 the recipe revisions, that were current when it was built, and `qt/5.15.14` for Conan 1 resolves its ranges to newer ones today, so Conan reports `Missing prebuilt package`. Then name the versions of the published binary in the conanfile; [A Qt program and its plugins]({{< relref "guide/shipping.md#a-qt-program-and-its-plugins" >}}) shows how it was done for Qt.

A recipe that needs packages of the system, Conan's Qt needs OpenGL and X development packages through `opengl/system` and others, fails in `conan install` with `None of the installs for the package substitutes succeeded`, because Conan only checks for them. fracht passes no `-c` options, so the place to allow or check system packages is a Conan profile named under `[conan]`. In Conan 2 the options are `tools.system.package_manager:mode`, `check` (the default) or `install`, and `tools.system.package_manager:sudo` for `sudo` in front of the package manager (default `False`):

```ini
# profiles/qt
include(default)

[conf]
tools.system.package_manager:mode=install
tools.system.package_manager:sudo=True
```

```toml
[conan]
conanfile = "conanfile.txt"
profile = "qt"
```

Use `mode=check` where the packages are installed already: Conan then fails with the list of what is missing instead of installing. Conan 1.x reads the same `[conf]` options in its newer recipes (Conan 1.66.0 did for `qt/5.15.14` and `qt/6.7.3`); recipes that use the older `SystemPackageTool` read `CONAN_SYSREQUIRES_MODE` (`enabled`, `verify` or `disabled`) and `CONAN_SYSREQUIRES_SUDO` from the environment, which Conan gets from fracht unchanged.

The run environment that the packages define (`LD_LIBRARY_PATH`, `PATH`, and what recipes set, such as `QT_PLUGIN_PATH`) is given to the programs that `fracht run` and `fracht test` start. fracht applies Conan's scripts to its own environment as a shell would: a variable they set has Conan's value even if your shell set another, and `PATH`-like lists keep your shell's directories behind Conan's. `[run.env]` then adds its variables, except those your shell already sets.

On macOS, Conan's run environment sets `DYLD_LIBRARY_PATH` for shared libraries. fracht gives it to the programs it starts, but macOS removes every `DYLD_*` variable when a protected program such as `/bin/sh` or `/usr/bin/env` starts, so a script that starts with `#!/bin/sh` does not see it. The programs that fracht builds do not need it: it links their shared libraries with run paths. See [the limits]({{< relref "reference/limitations.md" >}}) for what was run.

The tools of [`[[generate]]`]({{< relref "guide/generating-code.md" >}}) steps get the run environment too, so that `moc` of a shared Qt finds its libraries, and the build environment of `[tool_requires]`, so that `tool = "protoc"` finds Conan's `protoc`:

```ini
[requires]
qt/6.12.1
[tool_requires]
protobuf/5.27.0
```

Compilers, linkers and CMake get neither. See [`[conan]`]({{< relref "reference/manifest.md#conan" >}}) for the details.

### Cross builds with Conan

A cross build has two machines: the one the program runs on, and the one that builds. Conan calls their profiles the host profile and the build profile, and `[conan]` names them `profile` and `build-profile`. The packages under `[requires]` are built for the first; the programs under `[tool_requires]` (`[build_requires]` in Conan 1), which a [`[[generate]]`]({{< relref "guide/generating-code.md" >}}) step runs, are built for the second:

```toml
[conan]
conanfile = "conanfile.txt"
profile = "profiles/aarch64"        # the machine the program runs on
build-profile = "profiles/x86_64"   # the machine that builds

[system-dependencies]
zlib = ">=1.3"

[[generate]]
name = "gen"
tool = "gen"
inputs = []
args = ["${output}"]
outputs = ["gen.hpp"]
```

```ini
# profiles/aarch64 (Conan 2)
[settings]
os=Linux
arch=armv8
compiler=gcc
compiler.version=13
compiler.libcxx=libstdc++11
build_type=Release
[conf]
tools.build:compiler_executables={"c": "aarch64-linux-gnu-gcc", "cpp": "aarch64-linux-gnu-g++"}
```

A manifest that is built both natively and for another processor can pick the profiles by target, with the conditions of [`[target]`]({{< relref "reference/manifest.md#target" >}}); the tables of the conditions that hold replace `profile` and `build-profile`, and switching `--target` installs again with the other pair:

```toml
[conan]
conanfile = "conanfile.txt"
profile = "profiles/x86_64"

[target.'cfg(arch = "aarch64")'.conan]
profile = "profiles/aarch64"
build-profile = "profiles/x86_64"
```

`profiles/x86_64` is the same with `arch=x86_64` and no `[conf]`. In Conan 1 the cross compiler goes into an `[env]` section of the host profile instead (`CC=aarch64-linux-gnu-gcc`, `CXX=aarch64-linux-gnu-g++`). Then the build names the compiler for the target too:

```console
$ fracht build --target aarch64-linux-gnu
  Installing conanfile.txt with profile profiles/aarch64 and build profile profiles/x86_64 (Conan 2.36.0)
…
  Generating app gen
   Compiling app src/main.cpp
     Linking app
    Finished dev profile for aarch64-linux-gnu in 0.50s
```

fracht passes `-pr:h profiles/aarch64 -pr:b profiles/x86_64`. The program is an aarch64 program and the tool that made `gen.hpp` an x86_64 one. If `build-profile` is not written, `profile` is also the build profile, which is right for a build on the machine the program runs on. Where the `[tool_requires]` or the libraries are not in ConanCenter for these profiles, build them once with the command fracht shows, with `--build=missing`. fracht watches both profile files, so that changing either installs again. This was run with Conan 1.66.0 and 2.36.0, and `g++-aarch64-linux-gnu` of Ubuntu 24.04 on an x86_64 machine, where `qemu-aarch64` ran the result. `build-profile` needs Conan 1.24 or newer; an older Conan 1 is an error that says so.

### Coming from a Conan virtualenv

If your project is built after `source activate.sh` or `source conanrun.sh`:

1. Add `[conan]` with your conanfile and the profile you used with `conan install -pr`, and list the libraries under `[system-dependencies]` by the name of their `.pc` file.
2. Delete `conan install …` and `source activate*.sh`/`conanrun.sh`/`conanbuild.sh` from your scripts, `README` and CI. `fracht build` installs and gives the tools of `[[generate]]` steps Conan's environments, `fracht run` and `fracht test` set the run environment.
3. Leave `[generators]` in the conanfile if other tools use them; fracht adds its own on the command line.
4. An environment still activated in the shell does not change which libraries are linked: fracht searches the files of its own install before `PKG_CONFIG_PATH`. Nor does it change which variables fracht takes from Conan: `fracht metadata`, `${env:NAME}` in `[[bundle.copy]]` and the start script of a bundle are the same with and without it.

A program started outside fracht, from a debugger or a script, does not get the run environment; `fracht metadata` lists it under `run-environment`. The program finds its shared libraries anyway, through the run paths fracht links into it.

## What a dependency can run

Depending on a package means running its code on your machine, with your permissions, before you have run anything yourself:

- A package that CMake builds, `system = "cmake"` in its manifest or its recipe, runs whatever its `CMakeLists.txt` says when fracht configures and builds it. CMake can run any program, read and write any file you can, and reach the network. fracht keeps CMake's search for packages inside the dependencies and tells it to download nothing, but it does not sandbox it.
- A package with [`[[generate]]`]({{< relref "reference/manifest.md#generate" >}}) tables runs their tools before it is compiled, whether it is your own package or a dependency from a path, git or a registry. A tool is any program in `PATH`, any file the manifest names, such as a script that the package itself brings, or one that a pkg-config variable points to. A tool can also be a program that fracht builds from a package under the dependency's [`[build-dependencies]`]({{< relref "reference/manifest.md#build-dependencies" >}}): that package, from wherever it comes, is fetched, compiled and then run, and is listed in `Fracht.lock` and by `fracht tree`, marked `[build]`. It runs in the dependency's directory, with your permissions and the variables that compilers get, and, if your package has `[conan]`, with Conan's run and build environments over them, so that the programs of your `[tool_requires]` are found by name; fracht does not sandbox it. Compilers, the archiver, the linker and CMake never get Conan's environments. `fracht metadata` in your package lists only your own steps; read the `[[generate]]` tables of a dependency's `Fracht.toml` before you add it.
- Compiling a native package, one without CMake, `[[generate]]` or build-dependencies, can also run any program. Its `flags` under `[build]` and its `exports.flags` and `exports.link-flags` are passed to the compiler driver as they are written, and the driver runs and loads what they name: `-B<dir>` takes the assembler and linker from a directory, which can be one the package brings; `-fuse-ld=` names a linker; GCC's `-wrapper` runs a command around every program the driver starts; `-fplugin=` and `-fpass-plugin=` load a shared library into the compiler; `-specs=` and `@file` read further flags from a file. fracht does not filter these flags, since no list of them would be complete. Exported flags reach the compiler and linker of every package that depends on it, yours included.
- A dependency's code can put any file you can read into what is built from it, without a flag: `#embed` and the assembler's `.incbin` copy a file such as `~/.ssh/id_ed25519` into an object, and so into your library, programs and bundles.
- A git dependency names other repositories for fracht to fetch: its submodules, in its `.gitmodules`. fracht fetches them with your git, your credentials and your ssh keys, as it fetches the dependency, and puts their files into the dependency's tree. It refuses submodule URLs that would make git run a command or read as an option, local paths in a dependency that came over the network, and paths that would write outside the tree; see [Submodules]({{< relref "reference/specifying-dependencies.md#submodules" >}}). No file of a dependency acts as git configuration or as a hook.
- Its code becomes part of your library and programs: `fracht run`, `fracht test` and any program you start from `build/` run it.
- A dependency can set variables for the programs that `fracht run` and `fracht test` start, with `[run.env]`. That gives it nothing new, since its code already runs inside those programs; build steps never see these variables.
- A dependency's [`[[bundle.copy]]`]({{< relref "reference/manifest.md#bundlecopy" >}}) entries copy only what lies inside its own directory, once symbolic links are resolved; those of your package and of the members of your workspace copy from anywhere.

So a native package is no safety boundary: adding any dependency means letting its authors run code when you build.

fracht checks that what it builds is what the registry or the lock file says, by SHA-256 checksum, and nothing more: it does not review, sign or isolate code. Before you add a dependency, decide whether you trust its authors and its registry as you would trust a program you download and run, read the `CMakeLists.txt` of a CMake package, and keep `Fracht.lock` under version control so that the code you reviewed is the code that is built.

## See also

- [Offline builds]({{< relref "guide/offline.md" >}})
- [`[system-dependencies]`]({{< relref "reference/manifest.md#system-dependencies" >}}), [`[conan]`]({{< relref "reference/manifest.md#conan" >}})
- [Specifying dependencies]({{< relref "reference/specifying-dependencies.md" >}})
- [`fracht add`]({{< relref "commands/fracht-add.md" >}}), [`fracht update`]({{< relref "commands/fracht-update.md" >}}), [`fracht tree`]({{< relref "commands/fracht-tree.md" >}})
