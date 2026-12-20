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
- **Typed errors** with `thiserror` in core and ops. A message says what failed, why, and what to do about it.
- **No panics in product code.** `unwrap`, `expect` and `panic!` are denied by lint outside tests. `unsafe` is forbidden.
- **Deterministic output.** Sort what you list. Put no timestamps into generated files, so archives and the lockfile are reproducible.
- **Comments say what the code cannot:** a reason, a constraint, a workaround.
- **Few dependencies, no C code** beyond `ring`, to keep the i686 musl cross-build working.

A change is done when its logic has unit tests, its behavior has one end-to-end test, and `cargo xtask ci` passes.

## Building this documentation

```console
$ hugo --source docs            # writes docs/public/
$ hugo server --source docs     # live preview
$ .github/scripts/check-docs-markdown.sh docs/public
```

The site has no theme and needs no network. Internal links use `relref`, so a broken link fails the build.

Next to every HTML page the build writes the page as Markdown, with the same name and `.md`, and in the root `llms.txt`, which lists them by section, and `llms-full.txt`, which holds them all. The templates are `layouts/partials/markdown/` and the files ending in `.md` and `.txt` in `layouts/`; links in them are absolute, from `publishedURL` in `hugo.toml`. The script checks that every page has its Markdown, that both files list every page, that no shortcode is left and that every link leads to a file of the site. CI runs it.
