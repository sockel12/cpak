---
title: Dependencies
weight: 10
---
## Adding and removing

```
$ cpak add fmt            # newest usable version, written as a requirement
$ cpak add fmt@10.2       # your own requirement
$ cpak add gtest-extras --dev
$ cpak add fmt --registry company
$ cpak add mylib --path ../mylib
$ cpak add mylib --git https://example.com/mylib.git --tag v1.2.0
$ cpak add mylib --url https://example.com/mylib.tar.gz --sha256 <64 hex digits>
$ cpak remove fmt
```

`cpak add` edits `Cpak.toml`, resolves, and writes `Cpak.lock`. If the new
set of dependencies cannot be resolved, the manifest is put back as it was.
`--dev` writes to `[dev-dependencies]`. `--tag`, `--rev` and `--branch` also
take `--git`; exactly one of them is required. `--path`, `--git`, `--url` and
`--registry` exclude each other (`--registry` only with the registry form).
`--path` takes the package name as well: `cpak add mylib --path ../mylib`.

Without a requirement, `add` picks the newest version that is not yanked, not
a pre-release, and does not need a newer C++ standard than the package's own,
and writes it as a requirement. The forms of dependencies in the manifest are
described on the [Cpak.toml page]({{< relref "reference/manifest.md" >}}).

`cpak tree` prints the resolved dependencies. Development dependencies are
marked `[dev]` and appear only below the package itself:

```
$ cpak tree
app 0.1.0
├── b 1.0.0 (default)
│   └── a 1.0.0 (default)
└── googletest 1.18.0 (builtin) [dev]
```

The text in brackets is where the package comes from: a registry name, a
directory, a URL, `url#commit` for git, or `vendor`.

## Version requirements

Requirements use Cargo's syntax: `"1.2"` and `"^1.2"` mean at least 1.2.0 and
below 2.0.0, `"~1.2.3"`, `">=1.12, <2"`, `"=1.4.0"` and `"*"` work as in
Cargo. A pre-release version such as `2.0.0-rc.1` matches only a requirement
that itself names a pre-release.

## One version per package

A C++ program cannot link two versions of one library, so unlike Cargo the
whole dependency graph shares exactly one version of each package. If two
dependencies need versions that cannot both be satisfied, resolution fails and
cpak explains why. Here `b` depends on `a ^1`, `c` depends on `a ^2`, and the
application depends on both:

```
$ cpak add c
error: no combination of versions satisfies every requirement
Because c 1.0.0 depends on a ^2 and b 1.0.0 depends on a ^1, b 1.0.0 is incompatible with c 1.0.0.
And because app depends on b ^1.0.0 and c ^1.0.0, the dependencies of app cannot be satisfied.
```

Other explanations name the cause directly:

```
Because app depends on a ^3 and a has no matching version (available: 1.0.0, 1.2.0, 2.0.0), the dependencies of app cannot be satisfied.

Because app depends on nn ^0.1 and nn 0.1.0 requires C++20, but the project is set to C++17, the dependencies of app cannot be satisfied.
```

```
error: `zzz` was not found in any source
```

Versions are passed over, and the explanation says so, when they are yanked
or when their `cxx-std` is newer than the standard of your package. A
dependency may need an older or equal standard; a package set to C++17 never
uses a dependency that needs C++20.

## Cpak.lock

Resolution is recorded in `Cpak.lock`, next to `Cpak.toml`. Commit it.

```toml
# Written by cpak. Commit this file; do not edit it by hand.
version = 1

[[package]]
name = "a"
version = "1.2.0"
source = "default"
checksum = "1306b8a0..."
```

`source` is the registry name, `builtin` for googletest, `url+<url>` for a URL
dependency or `git+<url>#<commit>` for a git dependency. Path dependencies
have neither `source` nor `checksum`. `checksum` is the SHA-256 of the
archive. If a registry later serves different bytes under a locked version,
the build fails and says that the registry changed under the same version.

- A locked version is kept as long as it satisfies every requirement. That
  includes a version that was yanked since; yanking never breaks a lockfile.
- `cpak build --locked` (also `run`, `test`, `compdb`, `tidy`) fails with
  "Cpak.lock is out of date and `--locked` forbids changing it" (and the hint
  "run without `--locked` to update it") if the lockfile would have to change. Use it in CI.
- `cpak update` forgets the locked versions and moves every dependency to the
  newest version the requirements allow. `cpak update fmt zlib` does that
  for the named packages only; a name that is not a dependency is an error.
  It prints what changed:

  ```
      Updating a 1.2.0 -> 1.0.0
  ```

  (Here `a 1.2.0` had been yanked in the meantime.) When nothing changes,
  it says every dependency is already at the newest version the requirements
  allow.

## Working offline

`cpak fetch` resolves and downloads every dependency into the home
directory, so that a later build can run with `--offline` (or with the
environment variable `CPAK_OFFLINE` set to anything non-empty). Offline,
cpak uses the cached index files and archives and fails on anything it would
have to download.

```
$ cpak fetch
     Fetched 4 packages; the build now works with --offline
```

`cpak vendor` copies the sources of every dependency that comes from a
registry, a URL or git into `vendor/<name>-<version>/` of your project.
Path dependencies and the built-in googletest are not copied. Builds use
`vendor/` for a package when `Cpak.lock` records its version; commit
`vendor/` together with `Cpak.lock`.

```
$ cpak vendor
    Vendored a 1.0.0
    Vendored b 1.0.0
note: builds now use vendor/ for these packages; commit it together with Cpak.lock
```

A vendored package is built inside your `build/` directory and not in the
shared cache, because it is no longer known to be unchanged.
