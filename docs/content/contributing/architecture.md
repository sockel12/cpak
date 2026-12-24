---
title: Architecture
weight: 15
summary: The crates, the stages of a command, where each concept lives, and how to add to it.
---
This page is for someone who changes fracht for the first time. It says where things are; [Repository]({{< relref "contributing/repository.md" >}}) has the rules, the build plan and how to add a compiler family, and the pages of the reference say what the files and commands mean. Paths below are relative to the repository root, and the module docs at the top of each file say more than this page does.

## The crates

| Crate | Holds |
|---|---|
| `crates/fracht-core` | Data in, data out: the manifest, the resolver, the build plan, the compiler families, the formats of the lockfile, the index and `fracht metadata`, the planning of bundles, the choice of the program that `run` and `test` start, the placement of dependencies in `build/`, which libraries of a build are shared (`build_libraries.rs`), what is handed to CMake (`cmake.rs`), project templates (`template.rs`) and what changed between two lockfiles (`lock_changes.rs`). It reads no file, starts no process and opens no socket. |
| `crates/fracht-ops` | Everything that touches the machine: files, HTTP, git, finding and asking the compiler, running a plan, the registry client, Conan, reading what a program loads, the run environment of a graph, finding CMake. |
| `crates/fracht` | The binary: command-line arguments, output, and the wiring of the other two. Most commands share four files: `scope.rs` (the packages a command acts on), `graphs.rs` (loading their graphs), `toolchains.rs` (the compilers) and `build_session.rs` (placing, planning and executing the builds). Its own errors are `error.rs`: `CliError`, and `crate::Error` and `crate::Result` for what a command returns. |
| `crates/fracht-lsp` | The language server behind `fracht lsp`. It uses the parser of `fracht build`, so editor and command line report the same problems. |
| `crates/fracht-registry` | The registry server, a library and a program of its own. |
| `crates/fracht-testkit` | Sandboxed projects, fake compilers and tools, a registry builder. See [Testing]({{< relref "contributing/testing.md" >}}). |
| `xtask` | Developer commands, `cargo xtask <command>`. See [xtask]({{< relref "contributing/xtask.md" >}}). |

Dependencies point inward. `fracht` uses `fracht-ops` and `fracht-core`; `fracht-ops` uses `fracht-core`; `fracht-core` uses neither. So a decision that needs no file or process is a function in core with a unit test, and `fracht-ops` supplies what it needs to know about the machine as plain values, or through a small trait such as `Machine` in `crates/fracht-core/src/pkg_config/resolve.rs`, which `crates/fracht-ops/src/pkg_config.rs` implements with the real file system.

## What a command does

`fracht build` is the longest path; the other commands use a part of it. In the binary, `run` in `crates/fracht/src/main.rs` matches the subcommand, the function in `crates/fracht/src/commands/` takes the arguments of its command, and the stages below are done by `scope.rs`, `graphs.rs`, `toolchains.rs` and `build_session.rs` in `crates/fracht/src/` for the commands that build.

1. **Load the manifest and the workspace.** `Scope::find` in `crates/fracht/src/scope.rs` decides which package or members a command acts on, with `crates/fracht-ops/src/workspace.rs` (finding the top manifest and the members) and `crates/fracht-core/src/workspace.rs` (the `[workspace]` table and what members inherit). `crates/fracht-ops/src/package.rs` reads a package from disk; `Manifest::parse` in `crates/fracht-core/src/manifest/` turns the text into values.
2. **Resolve.** `crates/fracht-core/src/resolve/` picks one version per package with pubgrub, from what the registries offer; `crates/fracht-core/src/activate.rs` decides which packages are reached and with which features, in a workspace with the union over all members (`unified`). `crates/fracht-core/src/lockfile.rs` is `Fracht.lock`.
3. **Fetch.** `load_graphs` in `crates/fracht/src/graphs.rs` opens the session and calls `crates/fracht-ops/src/graph.rs` (`load`, `load_workspace`), which drives resolving, the lockfile and making the sources available: `registry.rs` and `http.rs` for registries, `git.rs` for git dependencies, `store.rs` for unpacked sources below the home directory, `vendor.rs` for `vendor/`, `builtin.rs` for the packages inside the executable.
4. **Detect the toolchain.** `crates/fracht/src/toolchains.rs` finds the compilers once for all graphs of a command, with `detect` in `crates/fracht-ops/src/detect.rs`, which asks them what they are, and adds the C++ dialects and C standards that the manifests need; the result is a `Toolchain` (`crates/fracht-core/src/toolchain.rs`). `crates/fracht-ops/src/cmake.rs` finds CMake for a graph that has a package built with it. System dependencies are read from `.pc` files by `crates/fracht-core/src/pkg_config/`, and `[conan]` is installed by `crates/fracht-ops/src/conan.rs` first.
5. **Plan.** `BuildSession::plan` in `build_session.rs` calls `fracht_core::plan::plan` (`crates/fracht-core/src/plan/`), which makes a `BuildPlan` of actions for one package and its dependencies, asking the `CompilerFamily` of the toolchain (`crates/fracht-core/src/compiler/`) for every program and argument. `crates/fracht-core/src/placement.rs`, which `build_session.rs` calls, decides in which directory of `build/` a dependency that can change is built, `crates/fracht-core/src/tool_packages.rs` which packages are built as tools for `[[generate]]` steps.
6. **Combine.** The plans of the members of a workspace and of the tools are joined into one graph of actions by `crates/fracht-core/src/combine.rs`, so that the whole command runs under one limit of jobs; two plans that hold the same action must agree on it.
7. **Execute.** `crates/fracht-ops/src/execute.rs` runs the actions that are out of date, several at a time. `crates/fracht-ops/src/fingerprint.rs` decides whether an output is still valid; `crates/fracht-ops/src/generate.rs` finds the programs of `[[generate]]` steps.

