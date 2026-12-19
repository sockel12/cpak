---
title: xtask commands
weight: 30
---
Developer commands, run as `cargo xtask <command>`.

| Command | What it does | Needs |
|---|---|---|
| `ci` | `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo xtask third-party --check`, and `cargo deny check` if `cargo-deny` is installed | Rust |
| `dist` | Static `i686-unknown-linux-musl` and `x86_64-unknown-linux-musl` binaries in `target/dist/<target>/`: `cpak`, `cpak-registry`, helper programs, test executables in `tests/`, and the three licence files, which have to go along with the binaries. Refuses to start if `LICENSE_THIRD_PARTY.txt` is out of date. Checks that each `cpak` is a static ELF executable of the right machine type. | Docker |
| `centos6` | Two steps. First, `cpak self-test` and the test executables, with the i686 binaries, in an `i386/centos:6` container. Then it builds the image `cpak-centos6-gcc` from `docker/centos6-gcc.Dockerfile` (CentOS 6 i386 with GCC 4.4.7 from the CentOS vault; the first build needs network access) and runs there `cpak new`, `cpak test` and `cpak run` for a default project (C++98 is chosen automatically), and `cpak test` for a project created with `--cxx-std 11` and `googletest = "~1.8"` | Docker, `dist` |
| `kernel-smoke` | Boots the CentOS 6.10 kernel (2.6.32) in QEMU with the i686 binaries as its whole userland and runs the same checks. The kernel image is downloaded once from `vault.centos.org` and checked against a pinned SHA-256. Time limit 10 minutes. | Docker or `qemu-system-i386`, `dist` |
| `vendor-googletest <version>` | Rebuilds an embedded googletest archive from the upstream release and adds it to the built-in packages | Network |
| `third-party` | Rewrites `LICENSE_THIRD_PARTY.txt`: the list of the software inside `cpak` and `cpak-registry` (linked crates, embedded googletest, musl, the Rust standard library) with the licence texts. Run it after changing dependencies; `--check` only compares, and `ci` runs that | Rust |

CentOS 6 with kernel 2.6.32 is the oldest supported host, and Rust does not
officially support kernels below 3.2. A container shares the host's kernel, so
`centos6` checks the old userland and only `kernel-smoke` checks the kernel.
Run both after changing anything that touches the operating system, and add a
check to `cpak self-test` (`crates/cpak-ops/src/selftest/`) when cpak starts
using a new OS facility.

## CI and releases

The workflows in `.github/workflows/` call the same commands as above.

| Workflow | When | What |
|---|---|---|
| `ci.yml` | push to `main`, every pull request | `cargo xtask ci` on Linux and macOS, `cargo xtask dist`, the documentation build. For pull requests to `main` also `centos6` and `kernel-smoke` |
| `docs.yml` | push to `main` that changes `docs/` | Publishes the documentation to GitHub Pages |
| `audit.yml` | weekly | `cargo deny check advisories` |
| `release.yml` | a tag `v<version>` | All checks, then archives for Linux (i686, x86_64) and macOS (Apple silicon, Intel) with checksums, as a draft release |

To release: set the version in `Cargo.toml`, merge, then tag that commit
`v<version>` and push the tag. The workflow refuses a tag that does not match
the version. Publish the draft by hand once it looks right.

Dependabot proposes updates of crates and actions every week. After a crate
update, run `cargo xtask third-party` on its branch.

## Building this documentation

```
$ hugo --source docs            # writes docs/public/
$ hugo server --source docs     # live preview
```

The site has no theme and needs no network. Internal links use `relref`, so a
broken link fails the build.
