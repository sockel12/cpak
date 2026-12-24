---
title: Build output and caches
weight: 80
summary: What is in build/ and in the fracht home, and what you can delete.
---
This page lists the files fracht writes in a package and in its home directory.

## In the package

Everything fracht writes into a package is in `build/`, except `Fracht.lock` and `vendor/`. Everything fracht compiles is in `build/`, including the dependencies. fracht writes only the entries shown here, and `fracht clean` removes only these; other files in `build/`, such as a CMake project in `build/cmake/`, are yours.

```text
build/
├── .lock            # held while a command uses build/
├── compile_commands.json
├── conan/           # what `conan install` generated for [conan], and fracht-install.json
├── dev/             # or release/
│   ├── bin/         # programs and test programs
│   ├── lib/         # lib<name>.a, or lib<name>.so.<soversion> for a shared package
│   ├── obj/         # <package>/<path>.o and .d files
│   ├── cmake/       # <package>/: build tree and install prefix of a CMake package
│   ├── fingerprint/
│   ├── generated/   # <package>/<step>/: what [[generate]] steps wrote
│   ├── deps/        # <name>-<version>-<hash>/, one per dependency and set of features
│   └── test/        # lib/, obj/, cmake/, fingerprint/ of what the tests need in another form
├── target/
│   └── <triple>/    # one per --target, as written
│       ├── conan/   # as build/conan/, for [conan] with this target
│       └── dev/     # or release/, laid out as build/dev/
└── package/         # archives made by `fracht package`
```

