---
title: Shared libraries
weight: 45
summary: Build packages as .so or .dylib files instead of static libraries.
---
fracht builds every package as a static library, `lib<name>.a`, and links it into each program that uses it. A package can be built as a shared library instead, `lib<name>.so`, which the programs load when they start. The sources stay as they are.

## When to use them

- Several programs, or a program and its plugins, use the same large library, and it should exist once on disk and in memory.
- A library keeps global state, such as a registry of types or a logger, that a program and the libraries it loads must share.
- A library is shipped and replaced on its own, without linking the programs again.

Static libraries are simpler: one file to ship, no run paths, no question of which copy is loaded. Keep them where none of the above applies.

## Choosing

The package you build, the root, or in a [workspace]({{< relref "reference/workspaces.md" >}}) its top, decides in `[libraries]`:

```toml
[libraries]
shared = ["geometry", "counter"]
```

A library can ask to be shared by default in its own manifest, with `library = "shared"` under `[package]`; the root's lists win over it. `default = "shared"` makes every package shared, and `static = [...]` names the exceptions. The details and every message are in the [manifest reference]({{< relref "reference/manifest.md#libraries" >}}).

```console
$ fracht run
   Compiling counter src/counter.cpp
     Linking libcounter.so.0.2
   Compiling geometry src/geometry.cpp
     Linking libgeometry.so.1
   Compiling app src/main.cpp
     Linking app
    Finished dev profile in 0.41s
     Running `build/dev/bin/app`
```

The library is `build/dev/lib/libgeometry.so.1`: its name carries the major version, or `0.<minor>` below 1.0.0, so a program never loads a version that is incompatible with the one it was linked with. On macOS it is `libgeometry.1.dylib`. The program finds it through a run path to `build/dev/lib/`, so `fracht run`, `fracht test` and a debugger need no `LD_LIBRARY_PATH`. `fracht tree` shows which packages are shared and why:

```text
app 0.1.0
├── geometry 1.4.0 (/home/you/geometry) shared library: named in `shared` under [libraries]
│   └── counter 0.2.0 (/home/you/counter) shared library: named in `shared` under [libraries]
└── counter 0.2.0 (/home/you/counter) shared library: named in `shared` under [libraries]
```

Once a package is shared, everything is compiled with `-fPIC`; the first build after the switch compiles everything again.

## One copy of each library

A running program is made of images: the program file and each shared library it loads. A static library is linked into every image that uses it, directly or through other static libraries. If two images use it, it exists twice, with its code and its global variables. In a picture in words:

- `app` uses `geometry`, a shared library, and `counter`, a static one; `geometry` uses `counter` too.
- `counter` is linked into `libgeometry.so` and into `app`.
- When `app` runs, there are two counters: `app` counts in one, `geometry` in the other.

fracht refuses such a build before compiling anything, and says which package to make shared:

```text
error: package `counter` is a static library that both the programs of `app` and the shared library of `geometry` would link in, so its code and its global variables would exist twice in one running program
  build `counter` as a shared library too: add it to `shared` under [libraries]: shared = ["counter", "geometry"]
```

With `counter` shared, there is one counter, in `libcounter.so`, which both load. A static library that only `geometry` uses stays inside `libgeometry.so` and is not linked into `app` again. A package of headers only has nothing to duplicate and never counts.

### When the package itself is shared

A library with `library = "shared"` under its own `[package]` builds its programs and test programs against its own shared library: they link `lib<name>.so.<soversion>` and nothing else of the package, and `fracht run` and `fracht test` start them through a run path. Its static dependencies are inside that library, so the program does not link them again, and what the program and the library use of them is one copy.

The program gets such a dependency only through the library, and a shared library holds only the parts of a static library that it uses itself: the object files of the archive that something in the library needed. A program or a test that calls a function of a static dependency that the library never calls fails in the linker:

```text
/usr/bin/ld: /home/you/core/build/dev/obj/core/src/main.cpp.o: in function `main':
/home/you/core/src/main.cpp:6:(.text+0x2c): undefined reference to `util::unused_by_core()'
collect2: error: ld returned 1 exit status
error: Linking core failed (exit status: 1)
```

On macOS the linker says `Undefined symbols for architecture arm64: "util::unused_by_core()", referenced from: _main in main.cpp.o`. Make that dependency shared too, here with `shared = ["util"]` under `[libraries]`; then the program and the library load it both. fracht does not refuse this up front, since linking the dependency into the program as well would make a second copy, and most programs of a library call only the library.

This differs from a static package with a shared dependency: there the program links the static libraries of its package and their dependencies itself, so a static library that a shared dependency also holds would be in both images, and fracht refuses it.

This holds for fracht's own packages. A static library of the system that two images link, through `[system-dependencies]`, is not detected; use the shared form of such a library.

### In a workspace

In a workspace, the `[libraries]` of the top `Fracht.toml` decides for every member, as `[conan]` and `[profile]` do; a member's own `[libraries]` is ignored with a warning, and its `library = "shared"` still counts. A member that is shared in the build of another member is a shared library in its own build too, so its programs and tests load it. It is one file: with `shared = ["core"]`, `build/dev/core/lib/libcore.so.1` is what the programs and tests of `core` load, and what the programs and tests of `app` load, through their run path `build/dev/core/lib`. `fracht bundle -p app` ships that file. Where `app` builds `core` otherwise, with other features or a higher `cxx-std`, `app` loads its own build of it from `build/dev/core/as-<hash>/lib/`; see [Members that use each other]({{< relref "reference/workspaces.md#members-that-use-each-other" >}}). Where the tests of `core` need it in another form, they load `build/dev/core/test/lib/libcore.so.1`, which no other member does.

## In a bundle

[`fracht bundle`]({{< relref "commands/fracht-bundle.md" >}}) finds the shared packages through the program's run paths like any other shared library, copies them into `lib/` of the bundle under the names the program loads them by, together with what they need in turn, such as a library that Conan installed, and links the program again to find them beside itself. See [Shipping a program]({{< relref "guide/shipping.md" >}}). On macOS a bundle cannot hold shared libraries yet.

## What does not go together

- `link = "static"` in a profile builds a program that loads nothing, and `link = "static-runtime"` would give every shared library a C++ runtime of its own; both are errors with a shared package. Use `link = "dynamic"`; `fracht bundle` ships the C++ runtime with the program.
- A static library of the system that was not compiled with `-fPIC` cannot go into a shared library; the linker says `recompile with -fPIC`. Build that library position-independent, or use its shared form.
- Windows is not supported yet, and there is no control over which symbols a library exports: all of them are. Libraries that a program opens itself with `dlopen`, such as plugins, are not built by fracht. See [Limitations]({{< relref "reference/limitations.md" >}}).
