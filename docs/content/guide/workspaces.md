---
title: Workspaces
weight: 45
summary: Keep an application and its libraries in one repository, built together.
---
A repository often holds more than one package: an application and the libraries it is made of. A [workspace]({{< relref "reference/workspaces.md" >}}) builds them together. The packages share one `Fracht.lock`, so they all use the same version of each dependency, and one `build/`, so a dependency is compiled once for all of them.

## Create the workspace

`fracht new --workspace` creates a directory with a top `Fracht.toml` and the files a repository needs once, and no package:

```console
$ fracht new --workspace shop
     Created workspace in /home/you/shop
note: `members` is empty; `fracht new <name>` inside /home/you/shop creates a package and adds it to `members`
$ cd shop
$ cat Fracht.toml
[workspace]
members = []

[workspace.package]
version = "0.1.0"
license = "MIT"
cxx-std = "17"
```

Then create the members. `fracht new` notices the workspace, adds each new package to `members`, and says so:

```console
$ fracht new app
     Created application `app` in /home/you/shop/app
note: `app` is a member of the workspace in /home/you/shop; it shares its Fracht.lock and build/
  added "app" to `members` of [workspace] in /home/you/shop/Fracht.toml
$ fracht new libs/core --lib
     Created library `core` in /home/you/shop/libs/core
note: `core` is a member of the workspace in /home/you/shop; it shares its Fracht.lock and build/
  added "libs/core" to `members` of [workspace] in /home/you/shop/Fracht.toml
```

`members` is now `["app", "libs/core"]`. A package that a pattern such as `"libs/*"` covers is not listed again. The members have no `.clang-format`, `.clang-tidy` or `.gitignore` of their own, since the top's apply to them.

In a repository that already holds several packages, `fracht init --workspace` makes the top manifest and lists them:

```console
$ cd ~/code/shop
$ fracht init --workspace
     Created workspace in /home/you/code/shop; added Fracht.toml, .clang-format, .clang-tidy
note: `members` lists the packages below it: app, libs/core
  they keep their own `version`, `license` and `cxx-std`; `{ workspace = true }` in a package takes the value from [workspace.package]
```

You can also write the top `Fracht.toml` by hand; the [reference]({{< relref "reference/workspaces.md" >}}) has every key.

## Share values

Each member takes its version, its license and its C++ standard from `[workspace.package]`, so that one line changes them all. `fracht new` wrote them that way, because the top sets them. Let `app` use `core`: add the dependency to `app/Fracht.toml` and call `core::greeting()` from `app/src/main.cpp`.

```toml
[package]
name = "app"
version = { workspace = true }
cxx-std = { workspace = true }
license = { workspace = true }

[dependencies]
core = { path = "../libs/core" }
```

A dependency that several members use can be written once, under `[workspace.dependencies]` at the top, and taken with `fmt = { workspace = true }`. `fracht add fmt` in a member writes that line when the top has `fmt`.

## Build everything

At the top, `fracht build` builds every member:

```console
$ fracht build
   Compiling core src/core.cpp
   Compiling app src/app.cpp
   Compiling app src/main.cpp
   Archiving libcore.a
   Archiving libapp.a
     Linking app
    Finished dev profile in 0.71s
$ fracht run
     Running build/dev/app/bin/app
Hello from app! Hello from core!
```

A status line names a file relative to the directory the command was started in when the file lies below it, else relative to the top of the workspace, so `fracht run` prints `Running build/dev/app/bin/app` in `app/` as well.

`core` is compiled once, in `build/dev/core/`, and `app` links that library. The members are built together, `-j N` steps at a time, so `app` compiles while `core` does. The same holds for `fracht build -p app` and then `fracht build -p core`. `core` is compiled with `-Wall -Wextra` also for `app`, so its warnings show up when you build `app`. `Fracht.lock` and `build/` are at the top. The program is in `build/dev/app/bin/`, the dependencies of all members in `build/dev/deps/`.

`fracht test` runs the tests of every member, one member after the other:

```console
$ fracht test
   ...
     Testing member `app`
     Running build/dev/app/bin/app-tests
   ...
     Testing member `core`
     Running build/dev/core/bin/core-tests
   ...
```

`fracht fmt` and `fracht tidy` use the `.clang-format` and `.clang-tidy` at the top for every member, since they look for the nearest file above each source.

## Work on one member

In a member's directory, a command acts on that member; at the top, `-p` picks one:

```console
$ cd libs/core && fracht test
$ cd ../.. && fracht build -p core
```

Either way, the whole workspace is resolved into the one `Fracht.lock`, so it is the same wherever you build. `fracht run` needs one program; when the members have several, choose with `-p` or `--bin`.

## Where things stay apart

- Each member has its own `[features]`, `[tools]` and `[build]`; `--features` needs one member, chosen with `-p`.
- A package that several members use is built once, with every feature any member asks of it, whichever members you build; unlike Cargo, the selection does not matter. See [Features in a workspace]({{< relref "reference/workspaces.md#features-in-a-workspace" >}}).
- A member that another member's tests need with other features, or that another member uses with a higher `cxx-std`, is built for it apart, in `build/dev/<member>/as-<hash>/`; see [Members that use each other]({{< relref "reference/workspaces.md#members-that-use-each-other" >}}).
- `[conan]` and `[profile]` belong at the top; in a member they are ignored with a warning.
- `fracht package -p core` packs one member, with the values it takes from the workspace written out.
- A package below the top that should stay on its own goes into `exclude`.

The [reference]({{< relref "reference/workspaces.md" >}}) has every key and rule.
