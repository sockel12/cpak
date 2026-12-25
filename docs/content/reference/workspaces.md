---
title: Workspaces
weight: 15
summary: Several packages under one top manifest, with one Fracht.lock and one build/.
---
A workspace is a set of packages, its members, that share one `Fracht.lock` and one `build/` directory. A dependency that several members use is resolved once, to one version, and compiled once. The `Fracht.toml` at the top of the workspace has a `[workspace]` table that lists the members.

```text
shop/
├── Fracht.toml        # [workspace]
├── Fracht.lock        # one for every member
├── build/             # one for every member
├── app/
│   └── Fracht.toml    # [package] name = "app"
└── libs/
    ├── geometry/
    │   └── Fracht.toml
    └── text/
        └── Fracht.toml
```

```toml
# shop/Fracht.toml
[workspace]
members = ["app", "libs/*"]

[workspace.package]
version = "0.4.0"
cxx-std = "17"

[workspace.dependencies]
fmt = "10"
```

```toml
# shop/app/Fracht.toml
[package]
name = "app"
version = { workspace = true }
cxx-std = { workspace = true }

[dependencies]
geometry = { path = "../libs/geometry" }
fmt = { workspace = true }
```

The [guide]({{< relref "guide/workspaces.md" >}}) walks through one. `fracht new --workspace <path>` creates the top manifest of an empty workspace, and `fracht init --workspace` makes one of a directory that holds packages already; see [`fracht new`]({{< relref "commands/fracht-new.md" >}}) and [`fracht init`]({{< relref "commands/fracht-init.md" >}}).

## The [workspace] table

| Key | Type | Default | Meaning |
|---|---|---|---|
| `members` | array of strings | `[]` | The directories of the members, relative to the top, with `/` between names. `*` matches any part of one name, as in `"libs/*"`. |
| `exclude` | array of strings | `[]` | Directories below the top that are not members. Everything below an excluded directory is excluded too. |

A pattern in `members` that matches a directory without a `Fracht.toml` skips it. A directory named without a pattern must have one:

```text
error: `members` under [workspace] in /src/shop/Fracht.toml names "tools/gen", but /src/shop/tools/gen has no Fracht.toml
  create the package there with `fracht new tools/gen`, or remove the entry
```

`fracht new` and `fracht init` add a package that `members` does not cover to `members`, at its place if the array is sorted and else at the end, and leave the rest of the top manifest as it is. They do not edit the top where a pattern covers the package, where `exclude` names it, or where the top cannot be read as a workspace; then they note or warn instead.

A pattern never matches `build/`, `vendor/` or `upstream/`, which fracht writes. A member that `members` names without a pattern is a member even if `exclude` covers it. Two members cannot have the same name, since the lockfile holds one package of each name.

### The top

The top manifest may be a package as well, with `[package]` and its sources beside `[workspace]`; then it is a member itself. Without `[package]` it is a *virtual* top, which may only have `[workspace]`, `[conan]`, `[libraries]`, `[profile.dev]`, `[profile.release]`, `[patch]` and `[override]`:

```text
error: /src/shop/Fracht.toml: TOML parse error at line 8, column 2
  |
8 | [build]
  |  ^^^^^
unknown field `build`, expected one of `workspace`, `conan`, `libraries`, `profile`, `patch`, `override`

  a Fracht.toml with [workspace] and no [package] may only have [workspace], [conan], [libraries], [profile], [patch] and [override]
```

### Finding the workspace

A command looks for `Fracht.toml` in the directory it starts in and above, as in a single package. Then it looks further up for a `Fracht.toml` with `[workspace]`. If there is one, the package must be a member or excluded:

```text
error: /src/shop/tools/gen is below the workspace in /src/shop, but is neither a member nor excluded
  add "tools/gen" to `members` under [workspace] in /src/shop/Fracht.toml, or to `exclude` there to keep it a package of its own
```

An excluded package is a package of its own, with its own `Fracht.lock` and `build/`. A workspace cannot hold another workspace:

```text
error: the workspace in /src/shop/libs/text is a member of the workspace in /src/shop
  a workspace cannot hold another: remove [workspace] from /src/shop/libs/text/Fracht.toml, or add "libs/text" to `exclude` under [workspace] in /src/shop/Fracht.toml
```

A package that no `[workspace]` covers works as before.

## The [workspace.package] table

The values that members take with `key = { workspace = true }`, or `key.workspace = true`, under `[package]`:

| Key | Meaning |
|---|---|
| `version` | As `version` under [`[package]`]({{< relref "reference/manifest.md#package" >}}). |
| `license` | As `license`. |
| `cxx-std` | As `cxx-std`. |
| `c-std` | As `c-std`. |

Other keys are errors. A member that takes a key the top does not set gets an error with the file and line of the member:

```text
error: /src/shop/app/Fracht.toml:4: `license` under [package] is taken from the workspace, but [workspace.package] of /src/shop/Fracht.toml has no `license`
  add `license` under [workspace.package] there, or write the value here
```

`name` cannot be taken; each member has its own.

## The [workspace.dependencies] table

