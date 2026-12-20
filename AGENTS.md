# fracht

fracht is a package manager and build tool for C++ in the style of Cargo, written in Rust. This file is for agents that change fracht itself. To use fracht in a C++ package, read [fracht for agents](https://sockel12.github.io/fracht/getting-started/for-agents.md). [CONTRIBUTING.md](CONTRIBUTING.md) has the details; this file only points into it.

## Crates

- `crates/fracht-core`: pure logic, no file, network or process access.
- `crates/fracht-ops`: everything with side effects.
- `crates/fracht`: the binary: arguments, output, wiring. Uses ops and core.
- `crates/fracht-testkit`: sandboxed projects, fake compilers and tools, registry builder.
- `crates/fracht-registry`: the registry server.
- `xtask`: developer commands, `cargo xtask <command>`.

Dependencies point inward: core uses neither ops nor the binary.

## Must pass

`cargo xtask ci`: `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`, `cargo test --workspace`, `cargo xtask third-party --check`, and `cargo deny check` if installed. Documentation changes also need `hugo --source docs --panicOnWarning --minify` and `.github/scripts/check-docs-markdown.sh docs/public`.

## Rules that are easy to break

- No `unwrap`, `expect`, `panic!`, `todo!` or `dbg!` outside `#[test]` functions, also not in helpers of test files: the lints deny them. `unsafe` is forbidden.
- Errors are typed with `thiserror`. A message says what failed, why and what to do.
- Logic that takes data and returns data goes into `fracht-core`, with a unit test. Domain values are newtypes built by parsing.
- Comments only for what the code cannot say: a reason, a constraint, a workaround.
- Sorted, deterministic output; no timestamps in generated files.
- The binary is one static musl program for CentOS 6 and kernel 2.6.32, 32-bit included: synchronous code, no async runtime, no C code beyond `ring`, no OpenSSL, few new crates. The language server, `fracht lsp`, is in 64-bit builds only, for CentOS 7 and kernel 3.10; `cargo xtask kernel-smoke 3.10` tests that. See CONTRIBUTING.md before touching anything the operating system provides.
- Below 1.0.0 nothing needs backward compatibility.
- A user-visible change updates `docs/`, a Hugo site in the style of Cargo's reference.

## Tests

End-to-end tests are in `crates/fracht/tests/`, built on `fracht-testkit`. The fake compilers and tools are in `crates/fracht-testkit/src/fakecc.rs` and `fakecc/`, built as the example `crates/fracht/examples/fakecc.rs`; run `cargo test -p fracht`, not a single `--test`, so that they are rebuilt.

## Commits and pull requests

Commit messages are `feat: …`, `fix: …`, `test: …`, `docs: …`, `refactor: …`, `ci: …` or `chore: …`, lower case, one step each. Work on a feature branch and open a pull request against `main`; never push to `main`.