`fracht build --dry-run -v` and `compile_commands.json` (`crates/fracht-core/src/compdb.rs`) show the plan without stage 7.

## Where the concepts live

| Concept | Where |
|---|---|
| Manifest tables and keys | `crates/fracht-core/src/manifest/`: `mod.rs` has `Manifest` and its top-level tables, `tables.rs` `[build]`, `[exports]` and `[[bin]]`, `profile.rs` `[profile]`, `conditional.rs` `[target.'cfg()']`, `dependency.rs` the forms of a dependency, `check.rs` the rules that need several keys. Other tables have a module of their own: `feature.rs`, `generate.rs`, `libraries.rs`, `conan.rs`, `run_env.rs`, `bundle.rs`, `cmake.rs`. |
| Placeholders (`${…}`) | `crates/fracht-core/src/scan.rs` splits a text into literal text and placeholders and knows no meaning. `placeholder.rs` gives `defines`, `flags` and `link-flags` their `${name}`, `${version}` and `${package-dir}`; `generate.rs` the placeholders of `[[generate]]`, among them `${bin:…}` and `${pkg-config:…}`; `run_env.rs` `${package-dir}` under `[run.env]` and `${bundle-dir}` under `[bundle.env]`. `${env:…}` at the start of `from` in `[[bundle.copy]]` is read by `bundle.rs` itself, not by `scan.rs`: it refuses any `${` elsewhere in the text, also after a `$$` and when unclosed, which the scanner would read as text or as a different fault. |
| The dependency graph | Resolving is `crates/fracht-core/src/resolve/`; loading it with sources on disk is `Graph` in `crates/fracht-ops/src/graph.rs`; `Unit` in `crates/fracht-core/src/plan/mod.rs` is what the planner gets of each package. |
| Tool packages | Build-dependencies whose programs `[[generate]]` steps run: `crates/fracht-core/src/tool_packages.rs`, built as roots of their own and joined by `combine.rs`. The finding of other tools, such as clang-format, is `crates/fracht-ops/src/tools.rs` and `crates/fracht-core/src/tools.rs`. |
| Placement in `build/` | `crates/fracht-core/src/placement.rs` and `crates/fracht-core/src/layout.rs`; the directories are described in [Build output]({{< relref "reference/build-output.md" >}}). |
| Fingerprints | `crates/fracht-ops/src/fingerprint.rs`: the command and the state of every input when an output was made. The environment variables that change what a build produces are `crates/fracht-core/src/environment.rs`. |
| Bundle | `crates/fracht-core/src/bundle.rs` (what `[[bundle.copy]]` names, the wording of the notes, and the parts both systems share), `elf.rs` for Linux and `macho.rs` for macOS (what a program loads, read from the bytes, without `ldd`, `otool` or the loader), `crates/fracht-ops/src/bundle.rs` (walking the libraries of the programs, copying, writing the directory and the start scripts), `crates/fracht/src/commands/bundle.rs`. On macOS the copies are also rewritten to load each other, with `install_name_tool`, and signed anew with `codesign` (found by `detect.rs`), since a changed file has lost its signature. A framework is found by `macho.rs` like a library (`framework_binary` splits its path), copied by `Contents::framework` in the ops crate into `Frameworks/`, and signed as a directory. |
| Conan | `crates/fracht-core/src/conan.rs` has one `Dialect` per major version of Conan; `crates/fracht-ops/src/conan.rs` runs it and reads the environments it wrote. |
| Reading pkg-config | `crates/fracht-core/src/pkg_config/`: `file.rs` the `.pc` syntax, `search.rs` where to look, `resolve.rs` the choice of modules. fracht does not run the `pkg-config` program. |
| Registry client | `crates/fracht-ops/src/registry.rs` and `http.rs`; the formats are `crates/fracht-core/src/index.rs` and `archive.rs`; the protocol is in [Registry protocol]({{< relref "reference/registry-protocol.md" >}}). |
| Registry server | `crates/fracht-registry/`: `route.rs` maps a request to parsed values, `storage.rs` is its files, `upload.rs` a publish. |
| Language server | `crates/fracht-lsp/`: `schema.rs` describes the tables and keys for completion and hover, and its tests hold it to what the parser accepts; `place.rs` finds where in the text an error belongs. It is in 64-bit builds only. |
| Run environment | `crates/fracht-core/src/run_env.rs` holds the declarations of `[run.env]` and `[bundle.env]` and how those of a graph come together; `crates/fracht-ops/src/run_env.rs` computes the variables for `run`, `test`, `bundle` and `metadata` in one place. |
| Settings, home directory | `crates/fracht-core/src/settings.rs`, `crates/fracht-ops/src/session.rs`, `home.rs`. |

