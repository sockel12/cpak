---
title: Templates
weight: 50
summary: Own templates for fracht new and fracht init.
---
`fracht new` and `fracht init` create files from a template. The built-in template is part of the fracht binary. This page covers writing your own.

```console
$ fracht new x --template company
$ fracht new --eject-template ~/.fracht/templates/company
     Created template with 8 files in /home/you/.fracht/templates/company
```

## Structure

A template is a directory `~/.fracht/templates/<name>/` (below `FRACHT_HOME` if set) with two subdirectories:

| Directory | Contents |
|---|---|
| `base/` | Files every package gets. |
| `bin/` | Files only an application gets, not with `--lib`. A file here replaces the file of the same path in `base/`. |

`--template <name>` selects `templates/<name>/`. A template named `default` replaces the built-in template for everyone who uses this home. A name that does not exist is an error that points to `--eject-template`.

`--eject-template <DIR>` writes the built-in template to `DIR` in this form, as a starting point, and creates no package.

## Placeholders

File names and file contents may contain placeholders:

| Placeholder | Replaced with |
|---|---|
| `{{name}}` | The package name. |
| `{{ident}}` | The name as a C++ identifier: `-` becomes `_`. |
| `{{cxx_std}}` | The standard, such as `17`. |
| `{{license}}` | The value of `--license`, or `MIT`. |

Hidden files such as `.gitignore` are included. `fracht new` refuses a destination that exists and is not empty. `fracht init` keeps existing files and adds the others. Afterwards, fracht makes sure `include/`, `src/` and `tests/` exist.

## License of generated files

The files that `fracht new`, `fracht init` and `--eject-template` write carry no license conditions from fracht. You may use, change and pass them on for any purpose, without a notice. The `license` line in the new `Fracht.toml` names the license of your package, not of fracht.
