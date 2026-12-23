---
title: xtask and releases
weight: 30
summary: Developer commands, CI workflows and the release process.
---
Developer commands run as `cargo xtask <command>`.

| Command | What it does | Needs |
|---|---|---|
| `ci` | `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo xtask third-party --check`, and `cargo deny check` if `cargo-deny` is installed | Rust |
| `dist` | Static `i686-unknown-linux-musl`, `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` binaries in `target/dist/<target>/`: `fracht`, `fracht-registry`, helper programs, test executables in `tests/`, and the three license files. Refuses to start if `LICENSE_THIRD_PARTY.txt` is out of date. Checks that each `fracht` is a static ELF executable of the right machine type. | Docker |
| `centos6` | Runs `fracht self-test` and the test executables with the i686 binaries in an `i386/centos:6` container. Then builds the image `fracht-centos6-gcc` from `docker/centos6-gcc.Dockerfile` (CentOS 6 i386 with GCC 4.4.7 from the CentOS vault; the first build needs network access) and runs the test executables again there, with `FRACHT_TEST_REQUIRE=cxx,env,sh`, so that the tests of the real compiler run against GCC 4.4.7 and fail rather than skip. Then it runs `fracht new`, `fracht test` and `fracht run` for a default project (C++98 is chosen automatically) and `fracht build --message-format json` on it with an unused variable, and `fracht test` for a project created with `--cxx-std 11` and `googletest = "~1.8"`. | Docker, `dist` |
| `kernel-smoke` | Boots the CentOS 6.10 kernel (2.6.32) in QEMU with the i686 binaries as its whole userland and runs the same checks. Downloads the kernel image once from `vault.centos.org` and checks it against a pinned SHA-256. Time limit: 10 minutes. | Docker or `qemu-system-i386`, `dist` |
| `kernel-smoke 3.10` | The same with the CentOS 7.9 kernel (3.10.0-1160) and the x86_64 binaries, which include the language server and its tests. The floor of `fracht lsp` rests on it. Both print the number of test programs, of tests passed, failed and ignored, and the skip messages, such as those of tests that need `/bin/sh` or `/usr/bin/env`, which the guest does not have. | Docker or `qemu-system-x86_64`, `dist` |
| `gitea` | Starts `gitea/gitea:28.5.0` in a container on a free port of `127.0.0.1`, with SQLite, no volume and no web installer, and creates a user and access tokens with the `gitea admin` command. Then builds `fracht` and follows the Gitea section of [Registry hosting]({{< relref "reference/registry-hosting.md#gitea" >}}) with it: an index repository with `config.json`, publishing by hand with `fracht package --index-line`, `curl` and `git`, a package that depends on another, a second version, an application that fetches, builds, runs and tests against the registry, `--offline`, yanking, a private organization with and without a token, and a `dl` on another origin that gets no token. It checks the error messages of `fracht publish` and `fracht yank`, which cannot write this index. The container is removed at the end, also when a step fails; the work directory is kept then and its path printed. Takes about half a minute once the image is pulled. | Docker, git, curl, a C++ compiler |
| `artifactory` | Starts `releases-docker.jfrog.io/jfrog/artifactory-oss:7.161.26` (images for x86_64 and arm64) in a container on a free port of `127.0.0.1`, with the embedded Derby database, which needs `JF_SHARED_DATABASE_ALLOWNONPOSTGRESQL=true`, and without any license, account or EULA. An empty `generate.token.json` in the bootstrap directory makes Artifactory write an admin token at startup, since the REST API of Artifactory OSS creates neither users nor permissions. The task creates the generic repository by patching the configuration, and access tokens for the user `admin`, the group `readers` and a group without permissions. Then it builds `fracht` and follows the Artifactory section of [Registry hosting]({{< relref "reference/registry-hosting.md#jfrog-artifactory" >}}): `fracht publish` of two versions of a package and of a package that depends on it, with a token and with user and password; an application that fetches, builds, runs and tests with a read-only token, also `--offline`; `fracht yank` and `--undo` through the `X-JFrog-Art-Api` header; a version with `+`; the answers to no credentials, a wrong token, a wrong password, a token without permissions and a read-only token that publishes; a replaced archive that the checksum catches; and a redirect to the Custom Base URL on another origin that gets no credentials. Then the races: which conditions a `PUT` honors (none), 2 and 8 publishes of different versions at once, two publishes of one version with different archives, and a publish at the same moment as a yank, five rounds each. Last, `nginx:1.31.11-alpine` in front terminates TLS with a certificate from an authority made for the run (with openssl from the Artifactory image; no key is kept) and passes the headers JFrog documents: the refusal without the authority, publishing a package of 4 MiB, fetching, building and yanking with `ca-bundle`, `SSL_CERT_FILE`, a certificate for another host name, folder redirects to the https Custom Base URL, and an http index that the proxy redirects to https. The task prints fracht's messages for these refusals. Containers, volume and network are removed at the end, also when a step fails; the work directory is kept then and its path printed. Artifactory needs about 3.5 GiB of memory and a minute or two to start; the whole task takes two to four minutes once the images (1.9 GB for Artifactory) are pulled. | Docker, curl, a C++ compiler |
| `conan --conan1 <conan> --conan2 <conan>` | Runs `[conan]` against real Conan 1 and Conan 2: a local recipe with `conan create`, a package with two libraries from ConanCenter, `fracht run` and `fracht test` with nothing activated, `fracht doctor`, a `conanfile.py` with `layout()`, and `fracht bundle --release`, whose bundle must start from another directory with an empty environment and, on macOS, load its libraries from the bundle (`DYLD_PRINT_LIBRARIES`). A package that ConanCenter has no binary for is built once with `conan install --build=missing`. The task runs on Linux and macOS. The Conan homes are in a temporary directory, or in `--cache <directory>` to keep downloads between runs | Network, a C++ compiler, the two `conan` programs |
| `vendor-googletest <version>` | Rebuilds an embedded googletest archive from the upstream release and adds it to the built-in packages. | Network |
| `third-party` | Rewrites `LICENSE_THIRD_PARTY.txt`: the software inside `fracht` and `fracht-registry` with its license texts. Run it after changing dependencies. `--check` only compares; `ci` runs that. | Rust |

