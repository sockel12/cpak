# cpak

cpak is a package manager and build tool for C++ in the style of Cargo. A
package is a directory with a `Cpak.toml` and a fixed layout of `include/`,
`src/` and `tests/`. cpak compiles it with the C++ compiler of the machine,
resolves and fetches its dependencies, and runs its tests with a built-in
googletest. It runs as one static binary, down to CentOS 6 with kernel 2.6.32.

- Documentation: [docs/](docs/), a Hugo site (`hugo server --source docs`)
- Working on cpak: [CONTRIBUTING.md](CONTRIBUTING.md)

"cpak" is a working name.

## Licence

cpak is licensed under either of

- the Apache License, Version 2.0 ([LICENSE_APACHE.txt](LICENSE_APACHE.txt))
- the MIT licence ([LICENSE_MIT.txt](LICENSE_MIT.txt))

at your option.

The programs contain software of others.
[LICENSE_THIRD_PARTY.txt](LICENSE_THIRD_PARTY.txt) lists it with its licences.

### Contributions

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in cpak by you, as defined in the Apache-2.0 licence,
shall be dual licensed as above, without any additional terms or conditions.

### Files that cpak writes

The files that `cpak new`, `cpak init` and `cpak new --eject-template` write,
which are the contents of [crates/cpak/templates/](crates/cpak/templates/),
are free of the conditions above. Anyone may use, change and pass them on for
any purpose, without a notice and without naming cpak.

googletest, which cpak compiles into the test program of a package, keeps its
own licence (BSD-3-Clause).
