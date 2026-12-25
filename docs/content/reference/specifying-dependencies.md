---
title: Specifying dependencies
weight: 20
summary: Dependency forms, requirement syntax and how versions are chosen.
---
This page describes the forms of a dependency in `Fracht.toml`, the syntax of version requirements, and how fracht chooses versions.

## Forms

| Source | Example |
|---|---|
| Default registry | `fmt = "10.2"` |
| Named registry | `fmt = { version = "10.2", registry = "company" }` |
| Directory | `mylib = { path = "../mylib" }` |
| Directory with a requirement | `mylib = { path = "../mylib", version = "1" }` |
| Git tag | `mylib = { git = "https://example.com/mylib.git", tag = "v1.2.0" }` |
| Git commit | `mylib = { git = "https://example.com/mylib.git", rev = "9f2c1ab" }` |
| Git branch | `mylib = { git = "https://example.com/mylib.git", branch = "main" }` |
| Git with a requirement | `mylib = { git = "...", tag = "v1.2.0", version = "1" }` |
| Archive | `mylib = { url = "https://example.com/mylib-1.0.tar.gz", sha256 = "<64 hex digits>" }` |
| With features | `curl = { version = "8", features = ["http2"], default-features = false }` |
| Optional | `openssl = { version = "3", optional = true }` |

`fracht add` writes these forms for you.

Rules:

