---
title: Build output and caches
weight: 60
---
## In the project

Everything cpak writes into a project is in `build/`, which `cpak clean`
removes (nothing else, and not `Cpak.lock` or `vendor/`).

```
build/
├── compile_commands.json
├── dev/             # or release/
│   ├── bin/         # <name>, <name>-tests
│   ├── lib/         # lib<name>.a
│   ├── obj/         # <package>/<path>.o and .d files
│   └── fingerprint/
└── package/         # archives made by `cpak package`
```

`cpak build` uses the `dev` profile (`-O0 -g`) and writes to `build/dev`.
`--release` uses the release profile (`-O2`, no `-g`, `-DNDEBUG`) and writes to
`build/release`. Profiles can be changed in `Cpak.toml`
([Cpak.toml]({{< relref "reference/manifest.md" >}})). The profile's flags apply
to dependencies as well. For the dev profile `-DNDEBUG` is added only when the
optimisation level is not 0.

`cpak build --dry-run` prints every command of a full build, whether or not it
is up to date:

```
$ cpak build --dry-run
/usr/bin/c++ -std=c++17 -O0 -g -Wall -Wextra -iquote /home/you/hello/include -iquote /home/you/hello/src -MD -MF ... -c .../src/hello.cpp -o .../obj/hello/src/hello.cpp.o
/usr/bin/ar rcs .../build/dev/lib/libhello.a .../obj/hello/src/hello.cpp.o
/usr/bin/c++ -std=c++17 -O0 -g -Wall -Wextra ... -c .../src/main.cpp -o ...
/usr/bin/c++ .../main.cpp.o .../libhello.a -o .../build/dev/bin/hello
```

(Paths shortened.) It still resolves dependencies, so it may read the index
and download sources.

## Incremental builds

Every step (compile, archive, link, CMake configure and build) records a
fingerprint in `fingerprint/`: a hash of the command line and compiler
identity, and size and modification time of every input, including the
headers the compiler reported in its `.d` file. A step runs again when its
output is missing, its command changed or an input changed. An input that
changed within the last two seconds is compared by content, so editors that
save twice in a second do not fool the build. A step whose input steps ran
again always runs again.

A second build of an unchanged package runs nothing and prints only
`Finished`. Steps run in parallel, `-j N` at a time (default: number of CPUs).
Warnings and notes of a successful compiler run are printed under the step.
When a step fails, cpak prints its output and the list of failed steps.

Two cpak processes never build in the same `build/` directory at once: the
second one prints `Blocking waiting for another build of this directory` and
waits for a lock file in the build directory.

## Shared builds in the home directory

The build of a package whose source can never change is shared by all
projects. That applies to packages from a registry (including the built-in
googletest), `url` dependencies and `git` dependencies, as long as all their
own dependencies are of that kind as well. Such a package is built into
`~/.cpak/built/<name>-<version>-<hash>/`, where the hash covers the compiler,
the target, the C++ standard flag, the profile settings and the exact
dependencies. A different compiler or profile gets a separate directory. A
second project that uses the same package with the same settings finds it
built.

Path dependencies and vendored packages are built in the project's `build/`
directory, because their source can change.

Shared directories are locked only while they are built:
`Blocking waiting for another build of a shared package`.

## The home directory

`~/.cpak` (or the directory named by `CPAK_HOME`). If `CPAK_HOME` is not set
and `HOME` is not set either, cpak stops with "cannot find a home directory".

| Path | Holds |
|---|---|
| `config.toml` | User settings: registries, mirrors, HTTP ([Configuring registries]({{< relref "registries/configuration.md" >}})) |
| `credentials.toml` | Tokens and passwords |
| `templates/` | User templates ([Templates]({{< relref "guide/templates.md" >}})) |
| `registry/<name>/` | Per registry: `config.json`, `index/` (copies of index files), `archives/` (downloaded archives) |
| `src/<registry>/<name>-<version>/` | Unpacked packages of that registry; `src/builtin/googletest-<version>-<first 12 hex digits of the archive's sha256>/` for googletest, so a corrected archive in a later cpak release is unpacked anew |
| `src/url/<sha256>/` | Unpacked `url` dependencies |
| `src/upstream/<sha256>[-<key>]/` | Downloaded sources of recipes |
| `src/git/<key>-<commit>/` | Exported trees of git dependencies |
| `git/<key>/` | Bare clones of git repositories |
| `built/` | Shared builds |

Unpacked sources are never modified after they were placed. There is no
command that cleans these caches; to reclaim the space, delete the
directories you want to be gone (they are recreated when needed).
