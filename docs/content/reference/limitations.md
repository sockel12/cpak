---
title: Limitations
weight: 130
summary: What fracht does not do.
---
This page lists what fracht does not do.

## Platforms and toolchains

- **No Windows.** fracht looks for `c++`, `g++` or `clang++` and recognizes only GCC, Clang and Apple Clang. A Visual C++ compiler is rejected.
- **Shared libraries of packages on Linux and macOS only.** [`[libraries]`]({{< relref "reference/manifest.md#libraries" >}}) is refused for a build for Windows. There is no export control: every symbol of a shared package is visible, as without `-fvisibility=hidden`. fracht builds no plugins, libraries that a program opens with `dlopen`, only libraries that programs link.
- **A static system library linked into two images is not noticed.** fracht refuses a static package that a program and a shared package would both link in, but it does not look into the `.a` files of [`[system-dependencies]`]({{< relref "reference/manifest.md#system-dependencies" >}}).
- **No system dependencies on Windows.** There are no built-in directories for `.pc` files there.
- **Cross builds use the host's `.pc` directories unless `PKG_CONFIG_LIBDIR` is set.** With `--target`, the built-in list is that of the target's architecture plus `/usr/lib/pkgconfig` and `/usr/share/pkgconfig`, which on most systems hold files of the host.
- **The libraries of the system must suit the machine that runs the program.** A prebuilt library, from Conan for example, may need a newer glibc or libstdc++ than the machine that runs the program. Binaries of ConanCenter for Conan 2 need glibc 2.28 to 2.34, so they do not run on CentOS 6 or 7.
- **`[conan]` drives Conan 1.x and 2.x on Linux and macOS only.** On Windows fracht cannot source Conan's run and build environments, which needs `/bin/sh`. Conan itself needs Python 3.6 (1.x) or 3.8 (2.x), which CentOS 6 and 7 do not ship; Conan is needed only where the package is built.
- **`[conan]` on macOS was run on Apple silicon with Apple Clang 21.0.0 on macOS 27.2, with Conan 1.66.0 and 2.35.0 (Python 3.14.11), and with zlib 1.3.1, fmt 11.0.2 and, as a `[tool_requires]` tool, re2c from ConanCenter (static and shared libraries).** ConanCenter had no binary of zlib or fmt for these settings (Apple Clang 21 for Conan 2, 16 for Conan 1) and Conan built them once from source with `--build=missing`, as [Libraries from Conan]({{< relref "guide/dependencies.md#libraries-from-conan" >}}) says. Conan 1.66.0 knows `apple-clang` up to version 16, so its profile names 16 for a newer compiler. Intel Macs, older macOS versions, Qt and any package that needs a framework were not run.
- **On macOS, `DYLD_LIBRARY_PATH` from Conan's run environment reaches the programs that fracht starts, but not the programs they start through the shell.** fracht reads the scripts through `/bin/sh` and takes the variables from its own process, which `dyld` does not strip; `fracht run` and `fracht test` start the program directly, so the program gets it, and `fracht metadata` lists it under `run-environment`. A program that macOS protects, such as `/bin/sh` and `/usr/bin/env`, loses every `DYLD_*` variable when it starts: a tool of `[[generate]]` that is a script with `#!/bin/sh` or `#!/usr/bin/env` does not see it, nor does anything such a script starts, and neither does a program that your program starts with `sh -c`. The programs that fracht links find the libraries of Conan without it, through run paths.
- **A program that links shared system libraries has the absolute run paths of the build machine.** It is not portable to a machine where the libraries are elsewhere.
- **Cross compilers are not provided.** [`--target`]({{< relref "reference/compiler-and-standard.md#cross-compiling" >}}) uses a cross compiler found in `PATH` or named by `CXX`; fracht does not download one. `fracht run` and `fracht test` cannot run a program for another processor, unless the system has an emulator registered for it.
- **The target is given on the command line only.** There is no setting for it in a configuration file or the environment, and no `cfg(…)` condition on the C library, such as musl or glibc.
- **A target is compared by processor, operating system and C library.** The C library is compared only when the triple names one (`musl…` or `gnu…`), and only these two are known. A compiler whose triple claims another C library than it uses, such as the `musl-gcc` wrapper, which reports the GNU triple, is refused for a musl target; name it with `CC` and build without `--target`.
- **macOS release binaries are not notarized.**
- **The language server needs a 64-bit build and, on Linux, CentOS 7 or newer.** [`fracht lsp`]({{< relref "commands/fracht-lsp.md#where-it-is-available" >}}) is left out of the i686 binary. On x86_64 it is tested on the CentOS 7 kernel, 3.10; on older 64-bit systems it is not supported, and arm64 is not tested on an old kernel.