Dependencies written as under [`[dependencies]`]({{< relref "reference/specifying-dependencies.md" >}}), which members take with `name = { workspace = true }` under `[dependencies]` or `[dev-dependencies]`:

```toml
[workspace.dependencies]
fmt = { version = "10", features = ["os"] }
geometry = { path = "libs/geometry" }
```

`name = { workspace = true }` works in the dependency tables of [target tables]({{< relref "reference/manifest.md#conditional-dependencies" >}}) as well, such as `[target.'cfg(unix)'.dependencies]`. A virtual top has no dependencies of its own: `[target.'…'.dependencies]` there is an error, as `[dependencies]` is, and its target tables may hold only `conan`.

A member may add `features`, which are added to those of the top, and `optional = true`. Any other key beside `workspace = true` is an error, and so is `optional` under `[workspace.dependencies]`, since whether a dependency is optional is each member's choice. A `path` is relative to the top; fracht rewrites it for the member.

A dependency taken from the workspace is the same as if the member had written it out: `fracht package` and `fracht publish` write it out in the packaged `Fracht.toml`, with the values of `[workspace.package]`, and leave `[workspace]` out.

## What the members share

| What | In a workspace |
|---|---|
| `Fracht.lock` | One, at the top. The members are resolved together: one version of each package for all of them, whichever member a command runs in. A `Fracht.lock` in a member is not read. |
| `build/` | One, at the top. Each member's own output is in `build/<profile>/<member>/`; the dependencies are in `build/<profile>/deps/`, shared by the members. See [Build output]({{< relref "reference/build-output.md#in-a-workspace" >}}). |
| `compile_commands.json` | One, `build/compile_commands.json`, for the sources of every member. A build of some members keeps the entries of the others. |
| `vendor/` | One, at the top, made by [`fracht vendor`]({{< relref "commands/fracht-vendor.md" >}}). |
| `.fracht/config.toml` | Read from the top, next to its `Fracht.toml`. A member's own is not read. |
| `[conan]` | Read from the top manifest only. `conan install` runs at the top, into `build/conan/` (`build/target/<triple>/conan/` with `--target`), and what it installs reaches every member. |
| `[profile.dev]`, `[profile.release]` | Read from the top manifest only. |
| [`[libraries]`]({{< relref "reference/manifest.md#libraries" >}}) | Read from the top manifest only; it decides which packages are shared libraries in the build of every member. A member's own `library = "shared"` under `[package]` still counts. |
| [`[patch]` and `[override]`]({{< relref "reference/specifying-dependencies.md#patching-and-overriding" >}}) | Read from the top manifest only; they apply to the one resolution of all members. In a member they are an error. |
| `[tools]`, `[features]`, `[build]` and the rest | Each member's own. |

A member's `[conan]`, `[libraries]` or `[profile]` table is ignored, with a warning:

```text
warning: [profile] of member `text` is ignored: in a workspace only the Fracht.toml at its top sets [profile]
  move it to /src/shop/Fracht.toml, where it applies to every member
```

A member's `[patch]` or `[override]` is an error instead, since it would change what every member resolves to:

```text
error: [patch] of member `text` is not read: in a workspace only the Fracht.toml at its top has [patch]
  move it to /src/shop/Fracht.toml, where it applies to every member
```

Every command says a warning or note once, however often it loads the workspace: `fracht add`, `update`, `tree` and the others print this one once. The same holds for what an up-to-date step printed when it last ran: a member that another member uses is shown once under its `Fresh` line, not once for each member.

When the members need versions of a package that do not fit together, the resolution fails and names the members:

```text
error: no combination of versions satisfies every requirement
Because text 1.0.0 depends on fmt ^9 and app 0.4.0 depends on fmt ^10, app 0.4.0 is incompatible with text 1.0.0.
And because the workspace depends on app =0.4.0 and text =1.0.0, the dependencies of the workspace cannot be satisfied.
```

The C++ standard of a resolution is the oldest `cxx-std` among the members: a dependency version is chosen only if every member could build it. Each member is then built with its own `cxx-std`.

## Which members a command acts on

| Where | Without options | `-p <name>` | `--workspace` |
|---|---|---|---|
| At the top | Every member, also when the top is a package. | That member; `-p` may be given more than once. | Every member. |
| In a member's directory | That member. | That member. | Every member. |

`build`, `test`, `fmt`, `tidy`, `compdb` and `tree` act on the members selected. `run` needs exactly one program among them, and `bundle` exactly one member:

```text
error: the selected members of the workspace have several programs: app (member `app`), gen (member `gen`)
  choose one with `fracht run -p <member>` or `fracht run --bin <name>`
```

`add`, `remove`, `package` and `publish` act on one member, chosen with `-p <name>` or by the directory. `fetch`, `update` and `vendor` act on the whole workspace. `clean` removes the one `build/`. `--features`, `--all-features` and `--no-default-features` need a single member, since they name features of one package:

```text
error: `--features` names features of one package, but 3 members of the workspace are selected
  choose the member with `-p <name>`
```

### Features in a workspace

