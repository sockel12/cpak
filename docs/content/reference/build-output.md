---
title: Build output and caches
weight: 80
summary: What is in build/ and in the fracht home, and what you can delete.
---
This page lists the files fracht writes in a package and in its home directory.

## In the package

Everything fracht writes into a package is in `build/`, except `Fracht.lock` and `vendor/`. `fracht clean` removes `build/`.

```text
build/
├── compile_commands.json
├── dev/             # or release/
│   ├── bin/         # <name>, <name>-tests
│   ├── lib/         # lib<name>.a
│   ├── obj/         # <package>/<path>.o and .d files
│   └── fingerprint/
└── package/         # archives made by `fracht package`
```

The `dev` profile uses `-O0 -g`. `--release` uses `-O2 -DNDEBUG` and no `-g`. Change either in [the manifest]({{< relref "reference/manifest.md" >}}).

`fracht build --dry-run` prints the commands of a full build, whether or not it is up to date:

```console
$ fracht build --dry-run
/usr/bin/c++ -std=c++17 -O0 -g -Wall -Wextra -iquote /home/you/hello/include -iquote /home/you/hello/src -MD -MF ... -c /home/you/hello/src/hello.cpp -o ...
/usr/bin/ar rcs /home/you/hello/build/dev/lib/libhello.a ...
/usr/bin/c++ -std=c++17 -O0 -g -Wall -Wextra ... -c /home/you/hello/src/main.cpp -o ...
/usr/bin/c++ ... /home/you/hello/build/dev/lib/libhello.a -o /home/you/hello/build/dev/bin/hello
```

It still resolves dependencies, so it may read the index and download sources.

## Incremental builds

Every step records a fingerprint: a hash of the command line and the compiler, and the size and modification time of every input, including the headers the compiler reports. A step runs again when its output is missing, its command changed or an input changed. A step whose input steps ran again always runs again. An input that changed in the last two seconds is compared by content.

Steps run in parallel, `-j N` at a time. Warnings of a successful compile are printed under the step. When a step fails, fracht prints its output and the list of failed steps.

Two fracht processes never build in the same `build/` at once. The second prints `Blocking waiting for another build of this directory` and waits.

## Shared builds

A package whose source cannot change is built once and shared by all packages. This applies to packages from a registry, including the built-in googletest, to `url` dependencies and to `git` dependencies, as long as all their own dependencies are of that kind too. They are built in `~/.fracht/built/<name>-<version>-<hash>/`. The hash covers the compiler, target, standard, profile settings and exact dependencies, so a different compiler or profile gets its own directory.

Path dependencies and vendored packages are built in the package's `build/`, because their source can change.

## The home directory

`~/.fracht`, or the directory named by `FRACHT_HOME`.

| Path | Contents |
|---|---|
| `config.toml` | User settings. See [Configuration]({{< relref "reference/configuration.md" >}}). |
| `credentials.toml` | Tokens and passwords. |
| `templates/` | User [templates]({{< relref "reference/templates.md" >}}). |
| `registry/<name>/` | Per registry: `config.json`, `index/` (copies of index files) and `archives/` (downloaded archives). |
| `src/<registry>/<name>-<version>/` | Unpacked packages of a registry. The built-in googletest is in `src/builtin/`. |
| `src/url/<sha256>/` | Unpacked `url` dependencies. |
| `src/upstream/` | Downloaded sources of recipes. |
| `src/git/<key>-<commit>/` | Exported trees of git dependencies. |
| `git/<key>/` | Bare clones of git repositories. |
| `built/` | Shared builds. |

## Cleaning up

Unpacked sources are never modified. No command cleans the home directory. To reclaim space, delete `built/`, `src/`, `git/` or `registry/`, or all of `~/.fracht` except `config.toml`, `credentials.toml` and `templates/`. fracht recreates what it needs.
