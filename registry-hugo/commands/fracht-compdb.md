# fracht compdb

> Write build/compile_commands.json without compiling.

Write build/compile_commands.json without compiling.

## Synopsis

```text
fracht compdb [OPTIONS]
```

## Description

`fracht compdb` writes `build/compile_commands.json` without compiling anything. The file lists every source of the package, its programs, its test programs and its dependencies, with the exact flags of the build. Files left out with `exclude` in `[build]` are not in it. `--release` selects the release flags, `--target` the cross compiler and its target.

`build`, `run`, `test` and `tidy` write the file too.

## Options

| Option | Description |
|---|---|
| `-C, --directory <DIR>` | Run as if started in this directory. |
| `--message-format <FORMAT>` | `human` (default) or `json`: print fracht's messages, such as an error in `Fracht.toml`, as JSON lines on stdout. See [JSON messages](https://sockel12.github.io/fracht/reference/message-format.md). |
| `--release` | Build with optimizations, into build/release. |
| `-j, --jobs <N>` | Number of parallel jobs; defaults to the number of CPUs. |
| `-v, --verbose` | Show the commands that are run. |
| `--locked` | Fail if Fracht.lock would have to change. |
| `--target <TRIPLE>` | Build for this target with its cross compiler `<TRIPLE>-g++`, into `build/target/<TRIPLE>`. |
| `--features <FEATURES>` | Switch on these [features](https://sockel12.github.io/fracht/reference/manifest.md#features) of the package, separated by commas or spaces. May be given more than once. |
| `--all-features` | Switch on every feature of the package. |
| `--no-default-features` | Leave the package's `default` feature off. |
| `--offline` | Use only what is already on this machine; never touch the network. |
| `-h, --help` | Print help. |

The options `-C`, `-v` and `-h` are described on the [command overview](https://sockel12.github.io/fracht/commands/index.md).

## Examples

```console
$ fracht compdb
```

Writes the compilation database.

```console
$ fracht compdb --release
```

Writes it with the release flags.

## See also

- [`fracht build`](https://sockel12.github.io/fracht/commands/fracht-build.md)
- [Building and running](https://sockel12.github.io/fracht/guide/building.md)