| Path below `build/<profile>/` | Contents |
|---|---|
| `bin/` | The programs: `<name>` of `src/main.cpp`, and one named after each program of `src/bin/` and each `[[bin]]`. The test programs: `<name>-tests` of the tests that no `[[test]]` claims, and `<name>-<test>-tests` for each `[[test]]`. |
| `bundle/` | What [`fracht bundle`]({{< relref "commands/fracht-bundle.md" >}}) writes: `bin/`, `lib/`, the files of `[[bundle.copy]]` and the start scripts. Emptied and written again by every `fracht bundle`. |
| `bundle-bin/` | The programs linked a second time for the bundle, with run paths relative to themselves. |
| `lib/`, `obj/`, `cmake/`, `fingerprint/` | The output of the package itself, of path dependencies and of vendored packages. An object file is named after its source, `obj/<package>/<path>.o`, so two programs with a `util.cpp` each in their own directory get two objects. A package built as a [shared library]({{< relref "guide/shared-libraries.md" >}}) has `lib/lib<name>.so.<soversion>` on Linux and `lib/lib<name>.<soversion>.dylib` on macOS instead of `lib/lib<name>.a`. |
| `generated/<package>/<step>/` | The outputs of a [`[[generate]]`]({{< relref "reference/manifest.md#generate" >}}) step. A file that the step no longer writes is removed on the next build. |
| `deps/<name>-<version>-<hash>/` | The output of one dependency whose source cannot change, with its own `lib/`, `obj/`, `cmake/` and `fingerprint/`. |
| `test/` | The package itself and path dependencies as the tests need them where that differs from the build; see [Features](#features). Laid out like `lib/`, `obj/`, `cmake/` and `fingerprint/` above. |

With `--target <triple>`, everything the compiler makes goes to `build/target/<triple>/<profile>/` instead of `build/<profile>/`, dependencies included, so builds for different targets share nothing and do not invalidate each other. `compile_commands.json` stays in `build/` and describes the most recent build, with or without `--target`. One `.lock` serves all of them.

The `dev` profile uses `-O0 -g`. `--release` uses `-O2 -DNDEBUG` and no `-g`. Change either, or add defines, flags and link flags such as a sanitizer, in [the manifest]({{< relref "reference/manifest.md#profiledev-and-profilerelease" >}}).

`fracht build --dry-run` prints the commands of a full build, whether or not it is up to date:

```console
$ fracht build --dry-run
/usr/bin/c++ -std=c++17 -O0 -g -Wall -Wextra -iquote /home/you/hello/include -iquote /home/you/hello/src -MD -MF ... -c /home/you/hello/src/hello.cpp -o ...
/usr/bin/ar rcs /home/you/hello/build/dev/lib/libhello.a ...
/usr/bin/c++ -std=c++17 -O0 -g -Wall -Wextra ... -c /home/you/hello/src/main.cpp -o ...
/usr/bin/c++ ... /home/you/hello/build/dev/lib/libhello.a -o /home/you/hello/build/dev/bin/hello
```

It still resolves dependencies, so it may read the index and download sources.

## In a workspace

In a [workspace]({{< relref "reference/workspaces.md" >}}) there is one `build/`, at the top, for every member. The output of each member goes to a directory of its own below the profile's, and the dependencies whose source cannot change are shared:

```text
build/
├── compile_commands.json   # for the sources of every member
├── conan/                  # of [conan] in the top manifest
└── dev/                    # or release/, or target/<triple>/dev/
    ├── app/                # bin/, lib/, obj/, fingerprint/, … of member `app`
    ├── geometry/           # of member `geometry`, also as `app` uses it
    │   └── as-<hash>/      # lib/, obj/, … of `geometry` as another member builds it otherwise
    └── deps/               # one entry per dependency and set of features, for all members
```

A member that another member depends on is built once, in its own directory, for both: `fracht build` at the top compiles `geometry` once, and so do `fracht build -p app` followed by `fracht build -p geometry`, in either order, or the same inside the members. The library of `geometry` is `build/dev/geometry/lib/libgeometry.a`, or its one shared library there, whichever member's build made it. A member is compiled with `-Wall -Wextra` also when another member uses it, because its code is yours; see [Workspaces]({{< relref "reference/workspaces.md#members-that-use-each-other" >}}).

Where another member builds it otherwise, the member is built for that member in `build/<profile>/<member>/as-<hash>/`, laid out like `lib/`, `obj/` and `fingerprint/` above. That is the case when the other member's tests or command-line features switch on features of it that its own build leaves off (features that members ask for under `[dependencies]` are on in every build of the workspace), when the other member has a higher `cxx-std`, with which every package of its build is compiled, when only the other member's build has a shared library and so compiles everything with `-fPIC`, or when one of its own dependencies is built otherwise in the other member's build. The hash covers all of that. Neither build overwrites the other, so going back and forth between the two members compiles nothing. The test programs of a member that need it in another form use its `test/`, which other members never load.

A [build-dependency]({{< relref "reference/manifest.md#build-dependencies" >}}) that is a member is built in the member's own directory, or in `as-<hash>/` where its own build differs, as for the machine that builds also with `--target`: below `build/<profile>/`, not `build/target/<triple>/`.

A path dependency that is no member is built in `build/<profile>/deps/<name>-<version>-<hash>/`, with a hash of the same kind, so that the members that use it share one build of it. It is still compiled with `-w`, and since its source can change, it is built again when it changes. The other dependencies are in `deps/` as described under [Dependencies](#dependencies).

A package that is no member of any workspace keeps the layout above, without the directory of the member, with its path dependencies directly in `build/<profile>/`.

## Incremental builds

Every step records a fingerprint: a hash of the command line and the compiler, and the size and modification time of every input, including the headers the compiler reports. A step runs again when its output is missing, its command changed or an input changed. A step whose input steps ran again always runs again. An input that changed in the last two seconds is compared by content. The fingerprint records the inputs as they were when the step started, so a file saved while the step runs makes it run again on the next build. For a header the step did not read last time, fracht learns of it only afterwards: if its time is after the step's start, the step runs again on the next build. An edit of such a header in the same tick of the file system's clock as the start, on some file systems the same second, goes unseen, as in Cargo.

A step removes its fingerprint before it starts, and writes it anew when it has succeeded. An output that Ctrl-C or a crash left behind half written has no fingerprint, so it is never taken for valid and the step runs again. The compilers and tools of the step get Ctrl-C from the terminal together with fracht.

A package that CMake builds is built again when any of its files outside `build/` changes, or when a file is added or removed. CMake then decides itself what to do. The packages that use it are linked again, but their sources are compiled again only if a header they include changed: the compiler reports the installed headers each source reads.

Steps run in parallel, `-j N` at a time. In a [workspace](#in-a-workspace), the steps of all members that a command builds, and of the [build-dependencies]({{< relref "reference/manifest.md#build-dependencies" >}}) their `[[generate]]` steps run, share those jobs, so the status lines of members can alternate. A step that several members need runs once. Warnings of a successful compile are printed under the step. When a step fails, fracht starts no other step, lets those that already run finish, and prints the output of each step that failed and the list of them, whichever members they belong to.

The fingerprint also keeps what the step printed, and lives as long as the step's output is valid: a step that runs again replaces it, and `fracht clean` removes it. A step that is up to date prints it again after the steps that ran, under a `Fresh` line, in the order of the build plan, so a warning stays in sight on every build until the source that causes it changes:

```console
$ fracht build
       Fresh hello src/main.cpp
/home/you/hello/src/main.cpp:2:9: warning: unused variable 'x' [-Wunused-variable]
    2 |     int x;
      |         ^
1 warning generated.
    Finished dev profile in 0.01s
```

With `--message-format json`, the same output comes as JSON lines; see [JSON messages]({{< relref "reference/message-format.md" >}}). A package that CMake builds shows its output only when a step fails or with `-v`, also when repeated.

Two fracht processes never build in the same `build/` at once. The second prints `Blocking waiting for another build of this directory` and waits. `fracht clean`, and `fracht compdb` and `fracht tidy` while they write `compile_commands.json`, wait the same way.

## Dependencies

Every package compiles its dependencies itself, once per profile. Nothing that is compiled is shared between packages, so the built-in googletest is compiled in every package that has tests. Only the downloads and the unpacked sources are shared, in [the home directory](#the-home-directory). The members of a [workspace](#in-a-workspace) share one `build/` and with it what they compile.

A dependency whose source cannot change is built in `build/<profile>/deps/<name>-<version>-<hash>/`. This applies to packages from a registry, including the built-in googletest, to `url` dependencies and to `git` dependencies, as long as all their own dependencies are of that kind too. The hash covers the compiler, target, standard, profile settings, including the profile's `defines`, `flags` and `link-flags`, and the exact dependencies with the place each comes from and the features that are on for each. It also covers whether the build compiles with `-fPIC`, which it does for every package once [`[libraries]`]({{< relref "reference/manifest.md#libraries" >}}) makes one of them shared; a dependency built as a shared library and as a static library uses the same directory, with `lib<name>.a` or the shared library in its `lib/`. A different compiler or a different version of a dependency gets its own directory, and the directory of the old one stays until `fracht clean`.

Path dependencies and vendored packages are built directly in `build/<profile>/`, because their source can change. A path package that only a [build-dependency]({{< relref "reference/manifest.md#build-dependencies" >}}) builds, the build-dependency itself included, is in `deps/<name>-<version>-<hash>/`; one that the program uses too, and that the tool's build builds alike, is shared with the program's build; in a workspace they are in `deps/` too, as [In a workspace](#in-a-workspace) says. No two packages of a build have the same name, so `obj/<package>/` and `cmake/<package>/` are unambiguous.

## Features

Every package is built with one set of [features]({{< relref "reference/manifest.md#features" >}}) per build. `fracht build` and `fracht run` use the set that the package's `[dependencies]` reach; `fracht test` uses the set that its `[dependencies]` and `[dev-dependencies]` reach, with the same features of the package itself. The two differ where a dev-dependency asks for more features of a package that the program uses too.

A package that gets the same features in both sets, and whose dependencies are the same in both, is built once and serves both. Every other package that both sets reach is built twice:

- A dependency whose source cannot change gets a second `deps/<name>-<version>-<hash>/`, because the hash covers the features.
- The package itself and path dependencies get their second form in `build/<profile>/test/`. A package that the build needs in another form because one of its dependencies differs counts too: the package itself, whenever any of its dependencies differs.

The programs link the first form, the test programs the second. Neither overwrites the other, so `fracht build` after `fracht test` compiles nothing that `fracht build` compiled before, and the other way round. A package that only the tests reach is built in its usual place.

`build/compile_commands.json` lists each source once: the sources of the library and the programs as `fracht build` compiles them, the test sources as `fracht test` does.

## The home directory

`~/.fracht`, or the directory named by `FRACHT_HOME`.

| Path | Contents |
|---|---|
| `config.toml` | User settings. See [Configuration]({{< relref "reference/configuration.md" >}}). |
| `credentials.toml` | Tokens and passwords. |
| `templates/` | User [templates]({{< relref "reference/templates.md" >}}). |
| `registry/<name>/` | Per registry: `config.json`, `index/` (copies of index files) and `archives/` (downloaded archives). |
| `src/<registry>/<name>-<version>-<checksum>/` | Unpacked packages of a registry, named with the first 32 hexadecimal digits of the archive's SHA-256. The built-in googletest is in `src/builtin/`. |
| `src/url/<sha256>/` | Unpacked `url` dependencies. |
| `src/upstream/` | Downloaded sources of recipes. |
| `src/git-2/<key>-<commit>/` | Exported trees of git dependencies, with the files of their submodules. The number in the name changes when the trees change their form, so that none of an older fracht is used. |
| `git/<key>/` | Bare clones of git repositories. |
| `conan/<digest>.json` | The proof of each install that `[conan]` had Conan make, one per output directory, named after the SHA-256 of its path: the digests of the install record and of the scripts fracht sources. See [When Conan runs again]({{< relref "reference/manifest.md#when-conan-runs-again" >}}). Deleting it only makes Conan install once more. |

Each of `registry/`, `src/` and `git/` holds a file `.fracht-cache`, written when fracht created the directory. [`fracht cache clean`]({{< relref "commands/fracht-cache.md" >}}) removes only directories that have it or that are empty.

An archive is unpacked into a directory `<name>.partial-<process id>` next to its place and then renamed, one process at a time; the file `<name>.lock` next to it is the lock. A failed unpack removes its partial directory, and one that a killed process left behind is removed the next time the same archive is unpacked. The tree of a git dependency is written into its partial directory one repository at a time, the dependency's own files and then those of each submodule, and renamed once all of them are there. A git repository is cloned the same way into `git/<key>.partial-<process id>`, under the lock `git/<key>.lock`, which a fetch into the clone holds too. A clone that is not a usable repository is removed and cloned again. Several fracht processes can therefore share one home directory.

Every unpacked directory is named after the archive, checksum or commit it came from, so a registry that serves a different archive under a version it served before gets unpacked anew, and the build uses what `Fracht.lock` records.

The home directory holds no build output. A build reads the unpacked sources and never changes them: objects, libraries and the build trees of CMake are written to the package's `build/`.

## Cleaning up

`fracht clean` removes the build output of the package, in a workspace that of every member, wherever it runs: `build/dev/`, `build/release/`, `build/target/` with the `conan/` of each target, `build/package/`, `build/conan/`, `build/compile_commands.json` and `build/.lock`. The proof of a Conan install in the home directory stays and no longer matches anything, so the next build installs again. It removes `build/` itself only if nothing else is left in it, so a CMake project or any other file of yours below `build/` stays. If a build is running, `clean` waits until it has finished. If `build` is a symbolic link that leads out of the package, `clean` leaves it alone and says so; if it is a file, `clean` stops with an error, as a build does. The next build compiles the package and its dependencies again.

[`fracht cache clean`]({{< relref "commands/fracht-cache.md" >}}) removes `registry/`, `src/` and `git/` from the home directory and keeps `config.toml`, `credentials.toml` and `templates/`. You can also delete any of the three directories by hand. fracht downloads and unpacks again what it needs. After that, a build usually compiles the dependencies again, because the unpacked sources are new files.
