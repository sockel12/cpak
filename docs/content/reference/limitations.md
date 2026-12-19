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
- **No examples, benchmarks or build scripts.** A package has programs (`src/main.cpp`, `src/bin/`, `[[bin]]`) and test programs (`tests/`, `[[test]]`), nothing else.
- **No dependencies per program.** Every program links the whole library and all `[dependencies]`; every test program also all `[dev-dependencies]`.
- **Tests cannot find a built program.** fracht tells a test program nothing about where the package's programs are. A test that runs one has to know the path `build/<profile>/bin/<name>` itself.
- **No C++20 modules.** Only `.c`, `.cc`, `.cpp` and `.cxx` files are compiled.
- **No platform-specific settings.** `[build]` and `[exports]` apply on every system. A library that needs `-framework Cocoa` on macOS only cannot say so.
- **Flags are not translated.** `flags` and `link-flags` reach the compiler as written. fracht does not check whether the compiler accepts them.
- **No `[patch]` or override** for the requirements of a dependency. If a dependency asks for a version that does not fit, use another version of it, a path dependency of your own, or a recipe.

## Dependencies and recipes

- **One version per package.** Conflicts are errors.
- **No shared builds.** Every package compiles its dependencies, including googletest, in its own `build/`. Only downloads and unpacked sources are shared.
- **Recipes take `.tar.gz` sources only** and have no patches. The same holds for `url` dependencies: only `.tar.gz`.
- **No git submodules.** fracht exports the tree with `git archive`, which leaves them out.
- **CMake recipes name their libraries.** `exports.libs` must match what the project installs. fracht does not discover them. CMake builds run one at a time.
- **In a CMake build, an exported flag cannot contain a space.** fracht joins `exports.flags` and `exports.link-flags` with spaces into the toolchain file. See [Recipes]({{< relref "reference/recipes.md" >}}).
- **One real CMake library** (fmt 10.2.1) has been built through a recipe.
- **A published package may depend only on registry packages.**

## Registries

- **No signing** of packages or index files. Integrity rests on the SHA-256 checksums in the index and in `Fracht.lock`.
- **`fracht publish` does not build or test** the package. It packs it and checks the manifest.
- **Direct-storage publishing is unprotected** against two simultaneous publishes of one package. The last write of the index file wins.
- **The registry server speaks plain HTTP with bearer tokens only.** It has no accounts and no per-package permissions: every token can publish and yank everything.
- **Artifactory, Gitea and GitHub hosting are not tested** against real installations. See [Registry hosting]({{< relref "reference/registry-hosting.md" >}}).
- **`ca-bundle` replaces** the built-in root certificates. It does not add to them.
- **Credentials go only to the origin of the registry's `index`.** Archives that need credentials must be on that origin.

## Commands

- **No JSON output.** Messages are for people. `build/compile_commands.json` and `fracht package --index-line` are the machine-readable outputs.
- **The cache is cleaned all at once.** `~/.fracht` holds downloaded archives, index copies, unpacked sources and git clones, and it grows. It holds no build output. [`fracht cache clean`]({{< relref "commands/fracht-cache.md" >}}) removes all of them; no command removes only what is old or unused.
- **No `search`, `login` or `install`.** Edit `config.toml` and `credentials.toml`, or set an environment variable.
- **`description`, `license` and `upstream-version`** in `[package]` are read, and no command uses them yet.
