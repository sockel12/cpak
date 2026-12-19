---
title: Repository and design rules
weight: 10
---
cpak is a Rust workspace (edition 2024, minimum Rust 1.92; the repository pins
the toolchain in `rust-toolchain.toml`).

| Path | Role |
|---|---|
| `crates/cpak-core` | Pure logic: manifest, resolver, build plan, index format, settings. No file, network or process access. |
| `crates/cpak-ops` | Everything with side effects: files, HTTP, git, compiler detection, executing a plan, the registry client. |
| `crates/cpak` | The `cpak` binary: argument parsing, output, wiring. Holds the project templates and the end-to-end tests. |
| `crates/cpak-testkit` | Test support (below). |
| `crates/cpak-registry` | The registry server: a library and the `cpak-registry` program. |
| `xtask` | Developer commands (`cargo xtask ...`). |
| `xtask/guest-init` | The init program of the QEMU guest of `kernel-smoke`. |
| `docs` | This documentation, a Hugo site. |

Dependencies point inward: `cpak` uses `cpak-ops` and `cpak-core`;
`cpak-core` uses neither. Every user-visible name (tool name, `Cpak.toml`,
`Cpak.lock`, the `.cpak` extension, `CPAK_HOME`, `~/.cpak`) is in
`crates/cpak-core/src/brand.rs`.

## Rules

- **Logic in `cpak-core`, effects in `cpak-ops`.** A function that can take
  data and return data belongs in core and gets a unit test.
- **Parse, don't validate.** Domain values (package name, version, standard,
  checksum) are types that can only be built by parsing.
- **Commands are data.** A program-plus-arguments value, never a command line
  concatenated into a string. That is also why `cpak build --dry-run` and the
  compilation database can show exactly what runs.
- **Typed errors** with `thiserror` in core and ops. A message says what
  failed, why, and what to do about it.
- **No panics in product code.** `unwrap`, `expect` and `panic!` are denied by
  lint outside tests; `unsafe` is forbidden.
- **Deterministic output.** Sort what you list; no timestamps in generated
  files (archives and the lockfile are reproducible).
- **Comments say what the code cannot:** a reason, a constraint, a
  workaround.
- **Few dependencies, no C code** beyond `ring`, to keep the i686 musl
  cross-build working.

A change is done when its logic has unit tests, its behaviour has one
end-to-end test, and `cargo xtask ci` passes.

Run `cargo test -p cpak`, not a single `--test`: only the former rebuilds
the fake tools, which are an example program of the `cpak` crate.
