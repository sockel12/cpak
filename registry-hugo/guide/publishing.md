# Publishing

> package, publish and yank.

This page covers packing a package, publishing it to a registry, and yanking a version. You need a configured registry; see [Configuration](https://sockel12.github.io/fracht/reference/configuration.md).

## Package

```console
$ fracht package --list
Fracht.toml
include/base/base.hpp
src/base.cpp
tests/base_test.cpp
$ fracht package
    Packaged 4 files, 409 bytes, sha256 6551efcc... into /home/me/base/build/package/base-0.1.0.fracht
```

`fracht package` writes `build/package/<name>-<version>.fracht`, a gzip-compressed tar file. `--list` prints the files without writing anything. `--index-line` also prints the line that describes the version in a registry's index, on standard output while the status goes to standard error:

```json
{"name":"base","vers":"0.1.0","cxx-std":"17","deps":[],"sha256":"6551efcc...","yanked":false}
```

The archive contains:

- `Fracht.toml`;
- top-level files whose names start with `LICENSE`, `COPYING`, `NOTICE` or `README`;
- for a package with the fixed layout, everything below `include/`, `src/` and `tests/`;
- for a package that CMake builds or that names its own `sources`, and has no `[source]`, all files except `Fracht.lock`, `build/`, `vendor/` and `upstream/`;
- for a recipe, nothing else; the code comes from `[source]`.

Files and directories whose names start with a dot are left out. Inside a git work tree, so is every file that git ignores. A symbolic link is packaged as what it points to, and one that leads out of the package is an error. Executable files stay executable. The details are under [`fracht package`](https://sockel12.github.io/fracht/commands/fracht-package.md); check the result with `fracht package --list`. Packing the same package twice gives the same checksum.

All `[dependencies]` of a published package must come from registries. `fracht package` refuses `path`, `git` and `url` dependencies. `[dev-dependencies]` are not listed and not checked.

## Publish

```console
$ fracht publish
   Published base 0.1.0 to registry `default`
$ fracht publish --registry company
$ fracht publish --dry-run
     Skipped upload of base 0.1.0 to registry `default` (dry run)
```

`fracht publish` packs the package and uploads it. It does not build or test the package first. `--dry-run` does everything except the upload.

Versions are immutable. Publishing a version that exists fails:

```text
error: registry `default` refused a 1.0.0 (409): this version is already published and versions are immutable
```

Publishing needs the registry's token. Registries that run the `fracht-registry` server take the archive through their API. For a registry that is plain storage, fracht writes the files itself; two people publishing the same package at the same moment can overwrite each other's index line. A registry whose index is a git repository, such as one on Gitea or GitHub, cannot be written that way: publish and yank there by hand. See [Registry hosting](https://sockel12.github.io/fracht/reference/registry-hosting.md).

### Publishing to a registry other than `default`

A dependency without `registry` comes from `default` for you, but a dependency in an index line without `registry` comes from the registry that holds the line. So when fracht writes the index line for `--registry company`, it adds `"registry":"default"` to every dependency that does not name a registry, and leaves the name out for dependencies from `company` itself.

Registry names are local to each `config.toml`. Users of the package must know the registry under the same name as you do, here `default`; otherwise fracht tells them which name the index line asks for.

The `fracht-registry` server writes index lines itself, from the `Fracht.toml` in the archive, and does not add these names. `fracht publish` prints a note when this can happen; give such dependencies `registry = "default"` in `Fracht.toml` before you publish there.

## Yank

```console
$ fracht yank 0.1.0 --registry company
      Yanked base 0.1.0 in registry `company`
$ fracht yank 0.1.0 --registry company --undo
    Restored base 0.1.0 in registry `company`
```

A yanked version is not chosen by new resolutions. Projects whose `Fracht.lock` names it keep building. Nothing is deleted.

Run `fracht yank` inside the package, or pass `--package <name>` to yank from anywhere. Yanking needs the registry's token.

## See also

- [Registry hosting](https://sockel12.github.io/fracht/reference/registry-hosting.md), [Registry server](https://sockel12.github.io/fracht/reference/registry-server.md)
- [`fracht package`](https://sockel12.github.io/fracht/commands/fracht-package.md), [`fracht publish`](https://sockel12.github.io/fracht/commands/fracht-publish.md), [`fracht yank`](https://sockel12.github.io/fracht/commands/fracht-yank.md)
