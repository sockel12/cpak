---
title: Command reference
weight: 20
---

Global options, valid for every command:

```
  -C, --directory <DIR>  Run as if started in this directory
  -v, --verbose          Show the commands that are run
  -h, --help             Print help
  -V, --version          Print version (cpak only, not subcommands)
```

`cpak` without arguments prints the help. Commands that need a package look for `Cpak.toml` in the current directory and its parents (`new`, `init` and `doctor` also work without one; `doctor` then skips the package part). The exit code is 0 on success and 1 on an error; `run` and `test` return the exit code of the program they start. Errors are printed as `error: ...` on standard error, with a hint on indented lines where there is one. Colour is used only on a terminal; `NO_COLOR` or `TERM=dumb` switch it off.

The list is generated from `cpak <command> --help`; the descriptions say what the command does beyond that.

## new

Creates the directory, writes the template into it and creates `include/`, `src/` and `tests/`. Fails if the destination exists and is not empty. With `--eject-template DIR` it writes the built-in template to `DIR` instead and needs no path. The name defaults to the directory name; without `--cxx-std` the standard is 17, or the newest the compiler knows completely if that is older. `--license` sets the `license` line of the manifest; without it that is `MIT`. cpak writes no licence file. See [Templates]({{< relref "guide/templates.md" >}}).

```
Create a package in a new directory

Usage: cpak new [OPTIONS] [PATH]

Arguments:
  [PATH]  

Options:
  -C, --directory <DIR>       Run as if started in this directory
      --lib                   Create a library: no src/main.cpp
      --name <NAME>           Package name; defaults to the directory's name
  -v, --verbose               Show the commands that are run
      --cxx-std <STD>         C++ standard, such as 17; defaults to 17 or the newest the compiler knows
      --license <SPDX>        Licence of the package, as an SPDX expression such as "MIT OR Apache-2.0" [default: MIT]
      --template <NAME>       Use this template from the templates directory in cpak's home
      --eject-template <DIR>  Instead of creating a package, write the built-in template to DIR
  -h, --help                  Print help
```

## init

Like `new`, in an existing directory (default `.`). Files that exist are kept; missing ones are added.

```
Create a package in an existing directory, keeping the files it has

Usage: cpak init [OPTIONS] [PATH]

Arguments:
  [PATH]  [default: .]

Options:
  -C, --directory <DIR>  Run as if started in this directory
      --lib              Create a library: no src/main.cpp
      --name <NAME>      Package name; defaults to the directory's name
  -v, --verbose          Show the commands that are run
      --cxx-std <STD>    C++ standard, such as 17; defaults to 17 or the newest the compiler knows
      --license <SPDX>   Licence of the package, as an SPDX expression such as "MIT OR Apache-2.0" [default: MIT]
      --template <NAME>  Use this template from the templates directory in cpak's home
  -h, --help             Print help
```

## build

Resolves dependencies (writing `Cpak.lock`), then compiles, archives and links what is out of date. `--dry-run` prints every command of a full build and runs none. `--release` builds into `build/release`. `--locked` fails if `Cpak.lock` would change; `--offline` forbids the network.

```
Compile the package and its dependencies

Usage: cpak build [OPTIONS]

Options:
  -C, --directory <DIR>  Run as if started in this directory
      --dry-run          Print the commands of a full build instead of running them
      --release          Build with optimisations, into build/release
  -v, --verbose          Show the commands that are run
  -j, --jobs <N>         Number of parallel jobs; defaults to the number of CPUs
      --locked           Fail if Cpak.lock would have to change
      --offline          Use only what is already on this machine; never touch the network
  -h, --help             Print help
```

## run

Builds and runs `build/<profile>/bin/<name>`. Arguments after `--` go to the program. Exit code is the program's. Fails if the package has no `src/main.cpp`.

```
Build and run the package's program

Usage: cpak run [OPTIONS] [-- <ARGS>...]

Arguments:
  [ARGS]...  Arguments for the program

Options:
  -C, --directory <DIR>  Run as if started in this directory
      --release          Build with optimisations, into build/release
  -j, --jobs <N>         Number of parallel jobs; defaults to the number of CPUs
  -v, --verbose          Show the commands that are run
      --locked           Fail if Cpak.lock would have to change
      --offline          Use only what is already on this machine; never touch the network
  -h, --help             Print help
```

## test