Every package is built with one set of [features]({{< relref "reference/manifest.md#features" >}}) for the whole workspace: the union of what all members ask of it, through `[dependencies]` and the features those switch on, plus `default` unless every one of them says `default-features = false`. A member counts as asking for its own defaults. So `fracht build -p app`, `fracht build -p core` and `fracht build --workspace` build a package they share the same way, once, and a program behaves the same however it was built. Cargo unifies over the selected members only; fracht over all of them, so that the selection never changes a build.

| Asks | Counts for |
|---|---|
| `[dependencies]` of any member, and the features they switch on | every build in the workspace, of every member |
| `[dev-dependencies]` of a member | the tests of that member only; never what another member builds or tests |
| `--features`, `--all-features`, `--no-default-features` | the command: they replace the selected member's own features, and what those switch on in the packages it shares; a feature that another member asks for stays on |

An optional dependency that one member switches on is built for every member whose build reaches the package that has it, and `[target.'cfg(feature = "…")']` tables follow the unified set. A build whose features differ from the plain build, because of the command line or of a member's tests, puts the dependencies it changes into directories of their own, so neither build overwrites the other; only the selected member's own sources are compiled again when its features change, as in a package alone.

## Members that use each other

A member that depends on another member, by `path`, uses that member's own build: `core` is compiled and archived, or linked as a shared library, once per profile, in `build/<profile>/core/`, whether the command runs at the top, with `-p`, or inside a member, and in whatever order. `fracht build -p app` followed by `fracht build -p core` compiles `core` once. A command builds the members it selects together, as one set of steps under one lock and one `-j`: a step that two members need, such as compiling a source of `core`, runs once, and another fracht process waits for the lock, so nothing writes to `build/<profile>/core/` twice at the same time. While `core` is archived, the sources of `app` compile; `app` is linked once the library is there.

A member is compiled with its own warnings, `-Wall -Wextra`, also as the dependency of another member, because its code is yours: building `app` shows the warnings in the sources of `core`. Other dependencies, path dependencies that are no member among them, are compiled with `-w`.

The build of `core` for `app` is its own build only if it is built the same way. Where it is built otherwise, it is built for `app` in `build/<profile>/core/as-<hash>/`, and both builds stay; switching between the two members compiles nothing again:

| `app` | Where `core` is built for `app` |
|---|---|
| Uses `core` with its default features, has the same `cxx-std` and no shared library that `core`'s own build lacks | `build/dev/core/`, the build of `core` itself |
| Switches on features of `core` through `[dependencies]` | `build/dev/core/`: the workspace builds `core` with them anyway |
| Needs other features of `core` for its tests, or from the command line | `build/dev/core/as-<hash>/` |
| Has a higher `cxx-std`, with which every package of its build is compiled | `build/dev/core/as-<hash>/` |
| Has a shared library in its build that the build of `core` lacks, so everything is compiled with `-fPIC`, or the other way round | `build/dev/core/as-<hash>/` |
| Builds a dependency of `core` otherwise, for one of these reasons | `build/dev/core/as-<hash>/` |

The hash covers the compiler, the standard, the profile, `-fPIC`, the features of `core` and of everything it depends on, and where each of those is built. The own build of `core` is the one with the features the workspace asks of it; `fracht build -p core --features fast` builds it in `build/dev/core/` too, and the next build without `--features` compiles it there again. The tests of `core` use the library in `build/dev/core/` when they need it as the programs do, else their own in `build/dev/core/test/`, which no other member uses. See [Build output]({{< relref "reference/build-output.md#in-a-workspace" >}}) for the directories.

A path dependency that is no member is built once for all members that use it the same way, in `build/<profile>/deps/<name>-<version>-<hash>/`.

`build/compile_commands.json` lists each source of a member once: with the command and the object file of the member's own build when the command builds that member, else of the build that compiled it for another member.

To know how `core` is built on its own, a build of `app` also resolves the graph of `core` as `core` would build it, with its dev-dependencies. It downloads them if they are not on this machine yet, so a build of one member may fetch what the tests of a member it uses need.

## Commands that know the workspace

- [`fracht new`]({{< relref "commands/fracht-new.md" >}}) and [`fracht init`]({{< relref "commands/fracht-init.md" >}}) say whether the new package is a member of the workspace above it, and warn when it is below one without being a member. A new member writes `{ workspace = true }` for each of the four fields that `[workspace.package]` sets.
- [`fracht add`]({{< relref "commands/fracht-add.md" >}}) writes `name = { workspace = true }` when `[workspace.dependencies]` has the dependency and no version or source is given.
- [`fracht metadata`]({{< relref "commands/fracht-metadata.md" >}}) has a `workspace` object; at a virtual top, only that. In a member, `dependencies` is what that member reaches.
- [`fracht doctor`]({{< relref "commands/fracht-doctor.md" >}}) shows the workspace and its members, and checks the top's `[conan]`.
- [`fracht lsp`]({{< relref "commands/fracht-lsp.md" >}}) knows the workspace tables and checks a member's manifest with what it takes from the top.
