---
title: Commands
weight: 40
summary: One page for every fracht command.
compact: true
nolist: true
---
`fracht [OPTIONS] <COMMAND>` runs a command. Commands that need a package look for `Fracht.toml` in the current directory and its parents. `new`, `init`, `doctor`, `cache` and `lsp` also work without one.

## Global options

Every command accepts these options. `-V` belongs to `fracht` itself.

| Option | Description |
|---|---|
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `-v, --verbose` | Show the commands that are run. |
| `-h, --help` | Print help. |
| `-V, --version` | Print the version and, when known, the commit and its date, as in `fracht 0.1.1 (667d087fc 2026-12-19)`. |

`-C <DIR>` changes to `DIR` before anything else, as `git -C` and `make -C` do: the package is looked for from there, relative paths on the command line are taken from there, and the programs and tests that `run` and `test` start run there. A `DIR` that does not exist is an error for every command.

`fracht` without arguments prints the help. Errors are printed to standard error as `error: ...`, with hints on indented lines; `build`, `test --no-run`, `tidy` and `compdb` print them as JSON lines on standard output with `--message-format json`, see [JSON messages]({{< relref "reference/message-format.md" >}}). Messages use color only on a terminal; `NO_COLOR` and `TERM=dumb` switch it off.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Success. |
| 1 | An error, which fracht has printed. |
| 2 | A usage error: an unknown command or option, or a missing or invalid argument. |
| 130 | `fracht test` was interrupted by Ctrl-C while it ran several test programs. |

`fracht run`, and `fracht test` when it runs one test program, end with the exit code of that program instead. On Linux and macOS fracht hands its process over to the program once the build is done, so the program gets Ctrl-C and other signals itself, the shell waits until it has ended, and a program ended by a signal ends the command by that signal, which the shell reports as 128 plus its number: 134 for `SIGABRT` (6), 139 for `SIGSEGV` (11). On other systems, and with `--target`, fracht runs the program as a child, gives 128 plus the signal's number for a program ended by a signal, and prints which signal it was. `fracht test` running several test programs ends with 1 if any of them failed, however it failed. `fracht lsp` ends with 1 without a message when the editor ends the session without the protocol's `shutdown`.

A closed standard output or standard error, as in `fracht build 2>&1 | head`, does not change the exit code: the command goes on and only its messages are lost. `fracht tree`, `fracht build --dry-run`, `fracht metadata` and `fracht package --list`, whose purpose is that output, stop early with 0.

## Package

| Command | Description |
|---|---|
| [`fracht new`]({{< relref "commands/fracht-new.md" >}}) | Create a package in a new directory |
| [`fracht init`]({{< relref "commands/fracht-init.md" >}}) | Create a package in an existing directory, keeping the files it has |

## Build

| Command | Description |
|---|---|
| [`fracht build`]({{< relref "commands/fracht-build.md" >}}) | Compile the package and its dependencies |
| [`fracht run`]({{< relref "commands/fracht-run.md" >}}) | Build and run the package's program |
| [`fracht test`]({{< relref "commands/fracht-test.md" >}}) | Build and run the package's tests |
| [`fracht bundle`]({{< relref "commands/fracht-bundle.md" >}}) | Build the programs and write them with the shared libraries they load into `build/<profile>/bundle` |
| [`fracht clean`]({{< relref "commands/fracht-clean.md" >}}) | Remove the build output |
| [`fracht compdb`]({{< relref "commands/fracht-compdb.md" >}}) | Write `build/compile_commands.json` without compiling |
| [`fracht metadata`]({{< relref "commands/fracht-metadata.md" >}}) | Print the package, its programs and its test programs as JSON |

## Dependencies

| Command | Description |
|---|---|
| [`fracht tree`]({{< relref "commands/fracht-tree.md" >}}) | Show the package's dependencies as a tree |
| [`fracht add`]({{< relref "commands/fracht-add.md" >}}) | Add a dependency to `Fracht.toml` |
| [`fracht remove`]({{< relref "commands/fracht-remove.md" >}}) | Remove a dependency from `Fracht.toml` |
| [`fracht update`]({{< relref "commands/fracht-update.md" >}}) | Move dependencies to the newest versions the requirements allow |
| [`fracht fetch`]({{< relref "commands/fracht-fetch.md" >}}) | Download everything the package needs, for building offline later |
| [`fracht vendor`]({{< relref "commands/fracht-vendor.md" >}}) | Copy the sources of all dependencies into `vendor/` |

## Publishing

| Command | Description |
|---|---|
| [`fracht package`]({{< relref "commands/fracht-package.md" >}}) | Create the archive a registry stores for this package |
| [`fracht publish`]({{< relref "commands/fracht-publish.md" >}}) | Upload this package to a registry |
| [`fracht yank`]({{< relref "commands/fracht-yank.md" >}}) | Take a published version out of circulation without deleting it |

## Tools

| Command | Description |
|---|---|
| [`fracht fmt`]({{< relref "commands/fracht-fmt.md" >}}) | Format the package's sources with clang-format |
| [`fracht tidy`]({{< relref "commands/fracht-tidy.md" >}}) | Check the package's sources with clang-tidy |
| [`fracht doctor`]({{< relref "commands/fracht-doctor.md" >}}) | Show the compiler and tools found on this machine and what is wrong with them |
| [`fracht cache clean`]({{< relref "commands/fracht-cache.md" >}}) | Remove the downloads and unpacked sources in the home directory |
| [`fracht lsp`]({{< relref "commands/fracht-lsp.md" >}}) | Run a language server for `Fracht.toml` and the settings files |

`fracht help [COMMAND]` prints the help of a command.
