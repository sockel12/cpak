---
title: Workspaces
weight: 45
summary: Keep an application and its libraries in one repository, built together.
---
A repository often holds more than one package: an application and the libraries it is made of. A [workspace]({{< relref "reference/workspaces.md" >}}) builds them together. The packages share one `Fracht.lock`, so they all use the same version of each dependency, and one `build/`, so a dependency is compiled once for all of them.

## Create the workspace

Start with a directory and a `Fracht.toml` that lists where the members are:

```console
$ mkdir shop && cd shop
$ cat > Fracht.toml <<'EOF'
[workspace]
members = ["app", "libs/*"]

[workspace.package]
version = "0.4.0"
cxx-std = "17"
EOF
```

Then create the members. `fracht new` notices the workspace:

```console
$ fracht new libs/geometry --lib
     Created library `geometry` in /home/you/shop/libs/geometry
note: `geometry` is a member of the workspace in /home/you/shop; it shares its Fracht.lock and build/
$ fracht new app
     Created application `app` in /home/you/shop/app
note: `app` is a member of the workspace in /home/you/shop; it shares its Fracht.lock and build/
```

## Share values

Each member takes its version and its C++ standard from `[workspace.package]`, so that one line changes them all. `fracht new` wrote them that way, because the top sets them; `app/Fracht.toml` only needs its dependency on `geometry`:

```toml
[package]
name = "app"
version = { workspace = true }
cxx-std = { workspace = true }

[dependencies]
geometry = { path = "../libs/geometry" }
```

A dependency that several members use can be written once, under `[workspace.dependencies]` at the top, and taken with `fmt = { workspace = true }`. `fracht add fmt` in a member writes that line when the top has `fmt`.

## Build everything

At the top, `fracht build` builds every member:

```console
$ fracht build
   Compiling app src/app.cpp
   Compiling geometry src/geometry.cpp
   Compiling app src/main.cpp
   Archiving libgeometry.a
   Archiving libapp.a
     Linking app
    Finished dev profile in 0.71s
$ fracht run
     Running build/dev/app/bin/app
Hello from app!
```

A status line names a file relative to the directory the command was started in when the file lies below it, else relative to the top of the workspace, so `fracht run` prints `Running build/dev/app/bin/app` in `app/` as well.

`geometry` is compiled once, in `build/dev/geometry/`, and `app` links that library; the build of `geometry` as a member then has nothing left to do. The same holds for `fracht build -p app` and then `fracht build -p geometry`. `geometry` is compiled with `-Wall -Wextra` also for `app`, so its warnings show up when you build `app`. `Fracht.lock` and `build/` are at the top. The program is in `build/dev/app/bin/`, the dependencies of all members in `build/dev/deps/`.

`fracht test` runs the tests of every member, one member after the other:

```console
$ fracht test
   ...
     Testing member `app`
     Running build/dev/app/bin/app-tests
   ...
     Testing member `geometry`
     Running build/dev/geometry/bin/geometry-tests
   ...
```

## Work on one member

In a member's directory, a command acts on that member; at the top, `-p` picks one:

```console
$ cd libs/geometry && fracht test
$ cd ../.. && fracht build -p geometry
```

Either way, the whole workspace is resolved into the one `Fracht.lock`, so it is the same wherever you build. `fracht run` needs one program; when the members have several, choose with `-p` or `--bin`.

## Where things stay apart

- Each member has its own `[features]`, `[tools]` and `[build]`; `--features` needs one member, chosen with `-p`.
- A member that another member uses with other features, or with a higher `cxx-std`, is built for it apart, in `build/dev/<member>/as-<hash>/`; see [Members that use each other]({{< relref "reference/workspaces.md#members-that-use-each-other" >}}).
- `[conan]` and `[profile]` belong at the top; in a member they are ignored with a warning.
- `fracht package -p geometry` packs one member, with the values it takes from the workspace written out.
- A package below the top that should stay on its own goes into `exclude`.

The [reference]({{< relref "reference/workspaces.md" >}}) has every key and rule.
