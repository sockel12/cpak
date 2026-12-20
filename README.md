# fracht

<img src="docs/static/logo.svg" alt="" width="96" align="right">

[![CI](https://github.com/sockel12/fracht/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/sockel12/fracht/actions/workflows/ci.yml)
[![Coverage](https://img.shields.io/endpoint?url=https://raw.githubusercontent.com/sockel12/fracht/badges/coverage.json)](https://github.com/sockel12/fracht/actions/workflows/ci.yml)

fracht is a package manager and build tool for C++ in the style of Cargo. A
package is a directory with a `Fracht.toml` and a fixed layout of `include/`,
`src/` and `tests/`. fracht compiles it with the C++ compiler of the machine,
resolves and fetches its dependencies, and runs its tests with a built-in
googletest. It runs as one static binary, down to CentOS 6 with kernel 2.6.32.

- Documentation: [docs/](docs/), a Hugo site (`hugo server --source docs`)
- Working on fracht: [CONTRIBUTING.md](CONTRIBUTING.md)
- For coding agents: [fracht for agents](docs/content/getting-started/for-agents.md) to use fracht, [AGENTS.md](AGENTS.md) to work on it

## License

fracht is licensed under either of

- the Apache License, Version 2.0 ([LICENSE_APACHE.txt](LICENSE_APACHE.txt))
- the MIT license ([LICENSE_MIT.txt](LICENSE_MIT.txt))

at your option.

The logo, [docs/static/logo.svg](docs/static/logo.svg), was drawn for fracht
and is under the same license.

The programs contain software of others.
[LICENSE_THIRD_PARTY.txt](LICENSE_THIRD_PARTY.txt) lists it with its licenses.

### Contributions

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in fracht by you, as defined in the Apache-2.0 license,
shall be dual licensed as above, without any additional terms or conditions.

### Files that fracht writes

The files that `fracht new`, `fracht init` and `fracht new --eject-template` write,
which are the contents of [crates/fracht/templates/](crates/fracht/templates/),
are free of the conditions above. Anyone may use, change and pass them on for
any purpose, without a notice and without naming fracht.

googletest, which fracht compiles into the test program of a package, keeps its
own license (BSD-3-Clause).
