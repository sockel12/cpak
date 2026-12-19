---
title: Editor integration
weight: 50
---
Editors and language servers such as clangd read a compilation database. cpak
writes one to `build/compile_commands.json`:

- every `cpak build`, `run`, `test` and `tidy` writes it;
- `cpak compdb` writes it without compiling anything
  (`--release` selects the release flags).

```
$ cpak compdb
       Wrote /home/you/hello/build/compile_commands.json
```

The file lists every compiled source of the package, its tests and its
dependencies, with the exact flags of the build, as an `arguments` array. It is
only rewritten when its contents change, so editors do not reload it for
nothing.

clangd finds `build/compile_commands.json` from a source file inside the
project by itself; no setting is needed. `build/` is in the `.gitignore` that
new projects get.

## GCC and clangd

clangd does not know where GCC keeps its system headers. If the compiler is a
GCC that is not in `/usr/bin`, tell clangd to ask the compiler by starting it
with `--query-driver`:

```
clangd --query-driver=/opt/gcc-13/bin/*
```

`cpak doctor` prints this hint with the right directory, for example:

```
Hints
  clangd needs `--query-driver=/opt/gcc-13/bin/*` to find the system headers of GCC 13.2.0
    add it to the arguments your editor starts clangd with
```

## Dry runs

`cpak build --dry-run` prints the commands of a full build and runs nothing
and writes nothing, including the compilation database. Use `cpak compdb` for
that.
