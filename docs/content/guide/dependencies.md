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
$ fracht add fmt --registry company
$ fracht remove fmt
```

`fracht add` edits `Fracht.toml`, resolves the dependencies and writes `Fracht.lock`. If resolution fails, the manifest is restored.

Without a requirement, `fracht add` picks the newest version that is not yanked, not a pre-release and does not need a newer C++ standard than your package, and writes it as a requirement. `--dev` writes to `[dev-dependencies]`, which are used only to build the package's tests.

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

The text in parentheses is the source: a registry name, a directory, a URL, `url#commit` for git, or `vendor`. `[dev]` marks development dependencies.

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

Libraries built by [Conan](https://conan.io/) are found the same way. In Conan 2, a `conanfile.txt` with

```ini
[requires]
fmt/11.0.2

[generators]
PkgConfigDeps
```

and `conan install . --output-folder=build/conan` write `fmt.pc` into `build/conan`. Then:

```toml
[system-dependencies]
fmt = "11"
```

```console
$ PKG_CONFIG_PATH=$PWD/build/conan fracht run
```

Conan 1 writes the same files with the `pkg_config` generator and `conan install . -if build/conan`. It writes run paths into them; fracht drops those and gives the program its own, so the program starts without `LD_LIBRARY_PATH`. A later version of fracht will run Conan itself.

## What a dependency can run

Depending on a package means running its code on your machine, with your permissions, before you have run anything yourself:

- A package that CMake builds, `system = "cmake"` in its manifest or its recipe, runs whatever its `CMakeLists.txt` says when fracht configures and builds it. CMake can run any program, read and write any file you can, and reach the network. fracht keeps CMake's search for packages inside the dependencies and tells it to download nothing, but it does not sandbox it.
- Compiling a native package runs only the compiler, but its code becomes part of your library and programs: `fracht run`, `fracht test` and any program you start from `build/` run it.
- `exports.flags` and `exports.link-flags` of a dependency reach the compiler and linker of every package that depends on it, yours included.

fracht checks that what it builds is what the registry or the lock file says, by SHA-256 checksum, and nothing more: it does not review, sign or isolate code. Before you add a dependency, decide whether you trust its authors and its registry as you would trust a program you download and run, read the `CMakeLists.txt` of a CMake package, and keep `Fracht.lock` under version control so that the code you reviewed is the code that is built.

## See also

- [Offline builds]({{< relref "guide/offline.md" >}})
- [`[system-dependencies]`]({{< relref "reference/manifest.md#system-dependencies" >}})
- [Specifying dependencies]({{< relref "reference/specifying-dependencies.md" >}})
- [`fracht add`]({{< relref "commands/fracht-add.md" >}}), [`fracht update`]({{< relref "commands/fracht-update.md" >}}), [`fracht tree`]({{< relref "commands/fracht-tree.md" >}})