## Formats that are versioned

| Format | How | Where |
|---|---|---|
| `Fracht.lock` | The `version` key at the top, now 1. A file with another version is refused with a message that says to upgrade fracht. | `crates/fracht-core/src/lockfile.rs` |
| Index lines | The key `v` in each line, left out for the first format. The newest this fracht reads is `FORMAT`; a line of a newer one is left out, as if that version were not published, before anything else of it is read. | `crates/fracht-core/src/index.rs` |
| `fracht metadata` | The key `format` of the JSON, now 1. | `crates/fracht-core/src/metadata.rs` |

Below 1.0.0 nothing needs to stay compatible, but a format that other programs read, or that a registry stores, is changed with its number. The manifest `Fracht.toml` has no version today; it will get an `edition` key before 1.0.0, and nothing reads one yet.

## How to add

Each recipe lists the files to touch; the compiler and the tests point out the rest. Unit tests go in the module, an end-to-end test in `crates/fracht/tests/`.

### A manifest table or key

1. Add the field to the table's struct in `crates/fracht-core/src/manifest/` (or the module of its own). Every table has `deny_unknown_fields`, so a key that is not listed is refused.
2. Give the value a type that can only be built by parsing (`TryFrom<String>` with a `thiserror` error), not a bare `String`. A rule that involves several keys goes into `manifest/check.rs`.
3. If the key may differ by platform, add it to `conditional.rs`.
4. Use it in the planner (`crates/fracht-core/src/plan/`) or in ops. If an editor needs it, add it to `fracht metadata` in `metadata.rs`, and bump its `format` only if what existing readers see changes.
5. Describe it for completion and hover in `crates/fracht-lsp/src/schema.rs`; its tests fail if the description and the parser differ.
6. Document it in `docs/content/reference/manifest.md` (or the page of its topic).

### A placeholder

1. For `defines`, `flags` and `link-flags`, add a `Fact` and an entry of `FACTS` in `placeholder.rs`, and what it stands for in `Facts` and `expand`.
2. For `[[generate]]`, add a `Piece` in `generate.rs`, recognize it in `placeholder()`, say in `Field::known` which fields take it, and give it its value where the step is expanded.
3. For a new place that takes placeholders, call `scan::scan` and decide there what each one means; do not write a second scanner. Its tests in `scan.rs` hold the syntax: `$$` is a `$`, a `$` before anything but `{` or `$` stays, a placeholder ends at the first `}`.
4. Test the accepted and the refused forms, and document it where the table is documented.

### A subcommand

1. Add a variant to `Command` in `crates/fracht/src/main.rs`, with an arguments struct, and an arm in `run`.
2. Write the function in a file of `crates/fracht/src/commands/` and list the module in `commands/mod.rs`. Take what is shared from `scope.rs`, `graphs.rs`, `toolchains.rs` and `build_session.rs`.
3. Put logic that takes data and returns data into `fracht-core`, and what touches the machine into `fracht-ops`; the command only wires them and prints.
4. If it prints diagnostics with `--message-format json`, the lines are `crates/fracht-core/src/message.rs`.
5. Add `docs/content/commands/fracht-<name>.md`, list it in the table of `docs/content/commands/_index.md`, and add an end-to-end test.

### An error message

1. Put the error in the `thiserror` type nearest to the cause, in core or ops, not as a string. An error about the command line itself, such as `-p` or `--workspace`, is a variant of `CliError` in `crates/fracht/src/error.rs`. The message says what failed, why, and what to do.
2. A test pins the text, since people search for it and editors show it.
3. A position comes from the TOML parser for a syntax error (`place_of` in `crates/fracht/src/graphs.rs` turns it into a line and column). For an error found after parsing, `crates/fracht-lsp/src/place.rs` finds the table and key the error names, so the editor can underline it; add its case there.
4. If a user can cause it, the page of the reference that covers the feature says how to fix it.
