---
title: Repository
weight: 10
summary: Layout and design rules.
---
fracht is a Rust workspace. The repository pins the toolchain in `rust-toolchain.toml`; releases are built with it. The oldest Rust that builds fracht is `rust-version` in `Cargo.toml`, and CI checks that it does.

| Path | Role |
|---|---|
| `crates/fracht-core` | Pure logic: manifest, resolver, build plan, index format, settings. No file, network or process access. |
| `crates/fracht-ops` | Everything with side effects: files, HTTP, git, compiler detection, executing a plan, the registry client. |
| `crates/fracht` | The `fracht` binary: argument parsing, output, wiring. Holds the project templates and the end-to-end tests. |
| `crates/fracht-testkit` | Test support. |
| `crates/fracht-registry` | The registry server: a library and the `fracht-registry` program. |
| `xtask` | Developer commands, run as `cargo xtask <command>`. |
| `xtask/guest-init` | The init program of the QEMU guest of `kernel-smoke`. |
| `docs` | This documentation, a Hugo site. |

Dependencies point inward: `fracht` uses `fracht-ops` and `fracht-core`, and `fracht-core` uses neither. Every user-visible name (tool name, `Fracht.toml`, `Fracht.lock`, the `.fracht` extension, `FRACHT_HOME`, `~/.fracht`) is in `crates/fracht-core/src/brand.rs`.

## Rules

- **Logic in `fracht-core`, effects in `fracht-ops`.** A function that takes data and returns data belongs in core and gets a unit test.
- **Parse, don't validate.** Domain values such as package name, version, standard and checksum are types that can only be built by parsing.
- **Commands are data.** Build a program-plus-arguments value. Never concatenate a command line into a string. This is why `fracht build --dry-run` and the compilation database can show exactly what runs.
- **Flags belong to the compiler family.** Only `crates/fracht-core/src/compiler/` spells a compiler or linker flag; see [the build plan](#the-build-plan).
- **Typed errors** with `thiserror` in core and ops. A message says what failed, why, and what to do about it.
- **No panics in product code.** `unwrap`, `expect` and `panic!` are denied by lint outside tests. `unsafe` is forbidden.
- **Deterministic output.** Sort what you list. Put no timestamps into generated files, so archives and the lockfile are reproducible.
- **Comments say what the code cannot:** a reason, a constraint, a workaround.
- **Few dependencies, no C code** beyond `ring`, to keep the i686 musl cross-build working.

A change is done when its logic has unit tests, its behavior has one end-to-end test, and `cargo xtask ci` passes.

## The build plan

`fracht_core::plan` turns the packages, the toolchain and the profile into a `BuildPlan`: actions, each a step such as `Compile` or `Link` with its command, inputs and output. `fracht-ops/src/execute.rs` runs the actions that are out of date; `fracht build --dry-run -v` and `compile_commands.json` show them. The planner has a file per kind of step in `crates/fracht-core/src/plan/`: compiling, archiving and shared libraries, linking programs, CMake builds, `[[generate]]` steps, and the order of flags and defines from profile, exports and the package.

The planner writes no compiler flag itself. It says what it wants in domain values, such as the language of a source, the code generation of the profile, include directories of the package or of its dependencies, or a program linked with a run path, and the compiler family of the toolchain, a `CompilerFamily` in `crates/fracht-core/src/compiler/`, returns the program, its arguments and the file names. `gnu.rs` is the family of GCC, Clang and Apple Clang. Flags from the manifests (`flags`, `link-flags`) and from `.pc` files pass through unchanged.

## Adding a compiler family

1. Add the vendor to `Vendor` in `crates/fracht-core/src/toolchain.rs`, with the way detection recognizes it in `crates/fracht-ops/src/detect.rs`.
2. Write the family as a module of `crates/fracht-core/src/compiler/` that implements `CompilerFamily`, with unit tests of its argument lists as in `gnu.rs`.
3. Give the vendor its arm in `family_of` in `compiler/mod.rs`.
4. Build. Every `match` on `Vendor`, `HeaderReport`, `LinkKind` or `RunPaths` that the new family needs an answer from fails to compile until it has one; that includes how the executor reads a report of the headers a compile used, if the family reports them in another way than a depfile.

The end-to-end tests drive fake GCC and Clang drivers from `fracht-testkit`; a new family needs a fake of its own there before its behavior can be tested end to end.

## Building this documentation

```console
$ hugo --source docs            # writes docs/public/
$ hugo server --source docs     # live preview
$ .github/scripts/check-docs-markdown.sh docs/public
```

The site has no theme and needs no network. Internal links use `relref`, so a broken link fails the build.

Next to every HTML page the build writes the page as Markdown, with the same name and `.md`, and in the root `llms.txt`, which lists them by section, and `llms-full.txt`, which holds them all. The templates are `layouts/partials/markdown/` and the files ending in `.md` and `.txt` in `layouts/`; links in them are absolute, from `publishedURL` in `hugo.toml`. The script checks that every page has its Markdown, that both files list every page, that no shortcode is left and that every link leads to a file of the site. CI runs it.
