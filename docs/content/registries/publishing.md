---
title: Publishing
weight: 20
---
## package

```
$ cpak package --list
Cpak.toml
include/base/base.hpp
src/base.cpp
tests/base_test.cpp
$ cpak package
    Packaged 4 files, 409 bytes, sha256 6551efcc... into build/package/base-0.1.0.cpak
$ cpak package --index-line
{"name":"base","vers":"0.1.0","cxx-std":"17","deps":[],"sha256":"6551efcc...","yanked":false}
```

`cpak package` writes `build/package/<name>-<version>.cpak`. `--list` only
prints the files. `--index-line` also prints the line that describes the
version in a registry's index
([Registry protocol]({{< relref "reference/registry-protocol.md" >}})); a registry
that is a git repository needs that line added by hand.

What goes into the archive:

- `Cpak.toml`;
- top-level files whose names start with `LICENSE`, `COPYING`, `NOTICE` or
  `README`;
- for a package with the fixed layout: everything below `include/`, `src/` and
  `tests/`;
- for a package with its own `sources` and no `[source]`: all files except
  `Cpak.lock`, `build/`, `vendor/` and `upstream/`;
- for a recipe (a package with `[source]`): nothing else. The code is
  downloaded from `[source]`.

Files and directories whose names start with a dot are never included. The
archive is reproducible: files in path order, fixed modification time.
Publishing the same package twice gives the same checksum.

A package can be published only if all its `[dependencies]` come from
registries. `[dev-dependencies]` are not listed in the index and not checked.
cpak does not build or test the package before it publishes it.

## publish

```
$ cpak publish --registry local
   Published base 0.1.0 to registry `local`
```

`--registry <name>` picks the registry (default: `default`). `--dry-run`
packs and checks everything and skips the upload:

```
     Skipped upload of base 0.1.0 to registry `local` (dry run)
```

How the upload works depends on the registry's `config.json`
([Registry protocol]({{< relref "reference/registry-protocol.md" >}})):

- With an `api` key (the `cpak-registry` server), cpak sends the archive to
  `PUT {api}/api/v1/packages/{name}/{version}` with the registry's credentials.
  The server checks and indexes it.
- Without `api`, the registry is plain storage and cpak writes it directly:
  it reads the package's index file, refuses if the version is already there
  (409), writes the archive to the URL that the `dl` template gives, then
  writes the new index file. Both writes are `PUT` requests, or plain file
  writes for a directory or `file://` registry. Two people publishing the
  same package at the same moment can overwrite each other's index line;
  nothing prevents that.

Versions are immutable. Publishing a version that exists fails:

```
error: registry `local` refused base 0.1.0 (409): base 0.1.0 is already published and versions are immutable; publish a new version instead
```

A registry's refusal is shown as `refused <package> <version> (<status>):
<what the server said>`.

## yank

```
$ cpak yank 0.1.0 --registry local
      Yanked base 0.1.0 in registry `local`
note: projects that have it in their lockfile keep building; it is no longer chosen anew
$ cpak yank 0.1.0 --registry local --undo
    Restored base 0.1.0 in registry `local`
```

Yanking marks a version `"yanked": true` in the index. New resolutions pass
it over; a `Cpak.lock` that names it keeps using it. Nothing is deleted.
`--package <name>` yanks a package other than the one in the current directory
and needs no `Cpak.toml`, so it can run outside a package. Without
`--package` it must run inside the package. The settings of the project
(`.cpak/config.toml`) apply only when it runs inside a package. `--undo` takes the mark back. With a server
that offers the API it sends `PUT` or `DELETE` on the `yank` URL; otherwise it
rewrites the index file.

The same upload and yank steps need credentials only if the registry's `auth`
is set. See [Configuring registries]({{< relref "registries/configuration.md" >}}).