## Bundles

- **Shared libraries are bundled on Linux and macOS only.** [`fracht bundle`]({{< relref "commands/fracht-bundle.md" >}}) reads ELF and Mach-O files. There is no bundle for Windows.
- **No frameworks in a bundle for macOS.** A program that loads a framework outside macOS, such as Homebrew's Qt (`QtCore.framework`), cannot be bundled; one that loads plain libraries (`.dylib`) can.
- **A bundle for macOS is signed ad hoc only.** It starts on Macs it is copied to with `cp`, `scp` or `rsync`. Signing with a Developer ID and notarization, which Gatekeeper wants for a bundle that is downloaded, are left to you; see [`fracht bundle`]({{< relref "commands/fracht-bundle.md#macos" >}}). A file with a signature of its own, a copied plugin for example, is signed anew ad hoc once fracht changes it.
- **A bundle for macOS needs `install_name_tool` and `codesign`** of the Xcode command line tools as soon as a file in it has to be changed, which is the case for every program that loads a library outside macOS. A file without room in its header for the new names cannot be changed; it has to be linked with `-Wl,-headerpad_max_install_names`.
- **A universal library keeps an absolute run path that only some of its processors' code has**, since `install_name_tool` removes a run path only from all of them.
- **The libraries of glibc, musl and the system are never bundled.** Build the bundle on the oldest system it must run on. On macOS, the bundle starts on the macOS its newest program or library was built for and later ones.
- **Libraries opened with `dlopen` are bundled only if their files are copied** with [`[[bundle.copy]]`]({{< relref "reference/manifest.md#bundlecopy" >}}). On Linux, the program finds a library that only such a file needs only through `LD_LIBRARY_PATH`, which `[bundle.env]` has to set; on macOS the copies are changed to find it.
- **The variables of Conan's run environment are not carried into the bundle by themselves.** They point into Conan's cache; copy what they name and set them under [`[bundle.env]`]({{< relref "reference/manifest.md#bundleenv" >}}).
- **A `${env:NAME}` that holds several directories copies from the first only.**
- **A library that only the shell's `LD_LIBRARY_PATH` finds is not bundled.** [`fracht bundle`]({{< relref "commands/fracht-bundle.md" >}}) looks in the run paths of the link, in the directories that Conan's run environment and `[run.env]` themselves put into `LD_LIBRARY_PATH`, and in the run paths of the libraries; a library found nowhere else is left to the machine and listed.
- **The start script follows symbolic links with `readlink`,** which every Linux has but POSIX does not require.
- **No `[target.'cfg(…)']` form of [`[run.env]`]({{< relref "reference/manifest.md#runenv" >}}) or [`[bundle]`]({{< relref "reference/manifest.md#bundle" >}}).**
- **The licenses of bundled libraries are not checked.** Shipping a library such as Qt (LGPL) carries obligations that fracht does not check.

## Manifest