Builds and runs `build/<profile>/bin/<name>-tests`, which includes the dev-dependencies. `FILTER` is a plain word (matches tests whose name contains it) or a googletest filter (used as it is if it contains `*`, `?`, `:` or `-`). Arguments after `--` go to the test program. See [Testing]({{< relref "guide/testing.md" >}}).

```
Build and run the package's tests

Usage: cpak test [OPTIONS] [FILTER] [-- <ARGS>...]

Arguments:
  [FILTER]   Run only the tests whose name contains this, or matches it as a googletest filter
  [ARGS]...  Arguments for the test program, such as --gtest_repeat=10

Options:
  -C, --directory <DIR>  Run as if started in this directory
      --release          Build with optimisations, into build/release
  -j, --jobs <N>         Number of parallel jobs; defaults to the number of CPUs
  -v, --verbose          Show the commands that are run
      --locked           Fail if Cpak.lock would have to change
      --offline          Use only what is already on this machine; never touch the network
  -h, --help             Print help
```

## clean

Removes `build/` of the package. Nothing else.

```
Remove the build directory

Usage: cpak clean [OPTIONS]

Options:
  -C, --directory <DIR>  Run as if started in this directory
  -v, --verbose          Show the commands that are run
  -h, --help             Print help
```

## compdb

Writes `build/compile_commands.json` for editors without compiling. See [Editor integration]({{< relref "guide/editor.md" >}}).

```
Write build/compile_commands.json without compiling

Usage: cpak compdb [OPTIONS]

Options:
  -C, --directory <DIR>  Run as if started in this directory
      --release          Build with optimisations, into build/release
  -j, --jobs <N>         Number of parallel jobs; defaults to the number of CPUs
  -v, --verbose          Show the commands that are run
      --locked           Fail if Cpak.lock would have to change
      --offline          Use only what is already on this machine; never touch the network
  -h, --help             Print help
```

## tree

Prints the resolved dependency tree; `[dev]` marks development dependencies. May write `Cpak.lock`.

```
Show the package's dependencies as a tree

Usage: cpak tree [OPTIONS]

Options:
  -C, --directory <DIR>  Run as if started in this directory
      --offline          Use only what is already on this machine; never touch the network
  -v, --verbose          Show the commands that are run
  -h, --help             Print help
```

## add

Adds a dependency to `[dependencies]` (or `[dev-dependencies]` with `--dev`) and resolves. `PACKAGE` is `name` or `name@requirement`. `--path`, `--git` (with exactly one of `--tag`, `--rev`, `--branch`), `--url` (with `--sha256`) and `--registry` select where it comes from. If resolution fails, the manifest is restored. See [Dependencies]({{< relref "guide/dependencies.md" >}}).

```
Add a dependency to Cpak.toml

Usage: cpak add [OPTIONS] <PACKAGE>

Arguments:
  <PACKAGE>  Package to add, optionally with a requirement: fmt or fmt@10.2

Options:
  -C, --directory <DIR>  Run as if started in this directory
      --dev              Add to [dev-dependencies]: needed for the tests only
      --registry <NAME>  Take the package from this registry instead of the default one
  -v, --verbose          Show the commands that are run
      --path <DIR>       Take the package from a directory
      --git <URL>        Take the package from a git repository; needs --tag, --rev or --branch
      --tag <TAG>        
      --rev <REV>        
      --branch <BRANCH>  
      --url <URL>        Take the package from an archive; needs --sha256
      --sha256 <HEX>     
      --offline          Use only what is already on this machine; never touch the network
  -h, --help             Print help
```

## remove

Removes the dependency from whichever table holds it and resolves again.

```
Remove a dependency from Cpak.toml

Usage: cpak remove [OPTIONS] <PACKAGE>

Arguments:
  <PACKAGE>  

Options:
  -C, --directory <DIR>  Run as if started in this directory
      --offline          Use only what is already on this machine; never touch the network
  -v, --verbose          Show the commands that are run
  -h, --help             Print help
```

## fetch

Resolves and downloads all dependencies into the home directory, so that later builds can use `--offline`.

```
Download everything the package needs, for building offline later

Usage: cpak fetch [OPTIONS]

Options:
  -C, --directory <DIR>  Run as if started in this directory
      --offline          Use only what is already on this machine; never touch the network
  -v, --verbose          Show the commands that are run
  -h, --help             Print help
```

## vendor

Copies the sources of dependencies from registries, URLs and git into `vendor/<name>-<version>/`. Path dependencies and googletest are not copied.

