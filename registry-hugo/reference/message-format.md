# JSON messages

> The format of --message-format json, for editors, assistants and CI.

With `--message-format json`, `fracht build`, `fracht test --no-run`, `fracht tidy` and `fracht compdb` give every error and warning of the compilers, of clang-tidy and of fracht as data instead of text.

## Synopsis

```text
fracht build --message-format json [OPTIONS]
fracht test --no-run --message-format json [OPTIONS]
fracht tidy --message-format json [OPTIONS] [FILES]...
fracht compdb --message-format json [OPTIONS]
```

## Description

Standard output then holds only JSON: one object per line, each line written whole and flushed, also when steps run in parallel. The progress lines, such as `Compiling hello src/main.cpp` and `Finished …`, stay on standard error as they are. The exit code is the same as without the option.

`fracht run`, and `fracht test` without `--no-run`, do not take the option, because the programs they run write to standard output; `fracht test --message-format json` without `--no-run` is a usage error. `--message-format` and `--dry-run` exclude each other. A usage error of the command line is printed as text to standard error with exit code 2, before any JSON.

```json
{"reason":"compiler-message","package":"hello","severity":"warning","message":"unused variable 'x'","option":"-Wunused-variable","file":"/home/you/hello/src/main.cpp","line":3,"column":9,"notes":[],"rendered":"/home/you/hello/src/main.cpp: In function 'int main()':\n/home/you/hello/src/main.cpp:3:9: warning: unused variable 'x' [-Wunused-variable]\n    3 |     int x;\n      |         ^\n"}
{"reason":"tool-output","package":"hello","step":"Linking hello","text":"/usr/bin/ld: main.cpp.o: in function `main':\nmain.cpp:(.text+0x8): undefined reference to `helper()'\ncollect2: error: ld returned 1 exit status\n"}
{"reason":"fracht-message","severity":"error","message":"Linking hello failed (exit status: 1)"}
{"reason":"build-finished","success":false}
```

Keys are in kebab-case. A key whose value is unknown is left out; no value is `null`. Paths are absolute. A reader must ignore a `reason` and a key it does not know: new ones may come without notice, while the meaning of those described here stays.

## What is reported

Every step reports what it printed: a compile step its warnings, a failed step its errors. Each diagnostic that a compiler or clang-tidy printed in the form `file:line[:column]: severity: message` becomes a `compiler-message`; everything else a step printed becomes `tool-output`, so that nothing is lost. fracht reads the compilers' text; it does not ask them for another format. A step's output is read as English, since fracht runs compilers and clang-tidy with English messages; see [Environment variables](https://sockel12.github.io/fracht/reference/environment-variables.md#set-by-fracht).

A step that is up to date reports again what it printed when it last ran, so a warning appears on every build until its cause is fixed. These come after the steps that ran, in the order of the build plan, the same with any `-j`, and without the `Fresh` line that the text output puts above them. See [Build output](https://sockel12.github.io/fracht/reference/build-output.md#incremental-builds).

As in text, dependencies are compiled with `-w` and print no warnings, and a package that CMake builds reports its output only when a step fails or with `-v`.

`build-finished` is the last line of every command that took the option, also after an error.

## Reasons

### compiler-message

One error or warning of a compiler or of clang-tidy, with its notes. `fracht tidy` runs no compiler and the other commands run no clang-tidy, so the command tells which of them it came from.

| Key | Value |
|---|---|
| `package` | The package whose step printed it. |
| `severity` | `error` (also for a fatal error), `warning`, or `note` for a note that belongs to no error or warning, such as GCC's `#pragma message`. |
| `message` | The text after the severity, without `option`. |
| `option` | What the compiler printed in brackets at the end of the line: the warning flag, such as `-Wunused-variable` or `-Werror=unused-variable`, or the clang-tidy check, such as `readability-identifier-length`. Left out if there is none. |
| `file` | The file. A relative path is taken from the directory the step ran in. |
| `line` | The line, from 1. |
| `column` | The column, from 1, as the compiler counts it. Left out if the compiler gives none, as GCC before 4.5 does. |
| `notes` | The notes that belong to it, possibly `[]`: the `note:` lines after it, GCC's `required from` lines before it, and the nested notes of GCC 16 and newer (`• candidate 1: …`, with their place on the line below). Each has `message`, and `file`, `line` and `column` as above if the note names a place. |
| `rendered` | Everything the compiler printed for it, as it printed it, ending with a newline: the context before it (`In file included from …`, `In function …`), the source line and caret, and the notes. Without color. |

### tool-output

What a step printed that is not a diagnostic of the form above: messages of the linker, of `ar` and of CMake and make, a compiler's messages about itself such as `g++: error: unrecognized command-line option`, and Clang's `1 warning generated.`. Consecutive lines come as one.

| Key | Value |
|---|---|
| `package` | The package of the step. |
| `step` | The step as the progress line names it, such as `Linking hello`, `Compiling hello src/main.cpp`, or for `fracht tidy` `Checking src/main.cpp`. |
| `text` | The lines, each with its newline. |

### fracht-message

A warning, note or error of fracht itself, including the error that ends a failed command.

| Key | Value |
|---|---|
| `severity` | `error`, `warning` or `note`. |
| `message` | The text that text output prints after `error: `: a first line, often followed by lines indented by two spaces with details and advice. |
| `file`, `line`, `column` | Where in a file the message is about, if fracht knows it. Today only a `Fracht.toml` that is not valid TOML has a place. `column` counts characters from 1. |

### build-finished

| Key | Value |
|---|---|
| `success` | `true` if the command succeeded, that is if its exit code is 0. |

## Examples

```console
$ fracht build --message-format json 2>/dev/null | jq -r 'select(.reason == "compiler-message") | "\(.file):\(.line): \(.message)"'
```

Lists the errors and warnings of a build, one per line.

```console
$ fracht test --no-run --message-format json > messages.jsonl
```

Builds the tests and keeps the messages for a CI report.

## See also

- [`fracht build`](https://sockel12.github.io/fracht/commands/fracht-build.md)
- [`fracht metadata`](https://sockel12.github.io/fracht/commands/fracht-metadata.md)
- [Build output and caches](https://sockel12.github.io/fracht/reference/build-output.md)