CentOS 6 with kernel 2.6.32 is the oldest supported host, and CentOS 7 with kernel 3.10 the oldest for the language server. A container shares the host's kernel, so `centos6` checks the old userland and only `kernel-smoke` checks the kernel. Run them after changing anything that touches the operating system. When fracht starts to use a new OS facility, add a check to `fracht self-test` in `crates/fracht-ops/src/selftest/`.

## CI

The workflows in `.github/workflows/` call the same commands.

| Workflow | When | What |
|---|---|---|
| `ci.yml` | Push to `main`, every pull request | `cargo xtask ci` on Ubuntu 24.04 and 26.04 (x86_64) and Ubuntu 24.04 on arm64; `cargo xtask dist`; `centos6`, `kernel-smoke` and `kernel-smoke 3.10`; the static arm64 binaries on an arm64 machine; the documentation build and the check of its Markdown; `gitea` and `artifactory`. |
| `macos.yml` | Push to `main`, by hand | `cargo xtask ci` on macOS, and `cargo xtask conan` with real Conan 1 and 2. It is apart from `ci.yml` because macOS runners are often not to be had. Run it by hand for a branch that changes what differs on macOS, with `gh workflow run macos.yml --ref <branch>`, and see that it passed on the commit before a release tag. |
| `docs.yml` | Push to `main` that changes `docs/` | Publishes the documentation to GitHub Pages. |
| `audit.yml` | Weekly | `cargo deny check advisories` |
| `windows.yml` | Push to a branch `windows/**`, by hand | Builds on Windows and runs the `fracht-core` tests, which may fail, and a lab of experiments; nothing in it blocks a merge. |
| `release.yml` | A tag `v<version>` | All checks, then archives for Linux (i686, x86_64, arm64) and macOS (Apple silicon, Intel) with checksums and a build attestation, as a draft release. |

The `conan` job of `macos.yml` does the same on macOS, on the push to `main` and by hand. Both need Python 3.11 or later: the requirement files were compiled for it, and with Python 3.10 `pip install --require-hashes` stops because `pyjwt` then needs `typing_extensions`, which the files lack.

The `conan` job in `ci.yml` runs on every pull request but is not a required check, so that an outage of ConanCenter does not block a merge. It installs Conan 1 and 2 into two virtualenvs from `xtask/conan/conan1/requirements.txt` and `xtask/conan/conan2/requirements.txt`, which `pip-compile --generate-hashes requirements.in` wrote from the `requirements.in` next to each, in a container of `ubuntu-24.04` with its Python 3.12 (every package pinned by hash; Dependabot runs pip-compile on them, so transitive updates stay inside what Conan allows), and caches the Conan homes keyed on `xtask/conan/`. Dependabot updates both files; Conan 1 stays on 1.x. Conan 1 gets the profile `gcc11` because ConanCenter's binaries for it stop at GCC 11; if a new runner image ships a GCC that Conan 2's binaries do not cover, the job fails until ConanCenter does.

Dependabot proposes updates of crates and actions every week, and of the build environment of the static binaries: the base images in `docker/`, pinned by digest, and `cargo-zigbuild` and `ziglang` in `docker/dist-requirements.txt`, pinned by version and hash. The Rust version of that build comes from `rust-toolchain.toml`, not from the image. After a crate update, run `cargo xtask third-party` on its branch. Images that xtask names in its code, such as `i386/centos:6` in `xtask/src/centos6.rs`, are updated by hand. Builds and tests run with `--locked`: after changing a dependency, update `Cargo.lock` with a plain `cargo build` before `cargo xtask`.

## Releases

1. Set the version in `Cargo.toml` and merge.
2. Tag the merged commit on `main` `v<version>` and push the tag. The workflow refuses a tag on a commit that is not on `main`, and a tag that does not match the version.
3. Check the draft release and publish it.

The release holds one archive per target, named `fracht-<version>-<target>.tar.gz`, and a `SHA256SUMS` file.

| Target | Platform |
|---|---|
| `i686-unknown-linux-musl` | Linux, 32-bit x86, static |
| `x86_64-unknown-linux-musl` | Linux, 64-bit x86, static |
| `aarch64-unknown-linux-musl` | Linux, 64-bit Arm, static |
| `aarch64-apple-darwin` | macOS on Apple silicon |
| `x86_64-apple-darwin` | macOS on Intel |

Each archive contains `fracht`, `fracht-registry` and the license files.
