---
title: Generating code
weight: 35
summary: Run moc, rcc, protoc or a script of your own before the package is compiled.
---
Some libraries need a program to write C++ before the compiler runs: Qt's `moc`, `uic` and `rcc`, `protoc` for Protocol Buffers, or a script that turns a table into code. A `[[generate]]` table in `Fracht.toml` names such a program. fracht runs it before it compiles the package, compiles the sources it writes into the package's library, and runs it again only when what it reads, its arguments or the program change. Every key is described in [the manifest]({{< relref "reference/manifest.md#generate" >}}).

A step runs one program with its arguments, without a shell. It runs in the package directory and writes below `build/<profile>/generated/<package>/<name>/`, never into the package itself.

## Qt: moc, uic and rcc

`moc` runs once for each header that declares a class with `Q_OBJECT` or `Q_GADGET`; `uic` runs once for each `.ui` file of Qt Designer; `rcc` runs once for all resources.

```toml
[package]
name = "viewer"
version = "0.1.0"
cxx-std = "17"

[system-dependencies]
Qt6Widgets = "6"
Qt6Core = "6"

[[generate]]
name = "moc"
tool = "${pkg-config:Qt6Core:libexecdir}/moc"
for-each = "include/**/*.hpp"
containing = ["Q_OBJECT", "Q_GADGET"]
args = ["${input}", "-o", "${output}"]
outputs = ["moc_${stem}.cpp"]

[[generate]]
name = "uic"
tool = "${pkg-config:Qt6Core:libexecdir}/uic"
for-each = "ui/*.ui"
args = ["${input}", "-o", "${output}"]
outputs = ["ui_${stem}.h"]

[[generate]]
name = "resources"
tool = "${pkg-config:Qt6Core:libexecdir}/rcc"
inputs = ["resources/app.qrc", "resources/**"]
args = ["--name", "app", "resources/app.qrc", "-o", "${output}"]
outputs = ["qrc_app.cpp"]
```

- Qt 6 installs `moc`, `uic` and `rcc` outside `PATH`, in the directory that the variable `libexecdir` of `Qt6Core.pc` names. `${pkg-config:Qt6Core:libexecdir}` reads it from the `.pc` file that fracht found for `Qt6Core`, so the module must be under `[system-dependencies]`. Where they are in `PATH`, as with Qt 5, `tool = "moc"` is enough.
- The same works for a Qt from Conan, with [`[conan]`]({{< relref "reference/manifest.md#conan" >}}): the tools run with Conan's run environment, so they find Qt's shared libraries without anything exported in the shell. With Conan 1 and `qt/5.15.14` the three programs are in Qt's `bin/`, which Conan puts in `PATH`, and `tool = "moc"`, `"uic"` and `"rcc"` found them; with `qt/6.7.3` (Conan 1) and `qt/6.12.1` (Conan 2) they are in `libexec/`, and `${pkg-config:Qt6Core:libexecdir}` did. The runs, with the versions, are on [Shipping a program]({{< relref "guide/shipping.md#a-qt-program-and-its-plugins" >}}). See [Tools from Conan](#tools-from-conan).
- `uic` writes `ui_mainform.h` for `ui/mainform.ui`. The step's directory is on the package's include path, so `#include "ui_mainform.h"` finds it, and so does `#include "ui/ui_mainform.h"`. Changing the `.ui` file runs `uic` again and compiles only the files that include the header.
- `containing` chooses the headers that need `moc`. A header without the words is not passed to it, and adding `Q_OBJECT` to one later runs `moc` for it on the next build.
- `moc_window.cpp` for `include/viewer/window.hpp` is in `build/dev/generated/viewer/moc/include/viewer/`, and it is compiled into the library with the package's flags.
- `resources/**` lists the files that `app.qrc` names, so that a changed icon runs `rcc` again. fracht does not read the `.qrc` file.
- The package's library is a static library, and the linker leaves out the resources unless something refers to them. Call `Q_INIT_RESOURCE(app);` in `main`, with the name given to `rcc` with `--name`; without `--name`, `rcc` writes no function that `Q_INIT_RESOURCE` finds.

## Protocol Buffers: two outputs per file

`protoc` writes a source and a header for each `.proto` file and is told a directory, not the files.

```toml
[system-dependencies]
protobuf = "*"

[[generate]]
name = "protoc"
tool = "protoc"
for-each = "proto/**/*.proto"
args = ["--cpp_out=${output-dir}", "${input}"]
outputs = ["${stem}.pb.cc", "${stem}.pb.h"]
```