```
Copy the sources of all dependencies into vendor/

Usage: cpak vendor [OPTIONS]

Options:
  -C, --directory <DIR>  Run as if started in this directory
      --offline          Use only what is already on this machine; never touch the network
  -v, --verbose          Show the commands that are run
  -h, --help             Print help
```

## package

Writes `build/package/<name>-<version>.cpak`. `--list` prints the files and writes nothing. `--index-line` prints the registry index line as well. See [Publishing]({{< relref "registries/publishing.md" >}}).

```
Create the archive a registry stores for this package

Usage: cpak package [OPTIONS]

Options:
  -C, --directory <DIR>  Run as if started in this directory
      --list             Only print the files that would be packaged
      --index-line       Also print the line that describes this version in a registry's index
  -v, --verbose          Show the commands that are run
  -h, --help             Print help
```

## publish

Packs the package and uploads it to the registry (API or direct storage). `--dry-run` does everything except the upload.

```
Upload this package to a registry

Usage: cpak publish [OPTIONS]

Options:
  -C, --directory <DIR>  Run as if started in this directory
      --registry <NAME>  The registry to publish to, as named in config.toml [default: default]
      --dry-run          Do everything except the upload
  -v, --verbose          Show the commands that are run
      --offline          Use only what is already on this machine; never touch the network
  -h, --help             Print help
```

## yank

Marks a version of a package as yanked in the registry, or with `--undo` takes the mark back. Without `--package` it must run inside the package; `--package <name>` works outside a package, where the settings of the project (`.cpak/config.toml`) do not apply.

```
Take a published version out of circulation without deleting it

Usage: cpak yank [OPTIONS] <VERSION>

Arguments:
  <VERSION>  The version to take out of circulation

Options:
  -C, --directory <DIR>  Run as if started in this directory
      --package <NAME>   The package, if not the one in this directory
      --undo             Put the version back into circulation
  -v, --verbose          Show the commands that are run
      --registry <NAME>  The registry the version is in, as named in config.toml [default: default]
      --offline          Use only what is already on this machine; never touch the network
  -h, --help             Print help
```

## update

Forgets the locked versions of the named packages (all if none is named) and resolves to the newest versions the requirements allow. Reports what changed.

```
Move dependencies to the newest versions the requirements allow

Usage: cpak update [OPTIONS] [PACKAGES]...

Arguments:
  [PACKAGES]...  Packages to update; all if none is given

Options:
  -C, --directory <DIR>  Run as if started in this directory
      --offline          Use only what is already on this machine; never touch the network
  -v, --verbose          Show the commands that are run
  -h, --help             Print help
```

## fmt

Runs clang-format on the C and C++ files below `include/`, `src/` and `tests/`. `--check` changes nothing, lists files that need formatting and fails. See [Formatting and linting]({{< relref "guide/tools.md" >}}).

```
Format the package's sources with clang-format

Usage: cpak fmt [OPTIONS]

Options:
  -C, --directory <DIR>  Run as if started in this directory
      --check            Change nothing; list the files that need formatting and fail if there are any
  -j, --jobs <N>         Number of parallel jobs; defaults to the number of CPUs
  -v, --verbose          Show the commands that are run
  -h, --help             Print help
```

## tidy

Runs clang-tidy on the package's compiled source files (or those named), using `build/compile_commands.json`. `--fix` applies the fixes with clang-apply-replacements.

```
Check the package's sources with clang-tidy

Usage: cpak tidy [OPTIONS] [FILES]...

Arguments:
  [FILES]...  Source files to check; all of the package's if none is given

Options:
  -C, --directory <DIR>  Run as if started in this directory
      --fix              Apply the fixes clang-tidy suggests
      --release          Build with optimisations, into build/release
  -v, --verbose          Show the commands that are run
  -j, --jobs <N>         Number of parallel jobs; defaults to the number of CPUs
      --locked           Fail if Cpak.lock would have to change
      --offline          Use only what is already on this machine; never touch the network
  -h, --help             Print help
```

## doctor

Shows the compiler, the tools and the package, with problems and hints. Exit code 1 if there is a problem. See [Compiler and standard]({{< relref "guide/compiler.md" >}}).

```
Show the compiler and tools found on this machine and what is wrong with them

Usage: cpak doctor [OPTIONS]

Options:
  -C, --directory <DIR>  Run as if started in this directory
  -v, --verbose          Show the commands that are run
  -h, --help             Print help
```
