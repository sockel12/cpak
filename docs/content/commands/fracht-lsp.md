---
title: fracht lsp
weight: 21
summary: Run a language server for Fracht.toml and the settings files.
---
Run a language server for Fracht.toml and the settings files on stdin and stdout.

## Synopsis

```text
fracht lsp
```

## Description

`fracht lsp` speaks the [Language Server Protocol](https://microsoft.github.io/language-server-protocol/) on standard input and standard output, for an editor that starts it. It writes nothing else to standard output. It checks the files with the same code as `fracht build`, so both report a mistake in the same words.

### Files

| File | Served where |
|---|---|
| `Fracht.toml` | Anywhere. |
| `config.toml` | In a directory named `.fracht`, such as a package's `.fracht/config.toml`, and in the [home directory]({{< relref "reference/build-output.md#the-home-directory" >}}) (`FRACHT_HOME`, or `~/.fracht`). |
| `credentials.toml` | In a directory named `.fracht` and in the home directory. fracht itself reads only the home's. |

Files are recognized by their path; the language the editor gives them does not matter. Any other file gets no diagnostics and empty answers. Answers come from the text in the editor, saved or not, and each file stands for itself: workspace folders play no part.

### What it offers

| Feature | What it does |
|---|---|
| Diagnostics | The mistake `fracht build` reports for the file, in its words, at the key, value or table header it concerns. A mistake that concerns no part of the file, such as a missing `[package]`, is shown on the first line. Like fracht, it reports the first mistake of a file. |
| Package checks | When a `Fracht.toml` without mistakes is opened or saved, what fracht checks in the package's directory before it looks for a compiler: the directories of the fixed layout, that every pattern of `exclude`, `[[bin]]`, `[[test]]` and conditional `sources` matches a file, programs that clash, and a missing `cxx-std` or `c-std` for the package's sources. |
| Completion | Table names, the keys of a table, and values from a fixed set: `cxx-std`, `c-std`, `system`, `opt-level`, `debug`, `link`, `auth`, and the conditions of `[target.'cfg(…)']`. No package names or versions. |
| Hover | What a key or table means, its values, and a link to the reference. |
| Outline | Tables and keys; `[[bin]]` and `[[test]]` by their `name`. |
| Go to definition | On the `path` of a dependency: that package's `Fracht.toml`. |
| Links | The `path` of a dependency, and `git`, `url` and `index` values that start with `https://` or `http://`. |

For a syntax error, the command line also prints the line with a marker under the mistake; the editor marks it in the file instead. The include rule of the [package layout]({{< relref "guide/package-layout.md#include-rule" >}}) is not checked, nor anything that needs the dependencies.

Standard error is the log: the editor may show it. The server writes there only why it stopped, such as a broken message, and never anything of a file's contents.

`fracht lsp` runs no compiler or other program, does not use the network and writes no file. Nothing of the values in `credentials.toml` appears in its answers: errors there leave them out, as on the command line, and hovers describe keys only.

### Starting it from an editor

An editor that takes a language server as a command runs `fracht lsp`, with no arguments, for TOML files, and talks to it over standard input and output. The server needs no settings and no workspace. It counts positions in UTF-16, or in UTF-8 if the editor offers that.

The command ends with 0 after the protocol's `shutdown` and `exit`, and with 1 when the editor sends `exit` without `shutdown` or closes standard input without `exit`. A message that is not framed as the protocol requires ends it with 1 and an error on standard error; a message that is framed but not JSON gets an error answer and the session goes on.

## Options

| Option | Description |
|---|---|
| `-h, --help` | Print help. |

`-C` and `-v` have no effect on `fracht lsp`.

## Examples

```console
$ fracht lsp
```

Waits for an editor's messages on standard input.

A `Fracht.toml` with `flag = ["-Wall"]` under `[build]` gets this diagnostic on `flag`:

```text
unknown field `flag`, expected one of `system`, `sources`, `exclude`, `include-dirs`, `private-include-dirs`, `defines`, `flags`, `link-flags`, `cmake`, `test`
```

## See also

- [The manifest]({{< relref "reference/manifest.md" >}})
- [Configuration]({{< relref "reference/configuration.md" >}})
- [`fracht doctor`]({{< relref "commands/fracht-doctor.md" >}})
