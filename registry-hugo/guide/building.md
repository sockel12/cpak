# Building and running

> build, run, release builds and editor support.

This page covers building, running, release builds, the compilation database and cleaning.

## Build and run

```console
$ fracht build
$ fracht run
$ fracht run -- --verbose input.txt
```

`fracht build` compiles what is out of date. A build of an unchanged package prints only `Finished`. `fracht run` builds and starts `build/dev/bin/<name>`. Arguments after `--` go to the program, and its exit code becomes the exit code of `fracht run`. A package without `src/main.cpp`, `src/bin/` and `[[bin]]` has no program. With several programs, `fracht run --bin <name>` chooses one; see [Programs](https://sockel12.github.io/fracht/guide/package-layout.md#programs).

```console
$ fracht build -j 4
$ fracht build --release
```

`-j <N>` sets the number of parallel jobs. The default is the number of CPUs.

To cache compilations with ccache, put it in front of the compiler: `CXX="ccache g++" fracht build`. See [Compiler and standard](https://sockel12.github.io/fracht/reference/compiler-and-standard.md#finding-the-compiler).

## Profiles

| Profile | Selected by | Flags | Output |
|---|---|---|---|
| dev | default | `-O0 -g` | `build/dev` |
| release | `--release` | `-O2`, `-DNDEBUG` | `build/release` |

The flags apply to dependencies as well. Change them in `[profile.dev]` and `[profile.release]`; see the [manifest reference](https://sockel12.github.io/fracht/reference/manifest.md#profiledev-and-profilerelease). A profile can also add macros and flags to every package and every link, which is how a sanitizer is switched on:

```toml
[profile.dev]
flags = ["-fsanitize=address"]
link-flags = ["-fsanitize=address"]
```

## Other targets

`--target <triple>` builds with a cross compiler, such as `aarch64-linux-gnu-g++` for `--target aarch64-linux-gnu`, into `build/target/<triple>/<profile>`. See [Cross compiling](https://sockel12.github.io/fracht/reference/compiler-and-standard.md#cross-compiling), and [Portable binaries](https://sockel12.github.io/fracht/guide/portable-binaries.md) for programs that run on any Linux.

## See the commands

```console
$ fracht build --dry-run
$ fracht build -v
```

`--dry-run` prints every command of a full build and runs none. `-v` prints the commands as they run.

## Editors

```console
$ fracht compdb
       Wrote /home/you/hello/build/compile_commands.json
```

`fracht build`, `run`, `test` and `tidy` write `build/compile_commands.json` as well. `fracht compdb` writes it without compiling. The file lists every source of the package, its tests and its dependencies, with the exact flags. clangd finds it from any source file in the package.

If the compiler is a GCC outside `/usr/bin`, clangd must be told to ask the compiler for its system headers:

```console
$ clangd --query-driver=/opt/gcc-13/bin/*
```

`fracht doctor` prints this argument with the right directory.

For `Fracht.toml` and the settings files, an editor can run [`fracht lsp`](https://sockel12.github.io/fracht/commands/fracht-lsp.md), which reports mistakes as `fracht build` does, completes tables, keys and values, and explains keys.

Other tools learn the package's programs and test programs, and where a build puts them, from `fracht metadata`, which prints them as JSON without building. `fracht test --no-run` builds the test programs without running them.

## Clean

```console
$ fracht clean
```

This removes the build output in `build/`, and `build/` itself if nothing of yours is in it. It does not touch `Fracht.lock` or `vendor/`.

## See also

- [Build output and caches](https://sockel12.github.io/fracht/reference/build-output.md)
- [`fracht build`](https://sockel12.github.io/fracht/commands/fracht-build.md), [`fracht run`](https://sockel12.github.io/fracht/commands/fracht-run.md), [`fracht compdb`](https://sockel12.github.io/fracht/commands/fracht-compdb.md), [`fracht metadata`](https://sockel12.github.io/fracht/commands/fracht-metadata.md), [`fracht clean`](https://sockel12.github.io/fracht/commands/fracht-clean.md)
