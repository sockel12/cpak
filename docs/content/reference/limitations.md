---
title: Limitations
weight: 50
---
What cpak does not do. Each item was checked against the code.

## Platforms and toolchains

- **Windows and MSVC.** cpak finds `c++`, `g++` or `clang++` and recognises
  only GCC, Clang and Apple Clang. A Visual C++ compiler is "not a C++
  compiler" to it. Nothing was built or tested for Windows.
- **Shared libraries.** Everything is built as static libraries
  (`ar rcs`) and linked into the executable. CMake builds get
  `BUILD_SHARED_LIBS=OFF`. There is no way to produce or consume a
  `.so` or `.dylib` as a package.
- **Cross compilation.** There is no `--target`. Pointing `CXX`, `CC` and
  `AR` to a cross toolchain is the only way, and the built program cannot be
  run by `cpak run`.

## Manifest

- **No features.** There is no `[features]` table, no optional dependency
  and no platform-specific dependency.
- **No workspaces.** One `Cpak.toml` is one package; there is no table that
  groups packages.
- **One program per package.** `src/main.cpp` makes one executable; there are
  no other binaries, examples or benchmarks, and no build scripts.
- **C++20 modules** are not supported. Only `.c`, `.cc`, `.cpp` and `.cxx`
  files are compiled.
- **No `[patch]` or override** of the requirements of a transitive
  dependency. If a dependency asks for a version that does not fit, the only
  ways out are another version of that dependency, a path dependency of
  your own, or a recipe.

## Dependencies and recipes

- **One version per package**, by design (C++ cannot link two). Conflicts are
  errors.
- **No patches for recipes.** A recipe cannot change upstream code.
- **Only `.tar.gz`** archives, for `[source]` and for `url` dependencies.
  Zip, `.tar.xz` and `.tar.bz2` are not read.
- **Git submodules** are not fetched (cpak exports the tree with `git
  archive`, which leaves them out).
- **The library names** in `exports.libs` of a CMake recipe must match what
  the project installs; cpak does not find them by itself. Targets of the
  upstream CMake project may be named differently from `<name>::<name>`.
- **CMake recipes were tried on one real library**, by hand: fmt 10.2.1 with
  CMake 3.31.6 and g++ 14.2 in a Debian 13 container (see
  [Recipes and CMake]({{< relref "guide/recipes.md" >}})).
- **CMake builds run one at a time**, and CMake itself is only as new as the
  `cmake` on the machine.
- **A published package may depend only on registry packages.**

## Registries and publishing

- **No signing** of packages or index files. Integrity rests on SHA-256
  checksums from the index and in `Cpak.lock`; a registry you trust can
  still serve anything it likes under a new version.
- **Publishing does not build or test the package.** `cpak publish` only
  packs it and checks the manifest rules.
- **Direct-storage publishing has no protection against two simultaneous
  publishes** of the same package: the last writer of the index file wins.
- **The registry server accepts bearer tokens only**, speaks plain HTTP, and
  has no user accounts or per-package permissions: every token may publish
  and yank everything.
- **Artifactory, Gitea and GitHub** as hosts were not tested against real
  installations ([Hosting a registry]({{< relref "registries/hosting.md" >}})).
- **`ca-bundle` replaces the built-in root certificates**; it does not add
  to them.
- **Credentials go only to the origin of the registry's `index`.** Archives
  that need credentials must be on that origin; a `dl` on another origin is
  requested without them.

## Commands and caches

- **No JSON output.** Messages are for people; the only machine-readable
  output is `build/compile_commands.json`, and `cpak package --index-line`.
- **No cache clean-up command.** `~/.cpak` grows; delete what you do not
  want, or all of it.
- **No `cpak search`, `login` or `install`.** Registries are configured by
  editing `config.toml`, tokens by editing `credentials.toml` or setting an
  environment variable.
- `description`, `license` and `upstream-version` in `[package]` are read but
  nothing uses them yet.