- **Features only add, one set per package per build.** [Features]({{< relref "reference/manifest.md#features" >}}) cannot exclude each other, and a package cannot be built with two sets of features in one program. There are no weak dependency features (`dep?/feature`), no implicit features named after optional dependencies, no `required-features` for programs, and `--features` names features of the package you build only, not `<dependency>/<feature>`.
- **Dependencies cannot be conditional.** `[target.'cfg(…)']` tables change `[build]`, `[exports]` and `[system-dependencies]`, not `[dependencies]` or `[dev-dependencies]`. A dependency is resolved, locked and built on every system.
- **System dependencies cannot be optional or for tests only.** There is no `optional = true` and no `[dev-system-dependencies]`; use a `[target.'cfg(feature = "…")'.system-dependencies]` table.
- **Only the root package's `[conan]` counts.** A `[conan]` table in a dependency is not used; a path dependency's gets a note. The root's conanfile has to require what the dependencies list under `[system-dependencies]`.
- **`[conan]` reruns Conan when the conanfile, the profile or `conan.lock` changes, not when Conan does.** After upgrading Conan, changing its remotes or removing packages from its cache, run `fracht clean`. A profile that `include()`s another is not followed, and the profile of the build machine (`-pr:b`) is not watched.
- **`--target` does not change what Conan installs.** The Conan profile decides the architecture; for a cross build, name a profile for the target in `[conan]`.
- **Conan 1 with a `conanfile.py` that has `layout()`:** Conan 1 writes the files of `VirtualRunEnv` and `VirtualBuildEnv` into the package's source tree, where fracht does not look (Conan 1.66.0 with `basic_layout` wrote `conanrun.sh` into `build-release/conan/` of the package); the variables recipes set with `env_info` still arrive, those set with `runenv_info` and `buildenv_info`, and the programs of `tool_requires`, do not.
- **Only the tools of `[[generate]]` steps get Conan's build environment.** Compilers, the linker and the CMake build of a dependency get neither of Conan's environments: a CMake project that needs a program of `[tool_requires]` must be told its path, such as through its recipe.
- **A shell variable that Conan's run environment sets has Conan's value.** As after `source conanrun.sh`, the shell cannot override a variable that Conan's scripts set; `[run.env]` can be overridden by the shell. To give a program another value, set it under `[run.env]` of a package and unset it in the shell, or start the program yourself.
- **CMake projects get search paths, not flags.** The flags of system dependencies do not reach a CMake project's own compile lines; see [Recipes]({{< relref "reference/recipes.md#system-dependencies" >}}).
- **A member that another member builds otherwise is built twice.** In a [workspace]({{< relref "reference/workspaces.md#members-that-use-each-other" >}}), a member that another member uses with other features or a higher `cxx-std`, or in a build with a shared library that its own build lacks, is built once more for that member, in `build/<profile>/<member>/as-<hash>/`; a shared member is then two files, and each program loads the one built for it. Building a member with `--features` puts that build in the member's own directory, so the next build that wants the default features compiles it again.
- **A build of one member may download the dev-dependencies of a member it uses**, to know how that member is built on its own.
- **Features are not unified across members.** A workspace is resolved as one, and the members a command selects are built together, under one `-j`, but each member is built with the features it asks for: a dependency that two members use with different features is built once for each set.
- **Workspaces cannot nest, and only `version`, `license`, `cxx-std` and `c-std` can be taken from `[workspace.package]`.** A path dependency is not a member unless `members` names it.
- **No examples, benchmarks or build scripts.** A package has programs (`src/main.cpp`, `src/bin/`, `[[bin]]`) and test programs (`tests/`, `[[test]]`), nothing else.
- **No dependencies per program.** Every program links the whole library and all `[dependencies]`; every test program also all `[dev-dependencies]`.
- **No `configure_file`.** fracht fills in no template of its own: a package learns its name, version and directory only through the [placeholders]({{< relref "reference/manifest.md#placeholders" >}}) in its defines and flags.
- **Generated headers are private.** The headers a [`[[generate]]`]({{< relref "reference/manifest.md#generate" >}}) step writes are on the include path of its own package only. A package cannot export them to the packages that use it.
- **`[[generate]]` steps do not feed each other.** A step reads files of the package, not the outputs of another step, and steps run in no order among themselves.
- **No conditional `[[generate]]`.** A step cannot be limited to a system or a feature with `cfg(…)`; it runs on every system the package is built on.
- **One version of a package for tools and programs alike.** A package that is a [build-dependency]({{< relref "reference/manifest.md#build-dependencies" >}}) of one package and a dependency of another, or the dependency of a tool and of the program, is resolved to one version for the whole build. Two tools that need versions of a package that do not fit together are a conflict, as two libraries are.
- **No setting for the compiler of tools in a cross build.** With `--target`, the programs of build-dependencies are built with the compiler that fracht finds in `PATH` without `--target`. `CXX`, `CC` and `AR` name the target's compiler, and no other variable or setting names the one of the machine that builds.
- **A tool does not get `[run.env]`.** The programs of build-dependencies run with the environment of every tool of a step; the `[run.env]` of their package does not apply.
- **A package cannot run its own programs in its steps.** Its steps run before it is compiled; move the tool into a package of its own and name it under `[build-dependencies]`. A program of a package under `[dependencies]` only is no tool either.
- **A build-dependency is built with features of its own.** It is built once per build with the features that every package naming it under `[build-dependencies]` asks for, apart from the build of the same package under `[dependencies]`, whose features are not shared with it. `fracht tree` shows no features for a package that only a tool uses.
- **A tool that only the tests need is built by `fracht test` only.** The build-dependencies of `[dev-dependencies]` are built when the tests are.
- **With `--target`, a member of the workspace that is a tool is built apart from its own build**, in `build/<profile>/<member>/as-<hash>/`, as for the machine that builds and not for the target.
- **fracht knows only the files a step is told about.** A tool that reads more files, such as the `.proto` files that another one imports or the files a `.qrc` names, does not run again when they change unless `for-each` or `inputs` lists them. fracht reads no dependency file that a tool writes.
- **`moc`, `uic` and `rcc` are not set up for you.** Each needs a `[[generate]]` table. All three ran with a shared `qt/5.15.14` and `qt/6.7.3` from Conan 1.66.0 and a shared `qt/6.12.1` from Conan 2.36.0; see [Shipping a program]({{< relref "guide/shipping.md#a-qt-program-and-its-plugins" >}}).
- **Qt from ConanCenter was run on x86_64 Linux with GCC 11 and 13 only.** ConanCenter's Conan 1 binaries of Qt are for x86_64 Linux, and its Conan 1 recipes are not updated, so a conanfile has to name the versions, for `qt/5.15.14` two recipe revisions as well, that the published binary was built with; otherwise Conan says `Missing prebuilt package`. No Qt was built from source, and macOS, Windows and arm64 were not run. Qt 5 from Conan 1 sets no `QT_PLUGIN_PATH`, so its plugins reach a bundle through `[imports]` of the `conanfile.txt`, not `${env:QT_PLUGIN_PATH}`.
- **A static Qt needs its platform plugin linked by hand.** `qt/5.15.14` with `shared=False` built and ran under Xvfb with the xcb plugin, through `qtQXcbIntegrationPlugin` under `[system-dependencies]` and `Q_IMPORT_PLUGIN`; the offscreen plugin of a static Qt has no `.pc` file and was not made to link.
- **The tests of a test program share one process.** fracht runs each test program once; googletest runs its tests one after the other in that process.
- **Tests cannot find a built program.** fracht tells a test program nothing about where the package's programs are. A test that runs one has to know the path `build/<profile>/bin/<name>` itself.
- **No C++20 modules.** Only `.c`, `.cc`, `.cpp`, `.cxx`, `.c++`, `.C` and `.CPP` files are compiled.
- **Conditions know four systems and four processors.** `os` is Linux, macOS, Windows or FreeBSD, `arch` is x86, x86_64, ARM or AArch64. On any other target only negations such as `not(windows)` hold.
- **Flags are not translated.** `flags` and `link-flags` reach the compiler as written. fracht does not check whether the compiler accepts them.
- **No `[patch]` or override** for the requirements of a dependency. If a dependency asks for a version that does not fit, use another version of it, a path dependency of your own, or a recipe.