- A table needs `version`, `path`, `git` or `url`. `path`, `git` and `url` exclude each other.
- `optional`, `features` and `default-features` combine with every form; see [Features of dependencies]({{< relref "reference/manifest.md#features-of-dependencies" >}}) and [Optional dependencies]({{< relref "reference/manifest.md#optional-dependencies" >}}). `optional` is for `[dependencies]` only. The rules below leave them out.
- `registry` combines only with `version`. A registry name follows the rules of package names: lowercase ASCII letters, digits, `-` and `_`, starting with a letter, at most 64 characters. Any other name is an error, here, in `config.toml`, in `Fracht.lock` and in an index line.
- `path` combines only with `version`. A relative path starts at the directory of the manifest that names it.
- `git` needs exactly one of `tag`, `rev` or `branch`, and combines only with `version`. `git`, `tag`, `rev` and `branch` cannot start with `-`, which git would read as an option, and `git` cannot have the form `<transport>::<address>`, which hands it to a remote helper of git such as `ext::`, which runs a command. Write a URL such as `https://…` or `ssh://…`, a `user@host:path` address, or a path. `Fracht.lock` records the commit together with the reference, as in `git+https://example.com/mylib.git?tag=v1.2.0#<commit>`. The commit is the full id of 40 hexadecimal digits, or 64 in a SHA-256 repository, in lower case; anything else, such as `HEAD` or an abbreviated id, makes `Fracht.lock` invalid, and the error says to delete that package's entry so that the next build records the commit again. A branch moves only on `fracht update`. A changed `tag`, `rev` or `branch` takes effect on the next build, and `--locked` refuses it and names both references. fracht runs the `git` program. A repository's submodules come with it; see [Submodules](#submodules).
- `url` needs `sha256` and nothing else. The archive is a tar or zip file in any of the formats of a [recipe's `[source]`]({{< relref "reference/recipes.md#source" >}}) (`.tar.gz`, `.tar.xz`, `.tar.bz2`, `.tar.zst`, `.tar` or `.zip`, recognized by its content) that contains a fracht package: a `Fracht.toml` at its top level or in a single top-level directory. It may unpack to at most 4 GiB, 1 GiB with the 32-bit binary. Upstream source archives belong in a [recipe]({{< relref "reference/recipes.md" >}}).
- A `version` next to `path` or `git` is checked against the package found there. Without one, any version is accepted.
- A published package may depend only on registry packages.
- No package may depend on itself, directly or through others. fracht names the cycle, such as `cy1 → cy2 → cy1`. Unlike Cargo, this includes a development dependency that depends on your package: the libraries of a test program are linked in one order, so such a library would come before the one it needs.

## Platform-specific dependencies

`[target.'cfg(…)'.dependencies]`, `[target.'cfg(…)'.dev-dependencies]` and `[target.'cfg(…)'.build-dependencies]` take the forms above and apply where their condition holds. The dependencies are locked on every system and built where the condition holds. A name that several tables declare must agree on source, version requirement and `optional`; its features add up. See [Conditional dependencies]({{< relref "reference/manifest.md#conditional-dependencies" >}}).

```toml
[target.'cfg(os = "linux")'.dependencies]
epoll = "1"
```

## Submodules

A git dependency brings its submodules, and theirs, as `git clone --recursive` would: each one is fetched into its directory of the dependency's tree, at the commit that the dependency's commit records for it. So `Fracht.lock` needs no entry for a submodule, and `fracht update` takes a submodule to another commit only when the dependency's new commit points it there. `fracht vendor` copies the submodules' files with the rest; `--offline` uses the repositories already in `~/.fracht` and names the submodule it lacks. [Mirrors]({{< relref "reference/configuration.md#mirrors" >}}) apply to the URLs of submodules as to that of the dependency.

fracht reads the submodules from git's objects, never from a checkout: the gitlinks of the commit with `git ls-tree`, and the URLs from the `.gitmodules` of that commit. A gitlink that `.gitmodules` does not name is an error, since git could not fetch it either; an entry of `.gitmodules` without a gitlink is skipped, as git skips it. `update`, `shallow` and `branch` in `.gitmodules` are ignored. A URL that starts with `./` or `../` is taken relative to the URL of the repository that names it, as git takes it: `../other.git` next to `https://example.com/group/lib.git` is `https://example.com/group/other.git`.

`.gitmodules` comes from the dependency, so fracht refuses, and stops with an error that names the submodule:

- a path that is absolute, has a `.` or `..` component, names `.git` or lies inside it, lies below a symbolic link of the tree, or overlaps a file of the tree;
- a URL that starts with `-`, has a control character, has the form `<transport>::<address>` (such as `ext::` or `fd::`), or has a scheme other than `https`, `http`, `ssh`, `git+ssh`, `ssh+git`, `git` and `file`, any of which git would read as an option or hand to a program;
- an `ssh` URL whose host starts with `-`;
- a relative URL whose `..` climb above the host or root of the URL it is relative to, and a relative path that does not start with `./` or `../`;
- a local path or `file://` URL in a dependency that did not come from a local path or `file://` URL itself, as git refuses it for submodules since version 2.38.1;
- submodules nested more than 16 levels deep, or more than 1024 in one dependency.

## Requirements

Requirements use Cargo's syntax.

| Requirement | Matches |
|---|---|
| `"1.2"`, `"^1.2"` | At least 1.2.0, below 2.0.0 |
| `"~1.2.3"` | At least 1.2.3, below 1.3.0 |
| `"~1.8"` | At least 1.8.0, below 1.9.0 |
| `">=1.12, <2"` | Both comparisons hold |
| `"=1.4.0"` | Exactly 1.4.0 |
| `"*"` | Any version |

A pre-release such as `2.0.0-rc.1` matches only a requirement that itself names a pre-release.

## How versions are chosen

The whole dependency graph uses one version of each package. fracht picks the newest versions that satisfy every requirement in the graph. It passes over:

- yanked versions, unless `Fracht.lock` already names them;
- versions whose `cxx-std` is newer than the standard of your package.

A locked version is kept as long as it satisfies every requirement, until `fracht update`. A package that is not locked, such as one just added or named to `fracht update`, takes its newest version that fits; if that rules out a locked version that an older one would have allowed, the locked version moves.

Features do not choose versions. The graph is resolved as if every feature of your package were on, with the dev-dependencies, so `--features` never changes `Fracht.lock`. An optional dependency of a dependency takes part only if a feature that somebody asks for switches it on. A version that does not declare a feature its dependent asks for is passed over like a version that does not match. If no version that matches declares the feature, resolution fails and says so:

```text
Because app depends on net ^1 with feature `tls` and no version of net matching ^1 declares the feature `tls` (net 1.1.0 and 1.2.0 do not), the dependencies of app cannot be satisfied.
```

Every version counts as declaring `default`: asking for it of a version without it switches nothing on.

A dependency needs the same or an older standard than your package. A package set to C++17 never uses a version that needs C++20, and falls back to an older version if the requirement allows it.

## Conflicts

If no combination works, `fracht` explains why. Here `b` depends on `a ^1`, `c` depends on `a ^2`, and the package depends on both:

```text
error: no combination of versions satisfies every requirement
Because c 1.0.0 depends on a ^2 and b 1.0.0 depends on a ^1, b 1.0.0 is incompatible with c 1.0.0.
And because app depends on b ^1.0.0 and c ^1.0.0, the dependencies of app cannot be satisfied.
```

Other causes:

```text
Because app depends on a ^3 and a has no matching version (available: 1.0.0, 2.0.0), the dependencies of app cannot be satisfied.

Because b 1.0.0 depends on a ^1 and a 1.0.0 was yanked, b 1.0.0 cannot be used.

Because app depends on nn ^0.1 and nn 0.1.0 requires C++20, but the project is set to C++17, the dependencies of app cannot be satisfied.
```

```text
error: `zzz` was not found in any source
```

An explanation of more than 256 requirements in a row is not written out. fracht names where it ends instead:

```text
Because p10000 1.0.0 depends on nope ^1 and nope was not found in any source, the dependencies of app cannot be satisfied through a chain of more than 256 requirements, too long to explain here.
```

Of an explanation of more than 50 steps, fracht prints the first 40, where the conflict starts, and the last 10, how it reaches the project, with a line in between that says how many steps it leaves out:

```text
(1270 more steps of this explanation are left out here.)
```

A search that takes far more work than any real dependency graph needs is given up. A registry anyone can publish to could otherwise make fracht use all memory and time:

```text
error: gave up looking for a combination of versions after 1762 steps
  the versions on offer leave more combinations than fracht tries; require narrower versions in Fracht.toml (for example `=1.2.3`), update one package at a time with `fracht update <package>`, or report the packages that make the search this long to the registry's operators
```

To resolve a conflict, change a requirement, use another version of a dependency, or, where a dependency's requirement is what stands in the way, replace it with [`[override]`](#override) or take the package from your own copy with [`[patch]`](#patch).

## Patching and overriding

Two tables of the top manifest change what the whole graph uses, whoever asks for it:

```toml
[patch]
fmt  = { path = "../my-fmt" }                                   # my fixed copy
zlib = { git = "https://example.com/zlib.git", tag = "v1.3.1-fix" }

[override]
fmt = "11.0.2"     # replaces every requirement on fmt in the graph
```

Unlike Cargo, which can build two versions of a package side by side, fracht builds one, so a conflict between the requirements of two dependencies is final; `[override]` exists to settle it.

### [patch]

An entry says where a package comes from, for every package of the graph that depends on it, directly or not, and whatever source they name for it. It takes the forms of a dependency that name a source:

| Source | Example |
|---|---|
| Directory | `fmt = { path = "../my-fmt" }` |
| Git | `zlib = { git = "https://example.com/zlib.git", tag = "v1.3.1-fix" }`, or `rev` or `branch` |
| Archive | `fmt = { url = "https://example.com/fmt-11.0.2.tar.gz", sha256 = "<64 hex digits>" }` |
| Named registry | `fmt = { version = "=10.2.1", registry = "company" }` |

- The rules of the keys are those of [Forms](#forms). A relative `path` starts at the directory of the top manifest. A `version` next to `path` or `git` is checked against the package found there. With `registry`, the versions of that registry that match `version` are offered and no others.
- A version alone, such as `fmt = "11.0.2"` or `fmt = { version = "11.0.2" }`, names no source and is an error that points to `[override]`:

  ```text
  error: [patch] names where a package comes from, but this entry is only the version requirement "11.0.2"
    to replace every requirement on the package, put it under [override]; to take the package from elsewhere, give `path`, `git`, `url`, or `version` with `registry`
  ```

- `optional`, `features`, `default-features` and `workspace` are errors: the packages that depend on the patched package decide whether it is optional and which features are on, and a patch only says where it comes from. Cargo ignores `features` in a patch with a warning.
- The version the patch brings must satisfy every requirement on the package in the graph. fracht chooses other versions of the dependents where one of them accepts it; where none does, it names the patch's version, who asks for what, and the line that would force it:

  ```text
  error: the patch for `fmt` is 11.0.2, but
    `spdlog 1.12.0` asks for fmt >=9, <11
    add fmt = "11.0.2" under [override] to force it
  ```

### [override]

An entry is a version requirement, written as under `[dependencies]`: `"11.0.2"` means `^11.0.2`, and `"=11.0.2"` exactly 11.0.2. Only a string is allowed; a table is an error. The requirement replaces every requirement on the package, from every package of the graph, the top manifest's own `[dependencies]`, `[dev-dependencies]` and `[build-dependencies]` included. Then versions are chosen as usual: the newest that matches, a version in `Fracht.lock` kept while it matches, and a version whose `cxx-std` is newer than the project's passed over. An override never changes the features or the source of a package.

In the explanation of a conflict, a requirement that `[override]` replaced is marked:

```text
Because spdlog 1.12.0 depends on fmt ^12 (overridden by [override]) and fmt 12.0.0 requires C++20, but the project is set to C++17, spdlog 1.12.0 cannot be used.
```

With both tables for one package, the patch says where it comes from and the override is the one requirement its version must satisfy:

```text
error: the patch for `fmt` is 11.0.2, but
  [override] asks for fmt ^12
  change fmt under [override] to "11.0.2" to use the patch
```

### Where they count

- Only the tables of the top manifest count: of the package you build, or of the top of its [workspace]({{< relref "reference/workspaces.md" >}}), a virtual top included. In a member of a workspace they are an error that names the top. In a package that is a dependency, from a directory, git or a registry, they are ignored without a message, so a published package may contain them; `fracht package` and `fracht publish` keep them as written.
- An entry for a package that no package of the graph uses is a warning, not an error:

  ```text
  warning: `zlib` under [patch] was not used: no package of the graph depends on `zlib`
    correct the name, or remove it from [patch]
  ```

- Neither table may name the package itself or a member of the workspace.
- `Fracht.lock` records the patched source as the source of the package: none for a directory, `git+…#<commit>` for git, `url+…` for an archive, the registry's name for a registry. So the build is reproducible, and `--locked` fails when a change of either table would change `Fracht.lock`. `fracht update`, `fracht vendor` and `--offline` treat a patched package as a dependency of the same form. `fracht tree` marks a package `[patched]` or `[overridden]`.

## Which registry

1. A dependency with `registry = "name"` uses that registry.
2. A dependency without it uses `default`.
3. A dependency listed by a package in a registry, with no `registry` of its own, comes from the registry of that package.
4. A package pinned to `path`, `git` or `url` never asks a registry.

A build takes each package name from one registry. If two packages want a name from different registries, fracht stops and names both:

```text
error: `secretlib` is wanted from two registries: from `company` by internal 1.0.0, and from `default` by aaa-pub 1.0.0
  a build takes each name from one registry only, and fracht does not guess which one is meant
  to choose, give `secretlib` a registry in Fracht.toml: secretlib = { version = "...", registry = "company" }
```

A `registry` on the dependency in your own `Fracht.toml` decides for every package that only implies a registry. A registry that another package names explicitly, in its manifest or its index line, is never overridden; if it disagrees with yours, the build stops.

Naming a registry that `config.toml` does not define is an error. The built-in googletest is offered under `default` only.