- `${output-dir}` is the step's directory. `protoc` writes `proto/app/message.pb.cc` and `.pb.h` there for `proto/app/message.proto`, the place fracht expects, because the outputs of a file mirror its directory.
- The `.pb.cc` files are compiled into the library. The `.pb.h` files are headers: the step's directory is on the package's own include path, so `#include "proto/app/message.pb.h"` finds one, and so does `#include "message.pb.h"` next to it.
- `protobuf = "*"` links the protobuf library. Use the `protoc` of the same version, such as the one of the same Conan package (below).
- A `.proto` file that imports another runs again only when it changes itself, unless `protoc` reports what it read: see [Files the tool read](#files-the-tool-read). Or list the files with `inputs` and run `protoc` once: `inputs = ["proto/**/*.proto"]` with the files named in `args` and in `outputs` one by one.

## For one system or feature only

A step that only one system needs, such as a property list on macOS, is written as `[[target.'cfg(…)'.generate]]`, with the keys of `[[generate]]`. It exists only where its condition holds, and the names of all steps, conditional ones too, are unique:

```toml
[[target.'cfg(os = "macos")'.generate]]
name = "plist"
tool = "tools/make-plist"
inputs = ["Info.plist.in"]
args = ["Info.plist.in", "-o", "${output}"]
outputs = ["Info.plist.h"]
```

A tool package that only such a step runs is built only where the step exists. See [`[target]`]({{< relref "reference/manifest.md#target" >}}).

## Files the tool read

`fracht` runs a `for-each` step again for the file of the run only. A tool that reads more, such as the `.proto` file that another imports, can say which files it read: `protoc --dependency_out` writes them as rules of make. `${depfile}` in `args` is the path of a file that fracht names for this:

```toml
[[generate]]
name = "proto"
tool = "protoc"
for-each = "proto/*.proto"
args = ["--cpp_out=${output-dir}", "--dependency_out=${depfile}", "${input}"]
outputs = ["${stem}.pb.cc", "${stem}.pb.h"]
```

After the run fracht reads the file and remembers the files it lists. Editing `proto/types.proto`, which `proto/message.proto` imports, runs the step for `message.proto` again, and only that, and the sources that include `message.pb.h` are compiled again; a build where nothing changed runs nothing. A tool that does not write the file is an error that says so. The rules of the file are in [Dependency files]({{< relref "reference/manifest.md#dependency-files" >}}).

## Headers for the packages that use yours

The headers of a step are the package's own. With `public = true`, a package that uses yours includes them too:

```toml
# schemas/Fracht.toml
[[generate]]
name = "proto"
tool = "protoc"
for-each = "proto/*.proto"
args = ["--cpp_out=${output-dir}", "${input}"]
outputs = ["${stem}.pb.h", "${stem}.pb.cc"]
public = true
```

```cpp
// app/src/main.cpp, a package with schemas = { path = "../schemas" }
#include <message.pb.h>
```

The step runs before any source of a package that uses `schemas` is compiled, and the directory is on that package's include path with `-isystem`, like `schemas/include/`. See [Public headers]({{< relref "reference/manifest.md#public-headers" >}}).

## Tools from Conan

In a package with [`[conan]`]({{< relref "reference/manifest.md#conan" >}}), the tools of the steps run with Conan's run environment and its build environment over it. A tool given by name is searched for in Conan's directories first, so a program of `[tool_requires]` needs no path:

```ini
# conanfile.txt
[requires]
qt/6.12.1
protobuf/5.27.0
[tool_requires]
protobuf/5.27.0
```

```toml
[conan]
conanfile = "conanfile.txt"

[system-dependencies]
Qt6Core = "6"
protobuf = "*"

[[generate]]
name = "moc"
tool = "${pkg-config:Qt6Core:libexecdir}/moc"
for-each = "include/**/*.hpp"
containing = ["Q_OBJECT"]
args = ["${input}", "-o", "${output}"]
outputs = ["moc_${stem}.cpp"]

[[generate]]
name = "proto"
tool = "protoc"      # found in Conan's build environment
for-each = "proto/*.proto"
args = ["--cpp_out=${output-dir}", "${input}"]
outputs = ["${stem}.pb.cc", "${stem}.pb.h"]
```

```console
$ fracht build
  Installing conanfile.txt (Conan 2.35.0)
…
  Generating app moc include/app/window.hpp
  Generating app proto proto/greet.proto
   Compiling app generated/moc/include/app/moc_window.cpp
   Compiling app generated/proto/proto/greet.pb.cc
…
```

- Both tools start with nothing exported in the shell: `moc` finds Qt's shared libraries through the run environment, and `protoc` is found in `PATH` of the build environment.
- For a variable that both environments set, the build environment wins, and its directories come first in `PATH`: the programs of `[tool_requires]` are those meant to run during a build.
- The steps of dependencies get the same environments, those of the root package's `[conan]`, or of the workspace's top.
- Compilers, the linker and CMake get neither; `[run.env]` is not part of a tool's environment.
- What Conan's scripts set is part of each step's fingerprint: a new install that changes it runs the steps again. `fracht metadata` reports, under `generate[].program`, the program a build would run.

## A script of your own

A Python script that turns a CSV file into a table:

```toml
[[generate]]
name = "colors"
tool = "python3"
inputs = ["tools/make_colors.py", "data/colors.csv"]
args = ["tools/make_colors.py", "data/colors.csv", "${output}", "${output:2}"]
outputs = ["colors.cpp", "colors.hpp"]
```

```python
import csv, sys

source, header = sys.argv[3], sys.argv[4]
rows = list(csv.reader(open(sys.argv[2])))
with open(header, "w") as out:
    out.write("#pragma once\nextern const char* const color_names[%d];\n" % len(rows))
with open(source, "w") as out:
    out.write('#include "colors.hpp"\nconst char* const color_names[] = {\n')
    out.writelines('    "%s",\n' % name for name, *_ in rows)
    out.write("};\n")
```

- The script is in `inputs`, so editing it runs it again. fracht does not know what a tool reads unless `for-each` or `inputs` says so.
- `${output}` and `${output:2}` are the absolute paths of the two outputs; the sources of the package include `"colors.hpp"`.
- `tool = "python3"` is searched for in `PATH`, with [`[conan]`](#tools-from-conan) after Conan's directories. Name a file, such as `tool = "tools/make_colors.py"` with a `#!` line, to run the script itself.
- `fracht package` packs the files that `inputs` and `for-each` match and a tool file in the package, even outside `include/`, `src/` and `tests/`, so the step runs where the package is built.

## A generator of your own, built by fracht

A tool can be a program that fracht builds: one of your own, or one from a registry. Name its package under [`[build-dependencies]`]({{< relref "reference/manifest.md#build-dependencies" >}}) and the program as `${bin:<package>}`. In a workspace, the generator can be a member:

```toml
# Fracht.toml at the top
[workspace]
members = ["app", "tools/schemac"]
```

```toml
# app/Fracht.toml
[build-dependencies]
schemac = { path = "../tools/schemac" }

[[generate]]
name = "schema"
tool = "${bin:schemac}"
for-each = "schemas/*.schema"
args = ["${input}", "-o", "${output}"]
outputs = ["${stem}.hpp"]
```

```console
$ fracht run -p app
   Compiling schemac src/main.cpp
     Linking schemac
  Generating app schema schemas/greeting.schema
   Compiling app src/main.cpp
     Linking app
    Finished dev profile in 1.35s
     Running build/dev/app/bin/app
greeting v1
```

- fracht builds `schemac`, with its dependencies, before the step runs, for the machine that builds and with the profile of the build. `${bin:schemac}` is the path of the program it built.
- A program can also be an argument, such as a plugin of `protoc`: `args = ["--plugin=protoc-gen-x=${bin:protoc-gen-x}", "--x_out=${output-dir}", "proto/app.proto"]`. `${bin:<package>:<program>}` names a program of the package other than the one named like it.
- An edit of the generator builds it again. The steps that run it run again only if the program it gives differs, byte for byte, from the one they last ran.
- `fracht compdb` and `fracht tidy` build the generators too, since they run the steps.
- With `--target`, the generator is built with the compiler that fracht uses without `--target`, found in `PATH`; `CXX`, `CC` and `AR` name the target's compiler and do not apply to it.

## What fracht does with generated files

- `fracht build`, `run`, `test` and `bundle` run the steps first. `fracht compdb` and `fracht tidy` run them as well, so that `compile_commands.json` lists the generated sources and the files exist when an editor or clang-tidy reads them.
- A step that is up to date does not run, but prints what its tool printed when it last ran under a `Fresh` line, as a compiler's warnings are repeated: `Fresh app resources` followed by the tool's text on a build where nothing changed does not mean that `rcc` ran again.
- `fracht fmt` and `fracht tidy --fix` never change them.
- `fracht clean` removes them with the rest of `build/`.
- `fracht metadata` lists each step with its tool and directory, and `fracht doctor` shows where each tool was found. For a program that fracht builds, both name the build-dependency instead: `built-from` in `fracht metadata`, `built from package` in `fracht doctor`.
- A dependency's steps run in the dependency's directory and write into its own build directory. Its generated headers are its own, unless the step is [`public`](#headers-for-the-packages-that-use-yours).

## See also

- [`[[generate]]`]({{< relref "reference/manifest.md#generate" >}})
- [What a dependency can run]({{< relref "guide/dependencies.md#what-a-dependency-can-run" >}})
- [Limitations]({{< relref "reference/limitations.md" >}})