## Dependencies and recipes

- **One version per package.** Conflicts are errors.
- **No shared builds between packages.** Every package compiles its dependencies, including googletest, in its own `build/`; only the members of one [workspace]({{< relref "reference/workspaces.md" >}}) share theirs. Only downloads and unpacked sources are shared beyond that.
- **Recipes take `.tar.gz` sources only** and have no patches. The same holds for `url` dependencies: only `.tar.gz`. A `.tar.bz2`, `.tar.xz`, `.tar.zst`, `.zip` or plain `.tar` is reported by its format.
- **Archives are unpacked in memory.** A package archive from a registry may unpack to 512 MiB and hold 100000 entries, directories and links included. The upstream archive of a recipe and the archive of a `url` dependency, both pinned by `sha256`, may unpack to 4 GiB, 1 GiB with the 32-bit (i686) binary, and hold 1000000 entries. fracht holds the download and its unpacked files in memory at once; where memory runs out first, unpacking stops with an error that says so.
- **Small files have a size limit.** fracht reads a manifest of up to 1 MiB, `Fracht.lock` up to 16 MiB, `config.toml` and `credentials.toml` up to 1 MiB, a `.pc` file up to 256 KiB, Conan's scripts up to 4 MiB, and the files of its own build state in `build/` up to 64 MiB. A value of a `.pc` file may be 64 KiB long once its variables are expanded. Each of them must be a regular file, or a symbolic link to one: a link to a device, such as `/dev/zero`, is an error, also in [`fracht lsp`]({{< relref "commands/fracht-lsp.md" >}}).
- **No git submodules.** fracht exports the tree with `git archive`, which leaves them out.
- **CMake recipes name their libraries.** `exports.libs` must match what the project installs. fracht does not discover them. CMake builds run one at a time.
- **One real CMake library** (fmt 10.2.1) has been built through a recipe.
- **A published package may depend only on registry packages.**

