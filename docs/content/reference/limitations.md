---
title: Limitations
weight: 130
summary: What fracht does not do.
---
This page lists what fracht does not do.

## Platforms and toolchains

- **No Windows.** fracht looks for `c++`, `g++` or `clang++` and recognizes only GCC, Clang and Apple Clang. A Visual C++ compiler is rejected.
- **No shared libraries.** Everything is built as static libraries. You cannot produce or consume a `.so` or `.dylib` as a package.
- **No cross compilation.** There is no `--target`. You can point `CXX`, `CC` and `AR` to a cross toolchain, but `fracht run` cannot run the result.
- **macOS release binaries are not notarized.**

## Manifest

- **No features.** There is no `[features]` table, no optional dependency and no platform-specific dependency.
- **No workspaces.** One `Fracht.toml` is one package.
- **One program per package.** `src/main.cpp` makes one executable. There are no other binaries, examples, benchmarks or build scripts.
- **No C++20 modules.** Only `.c`, `.cc`, `.cpp` and `.cxx` files are compiled.
- **No `[patch]` or override** for the requirements of a dependency. If a dependency asks for a version that does not fit, use another version of it, a path dependency of your own, or a recipe.

## Dependencies and recipes

- **One version per package.** Conflicts are errors.
- **No shared builds.** Every package compiles its dependencies, including googletest, in its own `build/`. Only downloads and unpacked sources are shared.
- **Recipes take `.tar.gz` sources only** and have no patches. The same holds for `url` dependencies: only `.tar.gz`.
- **No git submodules.** fracht exports the tree with `git archive`, which leaves them out.
- **CMake recipes name their libraries.** `exports.libs` must match what the project installs. fracht does not discover them. CMake builds run one at a time.
- **One real CMake library** (fmt 10.2.1) has been built through a recipe.
- **A published package may depend only on registry packages.**

## Registries

- **No signing** of packages or index files. Integrity rests on the SHA-256 checksums in the index and in `Fracht.lock`.
- **`fracht publish` does not build or test** the package. It packs it and checks the manifest.
- **Direct-storage publishing narrows, but does not close,** the window in which two simultaneous publishes or yanks of one package lose an index line, on hosts that ignore conditional writes. See [several publishers]({{< relref "reference/registry-hosting.md#several-publishers" >}}).
- **The registry server speaks plain HTTP with bearer tokens only.** It has no accounts and no per-package permissions: every token can publish and yank everything.
- **GitHub hosting is not tested** against a real installation; Artifactory OSS and Gitea are, in one version each. See [Registry hosting]({{< relref "reference/registry-hosting.md" >}}).
- **`ca-bundle` replaces** the built-in root certificates. It does not add to them.
- **Credentials go only to the origin of the registry's `index`.** Archives that need credentials must be on that origin.

## Commands

- **No JSON output.** Messages are for people. `build/compile_commands.json` and `fracht package --index-line` are the machine-readable outputs.
- **The cache is cleaned all at once.** `~/.fracht` holds downloaded archives, index copies, unpacked sources and git clones, and it grows. It holds no build output. [`fracht cache clean`]({{< relref "commands/fracht-cache.md" >}}) removes all of them; no command removes only what is old or unused.
- **No `search`, `login` or `install`.** Edit `config.toml` and `credentials.toml`, or set an environment variable.
- **`description`, `license` and `upstream-version`** in `[package]` are read, and no command uses them yet.
