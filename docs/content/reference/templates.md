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

```text
~/.fracht/templates/company/
├── base/
│   ├── Fracht.toml
│   ├── include/{{name}}/{{name}}.hpp
│   ├── src/{{name}}.cpp
│   └── tests/{{name}}_test.cpp
└── bin/
    └── src/main.cpp
```

`base/` is required. An application, which is what `fracht new` creates without `--lib`, also needs its program from `bin/`: a file `bin/src/main.*`. A template that lacks either is an error that shows this layout, so a template whose files sit directly in `templates/<name>/` is not mistaken for an empty one.

`--template <name>` selects `templates/<name>/`. It takes a name, not a path: a value with `/` or `\` is an error that says where templates live. A template named `default` replaces the built-in template for everyone who uses this home. A name that does not exist is an error that points to `--eject-template`.

`--eject-template <DIR>` writes the built-in template to `DIR` in this form, as a starting point, and creates no package.

## Placeholders

File names and file contents may contain placeholders:

| Placeholder | Replaced with |
|---|---|
| `{{name}}` | The package name. |
| `{{ident}}` | The name as a C++ identifier: `-` becomes `_`. |
| `{{cxx_std}}` | The standard, such as `17`. |
| `{{license}}` | The value of `--license`, or `MIT`. |

Any other word in double braces, such as `{{author}}`, is an error that names the file and the placeholder. Double braces around anything that is not a single word, as in the C++ `std::array<int, 2> a{{1, 2}};`, are left as they are. A file that is not UTF-8 text, such as an image, is copied as it is, without replacing anything in it; its name is still filled in.

Hidden files such as `.gitignore` are included. `fracht new` refuses a destination that exists and is not empty. `fracht init` keeps existing files and adds the others; to an existing `.gitignore` it appends the lines of the template's that it lacks. Afterwards, fracht makes sure `include/`, `src/` and `tests/` exist.

## License of generated files

The files that `fracht new`, `fracht init` and `--eject-template` write carry no license conditions from fracht. You may use, change and pass them on for any purpose, without a notice. The `license` line in the new `Fracht.toml` names the license of your package, not of fracht.