- **Building a dependency runs its code.** A package that CMake builds runs its `CMakeLists.txt` with your permissions while fracht builds it, and the code of every dependency runs in your programs and tests. fracht does not sandbox or review it; see [What a dependency can run]({{< relref "guide/dependencies.md#what-a-dependency-can-run" >}}).

## Registries

- **No signing** of packages or index files. Integrity rests on the SHA-256 checksums in the index and in `Fracht.lock`.
- **`fracht publish` does not build or test** the package. It packs it and checks the manifest.
- **Direct-storage publishing narrows, but does not close,** the window in which two simultaneous publishes or yanks of one package lose an index line, on hosts that ignore conditional writes. See [several publishers]({{< relref "reference/registry-hosting.md#several-publishers" >}}).
- **The registry server speaks plain HTTP with bearer tokens only.** It has no accounts and no per-package permissions: every token can publish and yank everything.
- **GitHub hosting is not tested** against a real installation; Artifactory OSS and Gitea are, in one version each. See [Registry hosting]({{< relref "reference/registry-hosting.md" >}}).
- **`ca-bundle` replaces** the built-in root certificates. It does not add to them.
- **Credentials go only to the origin of the registry's `index`,** and only if you named that origin in `credentials.toml`, `FRACHT_REGISTRY_<NAME>_INDEX` or your own `config.toml`. Archives that need credentials must be on that origin, and a mirror of a private registry must be configured as its `index`.

## Commands

- **JSON from few commands.** [`fracht metadata`]({{< relref "commands/fracht-metadata.md" >}}) prints the package as JSON, and `build`, `test --no-run`, `tidy` and `compdb` print their messages as JSON with `--message-format json`; see [JSON messages]({{< relref "reference/message-format.md" >}}). The messages of other commands are for people. `build/compile_commands.json` and `fracht package --index-line` are the other machine-readable outputs.
- **Compiler messages are read from text.** fracht reads GCC's and Clang's `file:line:column: severity: message` form; it does not ask compilers for JSON or SARIF, which the old compilers fracht supports do not offer. There are no machine-applicable fixes.
- **The cache is cleaned all at once.** `~/.fracht` holds downloaded archives, index copies, unpacked sources and git clones, and it grows. It holds no build output. [`fracht cache clean`]({{< relref "commands/fracht-cache.md" >}}) removes all of them; no command removes only what is old or unused.
- **Ctrl-C during `fracht test` with several test programs ends fracht at once.** The test program that is running gets the signal as well and may still be shutting down when the shell is back, and fracht reports nothing. With one test program, chosen with `--test <name>` or because the package has only one, and with `fracht run`, the program takes the place of fracht and this does not happen.
- **No `search`, `login` or `install`.** Edit `config.toml` and `credentials.toml`, or set an environment variable.
- **`description`, `license` and `upstream-version`** in `[package]` are read, and no command uses them yet.
