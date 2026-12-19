---
title: Templates
weight: 70
---
`cpak new` and `cpak init` create files from a template. The built-in template
is what [First project]({{< relref "getting-started/first-project.md" >}})
shows. It is compiled into the cpak executable.

```
$ cpak new tool                 # application with the built-in template
$ cpak new mylib --lib          # no src/main.cpp
$ cpak new old --cxx-std 11
$ cpak new x --template company
```

`--lib` leaves out the `bin` layer (below). `--name` sets the package name
for a directory whose name is not a valid package name: lowercase letters,
digits, `-` and `_`, starting with a letter, at most 64 characters.

## Your own template

A user template is a directory in `~/.cpak/templates/<name>/` (below
`CPAK_HOME` if set) with two sub-directories:

- `base/` holds the files every package gets;
- `bin/` holds the files only an application gets (not with `--lib`); a file
  there replaces a file of the same path from `base/`.

File names and file contents may contain these placeholders:

| Placeholder | Replaced with |
|---|---|
| `{{name}}` | the package name |
| `{{ident}}` | the name as a C++ identifier (`-` becomes `_`) |
| `{{cxx_std}}` | the standard, such as `17` |
| `{{license}}` | the licence from `--license`, `MIT` without it |

Hidden files such as `.gitignore` are included. `cpak new` refuses a
destination that exists and is not empty. `cpak init` keeps files that exist
and only adds the others. After the files are written, cpak makes sure
`include/`, `src/` and `tests/` exist.

`--template <name>` selects `templates/<name>/`. A directory called `default`
replaces the built-in template for everyone using this home. A name that does
not exist is an error that points to `--eject-template`.

## Ejecting the built-in template

```
$ cpak new --eject-template ~/.cpak/templates/company
     Created template with 8 files in /home/you/.cpak/templates/company
```

This writes the built-in template, in the form cpak reads it (`base/` and
`bin/`), as a starting point for your own.

## Licence of the generated files

The files that `cpak new`, `cpak init` and `--eject-template` write are free
of the conditions of cpak's own licence: you may use, change and pass them on
for any purpose, without a notice. The `license` line in the new `Cpak.toml`
names the licence of your package, not of cpak.
